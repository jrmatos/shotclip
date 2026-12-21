//! Self-update from GitHub Releases. Anonymous by default (the repo is public); a token in
//! `GH_TOKEN` / `GITHUB_TOKEN` is used when set, e.g. to lift the API rate limit.

use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;

use crate::Tool;

pub struct Release {
    pub tag: String,
    pub asset_url: String,
}

pub enum Outcome {
    UpToDate(String),
    Updated { from: String, to: String },
}

fn token() -> Option<String> {
    for var in ["GH_TOKEN", "GITHUB_TOKEN"] {
        if let Ok(t) = std::env::var(var)
            && !t.trim().is_empty()
        {
            return Some(t.trim().to_owned());
        }
    }
    None
}

fn get(url: &str, accept: &str, token: Option<&str>) -> Result<ureq::http::Response<ureq::Body>> {
    let mut req = ureq::get(url)
        .header("User-Agent", "shotclip-updater")
        .header("Accept", accept)
        .header("X-GitHub-Api-Version", "2022-11-28");
    if let Some(t) = token {
        req = req.header("Authorization", format!("Bearer {t}"));
    }
    req.call().map_err(|e| match e {
        ureq::Error::StatusCode(404) if token.is_none() => {
            anyhow!("{url}: 404 (no release yet?)")
        }
        e => anyhow!("{url}: {e}"),
    })
}

/// Newest non-draft release of this tool that ships an asset for our target.
pub fn latest(tool: &Tool) -> Result<Release> {
    let token = token();
    let url = format!(
        "https://api.github.com/repos/{}/releases?per_page=30",
        tool.repo
    );
    let body = get(&url, "application/vnd.github+json", token.as_deref())?
        .body_mut()
        .read_to_string()?;
    let releases: Vec<Value> = serde_json::from_str(&body).context("parsing releases")?;
    let prefix = format!("{}-", tool.name);
    let asset = tool.asset_name();
    // The API does NOT list releases newest-first (it orders by the tagged commit), so pick
    // the most recently *published* one ourselves. ISO-8601 timestamps sort as strings.
    releases
        .iter()
        .filter(|r| !r["draft"].as_bool().unwrap_or(false))
        .filter(|r| {
            r["tag_name"]
                .as_str()
                .is_some_and(|t| t.starts_with(&prefix))
        })
        .filter_map(|r| {
            let url = r["assets"]
                .as_array()?
                .iter()
                .find(|a| a["name"] == asset.as_str())?["url"]
                .as_str()?
                .to_owned();
            let published = r["published_at"].as_str().unwrap_or_default().to_owned();
            Some((
                published,
                Release {
                    tag: r["tag_name"].as_str()?.to_owned(),
                    asset_url: url,
                },
            ))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, r)| r)
        .ok_or_else(|| {
            anyhow!(
                "no {} release with asset {asset} in {}",
                tool.name,
                tool.repo
            )
        })
}

/// Replace the running executable with the latest release if it differs from ours.
pub fn update(tool: &Tool) -> Result<Outcome> {
    let current = tool.release_tag(tool.build_id);
    let release = latest(tool)?;
    if release.tag == current {
        return Ok(Outcome::UpToDate(current));
    }
    let token = token();
    // A local build pushed before CI finished is newer than the latest release; replacing it
    // would downgrade. Only move forward when GitHub says our commit is behind the release's.
    let release_sha = release
        .tag
        .strip_prefix(&format!("{}-", tool.name))
        .unwrap_or(&release.tag);
    let url = format!(
        "https://api.github.com/repos/{}/compare/{release_sha}...{}",
        tool.repo, tool.build_id
    );
    let status = get(&url, "application/vnd.github+json", token.as_deref())
        .and_then(|mut r| Ok(r.body_mut().read_to_string()?))
        .ok()
        .and_then(|body| serde_json::from_str::<Value>(&body).ok())
        .and_then(|v| v["status"].as_str().map(str::to_owned));
    // "ahead" or "identical": ours is as new or newer. No answer (offline, or a commit GitHub
    // has never seen): leave the binary alone and try again next time.
    // A build without a commit id ("dev") can't be compared and is always replaced.
    let is_commit =
        tool.build_id.len() >= 7 && tool.build_id.chars().all(|c| c.is_ascii_hexdigit());
    if is_commit && !matches!(status.as_deref(), Some("behind" | "diverged")) {
        return Ok(Outcome::UpToDate(current));
    }
    let bytes = get(
        &release.asset_url,
        "application/octet-stream",
        token.as_deref(),
    )?
    .body_mut()
    .with_config()
    .limit(512 << 20)
    .read_to_vec()?;
    if bytes.len() < 1024 {
        bail!(
            "downloaded asset is suspiciously small ({} bytes)",
            bytes.len()
        );
    }
    let exe = std::env::current_exe()?;
    let staged = exe.with_extension("update");
    std::fs::write(&staged, &bytes)?;
    make_executable(&staged)?;
    let swapped = self_replace::self_replace(&staged);
    let _ = std::fs::remove_file(&staged);
    swapped.context("replacing executable")?;
    Ok(Outcome::Updated {
        from: current,
        to: release.tag,
    })
}

#[cfg(unix)]
fn make_executable(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    Ok(())
}

#[cfg(not(unix))]
fn make_executable(_: &Path) -> Result<()> {
    Ok(())
}
