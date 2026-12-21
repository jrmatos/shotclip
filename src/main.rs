//! shotclip: area screenshot -> floating bottom-left popup with Copy / Save.

mod annotate;
mod app;
mod capture;
mod clipboard;
mod editor;
mod gallery;
mod icon;
mod install;
mod overlay;
mod popup;
mod settings;
mod text;
mod tray;

use std::process::ExitCode;

use anyhow::Result;
use toolkit::Tool;
use toolkit::update::Outcome;

pub const TOOL: Tool = toolkit::tool!("jrmatos/shotclip");

const HELP: &str = "\
usage: shotclip [command]

  capture       select an area, then Copy / Save from the popup (default)
  capture --save  select an area and save it straight to ~/Pictures/Screenshots
  app           main window: recent screenshots + settings
  edit FILE     open a PNG in the annotation editor (arrows, shapes, text)
  tray          run the top-bar icon (started at login by `install`)
  install       install (Linux: ~/.local/bin, Alt+Shift+4; macOS: ~/Applications/shotclip.app,
                Cmd+Shift+4), tray / menu-bar icon, auto-update
  uninstall     remove the shortcut, tray service and update timer (keeps the binary)
  update        update to the latest release now (--notify: desktop notification)
  version       print version and build
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        // opened from Finder / Spotlight / Launchpad: show the main window, not a capture
        None if opened_as_mac_app() => gallery::run(),
        None | Some("capture") => app::run(args.iter().any(|a| a == "--save")),
        Some("install") => install::install(),
        Some("uninstall") => install::uninstall(),
        Some("app") => gallery::run(),
        Some("edit") => match args.get(1) {
            Some(path) => editor::run(
                std::path::Path::new(path),
                args.iter().any(|a| a == "--temp"),
            ),
            None => Err(anyhow::anyhow!("usage: shotclip edit FILE.png")),
        },
        Some("tray") => tray::run(),
        Some("update") => update(args.iter().any(|a| a == "--notify")),
        Some("version" | "--version" | "-V") => {
            println!("{}", TOOL.describe());
            Ok(())
        }
        Some("help" | "--help" | "-h") => {
            print!("{HELP}");
            Ok(())
        }
        Some(other) => {
            eprint!("unknown command: {other}\n\n{HELP}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("shotclip: {e:#}");
            ExitCode::FAILURE
        }
    }
}

/// macOS: started by LaunchServices (no arguments, no terminal) from inside shotclip.app.
fn opened_as_mac_app() -> bool {
    use std::io::IsTerminal;
    cfg!(target_os = "macos")
        && !std::io::stdout().is_terminal()
        && std::env::current_exe()
            .is_ok_and(|p| p.to_string_lossy().contains(".app/Contents/MacOS/"))
}

fn update(notify: bool) -> Result<()> {
    let result = toolkit::update::update(&TOOL);
    let message = match &result {
        Ok(Outcome::UpToDate(tag)) => format!("Up to date ({tag})"),
        Ok(Outcome::Updated { from, to }) => format!("Updated {from} → {to}"),
        Err(e) => format!("Update failed: {e:#}"),
    };
    println!("{message}");
    #[cfg(target_os = "linux")]
    {
        if notify {
            toolkit::linux::notify("shotclip", &message);
        }
        if matches!(result, Ok(Outcome::Updated { .. })) {
            // the tray is a long-running process: restart it onto the new binary
            toolkit::linux::try_restart_service("shotclip-tray");
        }
    }
    #[cfg(target_os = "macos")]
    {
        if notify {
            let script = format!(
                "display notification \"{}\" with title \"shotclip\"",
                message.replace('"', "'")
            );
            let _ = std::process::Command::new("osascript")
                .args(["-e", &script])
                .status();
        }
        if matches!(result, Ok(Outcome::Updated { .. })) {
            install::imp::resign_bundle();
            install::imp::restart_tray();
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let _ = notify;
    result.map(|_| ())
}
