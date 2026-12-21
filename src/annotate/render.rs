//! The one renderer: the editor shows its output and Copy/Save export it, so the editor is
//! WYSIWYG by construction. Shapes go through tiny-skia, text through cosmic-text.

use cosmic_text::{Attrs, Buffer, Color as CtColor, Family, Metrics, Shaping, Weight};
use image::RgbaImage;
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Rect, Stroke, Transform,
};

use super::fonts::Fonts;
use super::geometry::{arrow_head, smooth};
use super::{Fill, Item, Pt, Rgba, Shape, TextBg, TextStyle, norm};

/// Base image with every item drawn on top: the exported result.
pub fn flatten(base: &RgbaImage, items: &[Item], fonts: &mut Fonts) -> RgbaImage {
    let mut pm = pixmap_from_image(base);
    for item in items {
        draw_item(&mut pm, item, fonts, (0.0, 0.0));
    }
    image_from_pixmap(&pm)
}

/// Transparent full-size layer with `items`, for the editor's cached overlay.
pub fn layer<'a>(
    w: u32,
    h: u32,
    items: impl Iterator<Item = &'a Item>,
    fonts: &mut Fonts,
) -> Pixmap {
    let mut pm = Pixmap::new(w.max(1), h.max(1)).expect("layer size");
    for item in items {
        draw_item(&mut pm, item, fonts, (0.0, 0.0));
    }
    pm
}

/// Render one item into a pixmap covering just its bounds (clipped to the image).
/// Returns the pixmap and its top-left in image coordinates.
pub fn item_patch(
    item: &Item,
    fonts: &mut Fonts,
    img_w: u32,
    img_h: u32,
) -> Option<(Pixmap, i32, i32)> {
    let (x0, y0, x1, y1) = bounds(item, fonts);
    let x0 = (x0.floor() as i32).clamp(0, img_w as i32);
    let y0 = (y0.floor() as i32).clamp(0, img_h as i32);
    let x1 = (x1.ceil() as i32).clamp(0, img_w as i32);
    let y1 = (y1.ceil() as i32).clamp(0, img_h as i32);
    let mut pm = Pixmap::new((x1 - x0).max(0) as u32, (y1 - y0).max(0) as u32)?;
    draw_item(&mut pm, item, fonts, (x0 as f32, y0 as f32));
    Some((pm, x0, y0))
}

/// Visual bounds (x0, y0, x1, y1) in image px, including stroke, arrow head and text box.
pub fn bounds(item: &Item, fonts: &mut Fonts) -> (f32, f32, f32, f32) {
    let w = item.style.width;
    let pad = w / 2.0 + 2.0;
    let grow = |(x0, y0, x1, y1): (f32, f32, f32, f32), p: f32| (x0 - p, y0 - p, x1 + p, y1 + p);
    match &item.shape {
        Shape::Arrow { from, to } => grow(norm(*from, *to), pad + arrow_head(w, from.dist(*to)).1),
        Shape::Line { from, to } => grow(norm(*from, *to), pad),
        Shape::Rect { a, b } | Shape::Ellipse { a, b } => grow(norm(*a, *b), pad),
        Shape::Pen { points } => {
            let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for p in points {
                (x0, y0, x1, y1) = (x0.min(p.x), y0.min(p.y), x1.max(p.x), y1.max(p.y));
            }
            grow((x0, y0, x1, y1), pad)
        }
        Shape::Text { at, content, style } => {
            let (bx0, by0, bx1, by1) = text_box(fonts, *at, content, style);
            grow((bx0, by0, bx1, by1), 2.0)
        }
    }
}

