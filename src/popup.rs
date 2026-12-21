//! Floating "quick access" card in the bottom-left corner. At rest it is just the thumbnail;
//! hovering dims it and reveals the controls, CleanShot style: Copy above Save in the center,
//! a pencil (annotate) in the top-left corner and × in the top-right corner.

use std::num::NonZeroU32;
use std::rc::Rc;

use anyhow::{Result, anyhow};
use image::{RgbaImage, imageops};
use softbuffer::{Context, Surface};
use tiny_skia::{
    Color, FillRule, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Stroke, Transform,
};
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event_loop::ActiveEventLoop;
use winit::window::{CursorIcon, Window, WindowLevel};

use crate::text::{self, Canvas};

const MARGIN: f64 = 24.0;
const PAD: f64 = 6.0;
/// The card never gets smaller than this, so the controls always fit (tiny captures float
/// centered inside).
const MIN_AREA: (f64, f64) = (240.0, 150.0);
const THUMB_MAX: (f64, f64) = (300.0, 200.0);
const BTN: (f64, f64) = (112.0, 32.0);
const BTN_GAP: f64 = 8.0;
const CORNER_R: f64 = 13.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    None,
    /// Thumbnail background (not on a control): also opens the editor.
    Thumb,
    Edit,
    Close,
    Copy,
    Save,
}

