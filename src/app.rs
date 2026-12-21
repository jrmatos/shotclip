//! Event loop: overlay (select) -> popup (copy / save) -> exit.

use std::io::Cursor;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::Result;
use image::{ImageFormat, RgbaImage};
use toolkit::lock::InstanceGuard;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::monitor::MonitorHandle;
use winit::window::WindowId;

use crate::overlay::Overlay;
use crate::popup::{Hit, Popup};

pub fn run(save_only: bool) -> Result<()> {
    // one selection at a time; a second Alt+Shift+4 while selecting is ignored
    let Some(guard) = toolkit::lock::single_instance("shotclip")? else {
        return Ok(());
    };
    let t0 = Instant::now();
    let shot = crate::capture::screenshot()?;
    if std::env::var_os("SHOTCLIP_DEBUG_TIMING").is_some() {
        eprintln!("capture: {:?}", t0.elapsed());
    }

    let mut builder = EventLoop::builder();
    #[cfg(target_os = "linux")]
    {
        // XWayland: Wayland clients can't position their own windows, and the popup must sit
        // in the bottom-left corner
        use winit::platform::x11::EventLoopBuilderExtX11;
        builder.with_x11();
    }
    #[cfg(target_os = "macos")]
    {
        // no Dock icon for a capture; still takes focus so Esc reaches the overlay
        use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        builder.with_activation_policy(ActivationPolicy::Accessory);
    }
    let event_loop = builder.build()?;
    let mut app = App {
        shot,
        save_only,
        guard: Some(guard),
        overlays: Vec::new(),
        popup: None,
        dismiss_at: None,
        close_at: None,
        debug_select: debug_select(),
        error: None,
    };
    event_loop.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}

/// Testing hook: `SHOTCLIP_DEBUG_SELECT="x,y,w,h[,ms]"` fakes a drag `ms` (default 1500) after
/// launch, since there's no input injection on Wayland.
fn debug_select() -> Option<((f64, f64, f64, f64), Instant)> {
    let raw = std::env::var("SHOTCLIP_DEBUG_SELECT").ok()?;
    let v: Vec<f64> = raw
        .split(',')
        .filter_map(|s| s.trim().parse().ok())
        .collect();
    let ms = v.get(4).copied().unwrap_or(1500.0) as u64;
    (v.len() >= 4).then(|| {
        (
            (v[0], v[1], v[2], v[3]),
            Instant::now() + Duration::from_millis(ms),
        )
    })
}

/// Testing hook: `SHOTCLIP_DEBUG_MONITOR=N` puts the fake drag on overlay N (0 = primary).
fn debug_monitor() -> usize {
    std::env::var("SHOTCLIP_DEBUG_MONITOR")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
}

/// Split the whole-desktop screenshot into one image per monitor (primary first). The portal
/// captures every monitor as one image laid out like the desktop, so each monitor's rect is
/// mapped from desktop coordinates into the screenshot.
fn monitor_slices(
    el: &ActiveEventLoop,
    shot: &RgbaImage,
) -> Vec<(Option<MonitorHandle>, RgbaImage)> {
    let primary = el.primary_monitor();
    let mut mons: Vec<MonitorHandle> = el.available_monitors().collect();
    mons.sort_by_key(|m| Some(m) != primary.as_ref());
    if mons.len() < 2 {
        return vec![(mons.pop().or(primary), shot.clone())];
    }
    let rects: Vec<_> = mons
        .iter()
        .map(|m| {
            // macOS captures are laid out in points (see capture.rs); winit reports
            // pixels, each monitor at its own scale
            #[cfg(target_os = "macos")]
            let k = m.scale_factor();
            #[cfg(not(target_os = "macos"))]
            let k = 1.0;
            let (p, s) = (m.position(), m.size());
            (
                (p.x as f64 / k).round() as i32,
                (p.y as f64 / k).round() as i32,
                (s.width as f64 / k).round() as u32,
                (s.height as f64 / k).round() as u32,
            )
        })
        .collect();
    mons.into_iter()
        .zip(slice_rects(&rects, shot.width(), shot.height()))
        .map(|(m, (x, y, w, h))| {
            (
                Some(m),
                image::imageops::crop_imm(shot, x, y, w, h).to_image(),
            )
        })
        .collect()
}