pub fn draw_item(pm: &mut Pixmap, item: &Item, fonts: &mut Fonts, offset: (f32, f32)) {
    let ts = Transform::from_translate(-offset.0, -offset.1);
    let st = &item.style;
    let w = st.width.max(0.5);
    let stroke = Stroke {
        width: w,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    };
    let color = paint(st.color);
    match &item.shape {
        Shape::Line { from, to } => {
            if let Some(p) = segment(*from, *to) {
                pm.stroke_path(&p, &color, &stroke, ts, None);
            }
        }
        Shape::Arrow { from, to } => draw_arrow(pm, *from, *to, w, &color, &stroke, ts),
        Shape::Rect { a, b } => {
            let (x0, y0, x1, y1) = norm(*a, *b);
            let r = (w * 1.2).min((x1 - x0) / 2.0).min((y1 - y0) / 2.0).max(0.0);
            if let Some(path) = rounded_rect(x0, y0, x1 - x0, y1 - y0, r) {
                fill_shape(pm, &path, st.fill, st.color, ts);
                pm.stroke_path(&path, &color, &stroke, ts, None);
            }
        }
        Shape::Ellipse { a, b } => {
            let (x0, y0, x1, y1) = norm(*a, *b);
            if let Some(path) = Rect::from_ltrb(x0, y0, x1.max(x0 + 0.1), y1.max(y0 + 0.1))
                .and_then(PathBuilder::from_oval)
            {
                fill_shape(pm, &path, st.fill, st.color, ts);
                pm.stroke_path(&path, &color, &stroke, ts, None);
            }
        }
        Shape::Pen { points } => {
            let pts = smooth(points);
            if pts.len() < 2 {
                if let Some(c) = pts
                    .first()
                    .and_then(|p| PathBuilder::from_circle(p.x, p.y, w / 2.0))
                {
                    pm.fill_path(&c, &color, FillRule::Winding, ts, None);
                }
            } else {
                let mut pb = PathBuilder::new();
                pb.move_to(pts[0].x, pts[0].y);
                for p in &pts[1..] {
                    pb.line_to(p.x, p.y);
                }
                if let Some(path) = pb.finish() {
                    pm.stroke_path(&path, &color, &stroke, ts, None);
                }
            }
        }
        Shape::Text { at, content, style } => {
            draw_text(pm, fonts, *at, content, style, st.color, offset)
        }
    }
}

fn draw_arrow(
    pm: &mut Pixmap,
    from: Pt,
    to: Pt,
    w: f32,
    color: &Paint,
    stroke: &Stroke,
    ts: Transform,
) {
    let len = from.dist(to);
    if len < 0.5 {
        return;
    }
    let (head_len, half) = arrow_head(w, len);
    let (ux, uy) = ((to.x - from.x) / len, (to.y - from.y) / len);
    let base = to.add(-ux * head_len, -uy * head_len);
    // shaft ends inside the head so the round cap never pokes out of the tip
    let shaft_end = to.add(-ux * head_len * 0.6, -uy * head_len * 0.6);
    if let Some(p) = segment(from, shaft_end) {
        pm.stroke_path(&p, color, stroke, ts, None);
    }
    let mut pb = PathBuilder::new();
    pb.move_to(to.x, to.y);
    pb.line_to(base.x - uy * half, base.y + ux * half);
    // slight notch makes the head read as an arrow rather than a triangle
    let notch = to.add(-ux * head_len * 0.82, -uy * head_len * 0.82);
    pb.line_to(notch.x, notch.y);
    pb.line_to(base.x + uy * half, base.y - ux * half);
    pb.close();
    if let Some(head) = pb.finish() {
        pm.fill_path(&head, color, FillRule::Winding, ts, None);
        // round the head's corners a touch
        let s = Stroke {
            width: (w * 0.35).max(1.0),
            line_join: LineJoin::Round,
            ..Default::default()
        };
        pm.stroke_path(&head, color, &s, ts, None);
    }
}

fn fill_shape(pm: &mut Pixmap, path: &Path, fill: Fill, color: Rgba, ts: Transform) {
    let alpha = match fill {
        Fill::None => return,
        Fill::Translucent => (color.0[3] as f32 * 0.25) as u8,
        Fill::Solid => color.0[3],
    };
    pm.fill_path(
        path,
        &paint(color.with_alpha(alpha)),
        FillRule::Winding,
        ts,
        None,
    );
}

// ---------------------------------------------------------------- text

/// Line height relative to font size.
const LINE: f32 = 1.25;

fn attrs(style: &TextStyle) -> Attrs<'_> {
    Attrs::new()
        .family(Family::Name(style.font.family()))
        .weight(if style.bold {
            Weight::BOLD
        } else {
            Weight::NORMAL
        })
}

