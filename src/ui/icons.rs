//! FlowDraft's own line icons, drawn with egui shapes on a 16-unit grid so
//! the same design works at 16 px (small buttons) and 32 px (large buttons).
//! Original artwork: simple strokes in FlowDraft's style.

use eframe::egui::{pos2, vec2, Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke};

pub const INK: Color32 = Color32::from_rgb(64, 64, 64);
pub const BLUE: Color32 = Color32::from_rgb(43, 87, 154);
pub const PAPER: Color32 = Color32::WHITE;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    App,
    Paste,
    Cut,
    Copy,
    FormatPainter,
    AlignTextLeft,
    AlignTextCenter,
    AlignTextRight,
    TextTop,
    TextMiddle,
    TextBottom,
    TextRotate,
    Pointer,
    Connector,
    Text,
    ConnectionPoint,
    Fill,
    Line,
    Effects,
    Align,
    Position,
    AutoAlign,
    Group,
    Forward,
    Backward,
    Flip,
    Find,
    Replace,
    Select,
    Layers,
    Save,
    Undo,
    Redo,
    Touch,
    NewPage,
    BackgroundPage,
    TextBox,
    Container,
    Callout,
    TitleBlock,
    Picture,
    PageSetup,
    Orientation,
    PaperSize,
    AutoSize,
    LineJumps,
    Theme,
    Straight,
    Elbow,
    Dynamic,
    LineType,
    StreamMaterial,
    StreamEnergy,
    StreamSignal,
    LineProcess,
    LineInstrument,
    LinePneumatic,
    LineElectrical,
    Rulers,
    Grid,
    Guides,
    PageBreaks,
    DynamicGrid,
    ShapesWindow,
    TaskPanes,
    PanZoom,
    ShapeData,
    ZoomIn,
    ZoomOut,
    Zoom100,
    FitPage,
    Report,
    Presentation,
    Print,
    Export,
    Info,
    New,
    Open,
    Close,
    Options,
    Back,
    Search,
    Snap,
    Pin,
    ChangePicture,
    FitContents,
    Minimise,
    Expand,
    Unpin,
    Crosshair,
    Check,
    Play,
    Table,
    Flask,
    /// A colour icon of the RiSol ribbon group (drawn in its own palette; `ink` only says enabled or not).
    Risol(super::risol_icons::RisolIcon),
}

