//! Everything shotclip remembers between runs (~/.config/shotclip/settings.json): app options
//! set in the main window, plus the editor's last-used tool and styles.
//!
//! Several processes touch this file (main window, editor, popup), so writers go through
//! [`Settings::update`]: re-read, change only their own fields, write back.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::annotate::{PALETTE, Rgba, Style, TextStyle};

pub const DEFAULT_POPUP_TIMEOUT_S: u32 = 10;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    // --- app (main window → Settings)
    /// Where Save writes and the gallery reads. `None` = ~/Pictures/Screenshots.
    pub save_dir: Option<PathBuf>,
    /// Seconds before the capture popup closes itself; 0 = never.
    pub popup_timeout_s: u32,

    // --- editor
    pub tool: String,
    pub style: Style,
    pub text: TextStyle,
    /// Most recent custom (non-palette) colors, newest first.
    pub recent: Vec<Rgba>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            save_dir: None,
            popup_timeout_s: DEFAULT_POPUP_TIMEOUT_S,
            tool: "arrow".into(),
            style: Style::default(),
            text: TextStyle::default(),
            recent: vec![],
        }
    }
}

fn path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("shotclip/settings.json"))
}

pub fn default_save_dir() -> PathBuf {
    dirs::picture_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_default()
        .join("Screenshots")
}

impl Settings {
    pub fn load() -> Self {
        path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    fn save(&self) {
        let Some(p) = path() else { return };
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(p, json);
        }
    }

    /// Read-modify-write, so concurrent shotclip processes don't clobber each other's fields.
    pub fn update(f: impl FnOnce(&mut Settings)) -> Settings {
        let mut s = Self::load();
        f(&mut s);
        s.save();
        s
    }

    pub fn screenshots_dir(&self) -> PathBuf {
        self.save_dir.clone().unwrap_or_else(default_save_dir)
    }

    pub fn remember_color(&mut self, c: Rgba) {
        if PALETTE.contains(&c) {
            return;
        }
        self.recent.retain(|r| *r != c);
        self.recent.insert(0, c);
        self.recent.truncate(4);
    }
}