/// Shaped text buffer and its (width, height).
pub fn layout(fonts: &mut Fonts, content: &str, style: &TextStyle) -> (Buffer, f32, f32) {
    let size = style.size.max(1.0);
    let mut buf = Buffer::new(&mut fonts.system, Metrics::new(size, size * LINE));
    buf.set_size(None, None);
    buf.set_text(content, &attrs(style), Shaping::Advanced, None);
    buf.shape_until_scroll(&mut fonts.system, false);
    let lines = content.split('\n').count().max(1) as f32;
    let w = buf.layout_runs().map(|r| r.line_w).fold(0.0, f32::max);
    (buf, w, lines * size * LINE)
}

/// Padding of the background box around the glyphs.
fn box_pad(style: &TextStyle) -> (f32, f32) {
    (style.size * 0.35, style.size * 0.18)
}

fn outline_radius(style: &TextStyle) -> f32 {
    (style.size * 0.07).max(1.5)
}

/// Area the text occupies including its background (x0, y0, x1, y1). An empty text still
/// reserves one line so the caret has somewhere to live.
pub fn text_box(
    fonts: &mut Fonts,
    at: Pt,
    content: &str,
    style: &TextStyle,
) -> (f32, f32, f32, f32) {
    let (_, w, h) = layout(fonts, content, style);
    let w = w.max(style.size * 0.3);
    let (px, py) = match style.bg {
        TextBg::Box => box_pad(style),
        TextBg::Outline => (outline_radius(style), outline_radius(style)),
        TextBg::None => (0.0, 0.0),
    };
    (at.x - px, at.y - py, at.x + w + px, at.y + h + py)
}

/// Caret position (x, top y, height) for byte offset `caret` in `content`.
pub fn caret_pos(
    fonts: &mut Fonts,
    at: Pt,
    content: &str,
    caret: usize,
    style: &TextStyle,
) -> (f32, f32, f32) {
    let line_h = style.size * LINE;
    let before = &content[..caret.min(content.len())];
    let line_i = before.matches('\n').count();
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let col = caret - line_start;
    let (buf, _, _) = layout(fonts, content, style);
    let mut x = 0.0;
    for run in buf.layout_runs().filter(|r| r.line_i == line_i) {
        x = run
            .glyphs
            .iter()
            .find(|g| g.start >= col)
            .map_or(run.line_w, |g| g.x);
    }
    (at.x + x, at.y + line_i as f32 * line_h, line_h)
}

fn draw_text(
    pm: &mut Pixmap,
    fonts: &mut Fonts,
    at: Pt,
    content: &str,
    style: &TextStyle,
    color: Rgba,
    offset: (f32, f32),
) {
    if content.is_empty() {
        return;
    }
    let (mut buf, w, h) = layout(fonts, content, style);
    let ox = at.x - offset.0;
    let oy = at.y - offset.1;
    let glyph_color = match style.bg {
        TextBg::None => color,
        TextBg::Box => {
            let (px, py) = box_pad(style);
            if let Some(path) = rounded_rect(
                ox - px,
                oy - py,
                w + 2.0 * px,
                h + 2.0 * py,
                style.size * 0.25,
            ) {
                pm.fill_path(
                    &path,
                    &paint(color),
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
            color.contrast()
        }
        TextBg::Outline => {
            let r = outline_radius(style);
            let halo = color.contrast();
            for i in 0..12 {
                let a = i as f32 * std::f32::consts::TAU / 12.0;
                blit_text(
                    pm,
                    fonts,
                    &mut buf,
                    ox + a.cos() * r,
                    oy + a.sin() * r,
                    halo,
                );
            }
            color
        }
    };
    blit_text(pm, fonts, &mut buf, ox, oy, glyph_color);
}

fn blit_text(pm: &mut Pixmap, fonts: &mut Fonts, buf: &mut Buffer, ox: f32, oy: f32, color: Rgba) {
    let [r, g, b, a] = color.0;
    let (w, h) = (pm.width() as i32, pm.height() as i32);
    let (ox, oy) = (ox.round() as i32, oy.round() as i32);
    let data = pm.data_mut();
    buf.draw(
        &mut fonts.system,
        &mut fonts.cache,
        CtColor::rgba(r, g, b, a),
        |x, y, gw, gh, c| {
            let alpha = c.a() as u32;
            if alpha == 0 {
                return;
            }
            for yy in y..y + gh as i32 {
                for xx in x..x + gw as i32 {
                    let (px, py) = (xx + ox, yy + oy);
                    if px < 0 || py < 0 || px >= w || py >= h {
                        continue;
                    }
                    let i = (py * w + px) as usize * 4;
                    // source-over onto premultiplied RGBA
                    let inv = 255 - alpha;
                    let src = [c.r() as u32, c.g() as u32, c.b() as u32];
                    for k in 0..3 {
                        data[i + k] = ((src[k] * alpha + data[i + k] as u32 * inv) / 255) as u8;
                    }
                    data[i + 3] = (alpha + data[i + 3] as u32 * inv / 255) as u8;
                }
            }
        },
    );
}

// ---------------------------------------------------------------- helpers

pub fn paint(c: Rgba) -> Paint<'static> {
    let [r, g, b, a] = c.0;
    let mut p = Paint::default();
    p.set_color(Color::from_rgba8(r, g, b, a));
    p.anti_alias = true;
    p
}

fn segment(a: Pt, b: Pt) -> Option<Path> {
    let mut pb = PathBuilder::new();
    pb.move_to(a.x, a.y);
    // zero-length paths are dropped by tiny-skia; nudge so a click still leaves a dot
    pb.line_to(b.x + if a == b { 0.01 } else { 0.0 }, b.y);
    pb.finish()
}

pub fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let k = 0.447_715_3 * r; // cubic approximation of a quarter circle (1 - 0.5523)
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - k, y, x + w, y + k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - k, x + w - k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + k, y + h, x, y + h - k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + k, x + k, y, x + r, y);
    pb.close();
    pb.finish()
}

