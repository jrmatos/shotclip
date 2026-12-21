//! Full-screen frozen screenshot of one monitor; drag to select an area.

use std::num::NonZeroU32;
use std::rc::Rc;

use anyhow::{Result, anyhow};
use image::{RgbaImage, imageops};
use softbuffer::{Context, Surface};
use winit::event_loop::ActiveEventLoop;
use winit::monitor::MonitorHandle;
use winit::window::{CursorIcon, Window, WindowLevel};

use crate::text::{self, Canvas};

const HINT: &str = "Drag to capture  ·  Esc to cancel";

/// One frozen overlay per monitor, each showing only that monitor's part of the desktop.
pub struct Overlay {
    pub window: Rc<Window>,
    /// The monitor this overlay covers (the popup opens on the one where the drag happened).
    pub monitor: Option<MonitorHandle>,
    /// This monitor's slice of the desktop screenshot, full resolution.
    shot: RgbaImage,
    surface: Surface<Rc<Window>, Rc<Window>>,
    size: (u32, u32),
    /// The screenshot scaled to the window, as-is and dimmed (0RGB).
    bright: Vec<u32>,
    dim: Vec<u32>,
    pub start: Option<(f64, f64)>,
    pub end: Option<(f64, f64)>,
}

impl Overlay {
    pub fn new(
        el: &ActiveEventLoop,
        monitor: Option<MonitorHandle>,
        shot: RgbaImage,
    ) -> Result<Self> {
        let expected = monitor.as_ref().map(|m| m.size());
        let attrs = Window::default_attributes()
            .with_title("shotclip")
            .with_decorations(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_window_icon(
                winit::window::Icon::from_rgba(crate::icon::app_icon_rgba(64), 64, 64).ok(),
            );
        // macOS "fullscreen" means a new Space with a slide animation: cover the monitor with
        // a plain borderless window instead, raised over the menu bar below
        #[cfg(not(target_os = "macos"))]
        let attrs =
            attrs.with_fullscreen(Some(winit::window::Fullscreen::Borderless(monitor.clone())));
        #[cfg(target_os = "macos")]
        let attrs = match &monitor {
            Some(m) => {
                let k = m.scale_factor();
                attrs
                    .with_resizable(false)
                    .with_position(m.position().to_logical::<f64>(k))
                    .with_inner_size(m.size().to_logical::<f64>(k))
            }
            None => attrs.with_maximized(true),
        };
        #[cfg(target_os = "linux")]
        let attrs = {
            // WM_CLASS matches shotclip.desktop, so the dock shows our icon
            use winit::platform::x11::WindowAttributesExtX11;
            attrs.with_name("shotclip", "shotclip")
        };
        let window = Rc::new(el.create_window(attrs)?);
        window.set_cursor(CursorIcon::Crosshair);
        #[cfg(target_os = "macos")]
        {
            mac_window(&window, MAC_SHIELD_LEVEL);
            window.focus_window();
        }
        let context = Context::new(window.clone()).map_err(|e| anyhow!("{e}"))?;
        let surface = Surface::new(&context, window.clone()).map_err(|e| anyhow!("{e}"))?;
        let mut ov = Self {
            window,
            monitor,
            shot,
            surface,
            size: (0, 0),
            bright: vec![],
            dim: vec![],
            start: None,
            end: None,
        };
        // scale the screenshot to the fullscreen size now, so the first frame is just a copy
        if let Some(sz) = expected {
            ov.prepare(sz.width.max(1), sz.height.max(1))?;
        }
        Ok(ov)
    }

    fn prepare(&mut self, w: u32, h: u32) -> Result<()> {
        let shot = &self.shot;
        self.surface
            .resize(NonZeroU32::new(w).unwrap(), NonZeroU32::new(h).unwrap())
            .map_err(|e| anyhow!("{e}"))?;
        if (w, h) == self.size {
            return Ok(());
        }
        self.size = (w, h);
        let scaled;
        let src = if shot.dimensions() == (w, h) {
            shot
        } else {
            scaled = imageops::resize(shot, w, h, imageops::FilterType::Triangle);
            &scaled
        };
        self.bright = src
            .pixels()
            .map(|p| u32::from_be_bytes([0, p[0], p[1], p[2]]))
            .collect();
        self.dim = self
            .bright
            .iter()
            .map(|&c| {
                let d = |s: u32| ((c >> s & 0xff) * 150 / 255) << s;
                d(16) | d(8) | d(0)
            })
            .collect();
        Ok(())
    }

    /// Selection in window pixels, clamped to the window.
    pub fn rect(&self) -> Option<(u32, u32, u32, u32)> {
        let ((x0, y0), (x1, y1)) = (self.start?, self.end?);
        let (w, h) = (self.size.0 as f64, self.size.1 as f64);
        let cx = |v: f64| v.clamp(0.0, w).round() as u32;
        let cy = |v: f64| v.clamp(0.0, h).round() as u32;
        let (l, r) = (cx(x0.min(x1)), cx(x0.max(x1)));
        let (t, b) = (cy(y0.min(y1)), cy(y0.max(y1)));
        Some((l, t, r - l, b - t))
    }

    /// Window px -> screenshot px.
    fn scale(&self) -> (f64, f64) {
        let shot = &self.shot;
        (
            shot.width() as f64 / self.size.0.max(1) as f64,
            shot.height() as f64 / self.size.1.max(1) as f64,
        )
    }

    /// The selected area cut from the full-resolution screenshot, if it's a real drag.
    pub fn crop(&self) -> Option<RgbaImage> {
        let (x, y, w, h) = self.rect()?;
        if w < 3 || h < 3 {
            return None;
        }
        let shot = &self.shot;
        let (sx, sy) = self.scale();
        let px = ((x as f64 * sx).round() as u32).min(shot.width() - 1);
        let py = ((y as f64 * sy).round() as u32).min(shot.height() - 1);
        let pw = ((w as f64 * sx).round() as u32).clamp(1, shot.width() - px);
        let ph = ((h as f64 * sy).round() as u32).clamp(1, shot.height() - py);
        Some(imageops::crop_imm(shot, px, py, pw, ph).to_image())
    }

    pub fn redraw(&mut self) -> Result<()> {
        let sz = self.window.inner_size();
        self.prepare(sz.width.max(1), sz.height.max(1))?;
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        let rect = self.rect();
        let (sx, sy) = self.scale();
        let mut buf = self.surface.buffer_mut().map_err(|e| anyhow!("{e}"))?;
        buf.copy_from_slice(&self.dim);
        let mut c = Canvas {
            buf: &mut buf,
            width: w,
            height: h,
        };

        match rect {
            Some((x, y, rw, rh)) if rw > 0 && rh > 0 => {
                let (x, y, rw, rh) = (x as usize, y as usize, rw as usize, rh as usize);
                for row in y..y + rh {
                    let i = row * w + x;
                    c.buf[i..i + rw].copy_from_slice(&self.bright[i..i + rw]);
                }
                let (xi, yi, wi, hi) = (x as i32, y as i32, rw as i32, rh as i32);
                for (bx, by, bw, bh) in [
                    (xi, yi, wi, 1),
                    (xi, yi + hi - 1, wi, 1),
                    (xi, yi, 1, hi),
                    (xi + wi - 1, yi, 1, hi),
                ] {
                    text::fill_rect(&mut c, bx, by, bw, bh, 0xffffff, 240);
                }
                let label = format!(
                    "{} × {}",
                    (rw as f64 * sx).round(),
                    (rh as f64 * sy).round()
                );
                size_label(&mut c, &label, xi + wi, yi + hi);
            }
            _ => {
                let tw = text::width(HINT, 15.0) as i32 + 28;
                let (bx, by) = ((w as i32 - tw) / 2, 48);
                text::fill_rect(&mut c, bx, by, tw, 34, 0x000000, 190);
                text::draw_centered(
                    &mut c,
                    HINT,
                    15.0,
                    w as f32 / 2.0,
                    by as f32 + 17.0,
                    0xffffff,
                );
            }
        }
        buf.present().map_err(|e| anyhow!("{e}"))?;
        Ok(())
    }
}

/// NSScreenSaverWindowLevel: above the menu bar and the Dock.
#[cfg(target_os = "macos")]
pub const MAC_SHIELD_LEVEL: isize = 1000;
/// NSStatusWindowLevel: above normal windows, like a notification.
#[cfg(target_os = "macos")]
pub const MAC_POPUP_LEVEL: isize = 25;

/// macOS: set the NSWindow level winit doesn't expose, and show the window on every Space,
/// including over full-screen apps.
#[cfg(target_os = "macos")]
pub fn mac_window(window: &Window, level: isize) {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(h) = handle.as_raw() else {
        return;
    };
    let view = h.ns_view.as_ptr().cast::<AnyObject>();
    // canJoinAllSpaces | stationary | fullScreenAuxiliary
    let behavior: usize = (1 << 0) | (1 << 4) | (1 << 8);
    // SAFETY: ns_view is the live NSView winit created for this window, on the main thread
    unsafe {
        let ns_window: *mut AnyObject = msg_send![view, window];
        if let Some(w) = ns_window.as_ref() {
            let _: () = msg_send![w, setLevel: level];
            let _: () = msg_send![w, setCollectionBehavior: behavior];
        }
    }
}

/// "W × H" badge just under the selection's bottom-right corner (flipped inside if no room).
fn size_label(c: &mut Canvas, label: &str, right: i32, bottom: i32) {
    let (bw, bh) = (text::width(label, 13.0) as i32 + 14, 24);
    let bx = (right - bw).clamp(0, (c.width as i32 - bw).max(0));
    let mut by = bottom + 6;
    if by + bh > c.height as i32 {
        by = bottom - bh - 6;
    }
    text::fill_rect(c, bx, by, bw, bh, 0x000000, 200);
    text::draw_centered(
        c,
        label,
        13.0,
        bx as f32 + bw as f32 / 2.0,
        by as f32 + bh as f32 / 2.0,
        0xffffff,
    );
}
