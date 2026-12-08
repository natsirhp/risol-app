//! How a process block looks: its state (solved, ready, under-specified ...), the colours of each state, the subtle
//! two-stop shading of the body, the status badge and the port markers. Pure data and maths, no GUI crate: the egui
//! front end only draws what is decided here.
//!
//! Colours are RiSol's palette (spec 10.5); the symbols are RiSol's own artwork (spec 10.12), each with one
//! fillable `id="body"` element that this module fills.

use crate::check::{Issue, Severity};
use crate::flowsheet::{block_badge, Badge, ResultsFile};
use crate::geometry::{Point, Vec2};
use crate::model::{Color, Connector, Document, ItemId, Page, Shape};
use crate::process::{PortKind, StreamRole};
use std::collections::HashSet;

/// Accessibility colour schemes (R22).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ColorScheme {
    #[default]
    Standard,
    ColorBlind,
    Monochrome,
}

impl ColorScheme {
    pub const ALL: [ColorScheme; 3] = [ColorScheme::Standard, ColorScheme::ColorBlind, ColorScheme::Monochrome];

    pub fn label(self) -> &'static str {
        match self {
            ColorScheme::Standard => "Standard",
            ColorScheme::ColorBlind => "Colour-blind",
            ColorScheme::Monochrome => "Monochrome",
        }
    }
}

/// The state of a block on the drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlockState {
    /// Calculated without problems.
    Solved,
    /// Fully specified, not calculated yet.
    Ready,
    /// Something is missing or wrong in the data (the flowsheet check found an error on the block).
    Spec,
    /// Calculated with warnings (approximate).
    Approx,
    /// The calculation failed.
    Failed,
    /// Calculated, but no flow enters the block.
    ZeroFlow,
}

impl BlockState {
    pub const ALL: [BlockState; 6] = [BlockState::Solved, BlockState::Ready, BlockState::Spec, BlockState::Approx, BlockState::Failed, BlockState::ZeroFlow];

