//! `shotclip edit <png>`: the annotation editor window (eframe/egui).

use eframe::egui;

mod icons;
mod script;
pub mod state;

use std::path::Path;

use anyhow::{Context as _, Result, anyhow};
use egui::{
    Color32, ColorImage, Context, CornerRadius, Key, Pos2, Rect, Sense, Stroke, StrokeKind,
    TextureHandle, TextureOptions, Vec2, pos2, vec2,
};

use crate::annotate::fonts::Fonts;
use crate::annotate::{
    Bundled, Fill, FontRef, PALETTE, Pt, Rgba, Shape, TextBg, geometry, pt, render,
};
use crate::settings::Settings;
use state::{EditKey, Editor, Mods, Tool};

const SIZES: [f32; 8] = [12.0, 16.0, 20.0, 24.0, 32.0, 48.0, 64.0, 96.0];
const WIDTHS: [(&str, f32); 3] = [("S", 3.0), ("M", 6.0), ("L", 10.0)];

pub fn run(path: &Path, temp: bool) -> Result<()> {
    let img = image::open(path)
        .with_context(|| format!("opening {}", path.display()))?
        .to_rgba8();
    if temp {
        let _ = std::fs::remove_file(path);
    }
    let settings = Settings::load();
    let tool = Tool::from_name(&settings.tool).unwrap_or(Tool::Arrow);
    let ed = Editor::new(img, tool, settings.style, settings.text.clone());

    let (iw, ih) = (ed.base.width() as f32, ed.base.height() as f32);
    let size = [
        (iw + 48.0).clamp(820.0, 1500.0),
        (ih + 150.0).clamp(480.0, 950.0),
    ];
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("shotclip")
            .with_app_id("shotclip")
            .with_inner_size(size)
            .with_min_inner_size([760.0, 420.0])
            .with_icon(std::sync::Arc::new(egui::IconData {
                rgba: crate::icon::app_icon_rgba(128),
                width: 128,
                height: 128,
            })),
        // Ctrl+C/X/V arrive as plain key events: the editor decides between the image, an
        // annotation and text (egui would only ever hand us clipboard *text* on Ctrl+V)
        clipboard_shortcuts: false,
        ..Default::default()
    };
    let script = script::Script::from_env()?;
    eframe::run_native(
        "shotclip",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            Ok(Box::new(App::new(ed, settings, script)))
        }),
    )
    .map_err(|e| anyhow!("editor window: {e}"))
}

struct View {
    /// Screen points per image pixel.
    zoom: f32,
    pan: Vec2,
    fit: bool,
}

struct Live {
    tex: TextureHandle,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
}

pub struct App {
    ed: Editor,
    fonts: Fonts,
    settings: Settings,
    base_tex: Option<TextureHandle>,
    layer_tex: Option<TextureHandle>,
    layer_key: Option<(u64, Option<u32>)>,
    live: Option<Live>,
    view: View,
    canvas_drag: bool,
    panning: bool,
    last_press: Option<(f64, Pos2)>,
    toast: Option<(String, f64)>,
    esc_armed_until: f64,
    font_search: String,
    script: Option<script::Script>,
}

