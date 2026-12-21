//! `shotclip tray`: resident top-bar icon (StatusNotifierItem) with a small menu. Captures run
//! as separate `shotclip capture` processes, exactly like the hotkey.
//!
//! Linux: StatusNotifierItem (`ksni`); the hotkey is a GNOME shortcut. macOS: a menu-bar item
//! (`tray-icon`) and this same process also owns the global Cmd+Shift+4 hotkey
//! (`global-hotkey`), both driven by a winit event loop on the main thread.

use anyhow::Result;

#[cfg(target_os = "linux")]
pub fn run() -> Result<()> {
    use anyhow::anyhow;
    use ksni::blocking::TrayMethods;

    let Some(_guard) = toolkit::lock::single_instance("shotclip-tray")? else {
        return Ok(()); // already running
    };
    // resolved now, before a self-update can swap the file: the path then runs the new build
    let exe = std::env::current_exe()?;
    // keep the dock icon/desktop entry in sync with this build (cheap, idempotent)
    if let Err(e) = crate::install::desktop_entry(&exe) {
        eprintln!("shotclip: desktop entry: {e:#}");
    }
    let _handle = linux::ShotTray { exe }
        .spawn()
        .map_err(|e| anyhow!("tray icon: {e} (is the AppIndicator extension enabled?)"))?;
    loop {
        std::thread::park();
    }
}

#[cfg(target_os = "macos")]
pub fn run() -> Result<()> {
    mac::run()
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn run() -> Result<()> {
    // Windows: the macOS implementation below (tray-icon + global-hotkey) should port as-is.
    anyhow::bail!("the tray icon is implemented on Linux and macOS so far")
}

/// Crop-mark corners around a dot, `n` px square, white on transparent.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn icon_pixmap(n: u32) -> tiny_skia::Pixmap {
    use tiny_skia::{Color, FillRule, LineCap, Paint, PathBuilder, Pixmap, Stroke, Transform};

    let s = n as f32 / 24.0;
    let mut pm = Pixmap::new(n, n).expect("icon size");
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(242, 242, 242, 255));
    paint.anti_alias = true;

    let (a, b, l) = (3.5 * s, 20.5 * s, 6.0 * s); // inset, far edge, arm length
    let mut pb = PathBuilder::new();
    for (x, y, dx, dy) in [
        (a, a, 1.0, 1.0),
        (b, a, -1.0, 1.0),
        (a, b, 1.0, -1.0),
        (b, b, -1.0, -1.0),
    ] {
        pb.move_to(x, y + dy * l);
        pb.line_to(x, y);
        pb.line_to(x + dx * l, y);
    }
    let stroke = Stroke {
        width: 2.0 * s,
        line_cap: LineCap::Round,
        ..Default::default()
    };
    pm.stroke_path(
        &pb.finish().unwrap(),
        &paint,
        &stroke,
        Transform::identity(),
        None,
    );
    let dot = PathBuilder::from_circle(12.0 * s, 12.0 * s, 3.0 * s).unwrap();
    pm.fill_path(&dot, &paint, FillRule::Winding, Transform::identity(), None);
    pm
}

#[cfg(target_os = "linux")]
mod linux {
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::OnceLock;
    use std::time::Duration;

    use crate::TOOL;
    use ksni::menu::{MenuItem, StandardItem};
    use ksni::{Icon, ToolTip};

    pub struct ShotTray {
        pub exe: PathBuf,
    }

    fn spawn_capture(exe: &Path) {
        let exe = exe.to_owned();
        std::thread::spawn(move || {
            // let the menu close first, or it ends up in the frozen screenshot
            std::thread::sleep(Duration::from_millis(350));
            let _ = Command::new(exe).arg("capture").status();
        });
    }

    fn check_updates(exe: &Path) {
        let exe = exe.to_owned();
        std::thread::spawn(move || {
            // `update --notify` reports the result and restarts this tray if it swapped the binary
            let _ = Command::new(exe).args(["update", "--notify"]).status();
        });
    }

    impl ksni::Tray for ShotTray {
        fn id(&self) -> String {
            "shotclip".into()
        }

        fn title(&self) -> String {
            "shotclip".into()
        }