/// Monitor rects (desktop px) -> the matching rects in a screenshot of the whole desktop.
fn slice_rects(
    rects: &[(i32, i32, u32, u32)],
    shot_w: u32,
    shot_h: u32,
) -> Vec<(u32, u32, u32, u32)> {
    let x0 = rects.iter().map(|r| r.0).min().unwrap_or(0);
    let y0 = rects.iter().map(|r| r.1).min().unwrap_or(0);
    let x1 = rects.iter().map(|r| r.0 + r.2 as i32).max().unwrap_or(1);
    let y1 = rects.iter().map(|r| r.1 + r.3 as i32).max().unwrap_or(1);
    let kx = shot_w as f64 / (x1 - x0).max(1) as f64;
    let ky = shot_h as f64 / (y1 - y0).max(1) as f64;
    rects
        .iter()
        .map(|&(x, y, w, h)| {
            let px = (((x - x0) as f64 * kx).round() as u32).min(shot_w.saturating_sub(1));
            let py = (((y - y0) as f64 * ky).round() as u32).min(shot_h.saturating_sub(1));
            let pw = ((w as f64 * kx).round() as u32).clamp(1, shot_w - px);
            let ph = ((h as f64 * ky).round() as u32).clamp(1, shot_h - py);
            (px, py, pw, ph)
        })
        .collect()
}

struct App {
    shot: RgbaImage,
    save_only: bool,
    guard: Option<InstanceGuard>,
    /// One per monitor; you drag on the one you're looking at.
    overlays: Vec<Overlay>,
    popup: Option<Popup>,
    /// Auto-dismiss deadline; cleared while hovered.
    dismiss_at: Option<Instant>,
    /// Close shortly after an action so the "Copied" / "Saved" feedback is visible.
    close_at: Option<Instant>,
    debug_select: Option<((f64, f64, f64, f64), Instant)>,
    error: Option<anyhow::Error>,
}

impl App {
    fn fail(&mut self, el: &ActiveEventLoop, e: anyhow::Error) {
        self.error.get_or_insert(e);
        el.exit();
    }

    fn finish_selection(
        &mut self,
        el: &ActiveEventLoop,
        crop: Option<RgbaImage>,
        monitor: Option<MonitorHandle>,
    ) {
        self.overlays.clear(); // closes the windows
        self.guard = None; // popup phase: allow the next capture
        let Some(crop) = crop else {
            return el.exit();
        };
        if self.save_only {
            match save(&crop) {
                Ok(path) => println!("{}", path.display()),
                Err(e) => self.error = Some(e),
            }
            return el.exit();
        }
        match Popup::new(el, crop, monitor) {
            Ok(p) => {
                p.window.request_redraw();
                self.popup = Some(p);
                self.dismiss_at = popup_deadline();
                // testing hook, pairs with SHOTCLIP_DEBUG_SELECT
                match std::env::var("SHOTCLIP_DEBUG_ACTION").as_deref() {
                    Ok("copy") => self.popup_action(el, Hit::Copy),
                    Ok("save") => self.popup_action(el, Hit::Save),
                    Ok("annotate") => self.popup_action(el, Hit::Thumb),
                    _ => {}
                }
            }
            Err(e) => self.fail(el, e),
        }
    }

