//! Put an image on the clipboard in a way that survives this process exiting.

use anyhow::Result;
use image::RgbaImage;

/// Linux: hand the PNG to `wl-copy` (Wayland) or `xclip` (X11). Both fork a background owner
/// that keeps serving the clipboard after we exit, which a short-lived tool needs.
#[cfg(target_os = "linux")]
pub fn copy_image(img: &RgbaImage) -> Result<()> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    use anyhow::{Context, bail};

    let png = crate::app::encode_png(img)?;
    let mut candidates: Vec<(&str, &[&str])> = vec![];
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        candidates.push(("wl-copy", &["--type", "image/png"]));
    }
    candidates.push((
        "xclip",
        &["-selection", "clipboard", "-t", "image/png", "-i"],
    ));

    for (cmd, args) in candidates {
        let Ok(mut child) = Command::new(cmd).args(args).stdin(Stdio::piped()).spawn() else {
            continue;
        };
        child.stdin.take().context("stdin")?.write_all(&png)?;
        let status = child.wait()?;
        if status.success() {
            return Ok(());
        }
    }
    bail!("no clipboard helper worked; install wl-clipboard (Wayland) or xclip (X11)")
}

/// Text currently on the clipboard, if any.
#[cfg(target_os = "linux")]
pub fn paste_text() -> Option<String> {
    use std::process::Command;
    let mut candidates: Vec<(&str, &[&str])> = vec![];
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        candidates.push(("wl-paste", &["--no-newline", "--type", "text"]));
    }
    candidates.push(("xclip", &["-selection", "clipboard", "-o"]));
    candidates.into_iter().find_map(|(cmd, args)| {
        let out = Command::new(cmd).args(args).output().ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"))
            .filter(|s| !s.is_empty())
    })
}

#[cfg(not(target_os = "linux"))]
pub fn paste_text() -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok()
}

/// Windows / macOS: the OS clipboard keeps data after the process exits.
#[cfg(not(target_os = "linux"))]
pub fn copy_image(img: &RgbaImage) -> Result<()> {
    let data = arboard::ImageData {
        width: img.width() as usize,
        height: img.height() as usize,
        bytes: std::borrow::Cow::Borrowed(img.as_raw()),
    };
    arboard::Clipboard::new()?.set_image(data)?;
    Ok(())
}
