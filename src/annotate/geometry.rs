//! Geometry shared by rendering and interaction: arrow heads, pen smoothing, hit-testing,
//! resize handles and Shift constraints. All in image px.

use super::fonts::Fonts;
use super::render::text_box;
use super::{Fill, Item, Pt, Shape, norm, pt};

/// (head length, head half-width) for an arrow of stroke width `w` and length `len`.
pub fn arrow_head(w: f32, len: f32) -> (f32, f32) {
    let head = (w * 3.2 + 9.0).min(len * 0.55).max(w * 1.5);
    (head, head * 0.55)
}

/// Chaikin corner-cutting (2 passes) for freehand strokes.
pub fn smooth(points: &[Pt]) -> Vec<Pt> {
    let mut pts = points.to_vec();
    for _ in 0..2 {
        if pts.len() < 3 {
            break;
        }
        let mut out = Vec::with_capacity(pts.len() * 2);
        out.push(pts[0]);
        for w in pts.windows(2) {
            let (a, b) = (w[0], w[1]);
            out.push(pt(0.75 * a.x + 0.25 * b.x, 0.75 * a.y + 0.25 * b.y));
            out.push(pt(0.25 * a.x + 0.75 * b.x, 0.25 * a.y + 0.75 * b.y));
        }
        out.push(*pts.last().unwrap());
        pts = out;
    }
    pts
}

pub fn dist_to_segment(p: Pt, a: Pt, b: Pt) -> f32 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len2 = dx * dx + dy * dy;
    if len2 == 0.0 {
        return p.dist(a);
    }
    let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0);
    p.dist(pt(a.x + t * dx, a.y + t * dy))
}

/// Does `p` hit the item? `tol` is the slack in image px (a few screen px at the current zoom).
pub fn hit(item: &Item, p: Pt, tol: f32, fonts: &mut Fonts) -> bool {
    let reach = item.style.width / 2.0 + tol;
    match &item.shape {
        Shape::Arrow { from, to } | Shape::Line { from, to } => {
            dist_to_segment(p, *from, *to) <= reach
        }
        Shape::Pen { points } => match points.len() {
            0 => false,
            1 => p.dist(points[0]) <= reach,
            _ => points
                .windows(2)
                .any(|w| dist_to_segment(p, w[0], w[1]) <= reach),
        },
        Shape::Rect { a, b } => {
            let (x0, y0, x1, y1) = norm(*a, *b);
            let inside = p.x >= x0 && p.x <= x1 && p.y >= y0 && p.y <= y1;
            if item.style.fill != Fill::None && inside {
                return true;
            }
            let outer =
                p.x >= x0 - reach && p.x <= x1 + reach && p.y >= y0 - reach && p.y <= y1 + reach;
            let deep = p.x > x0 + reach && p.x < x1 - reach && p.y > y0 + reach && p.y < y1 - reach;
            outer && !deep
        }
        Shape::Ellipse { a, b } => {
            let (x0, y0, x1, y1) = norm(*a, *b);
            let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
            let (rx, ry) = (((x1 - x0) / 2.0).max(0.5), ((y1 - y0) / 2.0).max(0.5));
            let d = (((p.x - cx) / rx).powi(2) + ((p.y - cy) / ry).powi(2)).sqrt();
            if item.style.fill != Fill::None && d <= 1.0 {
                return true;
            }
            // distance to the outline, approximated in radius units
            (d - 1.0).abs() * rx.min(ry) <= reach
        }
        Shape::Text { at, content, style } => {
            let (x0, y0, x1, y1) = text_box(fonts, *at, content, style);
            p.x >= x0 - tol && p.x <= x1 + tol && p.y >= y0 - tol && p.y <= y1 + tol
        }
    }
}

/// Resize handles: line/arrow ends, or 8 box handles (TL, T, TR, R, BR, B, BL, L).
pub fn handles(item: &Item) -> Vec<Pt> {
    match &item.shape {
        Shape::Arrow { from, to } | Shape::Line { from, to } => vec![*from, *to],
        Shape::Rect { a, b } | Shape::Ellipse { a, b } => {
            let (x0, y0, x1, y1) = norm(*a, *b);
            let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
            vec![
                pt(x0, y0),
                pt(mx, y0),
                pt(x1, y0),
                pt(x1, my),
                pt(x1, y1),
                pt(mx, y1),
                pt(x0, y1),
                pt(x0, my),
            ]
        }
        Shape::Pen { .. } | Shape::Text { .. } => vec![],
    }
}