    fn overlay_event(&mut self, el: &ActiveEventLoop, idx: usize, event: WindowEvent) {
        let Some(ov) = self.overlays.get_mut(idx) else {
            return;
        };
        match event {
            WindowEvent::RedrawRequested => {
                let t = Instant::now();
                if let Err(e) = ov.redraw() {
                    self.fail(el, e);
                } else if std::env::var_os("SHOTCLIP_DEBUG_TIMING").is_some() {
                    eprintln!(
                        "overlay frame {:?} ({:?})",
                        t.elapsed(),
                        ov.window.inner_size()
                    );
                }
            }
            WindowEvent::Resized(_) => ov.window.request_redraw(),
            WindowEvent::CursorMoved { position, .. } => {
                if ov.start.is_some() {
                    ov.end = Some((position.x, position.y));
                    ov.window.request_redraw();
                } else {
                    ov.end = Some((position.x, position.y)); // remember cursor for press
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed => {
                    ov.start = ov.end;
                    ov.window.request_redraw();
                }
                ElementState::Released => {
                    if let Some(crop) = ov.crop() {
                        let monitor = ov.monitor.clone();
                        self.finish_selection(el, Some(crop), monitor);
                    } else {
                        ov.start = None; // a click, not a drag: keep selecting
                        ov.window.request_redraw();
                    }
                }
            },
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            } => self.finish_selection(el, None, None),
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && event.logical_key == Key::Named(NamedKey::Escape) =>
            {
                self.finish_selection(el, None, None)
            }
            WindowEvent::CloseRequested => self.finish_selection(el, None, None),
            _ => {}
        }
    }