    pub fn label(&self) -> &'static str {
        match self {
            BlockState::Solved => "Solved",
            BlockState::Ready => "Ready to run",
            BlockState::Spec => "Needs data",
            BlockState::Approx => "Approximate",
            BlockState::Failed => "Failed",
            BlockState::ZeroFlow => "No flow",
        }
    }

    /// Outline colour (spec 10.5).
    pub fn outline(&self) -> Color {
        match self {
            BlockState::Solved => Color::rgb(0x1F, 0x6F, 0x43),
            BlockState::Ready => Color::rgb(0x1D, 0x4F, 0x91),
            BlockState::Spec => Color::rgb(0xB4, 0x23, 0x18),
            BlockState::Approx => Color::rgb(0xB5, 0x47, 0x08),
            BlockState::Failed => Color::rgb(0x7A, 0x2E, 0x8E),
            BlockState::ZeroFlow => Color::rgb(0x8A, 0x94, 0xA3),
        }
    }

    /// Body fill colour (spec 10.5).
    pub fn fill(&self) -> Color {
        match self {
            BlockState::Solved => Color::rgb(0xE7, 0xF4, 0xEC),
            BlockState::Ready => Color::rgb(0xE8, 0xEF, 0xF9),
            BlockState::Spec => Color::rgb(0xFB, 0xEA, 0xEA),
            BlockState::Approx => Color::rgb(0xFE, 0xF4, 0xE6),
            BlockState::Failed => Color::rgb(0xF4, 0xEA, 0xF7),
            BlockState::ZeroFlow => Color::rgb(0xFF, 0xFF, 0xFF),
        }
    }

    pub fn outline_for(&self, scheme: ColorScheme) -> Color {
        match scheme {
            ColorScheme::Standard => self.outline(),
            ColorScheme::ColorBlind => match self {
                // Okabe-Ito high-contrast palette
                BlockState::Solved => Color::rgb(0x00, 0x72, 0xB2),
                BlockState::Ready => Color::rgb(0x56, 0xB4, 0xE9),
                BlockState::Spec => Color::rgb(0xD5, 0x5E, 0x00),
                BlockState::Approx => Color::rgb(0xE6, 0x9F, 0x00),
                BlockState::Failed => Color::rgb(0xCC, 0x79, 0xA7),
                BlockState::ZeroFlow => Color::rgb(0x7F, 0x7F, 0x7F),
            },
            ColorScheme::Monochrome => match self {
                BlockState::Solved => Color::rgb(0x1E, 0x1E, 0x1E),
                BlockState::Ready => Color::rgb(0x45, 0x45, 0x45),
                BlockState::Spec => Color::rgb(0x00, 0x00, 0x00),
                BlockState::Approx => Color::rgb(0x59, 0x59, 0x59),
                BlockState::Failed => Color::rgb(0x11, 0x11, 0x11),
                BlockState::ZeroFlow => Color::rgb(0x88, 0x88, 0x88),
            },
        }
    }

    pub fn fill_for(&self, scheme: ColorScheme) -> Color {
        match scheme {
            ColorScheme::Standard => self.fill(),
            ColorScheme::ColorBlind => match self {
                BlockState::Solved => Color::rgb(0xE6, 0xF2, 0xFA),
                BlockState::Ready => Color::rgb(0xEE, 0xF7, 0xFC),
                BlockState::Spec => Color::rgb(0xFC, 0xEE, 0xE6),
                BlockState::Approx => Color::rgb(0xFE, 0xF6, 0xE6),
                BlockState::Failed => Color::rgb(0xFA, 0xEE, 0xF5),
                BlockState::ZeroFlow => Color::rgb(0xFF, 0xFF, 0xFF),
            },
            ColorScheme::Monochrome => match self {
                BlockState::Solved => Color::rgb(0xF0, 0xF0, 0xF0),
                BlockState::Ready => Color::rgb(0xF6, 0xF6, 0xF6),
                BlockState::Spec => Color::rgb(0xE4, 0xE4, 0xE4),
                BlockState::Approx => Color::rgb(0xEC, 0xEC, 0xEC),
                BlockState::Failed => Color::rgb(0xDC, 0xDC, 0xDC),
                BlockState::ZeroFlow => Color::rgb(0xFF, 0xFF, 0xFF),
            },
        }
    }

    /// The glyph on the badge. Every glyph differs in shape, so a black-and-white print still tells the states apart.
    pub fn glyph(&self) -> &'static str {
        match self {
            BlockState::Solved => "\u{2714}",
            BlockState::Ready => "\u{25cb}",
            BlockState::Spec => "!",
            BlockState::Approx => "~",
            BlockState::Failed => "\u{2716}",
            BlockState::ZeroFlow => "0",
        }
    }
}

/// How block bodies are filled (View > Block style).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BlockStyle {
    /// A subtle two-stop vertical shading of the state colour (the default).
    #[default]
    Shaded,
    /// One flat colour.
    Flat,
}

impl BlockStyle {
    pub fn label(&self) -> &'static str {
        match self {
            BlockStyle::Shaded => "Shaded",
            BlockStyle::Flat => "Flat",
        }
    }
}

/// The fill of a block body: one colour, or a vertical two-stop gradient (top, bottom).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BodyFill {
    pub top: Color,
    pub bottom: Option<Color>,
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    Color::rgb(m(a.r, b.r), m(a.g, b.g), m(a.b, b.b))
}

impl BodyFill {
    /// The fill of a block in `state`: flat = the state fill; shaded = lighter at the top and a touch
    /// towards the outline colour at the bottom (the change stays small so the state colour is still read at a glance).
    pub fn for_state(state: BlockState, style: BlockStyle) -> BodyFill {
        Self::for_state_scheme(state, style, ColorScheme::Standard)
    }

    pub fn for_state_scheme(state: BlockState, style: BlockStyle, scheme: ColorScheme) -> BodyFill {
        let fill = state.fill_for(scheme);
        let outline = state.outline_for(scheme);
        match style {
            BlockStyle::Flat => BodyFill { top: fill, bottom: None },
            BlockStyle::Shaded => BodyFill { top: mix(fill, Color::WHITE, 0.55), bottom: Some(mix(fill, outline, 0.16)) },
        }
    }

