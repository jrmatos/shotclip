//! `shotclip install` / `uninstall`: put the binary on PATH, bind the hotkey, enable updates.
//! Linux: GNOME shortcut + systemd user units (below). macOS: an app bundle + LaunchAgents
//! (`install/macos.rs`).

use anyhow::Result;

/// The capture hotkey, as shown in the UI.
#[cfg(target_os = "macos")]
pub const SHORTCUT: &str = "Cmd+Shift+4";
#[cfg(not(target_os = "macos"))]
pub const SHORTCUT: &str = "Alt+Shift+4";

#[cfg(target_os = "linux")]
mod imp {
    use anyhow::Result;
    use toolkit::linux;

    const SHORTCUT_ID: &str = "shotclip-capture-area";
    const BINDING: &str = "<Shift><Alt>4";
    const UPDATE_EVERY_MIN: u32 = 10;

    pub const ICON_SIZES: [u32; 8] = [16, 24, 32, 48, 64, 128, 256, 512];

    /// Dock/app-grid entry + icons. Also refreshed at tray startup, so updates keep it current.
    pub fn desktop_entry(exe: &std::path::Path) -> Result<()> {
        let icons: Vec<(u32, Vec<u8>)> = ICON_SIZES
            .iter()
            .map(|&s| (s, crate::icon::app_icon_png(s)))
            .collect();
        linux::install_desktop_entry(
            "shotclip",
            "shotclip",
            "Capture and annotate screenshots",
            exe,
            "app",
            &icons,
        )
    }

    pub fn install() -> Result<()> {
        let exe = linux::install_binary("shotclip")?;
        println!("installed {}", exe.display());
        desktop_entry(&exe)?;
        println!("app icon + desktop entry: ~/.local/share/applications/shotclip.desktop");
        if linux::has_gnome() {
            linux::add_gnome_shortcut(
                SHORTCUT_ID,
                "shotclip: capture area",
                BINDING,
                &format!("{} capture", exe.display()),
            )?;
            println!("bound Alt+Shift+4 (GNOME custom shortcut)");
        } else {
            println!(
                "not GNOME: bind Alt+Shift+4 to `{} capture` in your desktop's shortcut settings",
                exe.display()
            );
        }
        linux::install_session_service("shotclip-tray", "shotclip tray icon", &exe, "tray")?;
        println!("tray icon: systemd user service shotclip-tray.service (starts at login)");
        linux::install_update_timer("shotclip", &exe, UPDATE_EVERY_MIN)?;
        println!(
            "auto-update: systemd user timer shotclip-update.timer (every {UPDATE_EVERY_MIN} min)"
        );
        Ok(())
    }

    pub fn uninstall() -> Result<()> {
        if linux::has_gnome() {
            linux::remove_gnome_shortcut(SHORTCUT_ID)?;
        }
        linux::remove_session_service("shotclip-tray")?;
        linux::remove_desktop_entry("shotclip", &ICON_SIZES);
        linux::remove_update_timer("shotclip")?;
        println!(
            "removed shortcut, tray icon and update timer; delete {} to finish",
            linux::bin_dir().join("shotclip").display()
        );
        Ok(())
    }
}

#[cfg(target_os = "macos")]
#[path = "install/macos.rs"]
pub mod imp;

// Windows still needs a resident hotkey process (the macOS one in `tray.rs` would port) and a
// login item / scheduled task for updates. Not built yet.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
mod imp {
    use anyhow::{Result, bail};

    pub fn install() -> Result<()> {
        bail!("install is implemented on Linux and macOS so far")
    }

    pub fn uninstall() -> Result<()> {
        bail!("uninstall is implemented on Linux and macOS so far")
    }
}

pub fn install() -> Result<()> {
    imp::install()
}

#[cfg(target_os = "linux")]
pub use imp::desktop_entry;

pub fn uninstall() -> Result<()> {
    imp::uninstall()
}
