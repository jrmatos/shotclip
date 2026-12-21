//! `shotclip app`: the main window. Recent screenshots from the screenshots folder (click to
//! annotate; copy / open / trash) and app settings. Opened from the dock / app grid and the
//! tray menu.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, SystemTime};

use anyhow::{Result, anyhow};
use chrono::{DateTime, Local};
use eframe::egui;
use egui::{
    Color32, ColorImage, Context, CornerRadius, Pos2, Rect, Sense, Stroke, TextureHandle, Vec2,
    pos2, vec2,
};

use crate::TOOL;
use crate::settings::{DEFAULT_POPUP_TIMEOUT_S, Settings, default_save_dir};

const RECENT_LIMIT: usize = 60;
const CARD: Vec2 = vec2(232.0, 145.0);
const RESCAN_EVERY_S: f64 = 2.0;

pub fn run() -> Result<()> {
    // one main window; launching again (dock click) lets the shell focus the existing one
    let Some(_guard) = toolkit::lock::single_instance("shotclip-app")? else {
        return Ok(());
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("shotclip")
            .with_app_id("shotclip")
            .with_inner_size([1040.0, 700.0])
            .with_min_inner_size([620.0, 420.0])
            .with_icon(std::sync::Arc::new(egui::IconData {
                rgba: crate::icon::app_icon_rgba(128),
                width: 128,
                height: 128,
            })),
        ..Default::default()
    };
    eframe::run_native(
        "shotclip",
        options,
        Box::new(|cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            Ok(Box::new(Gallery::new(&cc.egui_ctx)))
        }),
    )
    .map_err(|e| anyhow!("main window: {e}"))
}

#[derive(PartialEq, Clone, Copy)]
enum Page {
    Recent,
    Settings,
}

struct Shot {
    path: PathBuf,
    modified: SystemTime,
}

struct Thumb {
    tex: TextureHandle,
    /// Full image size in px.
    dims: (u32, u32),
}

type Loaded = (PathBuf, Option<(ColorImage, (u32, u32))>);

struct Gallery {
    page: Page,
    settings: Settings,
    exe: PathBuf,
    shots: Vec<Shot>,
    thumbs: HashMap<PathBuf, Thumb>,
    failed: HashSet<PathBuf>,
    requested: HashSet<PathBuf>,
    to_loader: Sender<PathBuf>,
    from_loader: Receiver<Loaded>,
    last_scan: f64,
    scanned_dir: Option<(PathBuf, Option<SystemTime>)>,
    toast: Option<(String, f64)>,
    folder_edit: String,
    app_icon: TextureHandle,
}