    /// The white body of a block drawn without state colours.
    pub fn plain() -> BodyFill {
        BodyFill { top: Color::WHITE, bottom: None }
    }
}

/// Fill the element with `id="body"` of an SVG fragment: its `fill="none"` becomes the colour or a gradient;
/// nothing else is touched. A fragment without a body element is returned unchanged.
pub fn fill_body(svg: &str, fill: &BodyFill) -> String {
    let Some(id_at) = svg.find("id=\"body\"") else { return svg.to_string() };
    let Some(tag_start) = svg[..id_at].rfind('<') else { return svg.to_string() };
    let Some(rel_end) = svg[id_at..].find('>') else { return svg.to_string() };
    let tag_end = id_at + rel_end;
    let tag = &svg[tag_start..tag_end];
    let paint = match fill.bottom {
        Some(_) => "fill=\"url(#rsBodyShade)\"".to_string(),
        None => format!("fill=\"{}\"", fill.top.to_hex()),
    };
    let new_tag = if tag.contains("fill=\"none\"") { tag.replacen("fill=\"none\"", &paint, 1) } else { format!("{tag} {paint}") };
    let defs = match fill.bottom {
        Some(b) => format!(
            "<defs><linearGradient id=\"rsBodyShade\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0\" stop-color=\"{}\"/><stop offset=\"1\" stop-color=\"{}\"/></linearGradient></defs>",
            fill.top.to_hex(),
            b.to_hex()
        ),
        None => String::new(),
    };
    format!("{defs}{}{}{}", &svg[..tag_start], new_tag, &svg[tag_end..])
}

// ----------------------------------------------------------------------
// State of a block
// ----------------------------------------------------------------------

/// The ids of the shapes the flowsheet check found an error on.
pub fn error_targets(issues: &[Issue]) -> HashSet<ItemId> {
    issues.iter().filter(|i| i.severity == Severity::Error).map(|i| i.target).collect()
}

/// The state of `shape`, or `None` when it is not a block (no unit operation).
///
/// Order: an error from the flowsheet check on the block gives `Spec`; a result for the block decides next
/// (no flow into it: `ZeroFlow`; OK: `Solved`; warning: `Approx`; error: `Failed`); without a result the block is `Ready`.
pub fn block_state(doc: &Document, page: &Page, shape: &Shape, errors: &HashSet<ItemId>) -> Option<BlockState> {
    shape.unit_op.as_ref()?;
    if errors.contains(&shape.id) {
        return Some(BlockState::Spec);
    }
    let results = doc.results.as_ref();
    let Some(r) = results.and_then(|r| r.blocks.get(&crate::flowsheet::id_text(shape.id))) else { return Some(BlockState::Ready) };
    if inlet_flow_is_zero(page, shape, results) {
        return Some(BlockState::ZeroFlow);
    }
    Some(match block_badge(r) {
        Badge::Ok => BlockState::Solved,
        Badge::Warning => BlockState::Approx,
        Badge::Error => BlockState::Failed,
    })
}

/// D10: Whether a material stream is completely specified pre-solve (`true` -> green, `false` -> red).
pub fn stream_is_specified(conn: &Connector, errors: &HashSet<ItemId>) -> bool {
    let Some(st) = conn.stream.as_ref().filter(|s| s.role == StreamRole::Material) else {
        return false;
    };
    if errors.contains(&conn.id) {
        return false;
    }
    if let Some(src_id) = conn.start.attached_shape() {
        return !errors.contains(&src_id);
    }
    let sp = &st.specs;
    let has_comp = !sp.component_flows.is_empty()
        || (!sp.composition.is_empty() && (sp.composition_sum() - 1.0).abs() <= 1e-4);
    sp.intensive_spec_count() >= 2 && sp.has_flow_spec() && has_comp
}