/// Draws an icon into `rect` (any square size; designed on a 16 grid).
pub fn draw(p: &Painter, icon: Icon, rect: Rect, ink: Color32) {
    if let Icon::Risol(r) = icon {
        super::risol_icons::draw(p, r, rect, ink == INK);
        return;
    }
    let k = rect.width().min(rect.height()) / 16.0;
    let o = rect.center() - vec2(8.0, 8.0) * k;
    let at = |x: f32, y: f32| -> Pos2 { o + vec2(x, y) * k };
    let w = (1.1 * k).clamp(1.0, 2.2);
    let s = Stroke::new(w, ink);
    let blue = Stroke::new(w, BLUE);
    let line = |a: (f32, f32), b: (f32, f32), st: Stroke| {
        p.line_segment([at(a.0, a.1), at(b.0, b.1)], st);
    };
    let poly = |pts: &[(f32, f32)], st: Stroke| {
        p.add(Shape::line(pts.iter().map(|q| at(q.0, q.1)).collect(), st));
    };
    let closed = |pts: &[(f32, f32)], st: Stroke| {
        p.add(Shape::closed_line(pts.iter().map(|q| at(q.0, q.1)).collect(), st));
    };
    let fill = |pts: &[(f32, f32)], c: Color32| {
        p.add(Shape::convex_polygon(pts.iter().map(|q| at(q.0, q.1)).collect(), c, Stroke::NONE));
    };
    let rect_s = |x: f32, y: f32, w_: f32, h: f32, st: Stroke| {
        closed(&[(x, y), (x + w_, y), (x + w_, y + h), (x, y + h)], st);
    };
    let rect_f = |x: f32, y: f32, w_: f32, h: f32, c: Color32| {
        fill(&[(x, y), (x + w_, y), (x + w_, y + h), (x, y + h)], c);
    };
    let circle = |x: f32, y: f32, r: f32, st: Stroke| {
        p.circle_stroke(at(x, y), r * k, st);
    };
    let dot = |x: f32, y: f32, r: f32, c: Color32| {
        p.circle_filled(at(x, y), r * k, c);
    };
    let text = |x: f32, y: f32, t: &str, size: f32, c: Color32| {
        p.text(at(x, y), Align2::CENTER_CENTER, t, FontId::proportional(size * k), c);
    };
    let lines3 = |x0: f32, x1: f32, st: Stroke| {
        for (i, y) in [4.0, 7.0, 10.0, 13.0].iter().enumerate() {
            let (a, b) = match i % 2 {
                0 => (2.0, 14.0),
                _ => (x0, x1),
            };
            line((a, *y), (b, *y), st);
        }
    };
    match icon {
        Icon::Risol(_) => {}
        Icon::App => {
            // FlowDraft glyph: two boxes joined by a flow arrow.
            rect_f(1.0, 2.0, 6.0, 5.0, BLUE);
            rect_s(9.0, 9.0, 6.0, 5.0, Stroke::new(w, BLUE));
            poly(&[(4.0, 7.0), (4.0, 11.5), (8.0, 11.5)], blue);
            fill(&[(9.0, 11.5), (7.0, 10.2), (7.0, 12.8)], BLUE);
        }
        Icon::Paste => {
            rect_s(3.0, 3.0, 9.0, 12.0, s);
            rect_f(5.5, 1.5, 4.0, 3.0, INK);
            rect_s(7.0, 7.0, 7.0, 8.0, blue);
            p.rect_filled(Rect::from_min_max(at(7.5, 7.5), at(13.5, 14.5)), 0.0, PAPER);
            rect_s(7.0, 7.0, 7.0, 8.0, blue);
        }
        Icon::Cut => {
            circle(4.5, 12.0, 2.2, s);
            circle(11.5, 12.0, 2.2, s);
            line((5.8, 10.3), (11.0, 2.0), s);
            line((10.2, 10.3), (5.0, 2.0), s);
        }
        Icon::Copy => {
            rect_s(2.5, 2.5, 8.0, 9.0, s);
            p.rect_filled(Rect::from_min_max(at(5.5, 5.5), at(13.5, 14.5)), 0.0, PAPER);
            rect_s(5.5, 5.5, 8.0, 9.0, blue);
        }
        Icon::FormatPainter => {
            rect_s(2.0, 2.0, 10.0, 4.0, s);
            line((12.0, 4.0), (14.0, 4.0), s);
            poly(&[(14.0, 4.0), (14.0, 8.0), (8.0, 8.0), (8.0, 10.0)], s);
            rect_f(7.0, 10.0, 2.5, 5.0, BLUE);
        }
        Icon::AlignTextLeft => lines3(2.0, 9.0, s),
        Icon::AlignTextCenter => {
            for (i, y) in [4.0, 7.0, 10.0, 13.0].iter().enumerate() {
                let (a, b) = if i % 2 == 0 { (2.0, 14.0) } else { (4.5, 11.5) };
                line((a, *y), (b, *y), s);
            }
        }
        Icon::AlignTextRight => {
            for (i, y) in [4.0, 7.0, 10.0, 13.0].iter().enumerate() {
                let (a, b) = if i % 2 == 0 { (2.0, 14.0) } else { (7.0, 14.0) };
                line((a, *y), (b, *y), s);
            }
        }
        Icon::TextTop | Icon::TextMiddle | Icon::TextBottom => {
            rect_s(2.0, 2.0, 12.0, 12.0, s);
            let y = match icon {
                Icon::TextTop => 5.0,
                Icon::TextMiddle => 8.0,
                _ => 11.0,
            };
            line((4.5, y), (11.5, y), blue);
            line((5.5, y + 1.6), (10.5, y + 1.6), blue);
        }
        Icon::TextRotate => {
            text(6.0, 9.0, "A", 9.0, INK);
            poly(&[(11.0, 13.0), (13.5, 10.0), (13.5, 4.0)], blue);
            fill(&[(13.5, 2.5), (12.0, 5.0), (15.0, 5.0)], BLUE);
        }
        Icon::Pointer => {
            fill(&[(4.0, 2.0), (4.0, 13.0), (7.0, 10.5), (12.0, 10.5)], INK);
            line((7.5, 10.5), (10.0, 14.5), s);
        }
        Icon::Connector => {
            rect_s(1.5, 2.0, 5.0, 4.0, s);
            rect_s(9.5, 10.0, 5.0, 4.0, s);
            poly(&[(4.0, 6.0), (4.0, 12.0), (8.0, 12.0)], blue);
            fill(&[(9.5, 12.0), (7.5, 10.8), (7.5, 13.2)], BLUE);
        }
        Icon::Text => text(8.0, 8.0, "A", 13.0, INK),
        Icon::ConnectionPoint => {
            rect_s(3.0, 3.0, 10.0, 10.0, s);
            line((11.0, 6.0), (15.0, 10.0), blue);
            line((15.0, 6.0), (11.0, 10.0), blue);
        }
        Icon::Fill => {
            closed(&[(3.0, 7.0), (8.0, 2.0), (13.0, 7.0), (8.0, 12.0)], s);
            fill(&[(3.0, 7.0), (13.0, 7.0), (8.0, 12.0)], BLUE);
            rect_f(1.0, 13.5, 14.0, 2.0, BLUE);
        }
        Icon::Line => {
            line((2.0, 12.0), (11.0, 3.0), s);
            line((10.0, 2.0), (14.0, 6.0), s);
            rect_f(1.0, 13.5, 14.0, 2.0, BLUE);
        }
        Icon::Effects => {
            rect_f(5.0, 5.0, 9.0, 8.0, Color32::from_gray(180));
            p.rect_filled(Rect::from_min_max(at(2.0, 2.0), at(11.0, 10.0)), 0.0, PAPER);
            rect_s(2.0, 2.0, 9.0, 8.0, s);
        }
        Icon::Align => {
            line((2.0, 1.5), (2.0, 14.5), s);
            rect_f(3.0, 3.0, 10.0, 3.5, BLUE);
            rect_f(3.0, 9.0, 6.0, 3.5, BLUE);
        }
        Icon::Position => {
            rect_s(2.0, 5.0, 4.0, 6.0, s);
            rect_s(10.0, 5.0, 4.0, 6.0, s);
            line((6.5, 8.0), (9.5, 8.0), blue);
            line((8.0, 1.5), (8.0, 14.5), Stroke::new(w * 0.7, BLUE));
        }
        Icon::AutoAlign => {
            for x in [2.0, 7.0, 12.0] {
                rect_s(x, 5.0, 3.0, 5.0, s);
            }
            line((1.0, 13.0), (15.0, 13.0), blue);
        }
        Icon::Group => {
            p.add(Shape::dashed_line(
                &[at(1.5, 1.5), at(14.5, 1.5), at(14.5, 14.5), at(1.5, 14.5), at(1.5, 1.5)],
                Stroke::new(w * 0.8, INK),
                2.0 * k,
                1.5 * k,
            ));
            rect_s(3.5, 3.5, 5.0, 4.0, blue);
            rect_s(7.5, 8.5, 5.0, 4.0, blue);
        }
        Icon::Forward => {
            rect_s(2.0, 2.0, 8.0, 8.0, s);
            rect_f(6.0, 6.0, 8.0, 8.0, BLUE);
        }
        Icon::Backward => {
            rect_f(6.0, 6.0, 8.0, 8.0, BLUE);
            p.rect_filled(Rect::from_min_max(at(2.0, 2.0), at(10.0, 10.0)), 0.0, PAPER);
            rect_s(2.0, 2.0, 8.0, 8.0, s);
        }
        Icon::Flip => {
            line((8.0, 1.0), (8.0, 15.0), Stroke::new(w * 0.7, INK));
            closed(&[(6.5, 3.0), (6.5, 13.0), (1.5, 13.0)], s);
            fill(&[(9.5, 3.0), (9.5, 13.0), (14.5, 13.0)], BLUE);
        }
        Icon::Find | Icon::Search => {
            circle(6.5, 6.5, 4.0, s);
            line((9.5, 9.5), (14.0, 14.0), Stroke::new(w * 1.4, INK));
        }
        Icon::Replace => {
            text(5.0, 6.0, "a", 9.0, INK);
            text(11.0, 11.0, "b", 9.0, BLUE);
            poly(&[(3.0, 11.0), (3.0, 14.0), (7.0, 14.0)], s);
        }
        Icon::Select => {
            p.add(Shape::dashed_line(
                &[at(1.5, 1.5), at(11.5, 1.5), at(11.5, 9.5), at(1.5, 9.5), at(1.5, 1.5)],
                Stroke::new(w * 0.8, BLUE),
                2.0 * k,
                1.5 * k,
            ));
            fill(&[(8.0, 6.0), (8.0, 15.0), (10.5, 13.0), (14.5, 13.0)], INK);
        }
        Icon::Layers => {
            closed(&[(8.0, 2.0), (14.5, 5.5), (8.0, 9.0), (1.5, 5.5)], s);
            poly(&[(1.5, 8.5), (8.0, 12.0), (14.5, 8.5)], blue);
            poly(&[(1.5, 11.0), (8.0, 14.5), (14.5, 11.0)], blue);
        }
        Icon::Save => {
            closed(&[(2.0, 2.0), (12.0, 2.0), (14.0, 4.0), (14.0, 14.0), (2.0, 14.0)], s);
            rect_s(4.5, 2.0, 6.0, 4.0, s);
            rect_f(4.5, 9.0, 7.0, 5.0, BLUE);
        }
        Icon::Undo | Icon::Redo => {
            let m = |x: f32| if icon == Icon::Undo { x } else { 16.0 - x };
            let pts: Vec<(f32, f32)> = (0..=10)
                .map(|i| {
                    let a = std::f32::consts::PI * (1.0 - i as f32 / 10.0);
                    (m(8.5 + 4.5 * a.cos()), 9.5 - 4.5 * a.sin())
                })
                .collect();
            poly(&pts, blue);
            fill(&[(m(1.5), 9.5), (m(6.5), 9.5), (m(4.0), 13.0)], BLUE);
        }
        Icon::Touch => {
            circle(8.0, 5.0, 3.0, s);
            line((8.0, 5.0), (8.0, 14.0), s);
            line((5.0, 10.0), (11.0, 10.0), Stroke::new(w * 0.7, BLUE));
        }
        Icon::NewPage | Icon::New => {
            closed(&[(3.0, 1.5), (10.0, 1.5), (13.0, 4.5), (13.0, 14.5), (3.0, 14.5)], s);
            line((8.0, 7.0), (8.0, 12.0), blue);
            line((5.5, 9.5), (10.5, 9.5), blue);
        }
        Icon::BackgroundPage => {
            rect_f(5.0, 4.0, 9.0, 11.0, Color32::from_gray(200));
            p.rect_filled(Rect::from_min_max(at(2.0, 1.5), at(11.0, 12.5)), 0.0, PAPER);
            rect_s(2.0, 1.5, 9.0, 11.0, s);
        }
        Icon::TextBox => {
            p.add(Shape::dashed_line(
                &[at(1.5, 3.0), at(14.5, 3.0), at(14.5, 13.0), at(1.5, 13.0), at(1.5, 3.0)],
                Stroke::new(w * 0.8, INK),
                2.0 * k,
                1.5 * k,
            ));
            text(8.0, 8.0, "A", 8.0, BLUE);
        }
        Icon::Container => {
            rect_s(1.5, 2.0, 13.0, 12.0, s);
            rect_f(1.5, 2.0, 13.0, 3.0, BLUE);
            rect_s(4.0, 8.0, 3.0, 3.0, s);
            rect_s(9.0, 8.0, 3.0, 3.0, s);
        }
        Icon::Callout => {
            closed(&[(1.5, 2.0), (14.5, 2.0), (14.5, 10.0), (7.0, 10.0), (3.5, 14.0), (4.5, 10.0), (1.5, 10.0)], s);
            line((4.0, 5.0), (12.0, 5.0), blue);
            line((4.0, 7.5), (10.0, 7.5), blue);
        }
        Icon::TitleBlock => {
            rect_s(1.5, 3.0, 13.0, 10.0, s);
            line((1.5, 7.0), (14.5, 7.0), s);
            line((7.0, 7.0), (7.0, 13.0), s);
            line((3.0, 5.0), (12.0, 5.0), blue);
        }
        Icon::Picture | Icon::ChangePicture => {
            rect_s(1.5, 2.5, 13.0, 11.0, s);
            fill(&[(3.0, 12.0), (7.0, 7.0), (10.0, 10.5)], BLUE);
            fill(&[(8.0, 12.0), (11.0, 8.5), (13.5, 12.0)], BLUE);
            dot(11.0, 5.5, 1.3, INK);
            if icon == Icon::ChangePicture {
                p.circle_filled(at(13.0, 13.0), 3.0 * k, PAPER);
                circle(13.0, 13.0, 2.2, blue);
            }
        }
        Icon::PageSetup | Icon::PaperSize => {
            rect_s(3.0, 1.5, 10.0, 13.0, s);
            if icon == Icon::PageSetup {
                circle(8.0, 8.0, 2.5, blue);
                for (dx, dy) in [(0.0, -4.0), (0.0, 4.0), (-4.0, 0.0), (4.0, 0.0)] {
                    line((8.0 + dx * 0.6, 8.0 + dy * 0.6), (8.0 + dx * 0.95, 8.0 + dy * 0.95), blue);
                }
            } else {
                line((5.0, 12.0), (11.0, 4.0), blue);
                fill(&[(11.0, 4.0), (9.0, 4.3), (10.6, 6.0)], BLUE);
            }
        }
        Icon::Orientation => {
            rect_s(1.5, 4.0, 13.0, 9.0, s);
            rect_s(4.0, 1.5, 5.0, 7.0, blue);
        }
        Icon::AutoSize => {
            rect_s(1.5, 1.5, 7.0, 9.0, s);
            p.add(Shape::dashed_line(&[at(8.5, 1.5), at(14.5, 1.5), at(14.5, 10.5), at(8.5, 10.5)], Stroke::new(w * 0.8, BLUE), 2.0 * k, 1.5 * k));
            line((4.0, 13.5), (13.0, 13.5), blue);
        }
        Icon::LineJumps => {
            line((1.5, 10.0), (6.0, 10.0), s);
            let pts: Vec<(f32, f32)> = (0..=8)
                .map(|i| {
                    let a = std::f32::consts::PI * (1.0 - i as f32 / 8.0);
                    (8.0 + 2.0 * a.cos(), 10.0 - 2.0 * a.sin())
                })
                .collect();
            poly(&pts, s);
            line((10.0, 10.0), (14.5, 10.0), s);
            line((8.0, 2.0), (8.0, 14.0), blue);
        }
        Icon::Theme => {
            rect_f(2.0, 2.0, 5.5, 5.5, BLUE);
            rect_f(8.5, 2.0, 5.5, 5.5, Color32::from_rgb(237, 125, 49));
            rect_f(2.0, 8.5, 5.5, 5.5, Color32::from_rgb(112, 173, 71));
            rect_f(8.5, 8.5, 5.5, 5.5, Color32::from_rgb(255, 192, 0));
        }
        Icon::Straight => {
            line((2.0, 13.0), (13.0, 3.0), s);
            fill(&[(14.0, 2.0), (10.5, 3.2), (12.8, 5.5)], INK);
        }
        Icon::Elbow => {
            poly(&[(2.0, 13.0), (8.0, 13.0), (8.0, 3.0), (12.5, 3.0)], s);
            fill(&[(14.5, 3.0), (12.0, 1.6), (12.0, 4.4)], INK);
        }
        Icon::Dynamic => {
            rect_f(6.0, 6.0, 4.0, 4.0, Color32::from_gray(190));
            poly(&[(2.0, 13.0), (4.0, 13.0), (4.0, 3.0), (12.5, 3.0)], s);
            fill(&[(14.5, 3.0), (12.0, 1.6), (12.0, 4.4)], INK);
        }
        Icon::LineType => {
            line((1.5, 4.0), (14.5, 4.0), Stroke::new(w * 1.6, INK));
            p.add(Shape::dashed_line(&[at(1.5, 8.0), at(14.5, 8.0)], s, 2.0 * k, 1.5 * k));
            line((1.5, 12.0), (14.5, 12.0), s);
            line((6.0, 14.0), (7.5, 10.0), s);
            line((8.0, 14.0), (9.5, 10.0), s);
        }
        Icon::StreamMaterial => {
            let mat = Color32::from_rgb(0x1D, 0x4F, 0x91);
            line((1.5, 8.0), (12.0, 8.0), Stroke::new(w * 1.8, mat));
            fill(&[(14.8, 8.0), (10.8, 5.4), (10.8, 10.6)], mat);
        }
        Icon::StreamEnergy => {
            let en = Color32::from_rgb(0xB4, 0x23, 0x18);
            p.add(Shape::dashed_line(&[at(1.5, 8.0), at(11.8, 8.0)], Stroke::new(w * 1.5, en), 2.4 * k, 1.6 * k));
            fill(&[(14.8, 8.0), (10.8, 5.4), (10.8, 10.6)], en);
        }
        Icon::StreamSignal => {
            let sig = Color32::from_rgb(0x6B, 0x3F, 0xA0);
            p.add(Shape::dotted_line(&[at(1.5, 8.0), at(11.5, 8.0)], sig, 2.0 * k, 0.9 * k));
            fill(&[(14.8, 8.0), (10.8, 5.6), (10.8, 10.4)], sig);
        }
        Icon::LineProcess => {
            line((1.5, 8.0), (12.0, 8.0), Stroke::new(w * 1.8, INK));
            fill(&[(14.8, 8.0), (10.8, 5.5), (10.8, 10.5)], INK);
        }
        Icon::LineInstrument => {
            p.add(Shape::dashed_line(&[at(1.5, 8.0), at(14.5, 8.0)], s, 2.4 * k, 1.6 * k));
        }
        Icon::LinePneumatic => {
            line((1.5, 8.0), (14.5, 8.0), s);
            line((6.0, 10.5), (7.5, 5.5), s);
            line((8.5, 10.5), (10.0, 5.5), s);
        }
        Icon::LineElectrical => {
            p.add(Shape::dashed_line(&[at(1.5, 8.0), at(14.5, 8.0)], s, 2.2 * k, 1.4 * k));
            line((5.0, 10.5), (6.5, 5.5), s);
            line((7.5, 10.5), (9.0, 5.5), s);
            line((10.0, 10.5), (11.5, 5.5), s);
        }
        Icon::Rulers => {
            closed(&[(1.5, 1.5), (14.5, 1.5), (14.5, 5.0), (5.0, 5.0), (5.0, 14.5), (1.5, 14.5)], s);
            for x in [7.0, 10.0, 13.0] {
                line((x, 1.5), (x, 3.5), blue);
            }
            for y in [7.0, 10.0, 13.0] {
                line((1.5, y), (3.5, y), blue);
            }
        }
        Icon::Grid => {
            for v in [2.0, 6.0, 10.0, 14.0] {
                line((v, 2.0), (v, 14.0), Stroke::new(w * 0.7, INK));
                line((2.0, v), (14.0, v), Stroke::new(w * 0.7, INK));
            }
        }
        Icon::Guides => {
            rect_s(2.0, 2.0, 12.0, 12.0, Stroke::new(w * 0.7, INK));
            p.add(Shape::dashed_line(&[at(9.0, 0.5), at(9.0, 15.5)], blue, 2.0 * k, 1.5 * k));
            p.add(Shape::dashed_line(&[at(0.5, 6.0), at(15.5, 6.0)], blue, 2.0 * k, 1.5 * k));
        }
        Icon::PageBreaks => {
            rect_s(2.0, 1.5, 12.0, 13.0, s);
            p.add(Shape::dashed_line(&[at(2.0, 8.0), at(14.0, 8.0)], blue, 2.0 * k, 1.5 * k));
        }
        Icon::DynamicGrid => {
            rect_s(2.0, 3.0, 4.0, 4.0, s);
            rect_s(10.0, 9.0, 4.0, 4.0, s);
            line((1.0, 5.0), (15.0, 5.0), Stroke::new(w * 0.8, Color32::from_rgb(214, 40, 160)));
            line((12.0, 1.0), (12.0, 15.0), Stroke::new(w * 0.8, Color32::from_rgb(214, 40, 160)));
        }
        Icon::ShapesWindow => {
            rect_s(1.5, 1.5, 13.0, 13.0, s);
            line((6.0, 1.5), (6.0, 14.5), s);
            rect_f(2.5, 3.0, 2.5, 2.0, BLUE);
            rect_f(2.5, 7.0, 2.5, 2.0, BLUE);
        }
        Icon::TaskPanes => {
            rect_s(1.5, 1.5, 13.0, 13.0, s);
            line((10.0, 1.5), (10.0, 14.5), s);
            line((11.0, 4.0), (13.5, 4.0), blue);
            line((11.0, 7.0), (13.5, 7.0), blue);
        }
        Icon::PanZoom => {
            rect_s(1.5, 1.5, 13.0, 13.0, s);
            rect_s(5.0, 5.0, 6.0, 5.0, Stroke::new(w, Color32::from_rgb(200, 40, 40)));
        }
        Icon::ShapeData => {
            rect_s(1.5, 2.0, 13.0, 12.0, s);
            for y in [5.5, 8.5, 11.5] {
                line((3.0, y), (6.0, y), s);
                line((7.5, y), (13.0, y), blue);
            }
        }
        Icon::ZoomIn | Icon::ZoomOut => {
            circle(6.5, 6.5, 4.5, s);
            line((10.0, 10.0), (14.5, 14.5), Stroke::new(w * 1.4, INK));
            line((4.5, 6.5), (8.5, 6.5), blue);
            if icon == Icon::ZoomIn {
                line((6.5, 4.5), (6.5, 8.5), blue);
            }
        }
        Icon::Zoom100 => {
            text(8.0, 8.0, "1:1", 7.5, INK);
            rect_s(1.5, 3.0, 13.0, 10.0, Stroke::new(w * 0.7, BLUE));
        }
        Icon::FitPage => {
            rect_s(4.0, 3.5, 8.0, 9.0, s);
            for (a, b, c) in [((1.0, 1.0), (3.0, 1.0), (1.0, 3.0)), ((15.0, 15.0), (13.0, 15.0), (15.0, 13.0))] {
                poly(&[b, a, c], blue);
            }
            poly(&[(13.0, 1.0), (15.0, 1.0), (15.0, 3.0)], blue);
            poly(&[(1.0, 13.0), (1.0, 15.0), (3.0, 15.0)], blue);
        }
        Icon::Report => {
            rect_s(2.5, 1.5, 11.0, 13.0, s);
            rect_f(4.5, 9.0, 2.0, 4.0, BLUE);
            rect_f(7.5, 6.0, 2.0, 7.0, BLUE);
            rect_f(10.5, 4.0, 1.5, 9.0, BLUE);
        }
        Icon::Presentation => {
            rect_s(1.5, 2.5, 13.0, 9.0, s);
            line((8.0, 11.5), (8.0, 14.0), s);
            line((5.0, 14.5), (11.0, 14.5), s);
            fill(&[(6.5, 4.5), (6.5, 9.5), (10.5, 7.0)], BLUE);
        }
        Icon::Print => {
            rect_s(4.0, 1.5, 8.0, 4.0, s);
            rect_s(1.5, 5.5, 13.0, 6.0, s);
            rect_s(4.0, 9.5, 8.0, 5.0, blue);
        }
        Icon::Export => {
            rect_s(2.0, 4.0, 9.0, 10.5, s);
            line((7.0, 9.0), (14.5, 1.5), blue);
            poly(&[(10.0, 1.5), (14.5, 1.5), (14.5, 6.0)], blue);
        }
        Icon::Info => {
            circle(8.0, 8.0, 6.5, s);
            dot(8.0, 4.8, 1.0, BLUE);
            line((8.0, 7.0), (8.0, 12.0), Stroke::new(w * 1.4, BLUE));
        }
        Icon::Open => {
            poly(&[(1.5, 13.5), (1.5, 3.0), (6.0, 3.0), (7.5, 5.0), (13.0, 5.0), (13.0, 7.0)], s);
            closed(&[(1.5, 13.5), (4.0, 7.0), (15.0, 7.0), (12.5, 13.5)], blue);
        }
        Icon::Close => {
            line((3.5, 3.5), (12.5, 12.5), s);
            line((12.5, 3.5), (3.5, 12.5), s);
        }
        Icon::Options => {
            circle(8.0, 8.0, 3.0, s);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                line((8.0 + 4.0 * a.cos(), 8.0 + 4.0 * a.sin()), (8.0 + 6.0 * a.cos(), 8.0 + 6.0 * a.sin()), blue);
            }
        }
        Icon::Back => {
            circle(8.0, 8.0, 6.5, s);
            line((4.5, 8.0), (11.5, 8.0), s);
            poly(&[(7.5, 4.5), (4.5, 8.0), (7.5, 11.5)], s);
        }
        Icon::Snap => {
            for x in [3.0, 8.0, 13.0] {
                for y in [3.0, 8.0, 13.0] {
                    dot(x, y, 0.9, INK);
                }
            }
            rect_f(6.0, 6.0, 7.0, 7.0, BLUE);
        }
        Icon::Pin => {
            line((8.0, 9.0), (8.0, 15.0), s);
            rect_s(5.0, 2.0, 6.0, 5.0, s);
            line((3.5, 9.0), (12.5, 9.0), s);
        }
        Icon::FitContents => {
            rect_s(1.5, 1.5, 13.0, 13.0, s);
            rect_f(1.5, 1.5, 13.0, 2.5, BLUE);
            rect_s(5.0, 7.0, 6.0, 5.0, s);
        }
        Icon::Minimise => {
            poly(&[(8.0, 3.5), (3.5, 8.0), (8.0, 12.5)], s);
            poly(&[(12.5, 3.5), (8.0, 8.0), (12.5, 12.5)], s);
        }
        Icon::Expand => {
            poly(&[(3.5, 3.5), (8.0, 8.0), (3.5, 12.5)], s);
            poly(&[(8.0, 3.5), (12.5, 8.0), (8.0, 12.5)], s);
        }
        Icon::Unpin => {
            line((1.0, 8.0), (7.0, 8.0), s);
            rect_s(9.0, 5.0, 5.0, 6.0, s);
            line((7.0, 3.5), (7.0, 12.5), s);
        }
        Icon::Check => {
            circle(8.0, 8.0, 6.5, s);
            poly(&[(4.5, 8.5), (7.0, 11.0), (11.5, 5.0)], blue);
        }
        Icon::Play => {
            fill(&[(4.5, 2.5), (13.0, 8.0), (4.5, 13.5)], BLUE);
        }
        Icon::Table => {
            rect_s(1.5, 2.5, 13.0, 11.0, s);
            line((1.5, 6.0), (14.5, 6.0), s);
            line((1.5, 9.5), (14.5, 9.5), s);
            line((6.0, 2.5), (6.0, 13.5), s);
            rect_f(1.5, 2.5, 13.0, 3.5, Color32::from_rgb(200, 215, 235));
        }
        Icon::Flask => {
            closed(&[(6.0, 2.0), (10.0, 2.0), (10.0, 6.5), (14.0, 13.5), (2.0, 13.5), (6.0, 6.5)], s);
            line((5.0, 2.0), (11.0, 2.0), s);
            fill(&[(4.5, 10.5), (11.5, 10.5), (13.0, 13.0), (3.0, 13.0)], BLUE);
        }
        Icon::Crosshair => {
            line((8.0, 1.5), (8.0, 14.5), s);
            line((1.5, 8.0), (14.5, 8.0), s);
            circle(8.0, 8.0, 3.0, blue);
        }
    }
}

/// The small dropdown chevron drawn in a button's lower-right corner.
pub fn chevron(p: &Painter, at: Pos2, size: f32, ink: Color32) {
    let h = size * 0.5;
    p.add(Shape::convex_polygon(
        vec![pos2(at.x - h, at.y - h * 0.5), pos2(at.x + h, at.y - h * 0.5), pos2(at.x, at.y + h * 0.5)],
        ink,
        Stroke::NONE,
    ));
}