        fn icon_pixmap(&self) -> Vec<Icon> {
            static ICONS: OnceLock<Vec<Icon>> = OnceLock::new();
            ICONS
                .get_or_init(|| [16, 22, 24, 32, 48, 64].into_iter().map(icon).collect())
                .clone()
        }

        fn tool_tip(&self) -> ToolTip {
            ToolTip {
                title: "shotclip".into(),
                description: format!("{} to capture an area", crate::install::SHORTCUT),
                ..Default::default()
            }
        }

        fn activate(&mut self, _x: i32, _y: i32) {
            spawn_capture(&self.exe);
        }

        fn menu(&self) -> Vec<MenuItem<Self>> {
            vec![
                StandardItem {
                    label: "Open shotclip".into(),
                    icon_name: "view-grid-symbolic".into(),
                    activate: Box::new(|t: &mut Self| {
                        let _ = Command::new(&t.exe).arg("app").spawn();
                    }),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: format!("Capture Area    {}", crate::install::SHORTCUT),
                    icon_name: "applets-screenshooter-symbolic".into(),
                    activate: Box::new(|t: &mut Self| spawn_capture(&t.exe)),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: "Open Screenshots Folder".into(),
                    icon_name: "folder-pictures-symbolic".into(),
                    activate: Box::new(|_: &mut Self| {
                        if let Ok(dir) = crate::app::screenshots_dir() {
                            let _ = std::fs::create_dir_all(&dir);
                            let _ = open::that_detached(dir);
                        }
                    }),
                    ..Default::default()
                }
                .into(),
                MenuItem::Separator,
                StandardItem {
                    label: "Check for Updates".into(),
                    activate: Box::new(|t: &mut Self| check_updates(&t.exe)),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: format!("Version {} · build {}", TOOL.version, TOOL.build_id),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
                MenuItem::Separator,
                StandardItem {
                    label: "Quit".into(),
                    activate: Box::new(|_: &mut Self| std::process::exit(0)),
                    ..Default::default()
                }
                .into(),
            ]
        }
    }

    /// The crop-mark icon for the dark top bar. ARGB32, network byte order.
    fn icon(n: i32) -> Icon {
        let pm = super::icon_pixmap(n as u32);
        let data = pm
            .pixels()
            .iter()
            .flat_map(|p| {
                let c = p.demultiply();
                [c.alpha(), c.red(), c.green(), c.blue()]
            })
            .collect();
        Icon {
            width: n,
            height: n,
            data,
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::Duration;

    use anyhow::{Context, Result};
    use global_hotkey::hotkey::{Code, HotKey, Modifiers};
    use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
    use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
    use winit::application::ApplicationHandler;
    use winit::event::{StartCause, WindowEvent};
    use winit::event_loop::{ActiveEventLoop, EventLoop};
    use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
    use winit::window::WindowId;

    use crate::TOOL;

    enum UserEvent {
        HotKey(GlobalHotKeyEvent),
        Menu(MenuEvent),
    }

    struct Ids {
        open: MenuId,
        capture: MenuId,
        folder: MenuId,
        update: MenuId,
        quit: MenuId,
    }

    struct Tray {
        exe: PathBuf,
        // kept alive for the life of the process: dropping them removes the icon / hotkey
        tray: Option<TrayIcon>,
        hotkeys: Option<GlobalHotKeyManager>,
        ids: Option<Ids>,
        error: Option<anyhow::Error>,
    }

    pub fn run() -> Result<()> {
        let Some(_guard) = toolkit::lock::single_instance("shotclip-tray")? else {
            return Ok(()); // already running
        };
        // resolved now, before a self-update can swap the file
        let exe = std::env::current_exe()?;
        // ask for Screen Recording up front, so the first Cmd+Shift+4 just works
        let _ = crate::capture::ensure_permission();

        let event_loop = EventLoop::<UserEvent>::with_user_event()
            .with_activation_policy(ActivationPolicy::Accessory)
            .build()?;
        let proxy = event_loop.create_proxy();
        GlobalHotKeyEvent::set_event_handler(Some(move |e| {
            let _ = proxy.send_event(UserEvent::HotKey(e));
        }));
        let proxy = event_loop.create_proxy();
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e| {
            let _ = proxy.send_event(UserEvent::Menu(e));
        })));
        let mut app = Tray {
            exe,
            tray: None,
            hotkeys: None,
            ids: None,
            error: None,
        };
        event_loop.run_app(&mut app)?;
        app.error.map_or(Ok(()), Err)
    }

