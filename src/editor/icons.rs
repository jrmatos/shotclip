//! Small vector icons painted with egui (no icon font needed).

use eframe::egui;

use egui::{
    Align2, Color32, CornerRadius, FontId, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind,
    Ui, pos2, vec2,
};

use super::state::Tool;
use crate::annotate::{Fill, Rgba};

fn button(ui: &mut Ui, selected: bool, size: f32) -> (Response, Rect, Color32) {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let v = ui.style().interact_selectable(&resp, selected);
    if selected || resp.hovered() {
        let fill = if selected {
            ui.visuals().selection.bg_fill
        } else {
            v.weak_bg_fill
        };
        ui.painter()
            .rect_filled(rect.shrink(1.0), CornerRadius::same(6), fill);
    }
    let fg = if selected {
        Color32::WHITE
    } else {
        v.fg_stroke.color
    };
    (resp, rect, fg)
}

pub fn tool_button(ui: &mut Ui, tool: Tool, selected: bool) -> Response {
    let (resp, rect, c) = button(ui, selected, 30.0);
    let p = ui.painter();
    let s = Stroke::new(1.8, c);
    let r = rect.shrink(8.5);
    match tool {
        Tool::Select => {
            let o = r.left_top() + vec2(2.0, 0.0);
            let pts = vec![
                o,
                o + vec2(0.0, 13.0),
                o + vec2(3.5, 9.8),
                o + vec2(6.2, 14.0),
                o + vec2(8.0, 13.0),
                o + vec2(5.6, 8.9),
                o + vec2(10.0, 8.9),
            ];
            p.add(Shape::convex_polygon(pts, Color32::TRANSPARENT, s));
        }
        Tool::Arrow => {
            let (a, b) = (r.left_bottom(), r.right_top());
            p.line_segment([a, b], s);
            p.line_segment([b, b + vec2(-6.5, 0.0)], s);
            p.line_segment([b, b + vec2(0.0, 6.5)], s);
        }
        Tool::Line => {
            p.line_segment([r.left_bottom(), r.right_top()], s);
        }
        Tool::Rect => {
            p.rect_stroke(
                r.shrink2(vec2(0.0, 1.5)),
                CornerRadius::same(2),
                s,
                StrokeKind::Inside,
            );
        }
        Tool::Ellipse => {
            p.add(Shape::ellipse_stroke(
                r.center(),
                vec2(r.width() / 2.0, r.height() / 2.4),
                s,
            ));
        }
        Tool::Pen => {
            let pts: Vec<Pos2> = (0..=12)
                .map(|i| {
                    let t = i as f32 / 12.0;
                    pos2(
                        r.left() + t * r.width(),
                        r.center().y + (t * 7.0).sin() * 3.5 + (0.5 - t) * 6.0,
                    )
                })
                .collect();
            p.add(Shape::line(pts, s));
        }
        Tool::Text => {
            p.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "T",
                FontId::proportional(18.0),
                c,
            );
        }
    }
    resp
}

pub fn fill_button(ui: &mut Ui, fill: Fill, selected: bool) -> Response {
    let (resp, rect, c) = button(ui, selected, 26.0);
    let r = rect.shrink(7.0);
    let p = ui.painter();
    match fill {
        Fill::None => {}
        Fill::Translucent => {
            p.rect_filled(r, CornerRadius::same(2), c.gamma_multiply(0.35));
        }
        Fill::Solid => {
            p.rect_filled(r, CornerRadius::same(2), c);
        }
    }
    p.rect_stroke(
        r,
        CornerRadius::same(2),
        Stroke::new(1.5, c),
        StrokeKind::Inside,
    );
    resp
}

/// Curved undo (`redo = false`) / redo arrow.
pub fn history_button(ui: &mut Ui, redo: bool, enabled: bool) -> Response {
    let (resp, rect, mut c) = button(ui, false, 28.0);
    if !enabled {
        c = c.gamma_multiply(0.35);
    }
    let p = ui.painter();
    let ctr = rect.center() + vec2(0.0, 2.0);
    let rad = 6.5;
    let dir = if redo { 1.0 } else { -1.0 };
    let pts: Vec<Pos2> = (0..=10)
        .map(|i| {
            let a = std::f32::consts::PI * (1.1 + i as f32 * 0.08);
            pos2(ctr.x - dir * a.cos() * rad, ctr.y + a.sin() * rad)
        })
        .collect();
    let tip = pts[0];
    p.add(Shape::line(pts, Stroke::new(1.8, c)));
    p.line_segment([tip, tip + vec2(dir * 5.0, -1.0)], Stroke::new(1.8, c));
    p.line_segment([tip, tip + vec2(dir * 1.0, -5.0)], Stroke::new(1.8, c));
    resp
}

pub fn swatch(ui: &mut Ui, color: Rgba, selected: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
    let p = ui.painter();
    let [r, g, b, _] = color.0;
    let c = rect.center();
    if selected {
        p.circle_stroke(c, 10.0, Stroke::new(2.0, ui.visuals().strong_text_color()));
    } else if resp.hovered() {
        p.circle_stroke(c, 10.0, Stroke::new(1.0, ui.visuals().weak_text_color()));
    }
    p.circle_filled(c, 7.0, Color32::from_rgb(r, g, b));
    p.circle_stroke(c, 7.0, Stroke::new(1.0, Color32::from_white_alpha(40)));
    resp
}
