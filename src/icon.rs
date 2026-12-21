//! The app icon (dock, app grid, window icon), drawn in code so every size is crisp and there
//! are no binary assets to keep in sync: crop marks around a dot, like the tray icon, on a
//! blue→violet rounded tile.

use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LinearGradient, Paint, PathBuilder, Pixmap, Point,
    SpreadMode, Stroke, Transform,
};

use crate::annotate::render::rounded_rect;

pub fn app_icon(size: u32) -> Pixmap {
    let n = size as f32;
    let mut pm = Pixmap::new(size, size).expect("icon size");
    let ts = Transform::identity();

    // tile, with a little margin like other GNOME app icons
    let m = n * 0.06;
    let tile = Paint {
        anti_alias: true,
        shader: LinearGradient::new(
            Point::from_xy(0.0, m),
            Point::from_xy(0.0, n - m),
            vec![
                GradientStop::new(0.0, Color::from_rgba8(0x4f, 0x8d, 0xf8, 255)),
                GradientStop::new(1.0, Color::from_rgba8(0x6d, 0x28, 0xd9, 255)),
            ],
            SpreadMode::Pad,
            ts,
        )
        .expect("gradient"),
        ..Default::default()
    };
    if let Some(p) = rounded_rect(m, m, n - 2.0 * m, n - 2.0 * m, n * 0.22) {
        pm.fill_path(&p, &tile, FillRule::Winding, ts, None);
    }

    let mut white = Paint::default();
    white.set_color(Color::from_rgba8(255, 255, 255, 255));
    white.anti_alias = true;
    let (a, b, l) = (n * 0.27, n * 0.73, n * 0.15); // inset, far edge, arm length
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
        width: (n * 0.065).max(1.5),
        line_cap: LineCap::Round,
        ..Default::default()
    };
    if let Some(p) = pb.finish() {
        pm.stroke_path(&p, &white, &stroke, ts, None);
    }
    if let Some(dot) = PathBuilder::from_circle(n / 2.0, n / 2.0, n * 0.075) {
        pm.fill_path(&dot, &white, FillRule::Winding, ts, None);
    }
    pm
}

/// PNG bytes of the icon at `size` px.
pub fn app_icon_png(size: u32) -> Vec<u8> {
    app_icon(size).encode_png().expect("encode icon")
}

/// Straight-alpha RGBA, for window icons.
pub fn app_icon_rgba(size: u32) -> Vec<u8> {
    crate::annotate::render::image_from_pixmap(&app_icon(size)).into_raw()
}
