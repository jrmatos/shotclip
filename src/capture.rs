//! Full-screen capture of the primary display, per platform.

use anyhow::Result;
use image::RgbaImage;

/// Linux: the xdg-desktop-portal Screenshot API (non-interactive). It is the only route that
/// works on GNOME Wayland; it also works on KDE and wlroots desktops with a portal backend.
#[cfg(target_os = "linux")]
pub fn screenshot() -> Result<RgbaImage> {
    use anyhow::{Context, bail};
    use ashpd::desktop::screenshot::Screenshot;

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let uri = rt
        .block_on(async {
            Screenshot::request()
                .interactive(false)
                .modal(false)
                .send()
                .await?
                .response()
        })
        .context("portal screenshot")?
        .uri()
        .as_str()
        .to_owned();
    let Some(path) = uri.strip_prefix("file://").map(percent_decode) else {
        bail!("unexpected screenshot uri {uri}");
    };
    let img = image::open(&path)
        .with_context(|| format!("loading {path}"))?
        .to_rgba8();
    // GNOME's portal writes the file into ~/Pictures; it is only our source, don't leave it
    let _ = std::fs::remove_file(&path);
    Ok(img)
}

#[cfg(target_os = "linux")]
fn percent_decode(s: &str) -> String {
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(hi), Some(lo)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push(hi << 4 | lo);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Windows / macOS: xcap (GDI/DXGI, CoreGraphics), one capture per monitor composited into a
/// single image laid out like the desktop, the same shape the Linux portal returns. Monitor
/// rects are in points on macOS (pixels on Windows); the canvas uses the sharpest monitor's
/// scale, so a Retina screen keeps its full resolution.
#[cfg(not(target_os = "linux"))]
pub fn screenshot() -> Result<RgbaImage> {
    use anyhow::{Context, bail};

    #[cfg(target_os = "macos")]
    if !ensure_permission() {
        let _ = std::process::Command::new("open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")
            .status();
        bail!(
            "shotclip needs Screen Recording permission: allow it in System Settings › Privacy & \
             Security › Screen & System Audio Recording, then try again"
        );
    }

    let mut shots = vec![];
    for m in xcap::Monitor::all()? {
        let rect = (m.x()?, m.y()?, m.width()?.max(1), m.height()?.max(1));
        let img = m.capture_image()?;
        let img = RgbaImage::from_raw(img.width(), img.height(), img.into_raw())
            .context("bad capture buffer")?;
        shots.push((rect, img));
    }
    if shots.len() == 1 {
        return Ok(shots.pop().unwrap().1);
    }
    let Some(scale) = shots
        .iter()
        .map(|((_, _, w, _), img)| img.width() as f64 / *w as f64)
        .reduce(f64::max)
    else {
        bail!("no monitor");
    };
    let x0 = shots.iter().map(|s| s.0.0).min().unwrap_or(0);
    let y0 = shots.iter().map(|s| s.0.1).min().unwrap_or(0);
    let x1 = shots
        .iter()
        .map(|s| s.0.0 + s.0.2 as i32)
        .max()
        .unwrap_or(1);
    let y1 = shots
        .iter()
        .map(|s| s.0.1 + s.0.3 as i32)
        .max()
        .unwrap_or(1);
    let px = |v: i32| (v as f64 * scale).round();
    let mut desktop = RgbaImage::new(px(x1 - x0) as u32, px(y1 - y0) as u32);
    for ((x, y, w, h), img) in shots {
        let (tw, th) = (px(w as i32) as u32, px(h as i32) as u32);
        let img = if img.dimensions() == (tw, th) {
            img
        } else {
            image::imageops::resize(&img, tw, th, image::imageops::FilterType::Triangle)
        };
        image::imageops::overlay(&mut desktop, &img, px(x - x0) as i64, px(y - y0) as i64);
    }
    Ok(desktop)
}

/// macOS: whether we may capture other apps' windows. Without Screen Recording permission the
/// capture silently contains only the wallpaper. Asks (system prompt, first time only) if not.
#[cfg(target_os = "macos")]
pub fn ensure_permission() -> bool {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGPreflightScreenCaptureAccess() -> bool;
        fn CGRequestScreenCaptureAccess() -> bool;
    }
    // SAFETY: plain C calls without arguments, available since macOS 10.15
    unsafe { CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess() }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    #[test]
    fn decodes_portal_paths() {
        assert_eq!(
            super::percent_decode("/home/a/Screenshot%20from%202026.png"),
            "/home/a/Screenshot from 2026.png"
        );
        assert_eq!(super::percent_decode("/x/100%"), "/x/100%");
    }
}