impl Gallery {
    fn new(ctx: &Context) -> Self {
        let (to_loader, jobs) = channel::<PathBuf>();
        let (results, from_loader) = channel::<Loaded>();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            for path in jobs {
                let thumb = image::open(&path).ok().map(|img| {
                    let dims = (img.width(), img.height());
                    let t = img
                        .thumbnail(CARD.x as u32 * 2, CARD.y as u32 * 2)
                        .to_rgba8();
                    let ci = ColorImage::from_rgba_unmultiplied(
                        [t.width() as usize, t.height() as usize],
                        t.as_raw(),
                    );
                    (ci, dims)
                });
                if results.send((path, thumb)).is_err() {
                    break;
                }
                repaint.request_repaint();
            }
        });
        let settings = Settings::load();
        let icon = crate::icon::app_icon_rgba(64);
        let app_icon = ctx.load_texture(
            "app-icon",
            ColorImage::from_rgba_unmultiplied([64, 64], &icon),
            egui::TextureOptions::LINEAR,
        );
        Self {
            // testing hook: SHOTCLIP_DEBUG_PAGE=settings opens on the Settings page
            page: if std::env::var("SHOTCLIP_DEBUG_PAGE").as_deref() == Ok("settings") {
                Page::Settings
            } else {
                Page::Recent
            },
            folder_edit: settings.screenshots_dir().display().to_string(),
            settings,
            exe: std::env::current_exe().unwrap_or_else(|_| "shotclip".into()),
            shots: vec![],
            thumbs: HashMap::new(),
            failed: HashSet::new(),
            requested: HashSet::new(),
            to_loader,
            from_loader,
            last_scan: f64::NEG_INFINITY,
            scanned_dir: None,
            toast: None,
            app_icon,
        }
    }

    fn toast(&mut self, ctx: &Context, msg: impl Into<String>) {
        self.toast = Some((msg.into(), ctx.input(|i| i.time) + 2.5));
        ctx.request_repaint_after(Duration::from_millis(2600));
    }

    fn dir(&self) -> PathBuf {
        self.settings.screenshots_dir()
    }

    /// Re-list the folder when it changed (cheap mtime check every couple of seconds).
    fn rescan(&mut self, ctx: &Context, force: bool) {
        let now = ctx.input(|i| i.time);
        ctx.request_repaint_after(Duration::from_secs_f64(RESCAN_EVERY_S));
        if !force && now - self.last_scan < RESCAN_EVERY_S {
            return;
        }
        self.last_scan = now;
        let dir = self.dir();
        let stamp = std::fs::metadata(&dir).and_then(|m| m.modified()).ok();
        if !force && self.scanned_dir.as_ref() == Some(&(dir.clone(), stamp)) {
            return;
        }
        self.scanned_dir = Some((dir.clone(), stamp));
        let mut shots: Vec<Shot> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| {
                e.path()
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("png"))
            })
            .filter_map(|e| {
                let m = e.metadata().ok()?;
                m.is_file().then(|| Shot {
                    path: e.path(),
                    modified: m.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                })
            })
            .collect();
        shots.sort_by_key(|s| std::cmp::Reverse(s.modified));
        shots.truncate(RECENT_LIMIT);
        let keep: HashSet<&PathBuf> = shots.iter().map(|s| &s.path).collect();
        self.thumbs.retain(|p, _| keep.contains(p));
        self.requested.retain(|p| keep.contains(p));
        self.shots = shots;
    }

    fn pump_thumbnails(&mut self, ctx: &Context) {
        while let Ok((path, result)) = self.from_loader.try_recv() {
            match result {
                Some((img, dims)) => {
                    let tex = ctx.load_texture(
                        path.display().to_string(),
                        img,
                        egui::TextureOptions::LINEAR,
                    );
                    self.thumbs.insert(path, Thumb { tex, dims });
                }
                None => {
                    self.failed.insert(path);
                }
            }
        }
        for s in &self.shots {
            if !self.requested.contains(&s.path) {
                self.requested.insert(s.path.clone());
                let _ = self.to_loader.send(s.path.clone());
            }
        }
    }

    // ------------------------------------------------------------ actions

    fn annotate(&mut self, path: &Path) {
        let _ = Command::new(&self.exe).arg("edit").arg(path).spawn();
    }

    fn copy(&mut self, ctx: &Context, path: &Path) {
        let result = image::open(path)
            .map_err(anyhow::Error::from)
            .and_then(|img| crate::clipboard::copy_image(&img.to_rgba8()));
        match result {
            Ok(()) => self.toast(ctx, "Copied to clipboard"),
            Err(e) => self.toast(ctx, format!("Copy failed: {e:#}")),
        }
    }

    fn trash(&mut self, ctx: &Context, path: &Path) {
        #[cfg(target_os = "linux")]
        let result = Command::new("gio")
            .arg("trash")
            .arg(path)
            .status()
            .map_err(anyhow::Error::from)
            .and_then(|s| {
                if s.success() {
                    Ok(())
                } else {
                    Err(anyhow!("gio trash failed"))
                }
            });
        #[cfg(not(target_os = "linux"))]
        let result: Result<()> = trash::delete(path).map_err(anyhow::Error::from);
        match result {
            Ok(()) => {
                self.toast(ctx, "Moved to trash");
                self.rescan(ctx, true);
            }
            Err(e) => self.toast(ctx, format!("{e:#}")),
        }
    }

    fn capture(&mut self, ctx: &Context) {
        // get out of the way first, or the window ends up in the screenshot
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        let exe = self.exe.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(450));
            let _ = Command::new(exe).arg("capture").status();
        });
    }

    // ------------------------------------------------------------ pages

    fn nav(&mut self, ui: &mut egui::Ui) {
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.add(egui::Image::new((self.app_icon.id(), vec2(28.0, 28.0))));
            ui.label(egui::RichText::new("shotclip").size(18.0).strong());
        });
        ui.add_space(18.0);
        for (page, label) in [(Page::Recent, "Recent"), (Page::Settings, "Settings")] {
            let text = egui::RichText::new(label).size(15.0);
            let resp = ui.add_sized(
                [ui.available_width(), 32.0],
                egui::Button::selectable(self.page == page, text),
            );
            if resp.clicked() {
                self.page = page;
            }
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            ui.add_space(10.0);
            ui.label(
                egui::RichText::new(format!("build {}", TOOL.build_id))
                    .small()
                    .weak(),
            );
        });
    }

    fn recent(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.heading("Recent screenshots");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let capture = egui::Button::new(egui::RichText::new("Capture area").strong())
                    .fill(Color32::from_rgb(0x3b, 0x82, 0xf6))
                    .min_size(vec2(0.0, 30.0));
                if ui
                    .add(capture)
                    .on_hover_text(format!("Same as {}", crate::install::SHORTCUT))
                    .clicked()
                {
                    self.capture(&ctx);
                }
                if ui
                    .add(egui::Button::new("Open folder").min_size(vec2(0.0, 30.0)))
                    .clicked()
                {
                    let dir = self.dir();
                    let _ = std::fs::create_dir_all(&dir);
                    let _ = open::that_detached(dir);
                }
            });
        });
        ui.label(
            egui::RichText::new(self.dir().display().to_string())
                .small()
                .weak(),
        );
        ui.add_space(10.0);

        if self.shots.is_empty() {
            ui.add_space(60.0);
            ui.vertical_centered(|ui| {
                ui.label(egui::RichText::new("No screenshots here yet").size(17.0));
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(format!(
                        "Press {}, drag an area, then Save.",
                        crate::install::SHORTCUT
                    ))
                    .weak(),
                );
            });
            return;
        }

        let gap = 14.0;
        let card_w = CARD.x + 16.0;
        let cols = (((ui.available_width() + gap) / (card_w + gap)).floor() as usize).max(1);
        let paths: Vec<(PathBuf, SystemTime)> = self
            .shots
            .iter()
            .map(|s| (s.path.clone(), s.modified))
            .collect();
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                for row in paths.chunks(cols) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for (path, modified) in row {
                            self.card(ui, path, *modified);
                        }
                    });
                    ui.add_space(gap);
                }
            });
    }

    fn card(&mut self, ui: &mut egui::Ui, path: &Path, modified: SystemTime) {
        let ctx = ui.ctx().clone();
        egui::Frame::new()
            .fill(Color32::from_gray(34))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(8.0)
            .show(ui, |ui| {
                // cards sit in a horizontal row; their contents stack vertically
                ui.vertical(|ui| {
                    ui.set_width(CARD.x);
                    let (rect, resp) = ui.allocate_exact_size(CARD, Sense::click());
                    let p = ui.painter_at(rect);
                    p.rect_filled(rect, CornerRadius::same(6), Color32::from_gray(22));
                    let thumb = self.thumbs.get(path);
                    if let Some(t) = thumb {
                        let size = t.tex.size_vec2();
                        let k = (CARD.x / size.x).min(CARD.y / size.y);
                        let r = Rect::from_center_size(rect.center(), size * k);
                        p.image(
                            t.tex.id(),
                            r,
                            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    } else if self.failed.contains(path) {
                        p.text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            "can't read",
                            egui::FontId::proportional(13.0),
                            Color32::GRAY,
                        );
                    } else {
                        ui.ctx().request_repaint_after(Duration::from_millis(100));
                    }
                    if resp.hovered() {
                        p.rect_filled(rect, CornerRadius::same(6), Color32::from_black_alpha(80));
                        pencil_badge(&p, rect.center());
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.on_hover_text("Annotate").clicked() {
                        self.annotate(path);
                    }

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(when(modified)).strong());
                        if let Some(t) = self.thumbs.get(path) {
                            ui.label(
                                egui::RichText::new(format!("{} × {}", t.dims.0, t.dims.1))
                                    .small()
                                    .weak(),
                            );
                        }
                    });
                    ui.horizontal(|ui| {
                        if ui.small_button("Copy").clicked() {
                            self.copy(&ctx, path);
                        }
                        if ui
                            .small_button("Open")
                            .on_hover_text("Open in image viewer")
                            .clicked()
                        {
                            let _ = open::that_detached(path);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Trash").clicked() {
                                self.trash(&ctx, path);
                            }
                        });
                    });
                });
            });
    }

    fn settings_page(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.add_space(12.0);
        ui.heading("Settings");
        ui.add_space(12.0);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.set_max_width(680.0);

            section(ui, "Screenshots folder", |ui| {
                ui.label(egui::RichText::new("Where Save writes and where Recent looks.").weak());
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.folder_edit).desired_width(400.0));
                    if ui.button("Apply").clicked() {
                        let dir = PathBuf::from(shellexpand_home(self.folder_edit.trim()));
                        match std::fs::create_dir_all(&dir) {
                            Ok(()) => {
                                let value = (dir != default_save_dir()).then_some(dir);
                                self.settings = Settings::update(|s| s.save_dir = value);
                                self.folder_edit = self.settings.screenshots_dir().display().to_string();
                                self.rescan(&ctx, true);
                                self.toast(&ctx, "Screenshots folder updated");
                            }
                            Err(e) => self.toast(&ctx, format!("Can't use that folder: {e}")),
                        }
                    }
                    if ui.button("Default").clicked() {
                        self.settings = Settings::update(|s| s.save_dir = None);
                        self.folder_edit = self.settings.screenshots_dir().display().to_string();
                        self.rescan(&ctx, true);
                    }
                    if ui.button("Open").clicked() {
                        let _ = open::that_detached(self.dir());
                    }
                });
            });

            section(ui, "Capture popup", |ui| {
                let mut secs = self.settings.popup_timeout_s;
                ui.horizontal(|ui| {
                    ui.label("Close the popup after");
                    let slider = egui::Slider::new(&mut secs, 0..=60).custom_formatter(|v, _| {
                        if v == 0.0 { "never".into() } else { format!("{v:.0} s") }
                    });
                    if ui.add(slider).changed() {
                        self.settings = Settings::update(|s| s.popup_timeout_s = secs);
                    }
                    if secs != DEFAULT_POPUP_TIMEOUT_S && ui.small_button("Reset").clicked() {
                        self.settings = Settings::update(|s| s.popup_timeout_s = DEFAULT_POPUP_TIMEOUT_S);
                    }
                });
                ui.label(egui::RichText::new("Hovering the popup always keeps it open.").weak());
            });

            section(ui, "Keyboard shortcut", |ui| {
                ui.horizontal(|ui| {
                    ui.label("Capture area:");
                    ui.code(crate::install::SHORTCUT);
                });
                #[cfg(target_os = "macos")]
                let how = "Registered by the shotclip menu-bar icon (it turns off macOS's own \
                           Cmd+Shift+4 screenshot; `shotclip uninstall` gives it back).";
                #[cfg(not(target_os = "macos"))]
                let how = "To change it: GNOME Settings › Keyboard › View and Customize Shortcuts › \
                           Custom Shortcuts › “shotclip: capture area”.";
                ui.label(egui::RichText::new(how).weak());
            });

            section(ui, "Editor", |ui| {
                ui.label(egui::RichText::new("The editor remembers your last tool, colors, widths and text style.").weak());
                if ui.button("Reset editor styles").clicked() {
                    let d = Settings::default();
                    self.settings = Settings::update(|s| {
                        s.tool = d.tool;
                        s.style = d.style;
                        s.text = d.text;
                        s.recent = d.recent;
                    });
                    self.toast(&ctx, "Editor styles reset");
                }
            });

            section(ui, "Updates", |ui| {
                ui.label(format!("Version {} · build {} · {}", TOOL.version, TOOL.build_id, TOOL.target));
                ui.label(egui::RichText::new("shotclip checks for updates every 10 minutes and installs them itself.").weak());
                if ui.button("Check now").clicked() {
                    let _ = Command::new(&self.exe).args(["update", "--notify"]).spawn();
                    self.toast(&ctx, "Checking for updates…");
                }
            });
        });
    }
}

