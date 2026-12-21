//! Testing hook: `SHOTCLIP_DEBUG_EDIT=<file.json>` replays editor actions through the same
//! state machine the pointer drives (there's no input injection on Wayland).
//!
//! The file is a JSON array of steps, run one per frame, e.g.
//! `[{"tool":"arrow"},{"drag":[40,300,260,120]},{"tool":"text"},{"click":[300,100]},
//!   {"type":"Look here"},{"key":"escape"},{"font":"Hand"},{"size":48},{"wait":1500},{"save":1}]`
//! Coordinates are image pixels.

use eframe::egui;

use anyhow::{Context as _, Result};
use egui::Context;
use serde_json::Value;

use super::App;
use super::state::{EditKey, Mods, Tool};
use crate::annotate::{Bundled, Fill, FontRef, Rgba, TextBg, pt};

pub struct Script {
    steps: Vec<Value>,
    next: usize,
    wait_until: f64,
}

impl Script {
    pub fn from_env() -> Result<Option<Self>> {
        let Some(path) = std::env::var_os("SHOTCLIP_DEBUG_EDIT") else {
            return Ok(None);
        };
        let text = std::fs::read_to_string(&path).with_context(|| format!("reading {path:?}"))?;
        let steps: Vec<Value> = serde_json::from_str(&text).context("parsing edit script")?;
        Ok(Some(Self {
            steps,
            next: 0,
            wait_until: 0.0,
        }))
    }

    /// Run the next step. Returns false when the script is finished.
    pub fn step(&mut self, ctx: &Context, app: &mut App) -> bool {
        let now = ctx.input(|i| i.time);
        if now < self.wait_until {
            return true;
        }
        let Some(step) = self.steps.get(self.next).cloned() else {
            return false;
        };
        self.next += 1;
        let num = |k: &str| step.get(k).and_then(Value::as_f64).map(|v| v as f32);
        let arr = |k: &str| -> Option<Vec<f32>> {
            Some(
                step.get(k)?
                    .as_array()?
                    .iter()
                    .filter_map(Value::as_f64)
                    .map(|v| v as f32)
                    .collect(),
            )
        };
        let shift = step.get("shift").and_then(Value::as_bool).unwrap_or(false);
        let mods = Mods { shift };
        let ed = &mut app.ed;

        if let Some(t) = step
            .get("tool")
            .and_then(Value::as_str)
            .and_then(Tool::from_name)
        {
            ed.set_tool(t);
        }
        if let Some(c) = step
            .get("color")
            .and_then(Value::as_str)
            .and_then(Rgba::from_hex)
        {
            ed.set_color(c);
        }
        if let Some(w) = num("width") {
            ed.set_width(w);
        }
        if let Some(f) = step
            .get("fill")
            .and_then(|v| serde_json::from_value::<Fill>(v.clone()).ok())
        {
            ed.set_fill(f);
        }
        if let Some(v) = arr("drag").filter(|v| v.len() == 4) {
            let (a, b) = (pt(v[0], v[1]), pt(v[2], v[3]));
            ed.press(a, mods, 3.0, false, &mut app.fonts);
            ed.drag_to(pt((a.x + b.x) / 2.0, (a.y + b.y) / 2.0), mods);
            ed.release(b, mods);
        }
        for (k, double) in [("click", false), ("dblclick", true)] {
            if let Some(v) = arr(k).filter(|v| v.len() == 2) {
                ed.press(pt(v[0], v[1]), mods, 3.0, double, &mut app.fonts);
                ed.release(pt(v[0], v[1]), mods);
            }
        }
        if let Some(s) = step.get("type").and_then(Value::as_str) {
            ed.type_text(s);
        }
        if let Some(k) = step.get("key").and_then(Value::as_str) {
            let key = match k {
                "escape" => Some(EditKey::Escape),
                "enter" => Some(EditKey::Enter),
                "backspace" => Some(EditKey::Backspace),
                "delete" => Some(EditKey::Delete),
                _ => None,
            };
            if let Some(key) = key
                && !ed.edit_key(key)
                && key == EditKey::Delete
            {
                ed.delete_selected();
            }
        }
        if let Some(f) = step.get("font").and_then(Value::as_str) {
            let font = match f {
                "Inter" => FontRef::Bundled(Bundled::Inter),
                "Mono" => FontRef::Bundled(Bundled::Mono),
                "Serif" => FontRef::Bundled(Bundled::Serif),
                "Hand" => FontRef::Bundled(Bundled::Hand),
                other => FontRef::System(other.into()),
            };
            app.set_text_style(|t| t.font = font);
        }
        if let Some(s) = num("size") {
            app.set_text_style(|t| t.size = s);
        }
        if let Some(b) = step.get("bold").and_then(Value::as_bool) {
            app.set_text_style(|t| t.bold = b);
        }
        if let Some(bg) = step
            .get("bg")
            .and_then(|v| serde_json::from_value::<TextBg>(v.clone()).ok())
        {
            app.set_text_style(|t| t.bg = bg);
        }
        if step.get("undo").is_some() {
            app.ed.undo();
        }
        if step.get("redo").is_some() {
            app.ed.redo();
        }
        if step.get("copy").is_some() {
            app.copy(ctx);
        }
        if step.get("copy_annotation").is_some() {
            app.ed.copy_selected();
        }
        if step.get("paste").is_some() {
            app.ed.paste();
        }
        if step.get("duplicate").is_some() {
            app.ed.duplicate();
        }
        if step.get("save").is_some() {
            app.save(ctx);
        }
        if step.get("close").is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if let Some(ms) = num("wait") {
            self.wait_until = now + ms as f64 / 1000.0;
        }
        true
    }
}