    fn popup_event(&mut self, el: &ActiveEventLoop, event: WindowEvent) {
        let Some(p) = self.popup.as_mut() else { return };
        match event {
            WindowEvent::RedrawRequested => {
                if let Err(e) = p.redraw() {
                    self.fail(el, e);
                }
            }
            WindowEvent::CursorEntered { .. } => {
                self.dismiss_at = None;
                p.set_inside(true);
            }
            WindowEvent::CursorLeft { .. } => {
                p.set_hover(Hit::None);
                p.set_inside(false);
                if self.close_at.is_none() {
                    self.dismiss_at = popup_deadline();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.dismiss_at = None;
                p.set_inside(true); // popup may appear under a resting cursor (no Entered event)
                p.set_hover(p.hit(position.x as f32, position.y as f32));
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                let hit = p.hover;
                self.popup_action(el, hit);
            }
            _ => {}
        }
    }
}

impl App {
    fn popup_action(&mut self, el: &ActiveEventLoop, hit: Hit) {
        let Some(p) = self.popup.as_mut() else { return };
        if self.close_at.is_some() {
            return;
        }
        let result = match hit {
            Hit::Copy => crate::clipboard::copy_image(&p.image).map(|_| {
                p.copy_label = "Copied";
                Duration::from_millis(700)
            }),
            Hit::Save => save(&p.image).map(|path| {
                p.save_label = "Saved";
                if std::env::var_os("SHOTCLIP_DEBUG_TIMING").is_some() {
                    eprintln!("saved {}", path.display());
                }
                Duration::from_millis(900)
            }),
            Hit::Thumb | Hit::Edit => open_in_editor(&p.image).map(|_| Duration::ZERO),
            Hit::Close => Ok(Duration::ZERO),
            Hit::None => return,
        };
        match result {
            Ok(delay) => {
                self.close_at = Some(Instant::now() + delay);
                p.window.request_redraw();
            }
            Err(e) => self.fail(el, e),
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.overlays.is_empty() && self.popup.is_none() {
            for (monitor, slice) in monitor_slices(el, &self.shot) {
                match Overlay::new(el, monitor, slice) {
                    Ok(ov) => {
                        ov.window.request_redraw();
                        self.overlays.push(ov);
                    }
                    Err(e) => return self.fail(el, e),
                }
            }
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Some(i) = self.overlays.iter().position(|o| o.window.id() == id) {
            self.overlay_event(el, i, event);
        } else if self.popup.as_ref().is_some_and(|p| p.window.id() == id) {
            self.popup_event(el, event);
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let now = Instant::now();
        if let Some(((x, y, w, h), at)) = self.debug_select {
            if now >= at {
                self.debug_select = None;
                if let Some(ov) = self.overlays.get_mut(debug_monitor()) {
                    ov.start = Some((x, y));
                    ov.end = Some((x + w, y + h));
                    let crop = ov.crop();
                    let monitor = ov.monitor.clone();
                    self.finish_selection(el, crop, monitor);
                }
            } else if let Some(ov) = self.overlays.get_mut(debug_monitor()) {
                // show the fake selection while waiting so screenshots can verify the overlay
                if ov.start.is_none() {
                    ov.start = Some((x, y));
                    ov.end = Some((x + w, y + h));
                    ov.window.request_redraw();
                }
            }
        }
        if [self.close_at, self.dismiss_at]
            .iter()
            .flatten()
            .any(|t| now >= *t)
        {
            return el.exit();
        }
        let next = [
            self.close_at,
            self.dismiss_at,
            self.debug_select.map(|d| d.1),
        ]
        .into_iter()
        .flatten()
        .min();
        el.set_control_flow(next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}

pub fn encode_png(img: &RgbaImage) -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png)?;
    Ok(out.into_inner())
}

/// When the popup should close itself (`None` if the user set the timeout to "never").
fn popup_deadline() -> Option<Instant> {
    match crate::settings::Settings::load().popup_timeout_s {
        0 => None,
        s => Some(Instant::now() + Duration::from_secs(s as u64)),
    }
}

pub fn screenshots_dir() -> Result<PathBuf> {
    Ok(crate::settings::Settings::load().screenshots_dir())
}

/// `~/Pictures/Screenshots/Screenshot 2026-11-03 at 10.15.42.png` (suffixed if taken).
pub fn save(img: &RgbaImage) -> Result<PathBuf> {
    let dir = screenshots_dir()?;
    std::fs::create_dir_all(&dir)?;
    let stamp = chrono::Local::now().format("%Y-%m-%d at %H.%M.%S");
    let mut path = dir.join(format!("Screenshot {stamp}.png"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("Screenshot {stamp} ({n}).png"));
        n += 1;
    }
    std::fs::write(&path, encode_png(img)?)?;
    Ok(path)
}

/// Hand the capture to `shotclip edit` (its own process, so the popup can exit right away).
fn open_in_editor(img: &RgbaImage) -> Result<()> {
    let dir = dirs::runtime_dir().unwrap_or_else(std::env::temp_dir);
    let path = dir.join(format!(
        "shotclip-edit-{}.png",
        chrono::Local::now().format("%H%M%S%3f")
    ));
    std::fs::write(&path, encode_png(img)?)?;
    std::process::Command::new(std::env::current_exe()?)
        .arg("edit")
        .arg(&path)
        .arg("--temp")
        .spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::slice_rects;

    #[test]
    fn splits_side_by_side_monitors() {
        // laptop 1920x1080 at 0,0 + ultrawide 2560x1080 to its right
        let r = slice_rects(&[(0, 0, 1920, 1080), (1920, 0, 2560, 1080)], 4480, 1080);
        assert_eq!(r, vec![(0, 0, 1920, 1080), (1920, 0, 2560, 1080)]);
    }

    #[test]
    fn handles_negative_origin_and_hidpi_shot() {
        // second monitor left of primary; screenshot taken at 2x
        let r = slice_rects(&[(0, 0, 1000, 500), (-1000, 0, 1000, 500)], 4000, 1000);
        assert_eq!(r, vec![(2000, 0, 2000, 1000), (0, 0, 2000, 1000)]);
    }

    #[test]
    fn single_monitor_is_whole_shot() {
        assert_eq!(
            slice_rects(&[(0, 0, 800, 600)], 800, 600),
            vec![(0, 0, 800, 600)]
        );
    }
}