pub fn pixmap_from_image(img: &RgbaImage) -> Pixmap {
    let mut pm = Pixmap::new(img.width().max(1), img.height().max(1)).expect("image size");
    for (dst, src) in pm
        .data_mut()
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(img.as_raw().as_chunks::<4>().0)
    {
        let a = src[3] as u32;
        for k in 0..3 {
            dst[k] = (src[k] as u32 * a / 255) as u8;
        }
        dst[3] = src[3];
    }
    pm
}

pub fn image_from_pixmap(pm: &Pixmap) -> RgbaImage {
    let data = pm
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    RgbaImage::from_raw(pm.width(), pm.height(), data).expect("pixmap size")
}

#[cfg(test)]
mod tests {
    //! Golden-image tests: render fixed documents and compare with checked-in PNGs.
    //! Regenerate after an intentional visual change with `UPDATE_GOLDEN=1 cargo test`.
    use super::*;
    use crate::annotate::{Bundled, FontRef, Style, pt};

    fn base() -> RgbaImage {
        RgbaImage::from_fn(320, 200, |x, y| {
            let v = if (x / 20 + y / 20) % 2 == 0 { 70 } else { 90 };
            image::Rgba([v, v, v + 10, 255])
        })
    }

    fn item(id: u32, shape: Shape, color: Rgba, width: f32, fill: Fill) -> Item {
        Item {
            id,
            shape,
            style: Style { color, width, fill },
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn text(
        id: u32,
        at: Pt,
        s: &str,
        font: Bundled,
        size: f32,
        bold: bool,
        bg: TextBg,
        color: Rgba,
    ) -> Item {
        let style = TextStyle {
            font: FontRef::Bundled(font),
            size,
            bold,
            bg,
        };
        item(
            id,
            Shape::Text {
                at,
                content: s.into(),
                style,
            },
            color,
            1.0,
            Fill::None,
        )
    }

    fn check(name: &str, items: &[Item]) {
        let mut fonts = Fonts::bundled_only();
        let out = flatten(&base(), items, &mut fonts);
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("tests/golden/{name}.png"));
        if std::env::var_os("UPDATE_GOLDEN").is_some() || !path.exists() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            out.save(&path).unwrap();
            return;
        }
        let want = image::open(&path).unwrap().to_rgba8();
        assert_eq!(want.dimensions(), out.dimensions());
        // tolerate tiny rasterization differences across platforms
        let bad = want
            .pixels()
            .zip(out.pixels())
            .filter(|(a, b)| a.0.iter().zip(b.0.iter()).any(|(x, y)| x.abs_diff(*y) > 8))
            .count();
        let limit = (want.len() / 4) / 500; // 0.2 %
        if bad > limit {
            let actual = path.with_extension("actual.png");
            out.save(&actual).unwrap();
            panic!(
                "{name}: {bad} pixels differ (limit {limit}); wrote {}",
                actual.display()
            );
        }
    }

