# shotclip

A small, fast, CleanShot-style area screenshot tool for **Linux** and **macOS**, written in Rust.

Press the hotkey (**Alt+Shift+4** on Linux, **Cmd+Shift+4** on macOS), drag over an area (Esc or right-click
cancels), and a thumbnail card pops up in the bottom-left corner. Hovering it reveals **Copy** and **Save** in
the center, a pencil (annotate) in the top-left corner and × in the top-right. The card closes
itself after 10 s (hovering pauses that). The pencil (or a click anywhere else on the thumbnail) opens the
**annotation editor**: arrows, lines, shapes, pen and text with fonts, sizes and colors.

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/jrmatos/shotclip/main/install.sh | sh
```

The script downloads the binary for your platform from the
[latest release](https://github.com/jrmatos/shotclip/releases/latest) and runs `shotclip install`. To do it by hand,
download `shotclip-<target>`, `chmod +x` it and run `./shotclip install`.

| Platform | Release asset | `shotclip install` sets up |
|---|---|---|
| Linux x86_64 (GNOME, Wayland or X11) | `shotclip-x86_64-unknown-linux-gnu` | `~/.local/bin/shotclip`, Alt+Shift+4 (GNOME custom shortcut), tray icon (systemd user service), app-grid entry, auto-update timer |
| macOS, Apple silicon | `shotclip-aarch64-apple-darwin` | `~/Applications/shotclip.app`, Cmd+Shift+4, menu-bar icon (LaunchAgent, starts at login), auto-update LaunchAgent, `~/.local/bin/shotclip` link |
| macOS, Intel | `shotclip-x86_64-apple-darwin` | same as above |

**Linux notes.** Copy uses `wl-copy` (`sudo apt install wl-clipboard`) or `xclip`. The tray icon needs GNOME's
AppIndicator extension (on by default in Ubuntu). On other desktops, bind your hotkey to `shotclip capture`.

**macOS notes.**
- macOS reserves Cmd+Shift+4 for its own screenshot tool, and a system shortcut beats any app. `shotclip install`
  turns off just that one system shortcut (System Settings › Keyboard › Keyboard Shortcuts › Screenshots ›
  "Save picture of selected area as a file"), as CleanShot asks you to do. `shotclip uninstall` turns it back on.
- The first capture asks for **Screen Recording** permission (System Settings › Privacy & Security › Screen &
  System Audio Recording › shotclip). Without it macOS only lets the app see the wallpaper.
- The binary is ad-hoc signed, not notarized. Installing with `curl` (as above) avoids the Gatekeeper
  quarantine. Because each update is a new ad-hoc signature, macOS may ask for Screen Recording again after an
  update.

`shotclip uninstall` removes the hotkey, tray / menu-bar icon and auto-update, and tells you which files to delete.

## Main window (`shotclip app`)

Clicking the dock / app-grid icon (Linux), opening shotclip.app (macOS) or **Open shotclip** in the tray / menu
bar opens it. **Recent** shows the newest 60 PNGs in the
screenshots folder (click to annotate; Copy / Open / Trash). **Settings**: screenshots folder, popup auto-close
(0 = never), shortcut info, reset editor styles, updates. Settings live in `~/.config/shotclip/settings.json` (macOS:
`~/Library/Application Support/shotclip/settings.json`)
(`src/settings.rs`; writers re-read before saving so the window, editor and popup don't clobber each other).

## Annotation editor (`shotclip edit FILE.png`)

Tools: select/move/resize **V**, arrow **A**, line **L**, rectangle **R**, ellipse **O**, pen **P**, text **T**
(Shift: 45° lines, squares/circles). Style: 8 preset colors + custom picker (recent customs remembered),
stroke S/M/L or 1–40 px slider, fill none/translucent/solid. Text: Inter, JetBrains Mono, Source Serif, Caveat
(bundled) or any system font, 8–200 px, bold, background none/box/outline. Changing a style while something is
selected restyles it. Text boxes can be dragged in the Text tool, even while typing (a click without a
drag edits). Ctrl+Z / Ctrl+Shift+Z (Cmd on macOS) undo/redo, Del deletes, Ctrl+C copies the image (and remembers a selected
annotation), Ctrl+V pastes that annotation (or clipboard text while typing), Ctrl+X cuts it, Ctrl+D
duplicates it, Ctrl+S saves to
the screenshots folder, Ctrl+0 fit, Ctrl+1 100 %, wheel zooms, Space/middle-drag pans, Esc deselects/closes
(twice if there are unsaved changes). Last-used styles persist in `~/.config/shotclip/settings.json`.

Code: `src/annotate/` (model, renderer, geometry, history, settings; no UI) and `src/editor/` (egui app;
`state.rs` is a UI-free state machine driven by the pointer *and* the debug script). Golden-image tests live
in `tests/golden/` (`UPDATE_GOLDEN=1 cargo test` after an intentional visual change).

```
shotclip [capture]        select an area -> popup
shotclip app              main window: recent screenshots + settings (dock / app grid / tray)
shotclip edit FILE.png    annotation editor
shotclip tray             tray / menu-bar icon (macOS: also owns Cmd+Shift+4); started at login
shotclip capture --save   select an area -> save straight to the screenshots folder
shotclip install          install + hotkey + tray / menu-bar icon + auto-update
shotclip uninstall        remove the shortcut and timer
shotclip update           pull the latest release now
shotclip version
```

## How it works (Linux)

| Step | Mechanism |
|---|---|
| Hotkey | GNOME custom shortcut (`gsettings`), since Wayland has no global-hotkey API for apps |
| Capture | `org.freedesktop.portal.Screenshot`, non-interactive (silent on GNOME). The temp file the portal writes to `~/Pictures` is deleted |
| Overlay / popup | winit + softbuffer, forced onto **XWayland** (`with_x11`) because Wayland clients can't place their own windows. The popup is override-redirect, so the WM leaves it where we put it |
| Copy | `wl-copy` (or `xclip`), which keeps serving the clipboard after shotclip exits |
| App icon | Drawn in code (`src/icon.rs`); `install` (and every tray start) writes `~/.local/share/applications/shotclip.desktop` + hicolor PNGs, matched by Wayland app_id / X11 WM_CLASS `shotclip` |
| Tray icon | StatusNotifierItem via `ksni` (shown by GNOME's AppIndicator extension), run as `shotclip-tray.service`. Click = capture; menu: capture, open folder, check for updates, quit |
| Updates | systemd user timer `shotclip-update.timer` runs `shotclip update` every 10 min, then restarts the tray service onto the new binary |

## How it works (macOS)

| Step | Mechanism |
|---|---|
| Hotkey | `shotclip tray` (a LaunchAgent) registers Cmd+Shift+4 with `global-hotkey` (Carbon hot keys, no Accessibility permission needed) and spawns `shotclip capture` |
| Capture | `xcap` (CoreGraphics) per display, composited into one desktop image at the sharpest display's scale |
| Overlay / popup | winit + softbuffer; borderless windows raised above the menu bar and shown on every Space (no full-screen Space animation) |
| Copy | `arboard` (NSPasteboard) |
| Menu-bar icon | `tray-icon`, a template image so it follows light / dark menu bars |
| App bundle | `install` writes `~/Applications/shotclip.app` (`LSUIElement`, so no Dock icon) with a generated `.icns`, ad-hoc signed |
| Updates | LaunchAgent `io.github.jrmatos.shotclip.update` runs `shotclip update` every 10 min, re-signs the bundle and restarts the menu-bar agent |

Windows: capture, clipboard and trash are wired behind `cfg`, but hotkey and install aren't built yet. CI
`cargo check`s it so the code keeps compiling.

## Building

```sh
cargo build --release          # target/release/shotclip
cargo fmt --all && cargo clippy --all-targets && cargo test
```

Every push to `main` runs CI (`.github/workflows/release.yml`) and publishes a `shotclip-<sha>` release with one
binary per target; installed copies pick it up within ~10 minutes. `crates/toolkit` holds the reusable plumbing:
build identity, self-update from GitHub Releases, the single-instance lock and the Linux install helpers.

## Testing without input injection

GNOME Wayland can't fake mouse input, so there are env hooks:

- `SHOTCLIP_DEBUG_SELECT="x,y,w,h[,ms]"` drags that rect `ms` (default 1500) after launch.
- `SHOTCLIP_DEBUG_ACTION=copy|save|annotate` presses that popup button as soon as it shows.
- `SHOTCLIP_DEBUG_PAGE=settings` opens the main window on Settings.
- `SHOTCLIP_DEBUG_HOVER=thumb` shows the popup's hover controls without a mouse.
- `SHOTCLIP_DEBUG_EDIT=steps.json` replays editor actions (tool, color, width, fill, drag, click, type, key,
  font, size, bold, bg, undo, redo, copy, save, wait, close). See `src/editor/script.rs`.
- `SHOTCLIP_DEBUG_TIMING=1` prints capture / frame timings.

Grab what's on screen meanwhile with a silent portal screenshot.

## License

MIT. Bundled fonts are under the SIL Open Font License 1.1 (see `assets/fonts/README.md`).
