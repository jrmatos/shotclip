//! Minimal text rendering onto a 0RGB `u32` framebuffer (the softbuffer format).

use std::sync::OnceLock;

use fontdue::{Font, FontSettings};

fn font() -> &'static Font {
    static FONT: OnceLock<Font> = OnceLock::new();
    FONT.get_or_init(|| {
        Font::from_bytes(
            &include_bytes!("../assets/Inter-SemiBold.otf")[..],
            FontSettings::default(),
        )
        .expect("embedded font")
    })
}

pub struct Canvas<'a> {
    pub buf: &'a mut [u32],
    pub width: usize,
    pub height: usize,
}

pub fn width(text: &str, px: f32) -> f32 {
    text.chars()
        .map(|c| font().metrics(c, px).advance_width)
        .sum()
}

/// Draw `text` with its box centered on (cx, cy).
pub fn draw_centered(c: &mut Canvas, text: &str, px: f32, cx: f32, cy: f32, color: u32) {
    let lm = font().horizontal_line_metrics(px);
    let (ascent, descent) = lm.map_or((px * 0.8, -px * 0.2), |m| (m.ascent, m.descent));
    // cap-height-ish centering looks better than ascent/descent for short UI labels
    let baseline = cy + (ascent + descent) / 2.0 - descent * 0.25;
    draw(c, text, px, cx - width(text, px) / 2.0, baseline, color);
}

pub fn draw(c: &mut Canvas, text: &str, px: f32, x: f32, baseline: f32, color: u32) {
    let mut pen = x;
    for ch in text.chars() {
        let (m, cov) = font().rasterize(ch, px);
        let gx = (pen + m.xmin as f32).round() as i32;
        let gy = (baseline - m.height as f32 - m.ymin as f32).round() as i32;
        for row in 0..m.height {
            let y = gy + row as i32;
            if y < 0 || y as usize >= c.height {
                continue;
            }
            for col in 0..m.width {
                let x = gx + col as i32;
                if x < 0 || x as usize >= c.width {
                    continue;
                }
                let a = cov[row * m.width + col] as u32;
                if a == 0 {
                    continue;
                }
                let i = y as usize * c.width + x as usize;
                c.buf[i] = blend(c.buf[i], color, a);
            }
        }
        pen += m.advance_width;
    }
}

/// Blend `src` over `dst` (both 0RGB) with coverage `a` in 0..=255.
pub fn blend(dst: u32, src: u32, a: u32) -> u32 {
    let mix = |shift: u32| {
        let d = (dst >> shift) & 0xff;
        let s = (src >> shift) & 0xff;
        ((s * a + d * (255 - a)) / 255) << shift
    };
    mix(16) | mix(8) | mix(0)
}

/// Fill a rectangle with `color` at opacity `a` (0..=255).
pub fn fill_rect(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, color: u32, a: u32) {
    let (x0, y0) = (x.max(0) as usize, y.max(0) as usize);
    let x1 = ((x + w).max(0) as usize).min(c.width);
    let y1 = ((y + h).max(0) as usize).min(c.height);
    if x1 <= x0 {
        return;
    }
    for row in y0..y1 {
        for px in &mut c.buf[row * c.width + x0..row * c.width + x1] {
            *px = blend(*px, color, a);
        }
    }
}