/// Apply dragging handle `h` of the original shape `orig` to point `p`.
pub fn drag_handle(orig: &Shape, h: usize, p: Pt, shift: bool) -> Shape {
    match orig {
        Shape::Arrow { from, to } | Shape::Line { from, to } => {
            let (mut f, mut t) = (*from, *to);
            if h == 0 {
                f = if shift { snap_angle(t, p) } else { p };
            } else {
                t = if shift { snap_angle(f, p) } else { p };
            }
            if matches!(orig, Shape::Arrow { .. }) {
                Shape::Arrow { from: f, to: t }
            } else {
                Shape::Line { from: f, to: t }
            }
        }
        Shape::Rect { a, b } | Shape::Ellipse { a, b } => {
            let (mut x0, mut y0, mut x1, mut y1) = norm(*a, *b);
            match h {
                0 => (x0, y0) = (p.x, p.y),
                1 => y0 = p.y,
                2 => (x1, y0) = (p.x, p.y),
                3 => x1 = p.x,
                4 => (x1, y1) = (p.x, p.y),
                5 => y1 = p.y,
                6 => (x0, y1) = (p.x, p.y),
                _ => x0 = p.x,
            }
            let (na, nb) = (pt(x0, y0), pt(x1, y1));
            if matches!(orig, Shape::Rect { .. }) {
                Shape::Rect { a: na, b: nb }
            } else {
                Shape::Ellipse { a: na, b: nb }
            }
        }
        other => other.clone(),
    }
}

/// Shift on lines/arrows: snap the direction from `origin` to the nearest 45°.
pub fn snap_angle(origin: Pt, p: Pt) -> Pt {
    let (dx, dy) = (p.x - origin.x, p.y - origin.y);
    let len = (dx * dx + dy * dy).sqrt();
    let step = std::f32::consts::FRAC_PI_4;
    let a = (dy.atan2(dx) / step).round() * step;
    pt(origin.x + a.cos() * len, origin.y + a.sin() * len)
}

/// Shift on rectangles/ellipses: make the box square, keeping the drag direction.
pub fn square(origin: Pt, p: Pt) -> Pt {
    let (dx, dy) = (p.x - origin.x, p.y - origin.y);
    let s = dx.abs().max(dy.abs());
    pt(origin.x + s * dx.signum(), origin.y + s * dy.signum())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotate::Style;

    fn it(shape: Shape, fill: Fill) -> Item {
        Item {
            id: 1,
            shape,
            style: Style {
                fill,
                width: 4.0,
                ..Default::default()
            },
        }
    }

    #[test]
    fn hit_testing() {
        let mut f = Fonts::bundled_only();
        let line = it(
            Shape::Line {
                from: pt(0.0, 0.0),
                to: pt(100.0, 0.0),
            },
            Fill::None,
        );
        assert!(hit(&line, pt(50.0, 3.0), 2.0, &mut f));
        assert!(!hit(&line, pt(50.0, 10.0), 2.0, &mut f));

        let hollow = it(
            Shape::Rect {
                a: pt(0.0, 0.0),
                b: pt(100.0, 50.0),
            },
            Fill::None,
        );
        assert!(hit(&hollow, pt(1.0, 25.0), 2.0, &mut f));
        assert!(
            !hit(&hollow, pt(50.0, 25.0), 2.0, &mut f),
            "hollow rect interior is click-through"
        );
        let filled = it(
            Shape::Rect {
                a: pt(0.0, 0.0),
                b: pt(100.0, 50.0),
            },
            Fill::Solid,
        );
        assert!(hit(&filled, pt(50.0, 25.0), 2.0, &mut f));

        let circle = it(
            Shape::Ellipse {
                a: pt(0.0, 0.0),
                b: pt(100.0, 100.0),
            },
            Fill::None,
        );
        assert!(hit(&circle, pt(50.0, 1.0), 2.0, &mut f));
        assert!(!hit(&circle, pt(50.0, 50.0), 2.0, &mut f));
    }

    #[test]
    fn constraints() {
        let s = snap_angle(pt(0.0, 0.0), pt(100.0, 8.0));
        assert!(s.y.abs() < 0.01 && (s.x - 100.3).abs() < 0.5);
        assert_eq!(square(pt(0.0, 0.0), pt(-30.0, 10.0)), pt(-30.0, 30.0));
        let r = drag_handle(
            &Shape::Rect {
                a: pt(0.0, 0.0),
                b: pt(10.0, 10.0),
            },
            4,
            pt(20.0, 30.0),
            false,
        );
        assert_eq!(
            r,
            Shape::Rect {
                a: pt(0.0, 0.0),
                b: pt(20.0, 30.0)
            }
        );
    }
}
