//! Annotation document model: shapes and text drawn over a screenshot, in image-pixel
//! coordinates. Rendering lives in `render`, interaction in `crate::editor`.

pub mod fonts;
pub mod geometry;
pub mod history;
pub mod render;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pt {
    pub x: f32,
    pub y: f32,
}

pub const fn pt(x: f32, y: f32) -> Pt {
    Pt { x, y }
}

impl Pt {
    pub fn add(self, dx: f32, dy: f32) -> Pt {
        pt(self.x + dx, self.y + dy)
    }
    pub fn dist(self, o: Pt) -> f32 {
        ((self.x - o.x).powi(2) + (self.y - o.y).powi(2)).sqrt()
    }
}

/// Straight (non-premultiplied) sRGB color.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rgba(pub [u8; 4]);

impl Rgba {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self([r, g, b, 255])
    }

    pub fn from_hex(s: &str) -> Option<Self> {
        let h = s.trim().trim_start_matches('#');
        let p = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok();
        match h.len() {
            6 => Some(Self([p(0)?, p(2)?, p(4)?, 255])),
            8 => Some(Self([p(0)?, p(2)?, p(4)?, p(6)?])),
            _ => None,
        }
    }

    pub fn to_hex(self) -> String {
        let [r, g, b, a] = self.0;
        if a == 255 {
            format!("#{r:02x}{g:02x}{b:02x}")
        } else {
            format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
        }
    }

    pub fn with_alpha(self, a: u8) -> Self {
        let [r, g, b, _] = self.0;
        Self([r, g, b, a])
    }

    /// Black or white, whichever reads better on top of this color.
    pub fn contrast(self) -> Self {
        let [r, g, b, _] = self.0;
        let lum = 0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32;
        if lum > 150.0 {
            Self::rgb(17, 17, 20)
        } else {
            Self::rgb(255, 255, 255)
        }
    }
}

/// The preset palette, in toolbar order. Red is the default.
pub const PALETTE: [Rgba; 8] = [
    Rgba::rgb(0xef, 0x44, 0x44), // red
    Rgba::rgb(0xf9, 0x73, 0x16), // orange
    Rgba::rgb(0xfa, 0xcc, 0x15), // yellow
    Rgba::rgb(0x22, 0xc5, 0x5e), // green
    Rgba::rgb(0x3b, 0x82, 0xf6), // blue
    Rgba::rgb(0xa8, 0x55, 0xf7), // purple
    Rgba::rgb(0x11, 0x11, 0x14), // black
    Rgba::rgb(0xff, 0xff, 0xff), // white
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fill {
    #[default]
    None,
    Translucent,
    Solid,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextBg {
    #[default]
    None,
    /// Rounded box in the text color; the glyphs switch to black/white for contrast.
    Box,
    /// Contrasting halo around the glyphs, for legibility over busy screenshots.
    Outline,
}

/// Fonts shipped inside the binary, so output is identical on every machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Bundled {
    Inter,
    Mono,
    Serif,
    Hand,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FontRef {
    Bundled(Bundled),
    /// A system font family name (resolved through fontdb; falls back if missing).
    System(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextStyle {
    pub font: FontRef,
    pub size: f32,
    pub bold: bool,
    pub bg: TextBg,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font: FontRef::Bundled(Bundled::Inter),
            size: 24.0,
            bold: false,
            bg: TextBg::None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    Arrow {
        from: Pt,
        to: Pt,
    },
    Line {
        from: Pt,
        to: Pt,
    },
    /// Two opposite corners, in any order.
    Rect {
        a: Pt,
        b: Pt,
    },
    Ellipse {
        a: Pt,
        b: Pt,
    },
    Pen {
        points: Vec<Pt>,
    },
    /// `at` is the top-left of the first line.
    Text {
        at: Pt,
        content: String,
        style: TextStyle,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Style {
    pub color: Rgba,
    pub width: f32,
    pub fill: Fill,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            color: PALETTE[0],
            width: 6.0,
            fill: Fill::None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: u32,
    pub shape: Shape,
    pub style: Style,
}

impl Item {
    pub fn is_text(&self) -> bool {
        matches!(self.shape, Shape::Text { .. })
    }

    /// Translate every point of the shape.
    pub fn translate(&mut self, dx: f32, dy: f32) {
        match &mut self.shape {
            Shape::Arrow { from, to } | Shape::Line { from, to } => {
                *from = from.add(dx, dy);
                *to = to.add(dx, dy);
            }
            Shape::Rect { a, b } | Shape::Ellipse { a, b } => {
                *a = a.add(dx, dy);
                *b = b.add(dx, dy);
            }
            Shape::Pen { points } => points.iter_mut().for_each(|p| *p = p.add(dx, dy)),
            Shape::Text { at, .. } => *at = at.add(dx, dy),
        }
    }
}

/// Normalized (x0, y0, x1, y1) of two corners.
pub fn norm(a: Pt, b: Pt) -> (f32, f32, f32, f32) {
    (a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y))
}