    fn spawn(exe: &Path, args: &'static [&'static str], delay_ms: u64) {
        let exe = exe.to_owned();
        std::thread::spawn(move || {
            // let the menu close first, or it ends up in the frozen screenshot
            std::thread::sleep(Duration::from_millis(delay_ms));
            let _ = Command::new(exe).args(args).status();
        });
    }

    fn tray_icon() -> Result<Icon> {
        // 18 pt menu-bar glyph at 2x; a template image, so macOS tints it for light/dark bars
        let n = 36;
        let pm = super::icon_pixmap(n);
        let rgba = crate::annotate::render::image_from_pixmap(&pm).into_raw();
        Icon::from_rgba(rgba, n, n).context("tray icon")
    }

    impl Tray {
        fn setup(&mut self) -> Result<()> {
            let open = MenuItem::new("Open shotclip", true, None);
            let capture = MenuItem::new(
                format!("Capture Area    {}", crate::install::SHORTCUT),
                true,
                None,
            );
            let folder = MenuItem::new("Open Screenshots Folder", true, None);
            let update = MenuItem::new("Check for Updates", true, None);
            let version = MenuItem::new(
                format!("Version {} · build {}", TOOL.version, TOOL.build_id),
                false,
                None,
            );
            let quit = MenuItem::new("Quit shotclip", true, None);
            let menu = Menu::with_items(&[
                &open,
                &capture,
                &folder,
                &PredefinedMenuItem::separator(),
                &update,
                &version,
                &PredefinedMenuItem::separator(),
                &quit,
            ])?;
            self.ids = Some(Ids {
                open: open.id().clone(),
                capture: capture.id().clone(),
                folder: folder.id().clone(),
                update: update.id().clone(),
                quit: quit.id().clone(),
            });
            self.tray = Some(
                TrayIconBuilder::new()
                    .with_icon_templated(tray_icon()?)
                    .with_tooltip(format!(
                        "shotclip: {} to capture an area",
                        crate::install::SHORTCUT
                    ))
                    .with_menu(Box::new(menu))
                    .build()?,
            );
            let manager = GlobalHotKeyManager::new()?;
            let hotkey = HotKey::new(Some(Modifiers::META | Modifiers::SHIFT), Code::Digit4);
            if let Err(e) = manager.register(hotkey) {
                // the menu still works; tell the log why the key doesn't
                eprintln!("shotclip: could not register Cmd+Shift+4: {e}");
            }
            self.hotkeys = Some(manager);
            Ok(())
        }
    }

    impl ApplicationHandler<UserEvent> for Tray {
        fn new_events(&mut self, el: &ActiveEventLoop, cause: StartCause) {
            // the menu bar needs NSApplication running, which it is by the first event
            if cause == StartCause::Init
                && let Err(e) = self.setup()
            {
                self.error = Some(e);
                el.exit();
            }
        }

        fn resumed(&mut self, _el: &ActiveEventLoop) {}

        fn window_event(&mut self, _el: &ActiveEventLoop, _id: WindowId, _event: WindowEvent) {}

        fn user_event(&mut self, el: &ActiveEventLoop, event: UserEvent) {
            match event {
                UserEvent::HotKey(e) => {
                    if e.state == HotKeyState::Pressed {
                        spawn(&self.exe, &["capture"], 0);
                    }
                }
                UserEvent::Menu(e) => {
                    let Some(ids) = &self.ids else { return };
                    if e.id == ids.open {
                        spawn(&self.exe, &["app"], 0);
                    } else if e.id == ids.capture {
                        spawn(&self.exe, &["capture"], 350);
                    } else if e.id == ids.folder {
                        if let Ok(dir) = crate::app::screenshots_dir() {
                            let _ = std::fs::create_dir_all(&dir);
                            let _ = open::that_detached(dir);
                        }
                    } else if e.id == ids.update {
                        spawn(&self.exe, &["update", "--notify"], 0);
                    } else if e.id == ids.quit {
                        el.exit();
                    }
                }
            }
        }
    }
}