/// Does the block have inlet streams with results, all of them with zero molar flow?
fn inlet_flow_is_zero(page: &Page, shape: &Shape, results: Option<&ResultsFile>) -> bool {
    let Some(res) = results else { return false };
    let mut seen = false;
    for c in &page.connectors {
        if c.end.attached_shape() != Some(shape.id) || c.stream.is_none() {
            continue;
        }
        if let Some(sr) = res.streams.get(&crate::flowsheet::id_text(c.id)) {
            match sr.flow_molar {
                Some(f) if f.abs() <= 1e-12 => seen = true,
                Some(_) => return false,
                None => {}
            }
        }
    }
    seen
}

// ----------------------------------------------------------------------
// Badge, port markers, ports
// ----------------------------------------------------------------------

/// Radius of the state badge in screen pixels at any zoom.
pub const BADGE_RADIUS_PX: f32 = 6.0;

/// The badge centre in page units: (w + 2, -2) in symbol units, mapped to the shape box (`view_box` = the symbol's w x h).
pub fn badge_center(shape_center: Point, size: Vec2, view_box: [f32; 2]) -> Point {
    let sx = size.x / view_box[0].max(1e-3);
    let sy = size.y / view_box[1].max(1e-3);
    Point::new(shape_center.x + size.x * 0.5 + 2.0 * sx, shape_center.y - size.y * 0.5 - 2.0 * sy)
}

/// How a port is marked on hover and on selection (spec 10.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortMarker {
    /// Filled square, material (blue).
    FilledSquare,
    /// Open square with a small "Q", energy (red).
    OpenSquareQ,
    /// Open circle, signal (grey-blue).
    OpenCircle,
}

pub const PORT_MARKER_SIZE_PX: f32 = 5.0;

pub fn port_marker(kind: PortKind) -> (PortMarker, Color) {
    match kind {
        PortKind::Material | PortKind::Any => (PortMarker::FilledSquare, Color::rgb(0x1D, 0x4F, 0x91)),
        PortKind::Energy => (PortMarker::OpenSquareQ, Color::rgb(0xB4, 0x23, 0x18)),
        PortKind::Signal => (PortMarker::OpenCircle, Color::rgb(0x5B, 0x6B, 0x7F)),
    }
}

/// The indices of the connection points of `shape` that have a stream or line attached.
pub fn connected_ports(page: &Page, shape: ItemId) -> HashSet<usize> {
    let mut out = HashSet::new();
    for c in &page.connectors {
        for ep in [&c.start, &c.end] {
            if let crate::model::Endpoint::Attached { shape: sh, point } = ep {
                if *sh == shape {
                    out.insert(*point);
                }
            }
        }
    }
    out
}

/// The catalogue port a port id belongs to: slots of a multi port are called `inlet.2`, `feed.1`, ...
pub fn catalog_port(id: &str) -> &str {
    id.split('.').next().unwrap_or(id)
}

/// The slot number of a port id (`inlet.2` -> 2; a plain id is slot 1).
pub fn slot_number(id: &str) -> u32 {
    id.split_once('.').and_then(|(_, n)| n.parse().ok()).unwrap_or(1)
}

/// Is the port one of several slots of a multi port (`feed.2`)?
pub fn is_slot(id: &str) -> bool {
    id.contains('.')
}

