//! macOS install: `~/Applications/shotclip.app` (a menu-bar-only bundle, so Screen Recording
//! permission and Spotlight see one stable app), a LaunchAgent that keeps the menu-bar icon
//! and the Cmd+Shift+4 hotkey running (`shotclip tray`), and a LaunchAgent that runs
//! `shotclip update` every 10 minutes.
//!
//! macOS owns Cmd+Shift+4 ("Save picture of selected area"), and a system shortcut wins over
//! an app's hotkey, so install turns that one system shortcut off (uninstall turns it back on),
//! the same thing CleanShot asks you to do by hand.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

const BUNDLE_ID: &str = "io.github.jrmatos.shotclip";
const TRAY_LABEL: &str = "io.github.jrmatos.shotclip";
const UPDATE_LABEL: &str = "io.github.jrmatos.shotclip.update";
const UPDATE_EVERY_S: u32 = 600;
/// `com.apple.symbolichotkeys` id of "Save picture of selected area as a file" (Cmd+Shift+4).
const SYSTEM_AREA_SHORTCUT: &str = "30";

fn home() -> Result<PathBuf> {
    dirs::home_dir().context("no home directory")
}

pub fn app_dir() -> Result<PathBuf> {
    Ok(home()?.join("Applications/shotclip.app"))
}

fn app_binary() -> Result<PathBuf> {
    Ok(app_dir()?.join("Contents/MacOS/shotclip"))
}

fn agent_plist(label: &str) -> Result<PathBuf> {
    Ok(home()?.join(format!("Library/LaunchAgents/{label}.plist")))
}

fn log_path() -> Result<PathBuf> {
    Ok(home()?.join("Library/Logs/shotclip.log"))
}

fn uid() -> Result<String> {
    let out = Command::new("id").arg("-u").output()?;
    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}

fn run(cmd: &str, args: &[&str]) -> Result<()> {
    let out = Command::new(cmd)
        .args(args)
        .output()
        .with_context(|| format!("running {cmd}"))?;
    if !out.status.success() {
        bail!(
            "{cmd} {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn info_plist() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>{BUNDLE_ID}</string>
  <key>CFBundleName</key><string>shotclip</string>
  <key>CFBundleDisplayName</key><string>shotclip</string>
  <key>CFBundleExecutable</key><string>shotclip</string>
  <key>CFBundleIconFile</key><string>shotclip</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>{version}</string>
  <key>CFBundleVersion</key><string>{version}</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
"#,
        version = crate::TOOL.version
    )
}

/// `.icns` with PNG payloads (supported since 10.7): (type, pixel size) pairs.
fn icns() -> Vec<u8> {
    let entries: [(&[u8; 4], u32); 8] = [
        (b"ic11", 32),
        (b"ic12", 64),
        (b"ic07", 128),
        (b"ic13", 256),
        (b"ic08", 256),
        (b"ic14", 512),
        (b"ic09", 512),
        (b"ic10", 1024),
    ];
    let mut body = Vec::new();
    for (kind, size) in entries {
        let png = crate::icon::app_icon_png(size);
        body.extend_from_slice(kind);
        body.extend_from_slice(&(png.len() as u32 + 8).to_be_bytes());
        body.extend_from_slice(&png);
    }
    let mut out = b"icns".to_vec();
    out.extend_from_slice(&(body.len() as u32 + 8).to_be_bytes());
    out.extend_from_slice(&body);
    out
}

fn agent(label: &str, exe: &Path, args: &[&str], extra: &str) -> Result<String> {
    let log = xml_escape(&log_path()?.to_string_lossy());
    let mut argv = format!("<string>{}</string>", xml_escape(&exe.to_string_lossy()));
    for a in args {
        argv.push_str(&format!("<string>{a}</string>"));
    }
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{label}</string>
  <key>ProgramArguments</key><array>{argv}</array>
  <key>LimitLoadToSessionType</key><string>Aqua</string>
  <key>StandardOutPath</key><string>{log}</string>
  <key>StandardErrorPath</key><string>{log}</string>
{extra}</dict>
</plist>
"#
    ))
}

fn load_agent(label: &str, plist: &str) -> Result<()> {
    let path = agent_plist(label)?;
    std::fs::create_dir_all(path.parent().unwrap())?;
    unload_agent(label);
    std::fs::write(&path, plist)?;
    let domain = format!("gui/{}", uid()?);
    run(
        "launchctl",
        &["bootstrap", &domain, &path.to_string_lossy()],
    )
}

fn unload_agent(label: &str) {
    if let Ok(uid) = uid() {
        let _ = Command::new("launchctl")
            .args(["bootout", &format!("gui/{uid}/{label}")])
            .output();
    }
}