    const RED: Rgba = Rgba::rgb(0xef, 0x44, 0x44);
    const BLUE: Rgba = Rgba::rgb(0x3b, 0x82, 0xf6);
    const YELLOW: Rgba = Rgba::rgb(0xfa, 0xcc, 0x15);

    #[test]
    fn golden_shapes() {
        check(
            "shapes",
            &[
                item(
                    1,
                    Shape::Arrow {
                        from: pt(20.0, 170.0),
                        to: pt(140.0, 40.0),
                    },
                    RED,
                    6.0,
                    Fill::None,
                ),
                item(
                    2,
                    Shape::Line {
                        from: pt(20.0, 20.0),
                        to: pt(120.0, 20.0),
                    },
                    YELLOW,
                    3.0,
                    Fill::None,
                ),
                item(
                    3,
                    Shape::Rect {
                        a: pt(170.0, 20.0),
                        b: pt(300.0, 90.0),
                    },
                    BLUE,
                    4.0,
                    Fill::Translucent,
                ),
                item(
                    4,
                    Shape::Ellipse {
                        a: pt(170.0, 110.0),
                        b: pt(300.0, 185.0),
                    },
                    RED,
                    4.0,
                    Fill::None,
                ),
                item(
                    5,
                    Shape::Pen {
                        points: vec![
                            pt(40.0, 60.0),
                            pt(60.0, 80.0),
                            pt(80.0, 70.0),
                            pt(100.0, 95.0),
                        ],
                    },
                    YELLOW,
                    5.0,
                    Fill::None,
                ),
            ],
        );
    }

    #[test]
    fn golden_text() {
        let w = Rgba::rgb(255, 255, 255);
        check(
            "text",
            &[
                text(
                    1,
                    pt(10.0, 8.0),
                    "Inter 24",
                    Bundled::Inter,
                    24.0,
                    false,
                    TextBg::None,
                    w,
                ),
                text(
                    2,
                    pt(10.0, 46.0),
                    "Bold mono",
                    Bundled::Mono,
                    20.0,
                    true,
                    TextBg::None,
                    YELLOW,
                ),
                text(
                    3,
                    pt(14.0, 90.0),
                    "Box bg",
                    Bundled::Serif,
                    22.0,
                    false,
                    TextBg::Box,
                    RED,
                ),
                text(
                    4,
                    pt(170.0, 90.0),
                    "Outline",
                    Bundled::Hand,
                    32.0,
                    true,
                    TextBg::Outline,
                    BLUE,
                ),
                text(
                    5,
                    pt(10.0, 140.0),
                    "two\nlines",
                    Bundled::Inter,
                    16.0,
                    false,
                    TextBg::None,
                    w,
                ),
            ],
        );
    }

    #[test]
    fn text_layout_grows_with_size_and_lines() {
        let mut fonts = Fonts::bundled_only();
        let small = TextStyle {
            size: 12.0,
            ..Default::default()
        };
        let big = TextStyle {
            size: 48.0,
            ..Default::default()
        };
        let (_, ws, hs) = layout(&mut fonts, "hello", &small);
        let (_, wb, hb) = layout(&mut fonts, "hello", &big);
        assert!(wb > ws * 3.0 && hb > hs * 3.0, "{ws}x{hs} vs {wb}x{hb}");
        let (_, _, h2) = layout(&mut fonts, "a\nb", &small);
        assert!((h2 - 2.0 * hs).abs() < 0.5);
    }

    #[test]
    fn caret_moves_right_as_text_grows() {
        let mut fonts = Fonts::bundled_only();
        let s = TextStyle::default();
        let (x0, _, _) = caret_pos(&mut fonts, pt(0.0, 0.0), "abc", 0, &s);
        let (x3, _, _) = caret_pos(&mut fonts, pt(0.0, 0.0), "abc", 3, &s);
        let (_, y1, _) = caret_pos(&mut fonts, pt(0.0, 0.0), "ab\ncd", 4, &s);
        assert!(x3 > x0 + 10.0);
        assert!(y1 > 20.0);
    }
}
