//! Colour icons for the RiSol ribbon group. Original artwork drawn with egui
//! shapes on the same 16-unit grid as FlowDraft's line icons, but in colour,
//! using the state palette of spec 10.5 (green 1F6F43, blue 1D4F91, red B42318,
//! orange B54708 / E8791A, purple 7A2E8E, grey 8A94A3). A disabled button gets
//! the same drawing washed out to grey.

#![allow(dead_code)]

use eframe::egui::{vec2, Color32, Painter, Pos2, Rect, Shape, Stroke};

pub const GREEN: Color32 = Color32::from_rgb(0x1F, 0x6F, 0x43);
pub const BLUE: Color32 = Color32::from_rgb(0x1D, 0x4F, 0x91);
pub const RED: Color32 = Color32::from_rgb(0xB4, 0x23, 0x18);
pub const ORANGE: Color32 = Color32::from_rgb(0xE8, 0x79, 0x1A);
pub const PURPLE: Color32 = Color32::from_rgb(0x7A, 0x2E, 0x8E);
pub const GREY: Color32 = Color32::from_rgb(0x8A, 0x94, 0xA3);
pub const GREEN_TINT: Color32 = Color32::from_rgb(0xE7, 0xF4, 0xEC);
pub const BLUE_TINT: Color32 = Color32::from_rgb(0xE8, 0xEF, 0xF9);
pub const ORANGE_TINT: Color32 = Color32::from_rgb(0xFE, 0xF4, 0xE6);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RisolIcon {
    Run,
    Abort,
    Components,
    Environment,
    SolverOptions,
    MessageLog,
    ClearResults,
    Examples,
    CheckFlowsheet,
    ExportModel,
    ImportResults,
    StreamTable,
    Units,
    Data,
}

impl RisolIcon {
    pub const ALL: [RisolIcon; 14] = [
        RisolIcon::Run,
        RisolIcon::Abort,
        RisolIcon::Components,
        RisolIcon::Environment,
        RisolIcon::SolverOptions,
        RisolIcon::MessageLog,
        RisolIcon::ClearResults,
        RisolIcon::Examples,
        RisolIcon::CheckFlowsheet,
        RisolIcon::ExportModel,
        RisolIcon::ImportResults,
        RisolIcon::StreamTable,
        RisolIcon::Units,
        RisolIcon::Data,
    ];

    pub fn label(self) -> &'static str {
        match self {
            RisolIcon::Run => "Run",
            RisolIcon::Abort => "Abort",
            RisolIcon::Components => "Components",
            RisolIcon::Environment => "Environment",
            RisolIcon::SolverOptions => "Solver Options",
            RisolIcon::MessageLog => "Message Log",
            RisolIcon::ClearResults => "Clear results",
            RisolIcon::Examples => "Examples",
            RisolIcon::CheckFlowsheet => "Check Flowsheet",
            RisolIcon::ExportModel => "Export Model",
            RisolIcon::ImportResults => "Import Results",
            RisolIcon::StreamTable => "Stream Table",
            RisolIcon::Units => "Units",
            RisolIcon::Data => "Data",
        }
    }
}

/// A colour washed out for a disabled button.
fn wash(c: Color32) -> Color32 {
    let g = (c.r() as u32 * 30 + c.g() as u32 * 59 + c.b() as u32 * 11) / 100;
    let mix = |v: u8| (((v as u32 * 35 + g * 65) / 100) * 40 / 100 + 255 * 60 / 100) as u8;
    Color32::from_rgb(mix(c.r()), mix(c.g()), mix(c.b()))
}