fn c32(c: Rgba) -> Color32 {
    let [r, g, b, a] = c.0;
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

fn rgba(c: Color32) -> Rgba {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    Rgba([r, g, b, a])
}

const TEX: TextureOptions = TextureOptions {
    magnification: egui::TextureFilter::Nearest,
    minification: egui::TextureFilter::Linear,
    wrap_mode: egui::TextureWrapMode::ClampToEdge,
    mipmap_mode: Some(egui::TextureFilter::Linear),
};

impl App {
    fn new(ed: Editor, settings: Settings, script: Option<script::Script>) -> Self {
        Self {
            ed,
            fonts: {
                let t = std::time::Instant::now();
                let f = Fonts::with_system();
                if std::env::var_os("SHOTCLIP_DEBUG_TIMING").is_some() {
                    eprintln!(
                        "fonts: {:?} ({} system families)",
                        t.elapsed(),
                        f.system_families().len()
                    );
                }
                f
            },
            settings,
            base_tex: None,
            layer_tex: None,
            layer_key: None,
            live: None,
            view: View {
                zoom: 1.0,
                pan: Vec2::ZERO,
                fit: true,
            },
            canvas_drag: false,
            panning: false,
            last_press: None,
            toast: None,
            esc_armed_until: 0.0,
            font_search: String::new(),
            script,
        }
    }

    fn toast(&mut self, ctx: &Context, msg: impl Into<String>) {
        let now = ctx.input(|i| i.time);
        self.toast = Some((msg.into(), now + 2.5));
        ctx.request_repaint_after(std::time::Duration::from_millis(2600));
    }

    // ------------------------------------------------------------ actions

    fn copy(&mut self, ctx: &Context) {
        self.ed.commit_text();
        let img = self.ed.flatten(&mut self.fonts);
        match crate::clipboard::copy_image(&img) {
            Ok(()) => {
                self.ed.dirty = false;
                self.toast(ctx, "Copied to clipboard");
            }
            Err(e) => self.toast(ctx, format!("Copy failed: {e:#}")),
        }
    }

    fn save(&mut self, ctx: &Context) {
        self.ed.commit_text();
        let img = self.ed.flatten(&mut self.fonts);
        match crate::app::save(&img) {
            Ok(path) => {
                self.ed.dirty = false;
                let shown = dirs::home_dir()
                    .and_then(|h| {
                        path.strip_prefix(h)
                            .ok()
                            .map(|p| format!("~/{}", p.display()))
                    })
                    .unwrap_or_else(|| path.display().to_string());
                self.toast(ctx, format!("Saved to {shown}"));
            }
            Err(e) => self.toast(ctx, format!("Save failed: {e:#}")),
        }
    }

    fn open_in_viewer(&mut self, ctx: &Context) {
        self.ed.commit_text();
        let img = self.ed.flatten(&mut self.fonts);
        let dir = dirs::runtime_dir().unwrap_or_else(std::env::temp_dir);
        let path = dir.join(format!(
            "shotclip-view-{}.png",
            chrono::Local::now().format("%H%M%S")
        ));
        let result = crate::app::encode_png(&img)
            .and_then(|png| Ok(std::fs::write(&path, png)?))
            .and_then(|_| Ok(open::that_detached(&path)?));
        if let Err(e) = result {
            self.toast(ctx, format!("Open failed: {e:#}"));
        }
    }

    fn close(&mut self, ctx: &Context) {
        let now = ctx.input(|i| i.time);
        if self.ed.dirty && now > self.esc_armed_until {
            self.esc_armed_until = now + 2.5;
            self.toast(ctx, "Unsaved changes. Press Esc again to discard");
            return;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn set_text_style(&mut self, f: impl FnOnce(&mut crate::annotate::TextStyle)) {
        let mut t = self.ed.text.clone();
        f(&mut t);
        if t != self.ed.text {
            self.ed.set_text_style(t);
        }
    }

    // ------------------------------------------------------------ toolbar

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for t in Tool::ALL {
                let tip = format!("{} ({})", t.label(), t.key());
                if icons::tool_button(ui, t, self.ed.tool == t)
                    .on_hover_text(tip)
                    .clicked()
                {
                    self.ed.set_tool(t);
                }
            }
            ui.add_space(6.0);
            ui.separator();

            for c in PALETTE.iter().copied().chain(self.settings.recent.clone()) {
                if icons::swatch(ui, c, self.ed.style.color == c)
                    .on_hover_text(c.to_hex())
                    .clicked()
                {
                    self.ed.set_color(c);
                }
            }
            let mut custom = c32(self.ed.style.color);
            let resp = egui::color_picker::color_edit_button_srgba(
                ui,
                &mut custom,
                egui::color_picker::Alpha::Opaque,
            )
            .on_hover_text("Custom color");
            if resp.changed() {
                let c = rgba(custom);
                self.ed.set_color(c);
                self.settings.remember_color(c);
            }
            ui.add_space(6.0);
            ui.separator();

            let text_mode = self.ed.tool == Tool::Text || self.ed.target_is_text();
            ui.add_enabled_ui(!text_mode, |ui| {
                for (label, w) in WIDTHS {
                    if ui
                        .selectable_label(self.ed.style.width == w, label)
                        .on_hover_text(format!("{w} px"))
                        .clicked()
                    {
                        self.ed.set_width(w);
                    }
                }
                let mut w = self.ed.style.width;
                ui.spacing_mut().slider_width = 70.0;
                let r = ui
                    .add(egui::Slider::new(&mut w, 1.0..=40.0).show_value(false))
                    .on_hover_text("Stroke width");
                if r.changed() {
                    self.ed.set_width(w.round());
                }
            });
            ui.add_space(6.0);
            ui.separator();

            let boxy =
                matches!(self.ed.tool, Tool::Rect | Tool::Ellipse) || self.ed.target_is_box();
            ui.add_enabled_ui(boxy, |ui| {
                for (f, tip) in [
                    (Fill::None, "No fill"),
                    (Fill::Translucent, "Translucent fill"),
                    (Fill::Solid, "Solid fill"),
                ] {
                    if icons::fill_button(ui, f, self.ed.style.fill == f)
                        .on_hover_text(tip)
                        .clicked()
                    {
                        self.ed.set_fill(f);
                    }
                }
            });
            ui.add_space(6.0);
            ui.separator();

            if icons::history_button(ui, false, self.ed.history.can_undo())
                .on_hover_text("Undo (Ctrl+Z)")
                .clicked()
            {
                self.ed.undo();
            }
            if icons::history_button(ui, true, self.ed.history.can_redo())
                .on_hover_text("Redo (Ctrl+Shift+Z)")
                .clicked()
            {
                self.ed.redo();
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.menu_button("More", |ui| {
                    if ui.button("Open in image viewer").clicked() {
                        self.open_in_viewer(&ctx);
                        ui.close();
                    }
                });
                let save = egui::Button::new(egui::RichText::new("Save").strong())
                    .fill(Color32::from_rgb(0x3b, 0x82, 0xf6))
                    .min_size(vec2(64.0, 28.0));
                if ui
                    .add(save)
                    .on_hover_text("Save to ~/Pictures/Screenshots (Ctrl+S)")
                    .clicked()
                {
                    self.save(&ctx);
                }
                if ui
                    .add(egui::Button::new("Copy").min_size(vec2(64.0, 28.0)))
                    .on_hover_text("Copy image (Ctrl+C)")
                    .clicked()
                {
                    self.copy(&ctx);
                }
            });
        });
    }

    fn text_row(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Text");
            let current = self.ed.text.font.clone();
            let mut chosen: Option<FontRef> = None;
            egui::ComboBox::from_id_salt("font")
                .selected_text(current.label())
                .width(190.0)
                .height(360.0)
                .show_ui(ui, |ui| {
                    for b in Bundled::ALL {
                        let f = FontRef::Bundled(b);
                        if ui.selectable_label(current == f, b.label()).clicked() {
                            chosen = Some(f);
                        }
                    }
                    ui.separator();
                    ui.add(
                        egui::TextEdit::singleline(&mut self.font_search)
                            .hint_text("Search system fonts…"),
                    );
                    let q = self.font_search.to_lowercase();
                    for fam in self
                        .fonts
                        .system_families()
                        .iter()
                        .filter(|f| f.to_lowercase().contains(&q))
                        .take(300)
                    {
                        let f = FontRef::System(fam.clone());
                        if ui.selectable_label(current == f, fam).clicked() {
                            chosen = Some(f);
                        }
                    }
                });
            if let Some(f) = chosen {
                self.set_text_style(|t| t.font = f);
            }

            let mut size = self.ed.text.size;
            egui::ComboBox::from_id_salt("size")
                .selected_text(format!("{size}"))
                .width(56.0)
                .show_ui(ui, |ui| {
                    for s in SIZES {
                        ui.selectable_value(&mut size, s, format!("{s}"));
                    }
                });
            ui.add(
                egui::DragValue::new(&mut size)
                    .range(8.0..=200.0)
                    .speed(0.5)
                    .fixed_decimals(0)
                    .suffix(" px"),
            );
            if size != self.ed.text.size {
                self.set_text_style(|t| t.size = size.round());
            }

            let mut bold = self.ed.text.bold;
            if ui
                .toggle_value(&mut bold, egui::RichText::new("B").strong())
                .on_hover_text("Bold")
                .changed()
            {
                self.set_text_style(|t| t.bold = bold);
            }

            let mut bg = self.ed.text.bg;
            let name = |b: TextBg| match b {
                TextBg::None => "No background",
                TextBg::Box => "Box",
                TextBg::Outline => "Outline",
            };
            egui::ComboBox::from_id_salt("bg")
                .selected_text(name(bg))
                .show_ui(ui, |ui| {
                    for b in [TextBg::None, TextBg::Box, TextBg::Outline] {
                        ui.selectable_value(&mut bg, b, name(b));
                    }
                });
            if bg != self.ed.text.bg {
                self.set_text_style(|t| t.bg = bg);
            }
        });
    }

    fn status(&mut self, ui: &mut egui::Ui) {
        let now = ui.input(|i| i.time);
        ui.horizontal(|ui| {
            let ppp = ui.ctx().pixels_per_point();
            ui.label(format!(
                "{} × {}  ·  {:.0}%",
                self.ed.base.width(),
                self.ed.base.height(),
                self.view.zoom * ppp * 100.0
            ));
            if let Some((msg, until)) = &self.toast
                && now < *until
            {
                ui.separator();
                ui.label(egui::RichText::new(msg).color(Color32::from_rgb(0x86, 0xef, 0xac)));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button("1:1")
                    .on_hover_text("Actual size (Ctrl+1)")
                    .clicked()
                {
                    self.zoom_actual(ui.ctx());
                }
                if ui
                    .button("Fit")
                    .on_hover_text("Fit to window (Ctrl+0)")
                    .clicked()
                {
                    self.view.fit = true;
                }
            });
        });
    }

    fn zoom_actual(&mut self, ctx: &Context) {
        self.view.zoom = 1.0 / ctx.pixels_per_point();
        self.view.pan = Vec2::ZERO;
        self.view.fit = false;
    }

    // ------------------------------------------------------------ canvas

    fn sync_textures(&mut self, ctx: &Context) {
        let (w, h) = self.ed.base.dimensions();
        if self.base_tex.is_none() {
            let img =
                ColorImage::from_rgba_unmultiplied([w as usize, h as usize], self.ed.base.as_raw());
            self.base_tex = Some(ctx.load_texture("base", img, TEX));
        }
        let live_id = self.ed.live();
        let key = (self.ed.version, live_id);
        if self.layer_key != Some(key) {
            let pm = render::layer(
                w,
                h,
                self.ed.items.iter().filter(|i| Some(i.id) != live_id),
                &mut self.fonts,
            );
            let img = ColorImage::from_rgba_premultiplied([w as usize, h as usize], pm.data());
            match &mut self.layer_tex {
                Some(t) => t.set(img, TEX),
                None => self.layer_tex = Some(ctx.load_texture("layer", img, TEX)),
            }
            self.layer_key = Some(key);
        }
        self.live = None;
        if let Some(item) = live_id.and_then(|id| self.ed.item(id)).cloned()
            && let Some((pm, x, y)) = render::item_patch(&item, &mut self.fonts, w, h)
        {
            let img = ColorImage::from_rgba_premultiplied(
                [pm.width() as usize, pm.height() as usize],
                pm.data(),
            );
            let tex = ctx.load_texture("live", img, TEX);
            self.live = Some(Live {
                tex,
                x,
                y,
                w: pm.width(),
                h: pm.height(),
            });
        }
    }

    fn canvas(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let (iw, ih) = (self.ed.base.width() as f32, self.ed.base.height() as f32);
        let ppp = ctx.pixels_per_point();
        if self.view.fit {
            let margin = 24.0;
            self.view.zoom = ((rect.width() - margin) / iw)
                .min((rect.height() - margin) / ih)
                .min(1.0 / ppp)
                .max(0.01);
            self.view.pan = Vec2::ZERO;
        }
        let zoom = self.view.zoom;
        let origin = rect.center() + self.view.pan - vec2(iw, ih) * zoom / 2.0;
        let to_screen = |p: Pt| origin + vec2(p.x, p.y) * zoom;
        let to_img = |s: Pos2| {
            let v = (s - origin) / zoom;
            pt(v.x, v.y)
        };

        self.handle_pointer(&ctx, &resp, rect, origin);
        self.sync_textures(&ctx);

        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::ZERO, Color32::from_gray(24));
        let img_rect = Rect::from_min_size(origin, vec2(iw, ih) * zoom);
        painter.rect_stroke(
            img_rect.expand(1.0),
            CornerRadius::ZERO,
            Stroke::new(1.0, Color32::from_gray(60)),
            StrokeKind::Outside,
        );
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        for tex in [&self.base_tex, &self.layer_tex].into_iter().flatten() {
            painter.image(tex.id(), img_rect, uv, Color32::WHITE);
        }
        if let Some(l) = &self.live {
            let r = Rect::from_min_size(
                to_screen(pt(l.x as f32, l.y as f32)),
                vec2(l.w as f32, l.h as f32) * zoom,
            );
            painter.image(l.tex.id(), r, uv, Color32::WHITE);
        }

        // selection chrome
        let accent = Color32::from_rgb(0x60, 0xa5, 0xfa);
        if let Some(item) = self.ed.selected.and_then(|id| self.ed.item(id)).cloned() {
            let handles = geometry::handles(&item);
            let boxy = matches!(item.shape, Shape::Rect { .. } | Shape::Ellipse { .. });
            if handles.is_empty() || boxy {
                let (x0, y0, x1, y1) = render::bounds(&item, &mut self.fonts);
                let r =
                    Rect::from_two_pos(to_screen(pt(x0, y0)), to_screen(pt(x1, y1))).expand(2.0);
                let corners = [
                    r.left_top(),
                    r.right_top(),
                    r.right_bottom(),
                    r.left_bottom(),
                    r.left_top(),
                ];
                painter.extend(egui::Shape::dashed_line(
                    &corners,
                    Stroke::new(1.0, accent),
                    4.0,
                    3.0,
                ));
            }
            if !self.ed.is_dragging() {
                for h in handles {
                    let c = to_screen(h);
                    let hr = Rect::from_center_size(c, vec2(9.0, 9.0));
                    painter.rect_filled(hr, CornerRadius::same(2), Color32::WHITE);
                    painter.rect_stroke(
                        hr,
                        CornerRadius::same(2),
                        Stroke::new(1.5, accent),
                        StrokeKind::Inside,
                    );
                }
            }
        }

        // text caret (+ IME position)
        if let Some((x, y, h)) = self.ed.caret(&mut self.fonts) {
            let top = to_screen(pt(x, y));
            let bottom = to_screen(pt(x, y + h));
            let t = ctx.input(|i| i.time);
            if (t * 2.0) as i64 % 2 == 0 {
                painter.line_segment([top, bottom], Stroke::new(2.0, accent));
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
            let caret_rect = Rect::from_two_pos(top, bottom);
            ctx.output_mut(|o| {
                o.ime = Some(egui::output::IMEOutput {
                    purpose: Default::default(),
                    rect: caret_rect,
                    cursor_rect: caret_rect,
                    should_interrupt_composition: false,
                })
            });
        }

        // cursor
        if resp.hovered() {
            let icon = if self.panning || ctx.input(|i| i.key_down(Key::Space)) {
                egui::CursorIcon::Grab
            } else {
                match self.ed.tool {
                    Tool::Select => {
                        let over = ctx
                            .input(|i| i.pointer.hover_pos())
                            .map(to_img)
                            .is_some_and(|p| {
                                let tol = 6.0 / zoom;
                                self.ed
                                    .items
                                    .iter()
                                    .any(|i| geometry::hit(i, p, tol, &mut self.fonts))
                            });
                        if over {
                            egui::CursorIcon::Move
                        } else {
                            egui::CursorIcon::Default
                        }
                    }
                    Tool::Text => {
                        // existing text boxes (and the one being typed) can be dragged
                        let over_text = ctx
                            .input(|i| i.pointer.hover_pos())
                            .map(to_img)
                            .is_some_and(|p| {
                                let tol = 6.0 / zoom;
                                self.ed.items.iter().any(|i| {
                                    i.is_text() && geometry::hit(i, p, tol, &mut self.fonts)
                                })
                            });
                        if over_text {
                            egui::CursorIcon::Move
                        } else {
                            egui::CursorIcon::Text
                        }
                    }
                    _ => egui::CursorIcon::Crosshair,
                }
            };
            ctx.set_cursor_icon(icon);
        }
    }

    fn handle_pointer(&mut self, ctx: &Context, resp: &egui::Response, rect: Rect, origin: Pos2) {
        let zoom = self.view.zoom;
        let to_img = |s: Pos2| {
            let v = (s - origin) / zoom;
            pt(v.x, v.y)
        };
        let (pos, pressed, down, released, shift, middle, space, delta, scroll, zoom_delta, time) =
            ctx.input(|i| {
                (
                    i.pointer.interact_pos(),
                    i.pointer.primary_pressed(),
                    i.pointer.primary_down(),
                    i.pointer.primary_released(),
                    i.modifiers.shift,
                    i.pointer.middle_down(),
                    i.key_down(Key::Space),
                    i.pointer.delta(),
                    i.smooth_scroll_delta,
                    i.zoom_delta(),
                    i.time,
                )
            });
        let mods = Mods { shift };
        let Some(pos) = pos else { return };

        if pressed && resp.hovered() && rect.contains(pos) {
            if space {
                self.panning = true;
            } else {
                let double = self
                    .last_press
                    .is_some_and(|(t, p)| time - t < 0.4 && p.distance(pos) < 6.0);
                self.last_press = Some((time, pos));
                self.ed
                    .press(to_img(pos), mods, 6.0 / zoom, double, &mut self.fonts);
                self.canvas_drag = true;
            }
        }
        if self.canvas_drag {
            if down && delta != Vec2::ZERO {
                self.ed.drag_to(to_img(pos), mods);
            }
            if released || !down {
                self.ed.release(to_img(pos), mods);
                self.canvas_drag = false;
            }
        }
        if self.panning || (middle && resp.hovered()) {
            self.view.pan += delta;
            self.view.fit = false;
            if !down && !middle {
                self.panning = false;
            }
        }

        if resp.hovered() {
            let factor = zoom_delta * (scroll.y * 0.002).exp();
            if (factor - 1.0).abs() > 1e-4 {
                let ppp = ctx.pixels_per_point();
                let new_zoom = (zoom * factor).clamp(0.05, 16.0 / ppp);
                // keep the image point under the cursor fixed
                let img_pt = (pos - origin) / zoom;
                let new_origin = pos - img_pt * new_zoom;
                let (iw, ih) = (self.ed.base.width() as f32, self.ed.base.height() as f32);
                self.view.pan = new_origin - (rect.center() - vec2(iw, ih) * new_zoom / 2.0);
                self.view.zoom = new_zoom;
                self.view.fit = false;
            }
        }
    }

    fn keyboard(&mut self, ctx: &Context) {
        if ctx.egui_wants_keyboard_input() {
            return; // a toolbar text field has focus
        }
        let events = ctx.input(|i| i.events.clone());
        for ev in events {
            match ev {
                egui::Event::Text(s) if self.ed.editing.is_some() => self.ed.type_text(&s),
                egui::Event::Ime(egui::ImeEvent::Commit(s)) if self.ed.editing.is_some() => {
                    self.ed.type_text(&s)
                }
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    if self.ed.editing.is_some() {
                        if key == Key::V && modifiers.command {
                            if let Some(s) = crate::clipboard::paste_text() {
                                self.ed.type_text(&s);
                            }
                            continue;
                        }
                        let k = match key {
                            Key::Backspace => Some(EditKey::Backspace),
                            Key::Delete => Some(EditKey::Delete),
                            Key::ArrowLeft => Some(EditKey::Left),
                            Key::ArrowRight => Some(EditKey::Right),
                            Key::Home => Some(EditKey::Home),
                            Key::End => Some(EditKey::End),
                            Key::Enter => Some(EditKey::Enter),
                            Key::Escape => Some(EditKey::Escape),
                            _ => None,
                        };
                        if let Some(k) = k {
                            self.ed.edit_key(k);
                        }
                        continue;
                    }
                    let cmd = modifiers.command;
                    match key {
                        Key::Z if cmd && modifiers.shift => self.ed.redo(),
                        Key::Z if cmd => self.ed.undo(),
                        Key::Y if cmd => self.ed.redo(),
                        Key::S if cmd => self.save(ctx),
                        // copies the image as always, and remembers a selected annotation
                        // so Ctrl+V can paste a copy of it
                        Key::C if cmd => {
                            let annotation = self.ed.copy_selected();
                            self.copy(ctx);
                            if annotation
                                && self
                                    .toast
                                    .as_ref()
                                    .is_some_and(|t| t.0.starts_with("Copied"))
                            {
                                self.toast(
                                    ctx,
                                    "Copied image · Ctrl+V pastes the selected annotation",
                                );
                            }
                        }
                        Key::X if cmd => {
                            if self.ed.cut_selected() {
                                self.toast(ctx, "Cut annotation (Ctrl+V to paste)");
                            }
                        }
                        Key::V if cmd => {
                            if !self.ed.paste() {
                                self.toast(ctx, "Select an annotation and press Ctrl+C first");
                            }
                        }
                        Key::D if cmd => {
                            self.ed.duplicate();
                        }
                        Key::Num0 if cmd => self.view.fit = true,
                        Key::Num1 if cmd => self.zoom_actual(ctx),
                        Key::Delete | Key::Backspace => {
                            self.ed.delete_selected();
                        }
                        Key::Escape => {
                            if self.ed.selected.is_some() {
                                self.ed.selected = None;
                            } else {
                                self.close(ctx);
                            }
                        }
                        _ if !modifiers.any() => {
                            if let Some(t) = Tool::ALL
                                .into_iter()
                                .find(|t| Key::from_name(&t.key().to_string()) == Some(key))
                            {
                                self.ed.set_tool(t);
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if let Some(mut s) = self.script.take() {
            if s.step(&ctx, self) {
                self.script = Some(s);
            }
            ctx.request_repaint();
        }
        egui::Panel::top("tools").show(ui, |ui| {
            ui.add_space(4.0);
            self.toolbar(ui);
            ui.add_space(2.0);
        });
        if self.ed.tool == Tool::Text || self.ed.target_is_text() {
            egui::Panel::top("text").show(ui, |ui| {
                ui.add_space(2.0);
                self.text_row(ui);
                ui.add_space(2.0);
            });
        }
        egui::Panel::bottom("status").show(ui, |ui| self.status(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| self.canvas(ui));
        self.keyboard(&ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let (tool, style, text, recent) = (
            self.ed.tool.name().into(),
            self.ed.style,
            self.ed.text.clone(),
            self.settings.recent.clone(),
        );
        crate::settings::Settings::update(|s| {
            s.tool = tool;
            s.style = style;
            s.text = text;
            s.recent = recent;
        });
    }
}