#[derive(Clone, Copy)]
struct Bx {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Bx {
    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
}

pub struct Popup {
    pub window: Rc<Window>,
    surface: Surface<Rc<Window>, Rc<Window>>,
    pub image: RgbaImage,
    thumb: Pixmap,
    size: (u32, u32),
    scale: f32,
    /// The whole thumbnail area (controls live inside it).
    area: Bx,
    thumb_box: Bx,
    edit: (f32, f32),
    close: (f32, f32),
    copy: Bx,
    save: Bx,
    /// Pointer is over the card: controls are shown.
    pub inside: bool,
    pub hover: Hit,
    pub copy_label: &'static str,
    pub save_label: &'static str,
}

impl Popup {
    /// Opens in the bottom-left corner of `monitor` (where the area was selected).
    pub fn new(
        el: &ActiveEventLoop,
        image: RgbaImage,
        monitor: Option<winit::monitor::MonitorHandle>,
    ) -> Result<Self> {
        let monitor = monitor
            .or_else(|| el.primary_monitor())
            .or_else(|| el.available_monitors().next());
        let s = monitor.as_ref().map_or(1.0, |m| m.scale_factor());
        let (mon_pos, mon_size) = monitor.as_ref().map_or(
            (PhysicalPosition::new(0, 0), PhysicalSize::new(1920, 1080)),
            |m| (m.position(), m.size()),
        );

        // layout in physical px
        let (iw, ih) = (image.width() as f64, image.height() as f64);
        let k = (THUMB_MAX.0 * s / iw).min(THUMB_MAX.1 * s / ih).min(1.0);
        let (tw, th) = ((iw * k).round().max(1.0), (ih * k).round().max(1.0));
        let (aw, ah) = (tw.max(MIN_AREA.0 * s), th.max(MIN_AREA.1 * s));
        let pad = PAD * s;
        let w = (aw + 2.0 * pad).round();
        let h = (ah + 2.0 * pad).round();
        let bx = |x: f64, y: f64, w: f64, h: f64| Bx {
            x: x as f32,
            y: y as f32,
            w: w as f32,
            h: h as f32,
        };
        let area = bx(pad, pad, aw, ah);
        let thumb_box = bx(pad + (aw - tw) / 2.0, pad + (ah - th) / 2.0, tw, th);
        let corner = (CORNER_R + 7.0) * s;
        let edit = ((pad + corner) as f32, (pad + corner) as f32);
        let close = ((pad + aw - corner) as f32, (pad + corner) as f32);
        let (bw, bh, gap) = (BTN.0 * s, BTN.1 * s, BTN_GAP * s);
        let (cx, cy) = (pad + aw / 2.0, pad + ah / 2.0);
        let copy = bx(cx - bw / 2.0, cy - gap / 2.0 - bh, bw, bh);
        let save = bx(cx - bw / 2.0, cy + gap / 2.0, bw, bh);

        let small = imageops::resize(&image, tw as u32, th as u32, imageops::FilterType::Triangle);
        let thumb = Pixmap::from_vec(
            small.into_raw(),
            tiny_skia::IntSize::from_wh(tw as u32, th as u32).unwrap(),
        )
        .ok_or_else(|| anyhow!("thumbnail pixmap"))?;

        let pos = PhysicalPosition::new(
            mon_pos.x + (MARGIN * s) as i32,
            mon_pos.y + mon_size.height as i32 - h as i32 - (MARGIN * s) as i32,
        );
        #[allow(unused_mut)]
        let mut attrs = Window::default_attributes()
            .with_title("shotclip")
            .with_decorations(false)
            .with_resizable(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_inner_size(PhysicalSize::new(w as u32, h as u32))
            .with_position(pos);
        // macOS: winit maps physical px through the main screen's scale; hand it points
        // computed with this monitor's scale so it lands right on a mixed-DPI setup
        #[cfg(target_os = "macos")]
        {
            attrs = attrs
                .with_inner_size(PhysicalSize::new(w, h).to_logical::<f64>(s))
                .with_position(pos.to_logical::<f64>(s));
        }
        #[cfg(target_os = "linux")]
        {
            // override-redirect: the window manager won't move it or give it a taskbar entry
            use winit::platform::x11::{WindowAttributesExtX11, WindowType};
            attrs = attrs
                .with_override_redirect(true)
                .with_x11_window_type(vec![WindowType::Notification]);
        }
        // TODO(windows): WindowAttributesExtWindows::with_skip_taskbar(true)
        let window = Rc::new(el.create_window(attrs)?);
        #[cfg(target_os = "macos")]
        crate::overlay::mac_window(&window, crate::overlay::MAC_POPUP_LEVEL);
        let context = Context::new(window.clone()).map_err(|e| anyhow!("{e}"))?;
        let surface = Surface::new(&context, window.clone()).map_err(|e| anyhow!("{e}"))?;

        Ok(Self {
            window,
            surface,
            image,
            thumb,
            size: (w as u32, h as u32),
            scale: s as f32,
            area,
            thumb_box,
            edit,
            close,
            copy,
            save,
            // testing hook: SHOTCLIP_DEBUG_HOVER=thumb shows the controls without a mouse
            inside: std::env::var("SHOTCLIP_DEBUG_HOVER").as_deref() == Ok("thumb"),
            hover: Hit::None,
            copy_label: "Copy",
            save_label: "Save",
        })
    }

    pub fn hit(&self, x: f32, y: f32) -> Hit {
        let r = (CORNER_R + 3.0) as f32 * self.scale;
        let near = |c: (f32, f32)| (x - c.0).powi(2) + (y - c.1).powi(2) <= r * r;
        if near(self.close) {
            Hit::Close
        } else if near(self.edit) {
            Hit::Edit
        } else if self.copy.contains(x, y) {
            Hit::Copy
        } else if self.save.contains(x, y) {
            Hit::Save
        } else if self.area.contains(x, y) {
            Hit::Thumb
        } else {
            Hit::None
        }
    }

    pub fn set_inside(&mut self, inside: bool) {
        if inside != self.inside {
            self.inside = inside;
            if !inside {
                self.hover = Hit::None;
            }
            self.window.request_redraw();
        }
    }

    pub fn set_hover(&mut self, hit: Hit) {
        if hit != self.hover {
            self.hover = hit;
            self.window.set_cursor(if hit == Hit::None {
                CursorIcon::Default
            } else {
                CursorIcon::Pointer
            });
            self.window.request_redraw();
        }
    }

    pub fn redraw(&mut self) -> Result<()> {
        let (w, h) = self.size;
        let s = self.scale;
        let ts = Transform::identity();
        let mut pm = Pixmap::new(w, h).ok_or_else(|| anyhow!("pixmap {w}x{h}"))?;
        pm.fill(rgb(0x1c1c20));
        // card border
        let border = PathBuilder::from_rect(
            Rect::from_xywh(0.5, 0.5, w as f32 - 1.0, h as f32 - 1.0).unwrap(),
        );
        let hair = Stroke {
            width: 1.0,
            ..Default::default()
        };
        pm.stroke_path(&border, &paint(0x3a3a40), &hair, ts, None);
        // letterbox behind small captures
        let a = self.area;
        if let Some(r) = Rect::from_xywh(a.x, a.y, a.w, a.h) {
            pm.fill_rect(r, &paint(0x131316), ts, None);
        }
        let t = self.thumb_box;
        pm.draw_pixmap(
            t.x as i32,
            t.y as i32,
            self.thumb.as_ref(),
            &PixmapPaint::default(),
            ts,
            None,
        );

        if self.inside {
            if let Some(r) = Rect::from_xywh(a.x, a.y, a.w, a.h) {
                pm.fill_rect(r, &paint_a(0x000000, 120), ts, None);
            }
            let radius = 8.0 * s;
            let button_bg = |hit: Hit| {
                if self.hover == hit {
                    0xffffff
                } else {
                    0xeeeef0
                }
            };
            fill_round_rect(&mut pm, self.copy, radius, button_bg(Hit::Copy));
            fill_round_rect(&mut pm, self.save, radius, button_bg(Hit::Save));

            let r = CORNER_R as f32 * s;
            let corner_bg = |hit: Hit, hover_color: (u8, u8, u8)| {
                let mut p = paint(0);
                p.set_color(if self.hover == hit {
                    Color::from_rgba8(hover_color.0, hover_color.1, hover_color.2, 255)
                } else {
                    Color::from_rgba8(0, 0, 0, 185)
                });
                p
            };
            for (c, hit, hover_color) in [
                (self.edit, Hit::Edit, (0x3b, 0x82, 0xf6)),
                (self.close, Hit::Close, (220, 50, 50)),
            ] {
                if let Some(circle) = PathBuilder::from_circle(c.0, c.1, r) {
                    pm.fill_path(
                        &circle,
                        &corner_bg(hit, hover_color),
                        FillRule::Winding,
                        ts,
                        None,
                    );
                }
            }
            draw_pencil(&mut pm, self.edit.0, self.edit.1, r / 17.0);
        }

        self.surface
            .resize(NonZeroU32::new(w).unwrap(), NonZeroU32::new(h).unwrap())
            .map_err(|e| anyhow!("{e}"))?;
        let mut buf = self.surface.buffer_mut().map_err(|e| anyhow!("{e}"))?;
        for (dst, px) in buf.iter_mut().zip(pm.pixels()) {
            // opaque pixels, so premultiplied == straight
            *dst = u32::from_be_bytes([0, px.red(), px.green(), px.blue()]);
        }
        if self.inside {
            let mut c = Canvas {
                buf: &mut buf,
                width: w as usize,
                height: h as usize,
            };
            let px = 14.0 * s;
            let (cx, cy) = self.copy.center();
            text::draw_centered(&mut c, self.copy_label, px, cx, cy, 0x16161a);
            let (cx, cy) = self.save.center();
            text::draw_centered(&mut c, self.save_label, px, cx, cy, 0x16161a);
            text::draw_centered(
                &mut c,
                "×",
                17.0 * s,
                self.close.0,
                self.close.1 - 1.0 * s,
                0xffffff,
            );
        }
        buf.present().map_err(|e| anyhow!("{e}"))?;
        Ok(())
    }
}

fn rgb(c: u32) -> Color {
    Color::from_rgba8((c >> 16) as u8, (c >> 8) as u8, c as u8, 255)
}

fn paint(c: u32) -> Paint<'static> {
    paint_a(c, 255)
}

fn paint_a(c: u32, a: u8) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(Color::from_rgba8(
        (c >> 16) as u8,
        (c >> 8) as u8,
        c as u8,
        a,
    ));
    p.anti_alias = true;
    p
}