/// Draws `icon` into `rect` (any square size; designed on a 16 grid). `enabled` false washes it out.
pub fn draw(p: &Painter, icon: RisolIcon, rect: Rect, enabled: bool) {
    let k = rect.width().min(rect.height()) / 16.0;
    let o = rect.center() - vec2(8.0, 8.0) * k;
    let at = |x: f32, y: f32| -> Pos2 { o + vec2(x, y) * k };
    let col = |c: Color32| if enabled { c } else { wash(c) };
    let w = (1.1 * k).clamp(1.0, 2.2);
    let st = |c: Color32| Stroke::new(w, col(c));
    let line = |a: (f32, f32), b: (f32, f32), s: Stroke| {
        p.line_segment([at(a.0, a.1), at(b.0, b.1)], s);
    };
    let poly = |pts: &[(f32, f32)], s: Stroke| {
        p.add(Shape::line(pts.iter().map(|q| at(q.0, q.1)).collect(), s));
    };
    let fill = |pts: &[(f32, f32)], c: Color32| {
        p.add(Shape::convex_polygon(pts.iter().map(|q| at(q.0, q.1)).collect(), col(c), Stroke::NONE));
    };
    let rect_f = |x: f32, y: f32, w_: f32, h: f32, c: Color32, r: f32| {
        p.rect_filled(Rect::from_min_max(at(x, y), at(x + w_, y + h)), r * k, col(c));
    };
    let rect_s = |x: f32, y: f32, w_: f32, h: f32, c: Color32, r: f32| {
        p.rect_stroke(Rect::from_min_max(at(x, y), at(x + w_, y + h)), r * k, st(c), eframe::egui::StrokeKind::Middle);
    };
    let dot = |x: f32, y: f32, r: f32, c: Color32| {
        p.circle_filled(at(x, y), r * k, col(c));
    };
    let ring = |x: f32, y: f32, r: f32, c: Color32| {
        p.circle_stroke(at(x, y), r * k, st(c));
    };
    let white = Color32::WHITE;
    match icon {
        RisolIcon::Run => {
            dot(8.0, 8.0, 7.2, GREEN);
            fill(&[(6.2, 4.6), (12.0, 8.0), (6.2, 11.4)], white);
        }
        RisolIcon::Abort => {
            dot(8.0, 8.0, 7.2, RED);
            rect_f(5.0, 5.0, 6.0, 6.0, white, 1.0);
        }
        RisolIcon::Components => {
            line((4.5, 10.5), (8.0, 4.5), st(GREY));
            line((8.0, 4.5), (11.5, 10.5), st(GREY));
            line((4.5, 10.5), (11.5, 10.5), st(GREY));
            dot(8.0, 4.5, 2.7, GREEN);
            dot(4.5, 11.0, 3.0, BLUE);
            dot(11.5, 11.0, 2.4, ORANGE);
        }
        RisolIcon::Environment => {
            dot(8.0, 8.5, 6.8, BLUE_TINT);
            ring(8.0, 8.5, 6.8, BLUE);
            // dial arc: cool (green) to hot (orange)
            let arc = |a0: f32, a1: f32, c: Color32| {
                let pts: Vec<(f32, f32)> = (0..=6)
                    .map(|i| {
                        let a = (a0 + (a1 - a0) * i as f32 / 6.0).to_radians();
                        (8.0 + 4.6 * a.cos(), 8.5 - 4.6 * a.sin())
                    })
                    .collect();
                poly(&pts, Stroke::new(w * 1.6, col(c)));
            };
            arc(200.0, 140.0, GREEN);
            arc(135.0, 70.0, Color32::from_rgb(0xD9, 0xA4, 0x1E));
            arc(65.0, -20.0, ORANGE);
            line((8.0, 8.5), (11.0, 5.2), Stroke::new(w * 1.2, col(RED)));
            dot(8.0, 8.5, 1.5, BLUE);
        }
        RisolIcon::SolverOptions => {
            for (y, x, c) in [(3.5, 5.0, BLUE), (8.0, 11.0, ORANGE), (12.5, 7.0, GREEN)] {
                line((1.5, y), (14.5, y), st(GREY));
                dot(x, y, 2.5, white);
                dot(x, y, 2.0, c);
            }
        }
        RisolIcon::MessageLog => {
            rect_f(2.5, 1.5, 10.0, 13.0, white, 1.0);
            rect_s(2.5, 1.5, 10.0, 13.0, BLUE, 1.0);
            rect_f(2.5, 1.5, 10.0, 3.0, BLUE_TINT, 1.0);
            for y in [6.0, 8.5, 11.0] {
                line((4.5, y), (10.5, y), st(GREY));
            }
            dot(12.0, 12.0, 3.4, ORANGE);
            line((12.0, 10.3), (12.0, 12.2), Stroke::new(w * 1.1, col(white)));
            dot(12.0, 13.5, 0.55, white);
        }
        RisolIcon::ClearResults => {
            rect_f(1.5, 2.5, 11.0, 9.0, white, 0.5);
            rect_f(1.5, 2.5, 11.0, 3.0, BLUE_TINT, 0.5);
            rect_s(1.5, 2.5, 11.0, 9.0, BLUE, 0.5);
            line((1.5, 8.5), (12.5, 8.5), st(GREY));
            line((6.0, 2.5), (6.0, 11.5), st(GREY));
            dot(11.5, 11.5, 3.7, RED);
            line((10.0, 10.0), (13.0, 13.0), Stroke::new(w * 1.2, col(white)));
            line((13.0, 10.0), (10.0, 13.0), Stroke::new(w * 1.2, col(white)));
        }
        RisolIcon::Examples => {
            rect_f(1.5, 2.0, 5.5, 4.0, BLUE_TINT, 0.8);
            rect_s(1.5, 2.0, 5.5, 4.0, BLUE, 0.8);
            rect_f(9.0, 10.0, 5.5, 4.0, GREEN_TINT, 0.8);
            rect_s(9.0, 10.0, 5.5, 4.0, GREEN, 0.8);
            poly(&[(7.0, 4.0), (11.75, 4.0), (11.75, 9.0)], st(ORANGE));
            fill(&[(11.75, 10.0), (10.4, 8.0), (13.1, 8.0)], ORANGE);
            // a small spark: "an example to try"
            dot(3.5, 11.5, 1.2, ORANGE);
            line((3.5, 8.8), (3.5, 14.2), st(ORANGE));
            line((0.8, 11.5), (6.2, 11.5), st(ORANGE));
        }
        RisolIcon::CheckFlowsheet => {
            dot(8.0, 8.0, 6.2, GREEN_TINT);
            p.circle_stroke(at(8.0, 8.0), 6.2 * k, st(GREEN));
            poly(&[(4.8, 8.2), (7.1, 10.6), (11.5, 5.4)], Stroke::new(w * 1.4, col(GREEN)));
        }
        RisolIcon::ExportModel => {
            rect_f(2.0, 4.5, 9.0, 9.5, BLUE_TINT, 0.8);
            rect_s(2.0, 4.5, 9.0, 9.5, BLUE, 0.8);
            line((8.0, 8.5), (13.8, 2.7), Stroke::new(w * 1.3, col(ORANGE)));
            poly(&[(9.8, 2.7), (13.8, 2.7), (13.8, 6.7)], Stroke::new(w * 1.3, col(ORANGE)));
        }
        RisolIcon::ImportResults => {
            rect_f(2.0, 5.0, 12.0, 9.0, GREEN_TINT, 0.8);
            rect_s(2.0, 5.0, 12.0, 9.0, GREEN, 0.8);
            line((8.0, 1.5), (8.0, 9.5), Stroke::new(w * 1.3, col(BLUE)));
            poly(&[(5.5, 7.0), (8.0, 9.8), (10.5, 7.0)], Stroke::new(w * 1.3, col(BLUE)));
        }
        RisolIcon::StreamTable => {
            rect_f(1.5, 2.5, 13.0, 11.0, white, 0.5);
            rect_f(1.5, 2.5, 13.0, 3.2, BLUE_TINT, 0.5);
            rect_s(1.5, 2.5, 13.0, 11.0, BLUE, 0.5);
            line((1.5, 5.7), (14.5, 5.7), st(BLUE));
            line((1.5, 9.5), (14.5, 9.5), st(GREY));
            line((6.0, 2.5), (6.0, 13.5), st(GREY));
            line((10.5, 2.5), (10.5, 13.5), st(GREY));
        }
        RisolIcon::Units => {
            rect_f(2.0, 3.5, 12.0, 9.0, ORANGE_TINT, 0.8);
            rect_s(2.0, 3.5, 12.0, 9.0, ORANGE, 0.8);
            for x in [4.5, 7.0, 9.5, 12.0] {
                line((x, 3.5), (x, 6.8), st(BLUE));
            }
            line((4.5, 10.0), (11.5, 10.0), st(GREEN));
        }
        RisolIcon::Data => {
            rect_f(2.5, 2.0, 11.0, 12.0, BLUE_TINT, 0.8);
            rect_s(2.5, 2.0, 11.0, 12.0, BLUE, 0.8);
            line((4.5, 5.5), (11.5, 5.5), st(GREEN));
            line((4.5, 8.5), (11.5, 8.5), st(ORANGE));
            line((4.5, 11.5), (9.5, 11.5), st(PURPLE));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_a_label_and_the_washed_colour_is_light() {
        for i in RisolIcon::ALL {
            assert!(!i.label().is_empty());
        }
        let w = wash(GREEN);
        assert!(w.r() > 150 && w.g() > 150 && w.b() > 150, "{w:?}");
    }
}
