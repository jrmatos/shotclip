//! Linux install helpers: copy into ~/.local/bin, GNOME custom shortcuts, and a systemd
//! user timer that runs `<tool> update`.

use std::path::PathBuf;
use std::process::Command;

use anyhow::{Context, Result, bail};

const MEDIA_KEYS: &str = "org.gnome.settings-daemon.plugins.media-keys";
const KEYBINDING_ROOT: &str = "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings";

pub fn bin_dir() -> PathBuf {
    dirs::executable_dir()
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".local/bin"))
}

/// Copy the running executable to `~/.local/bin/<name>` (atomically) and return that path.
pub fn install_binary(name: &str) -> Result<PathBuf> {
    let dest = bin_dir().join(name);
    let exe = std::env::current_exe()?.canonicalize()?;
    if dest.canonicalize().ok().as_ref() == Some(&exe) {
        return Ok(dest);
    }
    std::fs::create_dir_all(bin_dir())?;
    let staged = dest.with_extension("install");
    std::fs::copy(&exe, &staged).with_context(|| format!("copying to {}", staged.display()))?;
    std::fs::rename(&staged, &dest)?;
    Ok(dest)
}

fn run(cmd: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(cmd)
        .args(args)
        .output()
        .with_context(|| format!("running {cmd}"))?;
    if !out.status.success() {
        bail!(
            "{cmd} {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn keybinding_paths() -> Result<Vec<String>> {
    let raw = run("gsettings", &["get", MEDIA_KEYS, "custom-keybindings"])?;
    // "['/a/', '/b/']" or "@as []"
    Ok(raw
        .split('\'')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect())
}

fn set_keybinding_paths(paths: &[String]) -> Result<()> {
    let list = paths
        .iter()
        .map(|p| format!("'{p}'"))
        .collect::<Vec<_>>()
        .join(", ");
    run(
        "gsettings",
        &[
            "set",
            MEDIA_KEYS,
            "custom-keybindings",
            &format!("[{list}]"),
        ],
    )?;
    Ok(())
}

pub fn has_gnome() -> bool {
    run("gsettings", &["list-keys", MEDIA_KEYS]).is_ok()
}

/// Register (or refresh) a GNOME custom shortcut. `binding` uses GTK accelerator syntax,
/// e.g. `<Shift><Alt>4`.
pub fn add_gnome_shortcut(id: &str, name: &str, binding: &str, command: &str) -> Result<()> {
    let path = format!("{KEYBINDING_ROOT}/{id}/");
    let mut paths = keybinding_paths()?;
    if !paths.contains(&path) {
        paths.push(path.clone());
        set_keybinding_paths(&paths)?;
    }
    let schema = format!("{MEDIA_KEYS}.custom-keybinding:{path}");
    run("gsettings", &["set", &schema, "name", name])?;
    run("gsettings", &["set", &schema, "binding", binding])?;
    run("gsettings", &["set", &schema, "command", command])?;
    Ok(())
}

pub fn remove_gnome_shortcut(id: &str) -> Result<()> {
    let path = format!("{KEYBINDING_ROOT}/{id}/");
    let paths: Vec<String> = keybinding_paths()?
        .into_iter()
        .filter(|p| *p != path)
        .collect();
    set_keybinding_paths(&paths)?;
    let schema = format!("{MEDIA_KEYS}.custom-keybinding:{path}");
    for key in ["name", "binding", "command"] {
        let _ = run("gsettings", &["reset", &schema, key]);
    }
    Ok(())
}

fn unit_dir() -> PathBuf {
    dirs::config_dir().unwrap_or_default().join("systemd/user")
}

/// Install `<name>-update.{service,timer}`: runs `<exe> update` shortly after login and
/// then every `every_min` minutes.
pub fn install_update_timer(name: &str, exe: &std::path::Path, every_min: u32) -> Result<()> {
    let dir = unit_dir();
    std::fs::create_dir_all(&dir)?;
    std::fs::write(
        dir.join(format!("{name}-update.service")),
        format!(
            "[Unit]\nDescription=Update {name} from GitHub releases\n\n\
             [Service]\nType=oneshot\nExecStart={} update\n",
            exe.display()
        ),
    )?;
    std::fs::write(
        dir.join(format!("{name}-update.timer")),
        format!(
            "[Unit]\nDescription=Check for {name} updates\n\n\
             [Timer]\nOnActiveSec=1min\nOnStartupSec=1min\nOnUnitActiveSec={every_min}min\n\n\
             [Install]\nWantedBy=timers.target\n"
        ),
    )?;
    run("systemctl", &["--user", "daemon-reload"])?;
    run(
        "systemctl",
        &["--user", "enable", "--now", &format!("{name}-update.timer")],
    )?;
    Ok(())
}

/// Installs and enables a systemd user timer that runs `<exe> <args>` on a calendar schedule.
/// `Persistent` makes a run that was missed while the machine was off or asleep happen on wake.
pub fn install_user_timer(
    unit: &str,
    description: &str,
    exe: &std::path::Path,
    args: &str,
    on_calendar: &str,
) -> Result<()> {
    let dir = unit_dir();
    std::fs::create_dir_all(&dir)?;
    std::fs::write(
        dir.join(format!("{unit}.service")),
        format!(
            "[Unit]\nDescription={description}\n\n\
             [Service]\nType=oneshot\nNice=10\nExecStart={} {args}\n",
            exe.display()
        ),
    )?;
    std::fs::write(
        dir.join(format!("{unit}.timer")),
        format!(
            "[Unit]\nDescription={description}\n\n\
             [Timer]\nOnCalendar={on_calendar}\nPersistent=true\n\n\
             [Install]\nWantedBy=timers.target\n"
        ),
    )?;
    run("systemctl", &["--user", "daemon-reload"])?;
    set_user_timer(unit, true)
}

/// Starts (and enables at login) or stops (and disables) a user timer.
pub fn set_user_timer(unit: &str, on: bool) -> Result<()> {
    let verb = if on { "enable" } else { "disable" };
    run(
        "systemctl",
        &["--user", verb, "--now", &format!("{unit}.timer")],
    )?;
    Ok(())
}

/// `None` when the timer is not installed.
pub fn user_timer_enabled(unit: &str) -> Option<bool> {
    if !unit_dir().join(format!("{unit}.timer")).exists() {
        return None;
    }
    let out = Command::new("systemctl")
        .args(["--user", "is-enabled", &format!("{unit}.timer")])
        .output()
        .ok()?;
    Some(out.status.success())
}

pub fn remove_user_timer(unit: &str) -> Result<()> {
    let _ = set_user_timer(unit, false);
    let dir = unit_dir();
    let _ = std::fs::remove_file(dir.join(format!("{unit}.service")));
    let _ = std::fs::remove_file(dir.join(format!("{unit}.timer")));
    run("systemctl", &["--user", "daemon-reload"])?;
    Ok(())
}

pub fn remove_update_timer(name: &str) -> Result<()> {
    let _ = run(
        "systemctl",
        &[
            "--user",
            "disable",
            "--now",
            &format!("{name}-update.timer"),
        ],
    );
    for ext in ["service", "timer"] {
        let _ = std::fs::remove_file(unit_dir().join(format!("{name}-update.{ext}")));
    }
    run("systemctl", &["--user", "daemon-reload"])?;
    Ok(())
}

/// Install `<unit>.service` as a long-running part of the graphical session (starts at login,
/// stops at logout, restarts on crash), e.g. a tray icon. `args` follow the executable.
pub fn install_session_service(
    unit: &str,
    description: &str,
    exe: &std::path::Path,
    args: &str,
) -> Result<()> {
    let dir = unit_dir();
    std::fs::create_dir_all(&dir)?;
    std::fs::write(
        dir.join(format!("{unit}.service")),
        format!(
            "[Unit]\nDescription={description}\nPartOf=graphical-session.target\n\
             After=graphical-session.target\n\n\
             [Service]\nExecStart={} {args}\nRestart=on-failure\nRestartSec=3\n# only stop the tray itself; captures and editors it launched keep running\nKillMode=process\n\n\
             [Install]\nWantedBy=graphical-session.target\n",
            exe.display()
        ),
    )?;
    run("systemctl", &["--user", "daemon-reload"])?;
    run(
        "systemctl",
        &["--user", "enable", &format!("{unit}.service")],
    )?;
    // restart (not just start) so a reinstall picks up the new binary
    run(
        "systemctl",
        &["--user", "restart", &format!("{unit}.service")],
    )?;
    Ok(())
}

pub fn remove_session_service(unit: &str) -> Result<()> {
    let _ = run(
        "systemctl",
        &["--user", "disable", "--now", &format!("{unit}.service")],
    );
    let _ = std::fs::remove_file(unit_dir().join(format!("{unit}.service")));
    run("systemctl", &["--user", "daemon-reload"])?;
    Ok(())
}

/// Restart a user service if it's running (after a self-update swapped the binary under it).
pub fn try_restart_service(unit: &str) {
    let _ = run(
        "systemctl",
        &["--user", "try-restart", &format!("{unit}.service")],
    );
}

/// Desktop notification via `notify-send`, best effort.
pub fn notify(summary: &str, body: &str) {
    let _ = Command::new("notify-send")
        .args([
            "--app-name",
            summary,
            "--expire-time",
            "4000",
            summary,
            body,
        ])
        .status();
}

/// Install `~/.local/share/applications/<id>.desktop` plus hicolor PNG icons, so the dock and
/// app grid show the right name and icon. `id` must match the Wayland app_id / X11 WM_CLASS.
/// Idempotent; tools call it on install and again at tray startup so updates refresh it.
pub fn install_desktop_entry(
    id: &str,
    name: &str,
    comment: &str,
    exec: &std::path::Path,
    exec_args: &str,
    icons: &[(u32, Vec<u8>)],
) -> Result<()> {
    let data = dirs::data_dir().context("no data dir")?;
    for (size, png) in icons {
        let dir = data.join(format!("icons/hicolor/{size}x{size}/apps"));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(format!("{id}.png"));
        if std::fs::read(&path).ok().as_deref() != Some(png.as_slice()) {
            std::fs::write(&path, png)?;
        }
    }
    let apps = data.join("applications");
    std::fs::create_dir_all(&apps)?;
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName={name}\nComment={comment}\nExec={} {exec_args}\n\
         Icon={id}\nStartupWMClass={id}\nTerminal=false\nCategories=Utility;Graphics;\n\
         Keywords=screenshot;capture;annotate;\n",
        exec.display()
    );
    let path = apps.join(format!("{id}.desktop"));
    if std::fs::read_to_string(&path).ok().as_deref() != Some(entry.as_str()) {
        std::fs::write(&path, entry)?;
        let _ = run("update-desktop-database", &[&apps.display().to_string()]);
        let _ = run(
            "gtk-update-icon-cache",
            &[
                "-f",
                "-t",
                &data.join("icons/hicolor").display().to_string(),
            ],
        );
    }
    Ok(())
}

pub fn remove_desktop_entry(id: &str, sizes: &[u32]) {
    let Some(data) = dirs::data_dir() else { return };
    let _ = std::fs::remove_file(data.join(format!("applications/{id}.desktop")));
    for size in sizes {
        let _ =
            std::fs::remove_file(data.join(format!("icons/hicolor/{size}x{size}/apps/{id}.png")));
    }
}
