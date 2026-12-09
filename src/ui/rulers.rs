//! Rulers along the top and left edge of the drawing page, in page units:
//! adaptive tick density, a cursor marker, faint marks showing the selection,
//! guides dragged out of a ruler, and the corner box whose crosshair drags out
//! a guide point (a vertical and a horizontal guide crossing).

use super::canvas::Canvas;
use super::commands::Command;
use super::icons::{self, Icon};
use super::panels::remember;
use eframe::egui::{self, vec2, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Ui};
use flowdraft::geometry::Point;
use flowdraft::model::Guide;
use flowdraft::Editor;

/// Thickness of the ruler strips, in screen pixels.
pub const WIDTH: f32 = 20.0;

const BG: Color32 = Color32::from_rgb(246, 246, 246);
const LINE: Color32 = Color32::from_rgb(150, 150, 150);
const TEXT: Color32 = Color32::from_rgb(96, 96, 96);
const MARK: Color32 = Color32::from_rgb(43, 87, 154);
const SEL: Color32 = Color32::from_rgb(214, 228, 245);

/// Tick spacing in page units: the smallest "nice" step in the page's real units (1, 2, 5, 10, 20, 50 ... mm, or inches,
/// or metres at a drawing scale) at least `min_px` pixels apart on screen (density 0 fine, 1 normal, 2 coarse), so the
/// labels read 0, 50, 100 rather than 0, 26, 53. `real_per_unit` is the real length of one page unit.
pub fn step_for(zoom: f32, density: u8, real_per_unit: f32) -> f32 {
    let min_px = match density {
        0 => 36.0,
        2 => 90.0,
        _ => 56.0,
    };
    let k = if real_per_unit.is_finite() && real_per_unit > 0.0 { real_per_unit } else { 1.0 };
    let mut decade = 1e-3_f32;
    while decade < 1e7 {
        for m in [1.0, 2.0, 5.0] {
            let real = m * decade;
            let units = real / k;
            if units * zoom >= min_px {
                return units;
            }
        }
        decade *= 10.0;
    }
    1e7 / k
}

fn label(setup: &flowdraft::model::PageSetup, pos: f32) -> String {
    let v = setup.to_real(pos.abs());
    let sign = if pos < -0.01 { "-" } else { "" };
    if v >= 1000.0 {
        let m = v / 1000.0;
        if (m - m.round()).abs() < 1e-3 { format!("{sign}{}m", m.round() as i64) } else { format!("{sign}{m:.1}m") }
    } else if (v - v.round()).abs() < 1e-3 {
        format!("{sign}{}", v.round() as i64)
    } else {
        format!("{sign}{}", (v * 100.0).round() / 100.0)
    }
}

/// The top ruler (with the corner box at its left end). Dragging down out
/// of it creates a horizontal guide.
pub fn top(ui: &mut Ui, canvas: &mut Canvas, ed: &Editor, cmds: &mut Vec<Command>) {
    let (full, _) = ui.allocate_exact_size(vec2(ui.available_width(), WIDTH), Sense::hover());
    let corner = Rect::from_min_size(full.min, vec2(WIDTH, WIDTH));
    let rect = Rect::from_min_max(Pos2::new(corner.right(), full.top()), full.max);
    let resp = ui.interact(rect, ui.make_persistent_id("ruler-top"), Sense::drag());
    remember(ui.ctx(), "ruler-top", rect);
    let p = ui.painter_at(full);
    p.rect_filled(rect, 0.0, BG);
    p.line_segment([full.left_bottom(), full.right_bottom()], Stroke::new(1.0_f32, LINE));

    let setup = &ed.page().setup;
    let origin = canvas.ruler_origin.x;
    // Faint band for the selection's extent.
    if let Some(b) = ed.selection_bounds() {
        let a = canvas.view.to_screen(b.min).x;
        let z = canvas.view.to_screen(b.max).x;
        p.rect_filled(Rect::from_min_max(Pos2::new(a.max(rect.left()), rect.top()), Pos2::new(z.min(rect.right()), rect.bottom())), 0.0, SEL);
    }
    let step = step_for(canvas.view.zoom, canvas.ruler_density[0], setup.to_real(1.0));
    let sub = step / 5.0;
    let left = canvas.view.to_world(rect.left_top()).x - origin;
    let right = canvas.view.to_world(rect.right_bottom()).x - origin;
    let mut x = (left / sub).floor() * sub;
    while x <= right {
        let sx = canvas.view.to_screen(Point::new(x + origin, 0.0)).x;
        if sx >= rect.left() {
            let k = (x / sub).round() as i64;
            let (h, lab) = if k % 5 == 0 { (WIDTH - 4.0, true) } else if sub * canvas.view.zoom >= 6.0 { (4.0, false) } else { (0.0, false) };
            if h > 0.0 {
                p.line_segment([Pos2::new(sx, rect.bottom() - h), Pos2::new(sx, rect.bottom())], Stroke::new(1.0_f32, LINE));
            }
            if lab {
                p.text(Pos2::new(sx + 3.0, rect.top() + 1.0), Align2::LEFT_TOP, label(setup, x), FontId::proportional(9.0), TEXT);
            }
        }
        x += sub;
    }
    if let Some(c) = canvas.cursor_world {
        let sx = canvas.view.to_screen(Point::new(c.x, 0.0)).x;
        if rect.x_range().contains(sx) {
            p.line_segment([Pos2::new(sx, rect.top()), Pos2::new(sx, rect.bottom())], Stroke::new(1.0_f32, MARK));
        }
    }

    // Corner box: crosshair glyph; drag it onto the page for a guide point.
    let cresp = ui.interact(corner, ui.make_persistent_id("ruler-corner"), Sense::drag()).on_hover_text("Drag onto the page to add a guide point");
    remember(ui.ctx(), "ruler-corner", corner);
    p.rect_filled(corner, 0.0, Color32::from_rgb(236, 236, 236));
    p.line_segment([corner.right_top(), corner.right_bottom()], Stroke::new(1.0_f32, LINE));
    icons::draw(&p, Icon::Crosshair, corner.shrink(3.0), if cresp.hovered() || cresp.dragged() { MARK } else { TEXT });
    if let Some(pos) = cresp.interact_pointer_pos() {
        let w = canvas.view.to_world(pos);
        let n = ed.page().guides.len();
        if cresp.drag_started() {
            cmds.push(Command::AddGuide(Guide { vertical: true, pos: w.x }));
            cmds.push(Command::AddGuide(Guide { vertical: false, pos: w.y }));
            canvas.selected_guide = None;
        } else if cresp.dragged() && n >= 2 {
            cmds.push(Command::MoveGuide(n - 2, w.x));
            cmds.push(Command::MoveGuide(n - 1, w.y));
        }
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    }

    guide_drag(ui, &resp, canvas, false, cmds);
}