fn section(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(Color32::from_gray(30))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(14.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(title).size(15.0).strong());
            ui.add_space(6.0);
            body(ui);
        });
    ui.add_space(12.0);
}

fn shellexpand_home(s: &str) -> String {
    match (s.strip_prefix("~/"), dirs::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest).display().to_string(),
        _ => s.to_owned(),
    }
}

/// "Today 11:47", "Yesterday 18:02", "Nov 1 09:12".
fn when(t: SystemTime) -> String {
    let dt: DateTime<Local> = t.into();
    let today = Local::now().date_naive();
    let day = dt.date_naive();
    if day == today {
        format!("Today {}", dt.format("%H:%M"))
    } else if today.pred_opt() == Some(day) {
        format!("Yesterday {}", dt.format("%H:%M"))
    } else {
        dt.format("%b %-d %H:%M").to_string()
    }
}

/// Same click-to-annotate badge as the capture popup: pencil in a dark circle.
fn pencil_badge(p: &egui::Painter, c: Pos2) {
    p.circle_filled(c, 22.0, Color32::from_black_alpha(175));
    let rot = |x: f32, y: f32| {
        let (s, co) = std::f32::consts::FRAC_PI_4.sin_cos();
        c + vec2(x * co - y * s, x * s + y * co)
    };
    let body = vec![
        rot(-3.5, -9.0),
        rot(3.5, -9.0),
        rot(3.5, 6.0),
        rot(0.0, 12.0),
        rot(-3.5, 6.0),
    ];
    p.add(egui::Shape::convex_polygon(
        body,
        Color32::WHITE,
        Stroke::NONE,
    ));
    let cap = vec![
        rot(-3.5, -13.0),
        rot(3.5, -13.0),
        rot(3.5, -10.4),
        rot(-3.5, -10.4),
    ];
    p.add(egui::Shape::convex_polygon(
        cap,
        Color32::WHITE,
        Stroke::NONE,
    ));
    let tip = vec![rot(-1.3, 8.2), rot(1.3, 8.2), rot(0.0, 12.0)];
    p.add(egui::Shape::convex_polygon(
        tip,
        Color32::from_gray(20),
        Stroke::NONE,
    ));
}

impl eframe::App for Gallery {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.rescan(&ctx, false);
        self.pump_thumbnails(&ctx);

        egui::Panel::left("nav")
            .exact_size(180.0)
            .show(ui, |ui| self.nav(ui));
        if let Some((msg, until)) = self.toast.clone()
            && ctx.input(|i| i.time) < until
        {
            egui::Panel::bottom("toast").show(ui, |ui| {
                ui.label(egui::RichText::new(msg).color(Color32::from_rgb(0x86, 0xef, 0xac)));
            });
        }
        egui::CentralPanel::default().show(ui, |ui| match self.page {
            Page::Recent => self.recent(ui),
            Page::Settings => self.settings_page(ui),
        });
    }
}
