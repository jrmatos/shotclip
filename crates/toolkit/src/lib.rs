//! Shared plumbing for shotclip: build identity, self-update from GitHub
//! Releases, single-instance locks, and per-OS install helpers.
//!
//! Every tool is released by CI as `<tool>-<git sha>` with one raw binary asset per target,
//! named `<tool>-<target triple>[.exe]`. The installed binary polls for a newer release and
//! replaces itself, so pushing to `main` updates the machine.

pub mod lock;
pub mod update;

#[cfg(target_os = "linux")]
pub mod linux;

/// Identity of a tool binary. Build with [`tool!`].
#[derive(Clone, Copy, Debug)]
pub struct Tool {
    pub name: &'static str,
    pub version: &'static str,
    /// Short git sha in CI release builds, `dev` for local builds.
    pub build_id: &'static str,
    pub target: &'static str,
    /// GitHub `owner/repo` that publishes the releases.
    pub repo: &'static str,
}

impl Tool {
    pub fn release_tag(&self, build_id: &str) -> String {
        format!("{}-{}", self.name, build_id)
    }

    pub fn asset_name(&self) -> String {
        format!(
            "{}-{}{}",
            self.name,
            self.target,
            std::env::consts::EXE_SUFFIX
        )
    }

    pub fn describe(&self) -> String {
        format!(
            "{} {} (build {}, {})",
            self.name, self.version, self.build_id, self.target
        )
    }
}

/// Expands to a [`Tool`] for the calling crate. Needs the tool's `build.rs` to export
/// `BUILD_ID` and `BUILD_TARGET` (see `tools/shotclip/build.rs`).
#[macro_export]
macro_rules! tool {
    ($repo:expr) => {
        $crate::Tool {
            name: env!("CARGO_PKG_NAME"),
            version: env!("CARGO_PKG_VERSION"),
            build_id: env!("BUILD_ID"),
            target: env!("BUILD_TARGET"),
            repo: $repo,
        }
    };
}