/// The left ruler. Dragging right out of it creates a vertical guide.
pub fn left(ui: &mut Ui, canvas: &mut Canvas, ed: &Editor, cmds: &mut Vec<Command>) {
    let (rect, _) = ui.allocate_exact_size(vec2(WIDTH, ui.available_height()), Sense::hover());
    let resp = ui.interact(rect, ui.make_persistent_id("ruler-left"), Sense::drag());
    remember(ui.ctx(), "ruler-left", rect);
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 0.0, BG);
    p.line_segment([rect.right_top(), rect.right_bottom()], Stroke::new(1.0_f32, LINE));

    let setup = &ed.page().setup;
    let origin = canvas.ruler_origin.y;
    if let Some(b) = ed.selection_bounds() {
        let a = canvas.view.to_screen(b.min).y;
        let z = canvas.view.to_screen(b.max).y;
        p.rect_filled(Rect::from_min_max(Pos2::new(rect.left(), a.max(rect.top())), Pos2::new(rect.right(), z.min(rect.bottom()))), 0.0, SEL);
    }
    let step = step_for(canvas.view.zoom, canvas.ruler_density[1], setup.to_real(1.0));
    let sub = step / 5.0;
    let top = canvas.view.to_world(rect.left_top()).y - origin;
    let bottom = canvas.view.to_world(rect.right_bottom()).y - origin;
    let mut y = (top / sub).floor() * sub;
    while y <= bottom {
        let sy = canvas.view.to_screen(Point::new(0.0, y + origin)).y;
        let k = (y / sub).round() as i64;
        let (w, lab) = if k % 5 == 0 { (WIDTH - 4.0, true) } else if sub * canvas.view.zoom >= 6.0 { (4.0, false) } else { (0.0, false) };
        if w > 0.0 {
            p.line_segment([Pos2::new(rect.right() - w, sy), Pos2::new(rect.right(), sy)], Stroke::new(1.0_f32, LINE));
        }
        if lab {
            // Rotated labels read bottom-up.
            let galley = ui.painter().layout_no_wrap(label(setup, y), FontId::proportional(9.0), TEXT);
            let pos = Pos2::new(rect.left() + 1.0, sy - 3.0);
            p.add(egui::epaint::TextShape::new(pos, galley, TEXT).with_angle(-std::f32::consts::FRAC_PI_2));
        }
        y += sub;
    }
    if let Some(c) = canvas.cursor_world {
        let sy = canvas.view.to_screen(Point::new(0.0, c.y)).y;
        if rect.y_range().contains(sy) {
            p.line_segment([Pos2::new(rect.left(), sy), Pos2::new(rect.right(), sy)], Stroke::new(1.0_f32, MARK));
        }
    }

    guide_drag(ui, &resp, canvas, true, cmds);
}

/// Dragging out of a ruler adds a guide and keeps moving it with the pointer.
fn guide_drag(ui: &Ui, resp: &egui::Response, canvas: &mut Canvas, vertical: bool, cmds: &mut Vec<Command>) {
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(if vertical { egui::CursorIcon::ResizeHorizontal } else { egui::CursorIcon::ResizeVertical });
    }
    let Some(pos) = resp.interact_pointer_pos() else { return };
    let world = canvas.view.to_world(pos);
    let v = if vertical { world.x } else { world.y };
    if resp.drag_started() {
        cmds.push(Command::AddGuide(Guide { vertical, pos: v }));
        canvas.selected_guide = None;
    } else if resp.dragged() {
        // usize::MAX means "the last guide" (the one this drag created).
        cmds.push(Command::MoveGuide(usize::MAX, v));
    }
}