fn fill_round_rect(pm: &mut Pixmap, b: Bx, r: f32, color: u32) {
    if let Some(path) = crate::annotate::render::rounded_rect(b.x, b.y, b.w, b.h, r) {
        pm.fill_path(
            &path,
            &paint(color),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

/// White pencil centered on (cx, cy), tip pointing down-left. `k` scales a ~26-unit glyph.
fn draw_pencil(pm: &mut Pixmap, cx: f32, cy: f32, k: f32) {
    let place = Transform::from_rotate(45.0)
        .post_scale(k, k)
        .post_translate(cx, cy);
    let white = paint(0xffffff);
    let mut body = PathBuilder::new();
    body.move_to(-3.5, -9.0);
    body.line_to(3.5, -9.0);
    body.line_to(3.5, 6.0);
    body.line_to(0.0, 12.0);
    body.line_to(-3.5, 6.0);
    body.close();
    if let Some(p) = body.finish() {
        pm.fill_path(&p, &white, FillRule::Winding, place, None);
    }
    // eraser cap, separated from the body by a small gap
    if let Some(r) = Rect::from_xywh(-3.5, -13.0, 7.0, 2.6) {
        pm.fill_path(
            &PathBuilder::from_rect(r),
            &white,
            FillRule::Winding,
            place,
            None,
        );
    }
}