/// Text before the slot number of a label and the stage-parameter name a column slot uses: `feed.2` -> `feed_stage.2`,
/// `side_draw.1` -> `draw_stage.1`. `None` for any other port.
pub fn column_stage_param(port_id: &str) -> Option<(String, char)> {
    let (base, n) = port_id.split_once('.')?;
    match base {
        "feed" => Some((format!("feed_stage.{n}"), 'F')),
        "side_draw" => Some((format!("draw_stage.{n}"), 'D')),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flowsheet::{BlockResult, ResultsFile, ResultStatus};
    use crate::process::{UnitOp, UnitOpKind};

    #[test]
    fn colour_table_matches_the_palette() {
        let t = |s: BlockState| (s.outline().to_hex().to_uppercase(), s.fill().to_hex().to_uppercase());
        assert_eq!(t(BlockState::Solved), ("#1F6F43".into(), "#E7F4EC".into()));
        assert_eq!(t(BlockState::Ready), ("#1D4F91".into(), "#E8EFF9".into()));
        assert_eq!(t(BlockState::Spec), ("#B42318".into(), "#FBEAEA".into()));
        assert_eq!(t(BlockState::Approx), ("#B54708".into(), "#FEF4E6".into()));
        assert_eq!(t(BlockState::Failed), ("#7A2E8E".into(), "#F4EAF7".into()));
        assert_eq!(t(BlockState::ZeroFlow), ("#8A94A3".into(), "#FFFFFF".into()));
        let glyphs: HashSet<_> = BlockState::ALL.iter().map(|s| s.glyph()).collect();
        assert_eq!(glyphs.len(), 6, "every state has its own glyph");
    }

    #[test]
    fn fill_edit_changes_only_the_body_element() {
        let svg = "<path id=\"body\" d=\"M0 0 H10\" fill=\"none\" stroke=\"currentColor\"/><g fill=\"none\"><path d=\"M1 1\" fill=\"none\"/></g>";
        let flat = fill_body(svg, &BodyFill { top: Color::rgb(0xE7, 0xF4, 0xEC), bottom: None });
        assert!(flat.contains("id=\"body\" d=\"M0 0 H10\" fill=\"#e7f4ec\"") || flat.contains("fill=\"#E7F4EC\""), "{flat}");
        assert!(flat.ends_with("<g fill=\"none\"><path d=\"M1 1\" fill=\"none\"/></g>"), "the details keep fill=none: {flat}");
        assert_eq!(flat.matches("fill=\"none\"").count(), 2);
        let shaded = fill_body(svg, &BodyFill::for_state(BlockState::Ready, BlockStyle::Shaded));
        assert!(shaded.starts_with("<defs><linearGradient id=\"rsBodyShade\""));
        assert!(shaded.contains("fill=\"url(#rsBodyShade)\""));
        assert_eq!(fill_body("<path d=\"M0 0\"/>", &BodyFill::plain()), "<path d=\"M0 0\"/>", "no body element: unchanged");
    }

    #[test]
    fn shading_is_subtle_and_stays_near_the_state_colour() {
        for s in BlockState::ALL {
            let f = BodyFill::for_state(s, BlockStyle::Shaded);
            let b = f.bottom.unwrap();
            let d = |x: Color, y: Color| (x.r as i32 - y.r as i32).abs().max((x.g as i32 - y.g as i32).abs()).max((x.b as i32 - y.b as i32).abs());
            assert!(d(f.top, s.fill()) < 140 && d(b, s.fill()) < 60, "{s:?}: top {:?} bottom {:?}", f.top, b);
            assert_ne!(f.top, b);
        }
        assert_eq!(BodyFill::for_state(BlockState::Solved, BlockStyle::Flat), BodyFill { top: BlockState::Solved.fill(), bottom: None });
    }

    fn block_doc(status: Option<&str>) -> (Document, ItemId) {
        let mut doc = Document::new();
        let id = doc.alloc_id();
        let mut s = Shape::new(id, crate::model::ShapeKind::Rectangle, Point::new(0.0, 0.0));
        s.unit_op = Some(UnitOp::new(UnitOpKind::Heater));
        doc.pages[0].shapes.push(s);
        if let Some(st) = status {
            let mut r = ResultsFile::new(ResultStatus::Converged);
            r.blocks.insert(crate::flowsheet::id_text(id), BlockResult { status: Some(st.into()), ..Default::default() });
            doc.results = Some(r);
        }
        (doc, id)
    }

    #[test]
    fn every_state_is_reached() {
        let none = HashSet::new();
        for (status, want) in [(None, BlockState::Ready), (Some("solved"), BlockState::Solved), (Some("warning"), BlockState::Approx), (Some("failed"), BlockState::Failed)] {
            let (doc, id) = block_doc(status);
            let s = doc.pages[0].shape(id).unwrap();
            assert_eq!(block_state(&doc, &doc.pages[0], s, &none), Some(want), "{status:?}");
        }
        // a check error wins over a result
        let (doc, id) = block_doc(Some("solved"));
        let errs: HashSet<ItemId> = [id].into_iter().collect();
        assert_eq!(block_state(&doc, &doc.pages[0], doc.pages[0].shape(id).unwrap(), &errs), Some(BlockState::Spec));
        // a shape without a unit operation is not a block
        let mut doc2 = Document::new();
        let sid = doc2.alloc_id();
        doc2.pages[0].shapes.push(Shape::new(sid, crate::model::ShapeKind::Rectangle, Point::new(0.0, 0.0)));
        assert_eq!(block_state(&doc2, &doc2.pages[0], doc2.pages[0].shape(sid).unwrap(), &none), None);
    }

    #[test]
    fn zero_flow_in_gives_the_zero_flow_state() {
        use crate::flowsheet::StreamResult;
        use crate::model::{Connector, Endpoint, Routing};
        use crate::process::{Stream, StreamRole};
        let (mut doc, id) = block_doc(Some("solved"));
        let cid = doc.alloc_id();
        let mut c = Connector::new(cid, Endpoint::Free { at: Point::new(-50.0, 0.0) }, Endpoint::Attached { shape: id, point: 0 }, Routing::Straight);
        c.stream = Some(Stream::new(StreamRole::Material, "1".to_string()));
        doc.pages[0].connectors.push(c);
        doc.results.as_mut().unwrap().streams.insert(crate::flowsheet::id_text(cid), StreamResult { flow_molar: Some(0.0), ..Default::default() });
        assert_eq!(block_state(&doc, &doc.pages[0], doc.pages[0].shape(id).unwrap(), &HashSet::new()), Some(BlockState::ZeroFlow));
        doc.results.as_mut().unwrap().streams.get_mut(&crate::flowsheet::id_text(cid)).unwrap().flow_molar = Some(2.0);
        assert_eq!(block_state(&doc, &doc.pages[0], doc.pages[0].shape(id).unwrap(), &HashSet::new()), Some(BlockState::Solved));
    }

    #[test]
    fn badge_sits_at_w_plus_2_minus_2_of_the_symbol() {
        // a 60 x 30 symbol drawn at twice its size: 2 symbol units are 4 page units
        let c = badge_center(Point::new(100.0, 50.0), Vec2::new(120.0, 60.0), [60.0, 30.0]);
        assert_eq!((c.x, c.y), (100.0 + 60.0 + 4.0, 50.0 - 30.0 - 4.0));
    }

    #[test]
    fn port_ids_and_slots() {
        assert_eq!(catalog_port("inlet.2"), "inlet");
        assert_eq!(catalog_port("outlet"), "outlet");
        assert_eq!((slot_number("feed.3"), slot_number("overhead")), (3, 1));
        assert!(is_slot("feed.1") && !is_slot("feed"));
        assert_eq!(column_stage_param("feed.2"), Some(("feed_stage.2".into(), 'F')));
        assert_eq!(column_stage_param("side_draw.1"), Some(("draw_stage.1".into(), 'D')));
        assert_eq!(column_stage_param("overhead"), None);
        assert_eq!(port_marker(PortKind::Material).0, PortMarker::FilledSquare);
        assert_eq!(port_marker(PortKind::Energy).0, PortMarker::OpenSquareQ);
        assert_eq!(port_marker(PortKind::Signal).0, PortMarker::OpenCircle);
    }

    #[test]
    fn r23e_stream_is_specified_red_then_green() {
        use crate::model::{Endpoint, Routing};
        use crate::process::{Quantity, Stream};
        let mut c = Connector::new(ItemId(1), Endpoint::Free { at: Point::ZERO }, Endpoint::Free { at: Point::new(50.0, 0.0) }, Routing::Straight);
        let mut st = Stream::new(StreamRole::Material, "1");
        c.stream = Some(st.clone());
        assert!(!stream_is_specified(&c, &HashSet::new()));
        st.specs.temperature = Some(Quantity::new(30.0, "°C"));
        st.specs.pressure = Some(Quantity::new(10.0, "bar(a)"));
        st.specs.mass_flow = Some(Quantity::new(5000.0, "kg/h"));
        st.specs.set_fraction("methane", 0.5);
        st.specs.set_fraction("ethane", 0.5);
        c.stream = Some(st);
        assert!(stream_is_specified(&c, &HashSet::new()));
    }
}