/// Turn macOS's own Cmd+Shift+4 on or off (it would otherwise swallow the key).
fn set_system_area_shortcut(enabled: bool) -> Result<()> {
    // 52 = '4', 21 = kVK_ANSI_4, 1179648 = Cmd|Shift: the stock binding, kept as-is
    let value = format!(
        "<dict><key>enabled</key><{enabled}/><key>value</key><dict>\
         <key>parameters</key><array><integer>52</integer><integer>21</integer>\
         <integer>1179648</integer></array><key>type</key><string>standard</string>\
         </dict></dict>"
    );
    run(
        "defaults",
        &[
            "write",
            "com.apple.symbolichotkeys",
            "AppleSymbolicHotKeys",
            "-dict-add",
            SYSTEM_AREA_SHORTCUT,
            &value,
        ],
    )?;
    // makes the change live without logging out
    let _ = Command::new(
        "/System/Library/PrivateFrameworks/SystemAdministration.framework/Resources/activateSettings",
    )
    .arg("-u")
    .output();
    Ok(())
}

/// Ad-hoc sign the bundle so its seal matches the (possibly just swapped) binary.
pub fn resign_bundle() {
    if let Ok(app) = app_dir()
        && app.exists()
    {
        let _ = Command::new("codesign")
            .args(["--force", "--sign", "-"])
            .arg(&app)
            .output();
    }
}

/// Restart the menu-bar agent onto the current binary (after an update).
pub fn restart_tray() {
    if let Ok(uid) = uid() {
        let _ = Command::new("launchctl")
            .args(["kickstart", "-k", &format!("gui/{uid}/{TRAY_LABEL}")])
            .output();
    }
}

pub fn install() -> Result<()> {
    let app = app_dir()?;
    let contents = app.join("Contents");
    std::fs::create_dir_all(contents.join("MacOS"))?;
    std::fs::create_dir_all(contents.join("Resources"))?;
    let bin = app_binary()?;
    let me = std::env::current_exe()?.canonicalize()?;
    if bin.canonicalize().ok().as_deref() != Some(me.as_path()) {
        // copy to a temp name and rename: replacing a running binary in place can crash it
        let staged = bin.with_extension("new");
        std::fs::copy(&me, &staged).context("copying the binary into the app bundle")?;
        std::fs::rename(&staged, &bin)?;
    }
    std::fs::write(contents.join("Info.plist"), info_plist())?;
    std::fs::write(contents.join("Resources/shotclip.icns"), icns())?;
    resign_bundle();
    // downloaded with a browser? don't let Gatekeeper's quarantine block the agents
    let _ = Command::new("xattr")
        .args(["-dr", "com.apple.quarantine"])
        .arg(&app)
        .output();
    println!("installed {}", app.display());

    // `shotclip` on the command line
    let link = home()?.join(".local/bin/shotclip");
    if let Some(dir) = link.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&bin, &link)?;
    println!(
        "linked {} (add ~/.local/bin to PATH to use it)",
        link.display()
    );

    match set_system_area_shortcut(false) {
        Ok(()) => println!("turned off macOS's own Cmd+Shift+4 so shotclip gets it"),
        Err(e) => println!(
            "could not turn off macOS's Cmd+Shift+4 ({e:#}): do it in System Settings › \
             Keyboard › Keyboard Shortcuts › Screenshots"
        ),
    }

    let tray = agent(
        TRAY_LABEL,
        &bin,
        &["tray"],
        "  <key>RunAtLoad</key><true/>\n  <key>ProcessType</key><string>Interactive</string>\n  \
         <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>\n",
    )?;
    load_agent(TRAY_LABEL, &tray)?;
    println!("menu-bar icon + Cmd+Shift+4: LaunchAgent {TRAY_LABEL} (starts at login)");

    let update = agent(
        UPDATE_LABEL,
        &bin,
        &["update"],
        &format!("  <key>StartInterval</key><integer>{UPDATE_EVERY_S}</integer>\n"),
    )?;
    load_agent(UPDATE_LABEL, &update)?;
    println!(
        "auto-update: LaunchAgent {UPDATE_LABEL} (every {} min)",
        UPDATE_EVERY_S / 60
    );
    println!(
        "first capture: macOS asks for Screen Recording permission for shotclip. Allow it in \
         System Settings › Privacy & Security › Screen & System Audio Recording."
    );
    Ok(())
}

pub fn uninstall() -> Result<()> {
    for label in [TRAY_LABEL, UPDATE_LABEL] {
        unload_agent(label);
        if let Ok(p) = agent_plist(label) {
            let _ = std::fs::remove_file(p);
        }
    }
    if let Err(e) = set_system_area_shortcut(true) {
        println!("could not turn macOS's Cmd+Shift+4 back on: {e:#}");
    }
    println!(
        "removed the menu-bar agent and update agent, and gave Cmd+Shift+4 back to macOS; \
         delete {} and ~/.local/bin/shotclip to finish",
        app_dir()?.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn icns_lengths_add_up() {
        let data = super::icns();
        assert_eq!(&data[..4], b"icns");
        let total = u32::from_be_bytes(data[4..8].try_into().unwrap()) as usize;
        assert_eq!(total, data.len());
        let mut i = 8;
        while i < data.len() {
            i += u32::from_be_bytes(data[i + 4..i + 8].try_into().unwrap()) as usize;
        }
        assert_eq!(i, data.len());
    }
}
