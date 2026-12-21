//! Editor document + interaction state machine, independent of egui. Pointer input arrives in
//! image coordinates, so the UI and the debug script drive the exact same code.

use image::RgbaImage;

use crate::annotate::fonts::Fonts;
use crate::annotate::geometry::{self, drag_handle, snap_angle, square};
use crate::annotate::history::History;
use crate::annotate::render;
use crate::annotate::{Fill, Item, Pt, Rgba, Shape, Style, TextStyle};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Arrow,
    Line,
    Rect,
    Ellipse,
    Pen,
    Text,
}

impl Tool {
    pub const ALL: [Tool; 7] = [
        Tool::Select,
        Tool::Arrow,
        Tool::Line,
        Tool::Rect,
        Tool::Ellipse,
        Tool::Pen,
        Tool::Text,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Tool::Select => "select",
            Tool::Arrow => "arrow",
            Tool::Line => "line",
            Tool::Rect => "rect",
            Tool::Ellipse => "ellipse",
            Tool::Pen => "pen",
            Tool::Text => "text",
        }
    }

    pub fn from_name(s: &str) -> Option<Tool> {
        Tool::ALL.into_iter().find(|t| t.name() == s)
    }

    pub fn key(self) -> char {
        match self {
            Tool::Select => 'V',
            Tool::Arrow => 'A',
            Tool::Line => 'L',
            Tool::Rect => 'R',
            Tool::Ellipse => 'O',
            Tool::Pen => 'P',
            Tool::Text => 'T',
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Tool::Select => "Select",
            Tool::Arrow => "Arrow",
            Tool::Line => "Line",
            Tool::Rect => "Rectangle",
            Tool::Ellipse => "Ellipse",
            Tool::Pen => "Pen",
            Tool::Text => "Text",
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Mods {
    pub shift: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKey {
    Backspace,
    Delete,
    Left,
    Right,
    Home,
    End,
    Enter,
    Escape,
}

enum Drag {
    Create {
        id: u32,
        origin: Pt,
    },
    /// `edit_after`: a text box grabbed in the Text tool (or mid-typing) goes back into
    /// editing on release, whether it was dragged or just clicked.
    Move {
        id: u32,
        last: Pt,
        moved: bool,
        edit_after: bool,
    },
    Handle {
        id: u32,
        handle: usize,
        orig: Shape,
    },
}

pub struct TextEditing {
    pub id: u32,
    /// Byte offset into the text content.
    pub caret: usize,
    original: String,
}

pub struct Editor {
    pub base: RgbaImage,
    pub items: Vec<Item>,
    next_id: u32,
    pub tool: Tool,
    /// Defaults for new items; also mirrors the selection's style in the toolbar.
    pub style: Style,
    pub text: TextStyle,
    pub selected: Option<u32>,
    pub editing: Option<TextEditing>,
    drag: Option<Drag>,
    /// Annotation copied with Ctrl+C / Ctrl+X, and how many times it has been pasted (each
    /// paste lands a bit further down-right so copies don't stack invisibly).
    clip: Option<Item>,
    pastes: u32,
    pub history: History,
    /// Bumped whenever items change outside the live item (invalidates the cached layer).
    pub version: u64,
    /// Changes since the last Copy/Save.
    pub dirty: bool,
}

/// Coalescing tags for restyle undo steps.
const TAG_STYLE: u64 = 1;
const TAG_TEXT_STYLE: u64 = 2;

impl Editor {
    pub fn new(base: RgbaImage, tool: Tool, style: Style, text: TextStyle) -> Self {
        Self {
            base,
            items: vec![],
            next_id: 1,
            tool,
            style,
            text,
            selected: None,
            editing: None,
            drag: None,
            clip: None,
            pastes: 0,
            history: History::default(),
            version: 0,
            dirty: false,
        }
    }

    fn changed(&mut self) {
        self.version += 1;
        self.dirty = true;
    }

    pub fn item(&self, id: u32) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    fn item_mut(&mut self, id: u32) -> Option<&mut Item> {
        self.items.iter_mut().find(|i| i.id == id)
    }

    /// The item being manipulated right now (drawn, moved, resized or typed into). The UI
    /// renders it separately so the cached layer doesn't have to be redrawn every frame.
    pub fn live(&self) -> Option<u32> {
        match &self.drag {
            Some(Drag::Create { id, .. } | Drag::Move { id, .. } | Drag::Handle { id, .. }) => {
                Some(*id)
            }
            None => self.editing.as_ref().map(|e| e.id),
        }
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn set_tool(&mut self, tool: Tool) {
        self.commit_text();
        self.tool = tool;
        if tool != Tool::Select {
            self.selected = None;
        }
    }

    fn top_hit(&self, p: Pt, tol: f32, fonts: &mut Fonts) -> Option<u32> {
        self.items
            .iter()
            .rev()
            .find(|i| geometry::hit(i, p, tol, fonts))
            .map(|i| i.id)
    }

    fn handle_hit(&self, p: Pt, tol: f32) -> Option<(u32, usize)> {
        let id = self.selected?;
        let item = self.item(id)?;
        geometry::handles(item)
            .iter()
            .position(|h| h.dist(p) <= tol * 1.6)
            .map(|h| (id, h))
    }

    /// Mouse button pressed at image point `p`. `tol` is the hit slack in image px.
    pub fn press(&mut self, p: Pt, _mods: Mods, tol: f32, double: bool, fonts: &mut Fonts) {
        // pressing on the text being edited grabs it (drag to move, click to keep typing);
        // clicking anywhere else commits it
        if let Some(e) = &self.editing {
            let id = e.id;
            let inside = self
                .item(id)
                .is_some_and(|i| geometry::hit(i, p, tol, fonts));
            self.commit_text();
            if inside && self.item(id).is_some() {
                self.grab(id, p, true);
                return;
            }
            if self.tool == Tool::Text {
                return; // a click away just finishes the text, like CleanShot
            }
        }

        // resize handles of the current selection win in every tool
        if let Some((id, handle)) = self.handle_hit(p, tol) {
            let orig = self.item(id).unwrap().shape.clone();
            self.history.checkpoint(&self.items);
            self.drag = Some(Drag::Handle { id, handle, orig });
            return;
        }

        match self.tool {
            Tool::Select => match self.top_hit(p, tol, fonts) {
                Some(id) => {
                    self.selected = Some(id);
                    self.sync_style_from_selection();
                    if double && self.item(id).is_some_and(Item::is_text) {
                        self.start_editing(id);
                        return;
                    }
                    self.grab(id, p, false);
                }
                None => self.selected = None,
            },
            Tool::Text => {
                let hit_text = self
                    .items
                    .iter()
                    .rev()
                    .find(|i| i.is_text() && geometry::hit(i, p, tol, fonts))
                    .map(|i| i.id);
                if let Some(id) = hit_text {
                    self.selected = Some(id);
                    self.sync_style_from_selection();
                    self.grab(id, p, true);
                    return;
                }
                self.history.checkpoint(&self.items);
                let id = self.alloc_id();
                // the click marks the middle of the first line, which feels right
                let at = p.add(0.0, -self.text.size * 0.62);
                self.items.push(Item {
                    id,
                    shape: Shape::Text {
                        at,
                        content: String::new(),
                        style: self.text.clone(),
                    },
                    style: self.style,
                });
                self.selected = Some(id);
                self.editing = Some(TextEditing {
                    id,
                    caret: 0,
                    original: String::new(),
                });
                self.changed();
            }
            tool => {
                self.history.checkpoint(&self.items);
                let id = self.alloc_id();
                let shape = match tool {
                    Tool::Arrow => Shape::Arrow { from: p, to: p },
                    Tool::Line => Shape::Line { from: p, to: p },
                    Tool::Rect => Shape::Rect { a: p, b: p },
                    Tool::Ellipse => Shape::Ellipse { a: p, b: p },
                    _ => Shape::Pen { points: vec![p] },
                };
                self.items.push(Item {
                    id,
                    shape,
                    style: self.style,
                });
                self.selected = None;
                self.drag = Some(Drag::Create { id, origin: p });
            }
        }
    }

    /// Start moving item `id` from `p` (one undo step if it actually moves).
    fn grab(&mut self, id: u32, p: Pt, edit_after: bool) {
        self.history.checkpoint(&self.items);
        self.drag = Some(Drag::Move {
            id,
            last: p,
            moved: false,
            edit_after,
        });
    }

    pub fn drag_to(&mut self, p: Pt, mods: Mods) {
        let Some(drag) = &mut self.drag else { return };
        match drag {
            Drag::Create { id, origin } => {
                let (id, origin) = (*id, *origin);
                let Some(item) = self.items.iter_mut().find(|i| i.id == id) else {
                    return;
                };
                match &mut item.shape {
                    Shape::Arrow { to, .. } | Shape::Line { to, .. } => {
                        *to = if mods.shift { snap_angle(origin, p) } else { p };
                    }
                    Shape::Rect { b, .. } | Shape::Ellipse { b, .. } => {
                        *b = if mods.shift { square(origin, p) } else { p };
                    }
                    Shape::Pen { points } => {
                        if points.last().is_none_or(|l| l.dist(p) >= 1.5) {
                            points.push(p);
                        }
                    }
                    Shape::Text { .. } => {}
                }
            }
            Drag::Move {
                id, last, moved, ..
            } => {
                let (dx, dy) = (p.x - last.x, p.y - last.y);
                *last = p;
                *moved |= dx != 0.0 || dy != 0.0;
                let id = *id;
                if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
                    item.translate(dx, dy);
                }
            }
            Drag::Handle { id, handle, orig } => {
                let shape = drag_handle(orig, *handle, p, mods.shift);
                let id = *id;
                if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
                    item.shape = shape;
                }
            }
        }
    }

    pub fn release(&mut self, p: Pt, mods: Mods) {
        self.drag_to(p, mods);
        let Some(drag) = self.drag.take() else { return };
        match drag {
            Drag::Create { id, .. } => {
                let tiny = self.item(id).is_some_and(|i| match &i.shape {
                    Shape::Arrow { from, to } | Shape::Line { from, to } => from.dist(*to) < 4.0,
                    Shape::Rect { a, b } | Shape::Ellipse { a, b } => {
                        (a.x - b.x).abs() < 4.0 || (a.y - b.y).abs() < 4.0
                    }
                    _ => false, // a pen click leaves a dot
                });
                if tiny {
                    self.items.retain(|i| i.id != id);
                    self.history.discard_last();
                    return;
                }
                self.selected = Some(id);
            }
            Drag::Move {
                id,
                moved,
                edit_after,
                ..
            } => {
                if !moved {
                    self.history.discard_last();
                }
                if moved {
                    self.changed();
                }
                if edit_after {
                    self.start_editing(id);
                }
                return;
            }
            Drag::Handle { .. } => {}
        }
        self.changed();
    }

    fn alloc_id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id - 1
    }

    // ------------------------------------------------------------ text editing

    fn start_editing(&mut self, id: u32) {
        let Some(Shape::Text { content, .. }) = self.item(id).map(|i| &i.shape) else {
            return;
        };
        let original = content.clone();
        self.history.checkpoint(&self.items);
        self.editing = Some(TextEditing {
            id,
            caret: original.len(),
            original,
        });
        self.selected = Some(id);
        self.changed();
    }

    /// Finish editing: empty text is removed; unchanged text leaves no undo step.
    pub fn commit_text(&mut self) {
        let Some(e) = self.editing.take() else { return };
        let content = match self.item(e.id).map(|i| &i.shape) {
            Some(Shape::Text { content, .. }) => content.clone(),
            _ => return,
        };
        if content.trim().is_empty() {
            self.items.retain(|i| i.id != e.id);
            self.selected = None;
            if e.original.is_empty() {
                self.history.discard_last();
            }
        } else if content == e.original {
            self.history.discard_last();
        }
        self.changed();
    }

    fn edit_content(&mut self, f: impl FnOnce(&mut String, &mut usize)) {
        let Some(e) = &mut self.editing else { return };
        let id = e.id;
        let mut caret = e.caret;
        if let Some(Item {
            shape: Shape::Text { content, .. },
            ..
        }) = self.items.iter_mut().find(|i| i.id == id)
        {
            f(content, &mut caret);
        }
        if let Some(e) = &mut self.editing {
            e.caret = caret;
        }
        self.dirty = true;
    }

    pub fn type_text(&mut self, s: &str) {
        let s: String = s
            .chars()
            .filter(|c| !c.is_control() || *c == '\n')
            .collect();
        self.edit_content(|content, caret| {
            content.insert_str(*caret, &s);
            *caret += s.len();
        });
    }

    /// Returns true if the key was consumed by text editing.
    pub fn edit_key(&mut self, key: EditKey) -> bool {
        if self.editing.is_none() {
            return false;
        }
        let prev = |s: &str, i: usize| s[..i].char_indices().next_back().map_or(0, |(j, _)| j);
        let next = |s: &str, i: usize| s[i..].chars().next().map_or(i, |c| i + c.len_utf8());
        match key {
            EditKey::Escape => self.commit_text(),
            EditKey::Enter => self.type_text("\n"),
            EditKey::Backspace => self.edit_content(|s, c| {
                if *c > 0 {
                    let p = prev(s, *c);
                    s.replace_range(p..*c, "");
                    *c = p;
                }
            }),
            EditKey::Delete => self.edit_content(|s, c| {
                let n = next(s, *c);
                s.replace_range(*c..n, "");
            }),
            EditKey::Left => self.edit_content(|s, c| *c = prev(s, *c)),
            EditKey::Right => self.edit_content(|s, c| *c = next(s, *c)),
            EditKey::Home => {
                self.edit_content(|s, c| *c = s[..*c].rfind('\n').map_or(0, |i| i + 1))
            }
            EditKey::End => {
                self.edit_content(|s, c| *c = s[*c..].find('\n').map_or(s.len(), |i| *c + i))
            }
        }
        true
    }

    /// Caret (x, top y, height) in image px while editing.
    pub fn caret(&self, fonts: &mut Fonts) -> Option<(f32, f32, f32)> {
        let e = self.editing.as_ref()?;
        match &self.item(e.id)?.shape {
            Shape::Text { at, content, style } => {
                Some(render::caret_pos(fonts, *at, content, e.caret, style))
            }
            _ => None,
        }
    }

    // ------------------------------------------------------------ commands

    /// Remember the selected annotation for [`Self::paste`]. False if nothing is selected.
    pub fn copy_selected(&mut self) -> bool {
        self.commit_text();
        let Some(item) = self.selected.and_then(|id| self.item(id)).cloned() else {
            return false;
        };
        self.clip = Some(item);
        self.pastes = 0;
        true
    }

    pub fn cut_selected(&mut self) -> bool {
        self.copy_selected() && self.delete_selected()
    }

    /// Paste a copy of the remembered annotation, selected and ready to drag.
    pub fn paste(&mut self) -> bool {
        let Some(mut item) = self.clip.clone() else {
            return false;
        };
        self.commit_text();
        self.pastes += 1;
        let d = 16.0 * self.pastes as f32;
        item.translate(d, d);
        item.id = self.alloc_id();
        self.history.checkpoint(&self.items);
        self.selected = Some(item.id);
        self.items.push(item);
        self.tool = Tool::Select;
        self.sync_style_from_selection();
        self.changed();
        true
    }

    /// Ctrl+D: copy + paste in one go (leaves the clipboard holding the duplicate's source).
    pub fn duplicate(&mut self) -> bool {
        self.copy_selected() && self.paste()
    }

    pub fn delete_selected(&mut self) -> bool {
        let Some(id) = self.selected.take() else {
            return false;
        };
        self.editing = None;
        self.history.checkpoint(&self.items);
        self.items.retain(|i| i.id != id);
        self.changed();
        true
    }

    pub fn undo(&mut self) {
        self.editing = None;
        self.drag = None;
        if self.history.undo(&mut self.items) {
            self.selected = self
                .selected
                .filter(|id| self.items.iter().any(|i| i.id == *id));
            self.changed();
        }
    }

    pub fn redo(&mut self) {
        self.editing = None;
        self.drag = None;
        if self.history.redo(&mut self.items) {
            self.changed();
        }
    }

    /// The item restyling applies to: the text being edited, else the selection.
    fn target(&self) -> Option<u32> {
        self.editing.as_ref().map(|e| e.id).or(self.selected)
    }

    pub fn target_is_text(&self) -> bool {
        self.target()
            .and_then(|id| self.item(id))
            .is_some_and(Item::is_text)
    }

    pub fn target_is_box(&self) -> bool {
        self.target()
            .and_then(|id| self.item(id))
            .is_some_and(|i| matches!(i.shape, Shape::Rect { .. } | Shape::Ellipse { .. }))
    }

    /// Make the toolbar show the selected item's style.
    fn sync_style_from_selection(&mut self) {
        let Some(item) = self.target().and_then(|id| self.item(id)).cloned() else {
            return;
        };
        self.style.color = item.style.color;
        if !item.is_text() {
            self.style.width = item.style.width;
            self.style.fill = item.style.fill;
        }
        if let Shape::Text { style, .. } = &item.shape {
            self.text = style.clone();
        }
    }

    fn restyle(&mut self, tag: u64, f: impl FnOnce(&mut Item)) {
        let Some(id) = self.target() else { return };
        self.history.checkpoint_coalesced(&self.items, tag);
        if let Some(item) = self.item_mut(id) {
            f(item);
        }
        self.changed();
    }

    pub fn set_color(&mut self, c: Rgba) {
        self.style.color = c;
        self.restyle(TAG_STYLE, |i| i.style.color = c);
    }

    pub fn set_width(&mut self, w: f32) {
        self.style.width = w;
        self.restyle(TAG_STYLE, |i| {
            if !i.is_text() {
                i.style.width = w;
            }
        });
    }

    pub fn set_fill(&mut self, f: Fill) {
        self.style.fill = f;
        self.restyle(TAG_STYLE, |i| i.style.fill = f);
    }

    pub fn set_text_style(&mut self, t: TextStyle) {
        self.text = t.clone();
        self.restyle(TAG_TEXT_STYLE, |i| {
            if let Shape::Text { style, .. } = &mut i.shape {
                *style = t;
            }
        });
    }

    pub fn flatten(&self, fonts: &mut Fonts) -> RgbaImage {
        render::flatten(&self.base, &self.items, fonts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotate::pt;

    fn editor() -> Editor {
        Editor::new(
            RgbaImage::new(400, 300),
            Tool::Arrow,
            Style::default(),
            TextStyle::default(),
        )
    }

    fn drag(e: &mut Editor, f: &mut Fonts, a: Pt, b: Pt) {
        e.press(a, Mods::default(), 3.0, false, f);
        e.drag_to(pt((a.x + b.x) / 2.0, (a.y + b.y) / 2.0), Mods::default());
        e.release(b, Mods::default());
    }

    #[test]
    fn draw_select_move_undo() {
        let (mut e, mut f) = (editor(), Fonts::bundled_only());
        drag(&mut e, &mut f, pt(10.0, 10.0), pt(100.0, 10.0));
        assert_eq!(e.items.len(), 1);
        assert_eq!(e.selected, Some(1));

        e.set_tool(Tool::Select);
        drag(&mut e, &mut f, pt(50.0, 10.0), pt(50.0, 60.0));
        match &e.items[0].shape {
            Shape::Arrow { from, .. } => assert_eq!(*from, pt(10.0, 60.0)),
            s => panic!("{s:?}"),
        }
        e.undo();
        match &e.items[0].shape {
            Shape::Arrow { from, .. } => assert_eq!(*from, pt(10.0, 10.0)),
            s => panic!("{s:?}"),
        }
        e.undo();
        assert!(e.items.is_empty());
    }

    #[test]
    fn tiny_drag_and_plain_click_leave_no_trace() {
        let (mut e, mut f) = (editor(), Fonts::bundled_only());
        drag(&mut e, &mut f, pt(10.0, 10.0), pt(11.0, 11.0));
        assert!(e.items.is_empty());
        assert!(!e.history.can_undo());
    }

    #[test]
    fn text_typing_and_commit() {
        let (mut e, mut f) = (editor(), Fonts::bundled_only());
        e.set_tool(Tool::Text);
        e.press(pt(50.0, 50.0), Mods::default(), 3.0, false, &mut f);
        e.type_text("héllo");
        e.edit_key(EditKey::Left);
        e.edit_key(EditKey::Backspace);
        e.edit_key(EditKey::Escape);
        assert!(e.editing.is_none());
        match &e.items[0].shape {
            Shape::Text { content, .. } => assert_eq!(content, "hélo"),
            s => panic!("{s:?}"),
        }
        // empty text vanishes without an undo step
        e.press(pt(200.0, 200.0), Mods::default(), 3.0, false, &mut f);
        e.edit_key(EditKey::Escape);
        assert_eq!(e.items.len(), 1);
    }

    #[test]
    fn drag_text_box_while_editing_and_in_text_tool() {
        let (mut e, mut f) = (editor(), Fonts::bundled_only());
        e.set_tool(Tool::Text);
        e.press(pt(50.0, 50.0), Mods::default(), 3.0, false, &mut f);
        e.type_text("hello");
        let at0 = match &e.items[0].shape {
            Shape::Text { at, .. } => *at,
            s => panic!("{s:?}"),
        };
        let grab = at0.add(10.0, 10.0);
        // drag the box being typed into: it moves and stays in editing
        drag(&mut e, &mut f, grab, grab.add(40.0, 30.0));
        assert!(e.editing.is_some());
        e.type_text("!");
        e.edit_key(EditKey::Escape);
        match &e.items[0].shape {
            Shape::Text { at, content, .. } => {
                assert_eq!(*at, at0.add(40.0, 30.0));
                assert_eq!(content, "hello!");
            }
            s => panic!("{s:?}"),
        }
        // Text tool on a committed box: drag moves it, no new item
        let grab = at0.add(50.0, 40.0);
        drag(&mut e, &mut f, grab, grab.add(-20.0, 0.0));
        e.edit_key(EditKey::Escape);
        assert_eq!(e.items.len(), 1);
        match &e.items[0].shape {
            Shape::Text { at, .. } => assert_eq!(*at, at0.add(20.0, 30.0)),
            s => panic!("{s:?}"),
        }
        // the moves undo one at a time
        e.undo();
        match &e.items[0].shape {
            Shape::Text { at, .. } => assert_eq!(*at, at0.add(40.0, 30.0)),
            s => panic!("{s:?}"),
        }
    }

    #[test]
    fn copy_paste_and_duplicate() {
        let (mut e, mut f) = (editor(), Fonts::bundled_only());
        assert!(!e.paste());
        drag(&mut e, &mut f, pt(10.0, 10.0), pt(100.0, 10.0));
        assert!(e.copy_selected());
        assert!(e.paste());
        assert!(e.paste());
        assert_eq!(e.items.len(), 3);
        let froms: Vec<Pt> = e
            .items
            .iter()
            .map(|i| match &i.shape {
                Shape::Arrow { from, .. } => *from,
                s => panic!("{s:?}"),
            })
            .collect();
        assert_eq!(froms, [pt(10.0, 10.0), pt(26.0, 26.0), pt(42.0, 42.0)]);
        assert_eq!(e.selected, Some(e.items[2].id));
        assert_eq!(e.tool, Tool::Select);
        // ids stay unique
        assert!(e.items[1].id != e.items[2].id && e.items[0].id != e.items[1].id);
        assert!(e.duplicate());
        assert_eq!(e.items.len(), 4);
        e.undo();
        assert_eq!(e.items.len(), 3);
        assert_eq!(e.selected, None); // the undone duplicate was selected
        e.selected = Some(e.items[2].id);
        assert!(e.cut_selected());
        assert_eq!(e.items.len(), 2);
        assert!(e.paste());
        assert_eq!(e.items.len(), 3);
    }

    #[test]
    fn restyle_selection_and_handles() {
        let (mut e, mut f) = (editor(), Fonts::bundled_only());
        e.set_tool(Tool::Rect);
        drag(&mut e, &mut f, pt(10.0, 10.0), pt(110.0, 60.0));
        e.set_color(Rgba::rgb(1, 2, 3));
        assert_eq!(e.items[0].style.color, Rgba::rgb(1, 2, 3));
        // drag the bottom-right handle
        drag(&mut e, &mut f, pt(110.0, 60.0), pt(200.0, 150.0));
        assert_eq!(
            e.items[0].shape,
            Shape::Rect {
                a: pt(10.0, 10.0),
                b: pt(200.0, 150.0)
            }
        );
        assert_eq!(e.items.len(), 1);
    }
}
