//! A small example process diagram shown on first start (and used by tests).

use crate::geometry::{Point, Vec2};
use crate::model::*;
use crate::process::{ColumnSettings, ColumnSpec, Component, PortInfo, Quantity, Stream, StreamRole, UnitOp, UnitOpKind, UnitParam};
use crate::stencil::StencilLibrary;

fn shape(doc: &mut Document, kind: ShapeKind, x: f32, y: f32, w: f32, h: f32, text: &str) -> ItemId {
    let id = doc.alloc_id();
    let mut s = Shape::new(id, kind, Point::new(x, y));
    s.size = Vec2::new(w, h);
    s.text = text.into();
    doc.pages[0].shapes.push(s);
    id
}

fn link(doc: &mut Document, a: ItemId, ap: usize, b: ItemId, bp: usize, routing: Routing) -> ItemId {
    let id = doc.alloc_id();
    let mut c = Connector::new(
        id,
        Endpoint::Attached { shape: a, point: ap },
        Endpoint::Attached { shape: b, point: bp },
        routing,
    );
    c.style.stroke_width = 2.0;
    doc.pages[0].connectors.push(c);
    id
}

fn style_of(doc: &mut Document, id: ItemId) -> &mut Style {
    &mut doc.pages[0].shape_mut(id).unwrap().style
}

/// "Unit 100" feed preheat example: equipment, process lines and a flow
/// control loop drawn with dashed signal lines.
pub fn example_document() -> Document {
    let mut doc = Document::new();
    doc.pages[0].name = "Process".into();

    let title = shape(&mut doc, ShapeKind::TextBox, 480.0, 50.0, 460.0, 36.0, "Unit 100 - Feed preheat (example)");
    style_of(&mut doc, title).font_size = 20.0;

    let tank = shape(&mut doc, ShapeKind::Rectangle, 120.0, 220.0, 110.0, 140.0, "T-101\nFeed tank");
    let pump = shape(&mut doc, ShapeKind::Ellipse, 300.0, 280.0, 80.0, 80.0, "P-101\nPump");
    let hx = shape(&mut doc, ShapeKind::RoundedRectangle, 480.0, 280.0, 130.0, 70.0, "E-101\nPreheater");
    let valve = shape(&mut doc, ShapeKind::Diamond, 660.0, 280.0, 70.0, 60.0, "FV-101");
    {
        let s = style_of(&mut doc, valve);
        s.fill = Color::rgb(255, 232, 204);
        s.stroke = Color::rgb(176, 96, 16);
        s.font_size = 11.0;
    }
    let reactor = shape(&mut doc, ShapeKind::RoundedRectangle, 850.0, 250.0, 110.0, 160.0, "R-101\nReactor");
    let product = shape(&mut doc, ShapeKind::Triangle, 850.0, 450.0, 100.0, 70.0, "\nProduct");
    {
        let s = style_of(&mut doc, product);
        s.fill = Color::rgb(220, 242, 220);
        s.stroke = Color::rgb(46, 125, 50);
    }
    let ft = shape(&mut doc, ShapeKind::Ellipse, 560.0, 150.0, 56.0, 56.0, "FT\n101");
    let fic = shape(&mut doc, ShapeKind::Ellipse, 660.0, 150.0, 56.0, 56.0, "FIC\n101");
    for id in [ft, fic] {
        let s = style_of(&mut doc, id);
        s.fill = Color::WHITE;
        s.stroke = Color::rgb(30, 30, 30);
        s.font_size = 11.0;
    }
    let note = shape(&mut doc, ShapeKind::TextBox, 320.0, 450.0, 300.0, 30.0, "Dashed lines are instrument signals");
    {
        let s = style_of(&mut doc, note);
        s.font_size = 12.0;
        s.text_color = Color::rgb(90, 96, 110);
    }

    link(&mut doc, tank, 1, pump, 3, Routing::Orthogonal);
    link(&mut doc, pump, 1, hx, 3, Routing::Straight);
    let feed = link(&mut doc, hx, 1, valve, 3, Routing::Straight);
    doc.pages[0].connector_mut(feed).unwrap().text = "Feed".into();
    link(&mut doc, valve, 1, reactor, 3, Routing::Orthogonal);
    link(&mut doc, reactor, 2, product, 0, Routing::Orthogonal);

    for (a, ap, b, bp) in [(ft, 1, fic, 3), (fic, 2, valve, 0)] {
        let id = link(&mut doc, a, ap, b, bp, Routing::Orthogonal);
        let c = doc.pages[0].connector_mut(id).unwrap();
        c.style.stroke_width = 1.2;
        c.style.line_style = LineStyle::Dashed;
        c.style.stroke = Color::rgb(80, 80, 90);
    }
    // Sensing line from the process line up to the transmitter.
    let id = doc.alloc_id();
    let mut sense = Connector::new(
        id,
        Endpoint::Free { at: Point::new(560.0, 280.0) },
        Endpoint::Attached { shape: ft, point: 2 },
        Routing::Straight,
    );
    sense.end_arrow = ArrowHead::None;
    sense.style.line_style = LineStyle::Dashed;
    sense.style.stroke_width = 1.2;
    sense.style.stroke = Color::rgb(80, 80, 90);
    doc.pages[0].connectors.push(sense);

    let p2 = doc.new_page("Page-2");
    doc.pages.push(p2);
    doc
}

/// The example document plus, when the stencil library has the symbols, a
/// "P&ID" page that redraws the same unit with ISA-style symbols and a
/// "PFD" page that is a checkable flowsheet (typed stencils, specs).
pub fn example_document_with(lib: &StencilLibrary) -> Document {
    let mut doc = example_document();
    if let Some(mut page) = pid_page(&mut doc, lib) {
        // A3 landscape sheet, arcs where lines cross.
        page.setup = PageSetup::paper("A3", Orientation::Landscape);
        page.setup.line_jumps = LineJumps::Arc;
        // Spread the drawing over the larger sheet (symbol sizes unchanged).
        let k = 1.4;
        for s in &mut page.shapes {
            s.center = Point::new(s.center.x * k + 10.0, s.center.y * k);
        }
        for c in &mut page.connectors {
            for ep in [&mut c.start, &mut c.end] {
                if let Endpoint::Free { at } = ep {
                    *at = Point::new(at.x * k + 10.0, at.y * k);
                }
            }
        }
        doc.pages.insert(1, page);
        // Border + title block on a background page behind the P&ID page only.
        let mut ed = crate::Editor::new(doc);
        ed.set_page(1);
        let (bg, tb) = ed.insert_title_block();
        let pid_uid = ed.doc.pages[1].uid;
        let bg_uid = ed.doc.pages[bg].uid;
        for p in ed.doc.pages.iter_mut().filter(|p| p.uid != pid_uid) {
            if p.background == Some(bg_uid) {
                p.background = None;
            }
        }
        ed.doc.pages[bg].name = "Title block".into();
        if let Some(t) = ed.doc.pages[bg].shape_mut(tb) {
            for (k, v) in [
                ("Company", "Example Process Co."),
                ("Title", "Unit 100 - Feed preheat P&ID"),
                ("Project", "Unit 100 revamp"),
                ("Drawing No.", "U100-PID-001"),
                ("Revision", "A"),
                ("Date", "2026-12-01"),
                ("Drawn", "FlowDraft"),
                ("Scale", "NTS"),
                ("Sheet", "1 of 1"),
            ] {
                t.set_data(k, v);
            }
        }
        let mut doc = ed.doc;
        doc.repair_ids();
        // A flowsheet page built from typed stencils, after the P&ID.
        if let Some(p) = pfd_page(&mut doc, lib) {
            doc.pages.insert(2, p);
            doc.repair_ids();
        }
        return doc;
    }
    doc
}

/// Builds the "P&ID" page. Returns None when the library lacks the symbols.
pub fn pid_page(doc: &mut Document, lib: &StencilLibrary) -> Option<Page> {
    lib.get("pid/centrifugal-pump")?;
    let mut page = doc.new_page("P&ID");
    let sym = |doc: &mut Document, page: &mut Page, id: &str, x: f32, y: f32, text: &str| -> Option<ItemId> {
        let def = lib.get(id)?;
        let sid = doc.alloc_id();
        let mut s = def.make_shape(sid, Point::new(x, y));
        s.text = text.into();
        if !text.is_empty() {
            s.set_data("Tag", text);
        }
        page.shapes.push(s);
        Some(sid)
    };
    let tank = sym(doc, &mut page, "pid/tank-cone-roof", 110.0, 260.0, "T-101");
    let pump = sym(doc, &mut page, "pid/centrifugal-pump", 260.0, 320.0, "P-101");
    let check = sym(doc, &mut page, "pid/check-valve", 370.0, 300.0, "");
    let hx = sym(doc, &mut page, "pid/shell-and-tube", 520.0, 330.0, "E-101");
    let fv = sym(doc, &mut page, "pid/control-valve", 690.0, 400.0, "FV-101");
    let drum = sym(doc, &mut page, "pid/vertical-drum", 860.0, 300.0, "R-101");
    let psv = sym(doc, &mut page, "pid/psv", 860.0, 190.0, "");
    let ft = sym(doc, &mut page, "pid/field-instrument", 600.0, 490.0, "FT-101");
    let fic = sym(doc, &mut page, "pid/dcs-instrument", 690.0, 300.0, "FIC-101");

    let line = |doc: &mut Document,
                    page: &mut Page,
                    a: Option<ItemId>,
                    ap: usize,
                    b: Option<ItemId>,
                    bp: usize,
                    preset: ConnectorPreset,
                    routing: Routing| {
        if let (Some(a), Some(b)) = (a, b) {
            let id = doc.alloc_id();
            let mut c = Connector::new(
                id,
                Endpoint::Attached { shape: a, point: ap },
                Endpoint::Attached { shape: b, point: bp },
                routing,
            );
            preset.apply(&mut c);
            page.connectors.push(c);
        }
    };
    use ConnectorPreset::*;
    use Routing::*;
    line(doc, &mut page, tank, 1, pump, 0, Process, Orthogonal);
    line(doc, &mut page, pump, 1, check, 0, Process, Orthogonal);
    line(doc, &mut page, check, 1, hx, 2, Process, Orthogonal);
    line(doc, &mut page, hx, 3, fv, 0, Process, Orthogonal);
    line(doc, &mut page, fv, 1, drum, 4, Process, Orthogonal);
    line(doc, &mut page, drum, 0, psv, 0, Process, Straight);
    line(doc, &mut page, ft, 1, fic, 3, Electrical, Orthogonal);
    line(doc, &mut page, fic, 2, fv, 2, Pneumatic, Straight);

    // Sensing line from the transmitter up to the process line.
    if let Some(ft) = ft {
        let id = doc.alloc_id();
        let mut c = Connector::new(
            id,
            Endpoint::Attached { shape: ft, point: 0 },
            Endpoint::Free { at: Point::new(600.0, 410.0) },
            Routing::Straight,
        );
        Signal.apply(&mut c);
        page.connectors.push(c);
    }
    // PSV discharge.
    if let Some(psv) = psv {
        let id = doc.alloc_id();
        let mut c = Connector::new(
            id,
            Endpoint::Attached { shape: psv, point: 1 },
            Endpoint::Free { at: Point::new(960.0, 194.0) },
            Routing::Straight,
        );
        Process.apply(&mut c);
        c.text = "To flare".into();
        page.connectors.push(c);
    }

    let text = |doc: &mut Document, page: &mut Page, x: f32, y: f32, w: f32, t: &str, size: f32| {
        let id = doc.alloc_id();
        let mut s = Shape::new(id, ShapeKind::TextBox, Point::new(x, y));
        s.size = Vec2::new(w, size * 1.8);
        s.text = t.into();
        s.style.font_size = size;
        page.shapes.push(s);
    };
    text(doc, &mut page, 500.0, 110.0, 520.0, "Unit 100 - Feed preheat (P&ID example)", 20.0);
    text(doc, &mut page, 805.0, 190.0, 70.0, "PSV-101", 11.0);

    // Legend of the line types.
    for (i, preset) in ConnectorPreset::ALL.into_iter().enumerate() {
        let y = 590.0 + i as f32 * 30.0;
        let id = doc.alloc_id();
        let mut c = Connector::new(
            id,
            Endpoint::Free { at: Point::new(80.0, y) },
            Endpoint::Free { at: Point::new(230.0, y) },
            Routing::Straight,
        );
        preset.apply(&mut c);
        page.connectors.push(c);
        text(doc, &mut page, 330.0, y, 180.0, preset.label(), 12.0);
    }
    Some(page)
}

/// A block for the process example: a shape with typed ports and a unit
/// operation. `ports` are (position as fractions of the size from the
/// centre, port info).
fn block(doc: &mut Document, kind: ShapeKind, x: f32, y: f32, w: f32, h: f32, text: &str, op: UnitOp, ports: Vec<((f32, f32), PortInfo)>) -> ItemId {
    let id = shape(doc, kind, x, y, w, h, text);
    let s = doc.pages[0].shape_mut(id).unwrap();
    s.ports = ports.iter().map(|((px, py), _)| Point::new(*px, *py)).collect();
    s.port_info = ports.into_iter().map(|(_, info)| info).collect();
    s.unit_op = Some(op);
    id
}

/// The worked example of the exchange format (`docs/flowsheet-model.md`):
/// Feed -> Pump -> Heater -> Flash -> Vapour / Liquid, with typed ports,
/// unit-operation parameters, stream specs and a component list.
pub fn process_example_document() -> Document {
    let mut doc = Document::new();
    doc.pages[0].name = "Flowsheet".into();
    doc.components = vec![Component::new("water", "Water", Some("7732-18-5")), Component::new("ethanol", "Ethanol", Some("64-17-5"))];

    let feed = block(&mut doc, ShapeKind::RoundedRectangle, 100.0, 200.0, 100.0, 50.0, "Feed", UnitOp::new(UnitOpKind::Source), vec![((0.5, 0.0), PortInfo::material_out("out", "Feed"))]);
    let pump = block(
        &mut doc,
        ShapeKind::Ellipse,
        260.0,
        200.0,
        70.0,
        70.0,
        "P-101
Pump",
        UnitOp::new(UnitOpKind::Pump).with("outlet_pressure", "5", "bar(g)").with("efficiency", "0.75", "-"),
        vec![((-0.5, 0.0), PortInfo::material_in("suction", "Suction")), ((0.5, 0.0), PortInfo::material_out("discharge", "Discharge"))],
    );
    let mut heater_op = UnitOp::new(UnitOpKind::Heater).with("outlet_temperature", "80", "°C").with("pressure_drop", "0.2", "delta_bar");
    heater_op.params.push(UnitParam::calc("duty", "kW"));
    let heater = block(
        &mut doc,
        ShapeKind::RoundedRectangle,
        440.0,
        200.0,
        120.0,
        60.0,
        "E-101
Heater",
        heater_op,
        vec![
            ((-0.5, 0.0), PortInfo::material_in("inlet", "Inlet")),
            ((0.5, 0.0), PortInfo::material_out("outlet", "Outlet")),
            ((0.0, 0.5), PortInfo::energy_in("duty", "Duty")),
        ],
    );
    let flash = block(
        &mut doc,
        ShapeKind::Rectangle,
        640.0,
        200.0,
        80.0,
        140.0,
        "V-101
Flash drum",
        UnitOp::new(UnitOpKind::Flash).with("pressure", "1.5", "bar(a)").with("duty", "0", "kW"),
        vec![
            ((-0.5, 0.0), PortInfo::material_in("feed", "Feed")),
            ((0.0, -0.5), PortInfo::material_out("vapour", "Vapour")),
            ((0.0, 0.5), PortInfo::material_out("liquid", "Liquid")),
        ],
    );
    let vapour = block(&mut doc, ShapeKind::RoundedRectangle, 640.0, 60.0, 100.0, 50.0, "Vapour", UnitOp::new(UnitOpKind::Sink), vec![((0.0, 0.5), PortInfo::material_in("in", "In"))]);
    let liquid = block(&mut doc, ShapeKind::RoundedRectangle, 640.0, 340.0, 100.0, 50.0, "Liquid", UnitOp::new(UnitOpKind::Sink), vec![((0.0, -0.5), PortInfo::material_in("in", "In"))]);

    let mut stream = |doc: &mut Document, a: ItemId, ap: usize, b: ItemId, bp: usize| {
        let id = link(doc, a, ap, b, bp, Routing::Orthogonal);
        let name = doc.next_stream_name();
        let c = doc.pages[0].connector_mut(id).unwrap();
        c.stream = Some(Stream::new(StreamRole::Material, name));
        StreamRole::Material.apply_look(c);
        id
    };
    let s1 = stream(&mut doc, feed, 0, pump, 0);
    stream(&mut doc, pump, 1, heater, 0);
    stream(&mut doc, heater, 1, flash, 0);
    stream(&mut doc, flash, 1, vapour, 0);
    stream(&mut doc, flash, 2, liquid, 0);
    let specs = &mut doc.pages[0].connector_mut(s1).unwrap().stream.as_mut().unwrap().specs;
    specs.temperature = Some(Quantity::new(25.0, "°C"));
    specs.pressure = Some(Quantity::new(1.01325, "bar(a)"));
    specs.mass_flow = Some(Quantity::new(1000.0, "kg/h"));
    specs.set_fraction("water", 0.7);
    specs.set_fraction("ethanol", 0.3);
    doc
}

/// The "PFD" page: the worked example of `docs/flowsheet-model.md` drawn
/// from typed stencils (Feed, pump, fired heater, flash drum, two products)
/// with parameters and stream specs, ready to check and export. Returns None
/// when the library lacks the symbols. Also sets the document's components.
pub fn pfd_page(doc: &mut Document, lib: &StencilLibrary) -> Option<Page> {
    for id in ["process/feed", "process/product", "pid/centrifugal-pump", "pid/fired-heater", "pid/vertical-drum"] {
        lib.get(id)?;
    }
    doc.components = vec![Component::new("water", "Water", Some("7732-18-5")), Component::new("ethanol", "Ethanol", Some("64-17-5"))];
    let mut page = doc.new_page("PFD");
    page.setup = PageSetup::paper("A4", Orientation::Landscape);

    // (stencil, centre, scale, tag, parameters: name, value, unit, calculated)
    type Param = (&'static str, &'static str, &'static str, bool);
    let mut block = |doc: &mut Document, id: &str, x: f32, y: f32, scale: f32, tag: &str, params: &[Param]| -> ItemId {
        let def = lib.get(id).expect("checked above");
        let sid = doc.alloc_id();
        let mut s = def.make_shape(sid, Point::new(x, y));
        s.size = s.size * scale;
        s.text = tag.into();
        s.set_data("Tag", tag);
        if let Some(op) = s.unit_op.as_mut() {
            for (name, value, unit, calc) in params {
                op.set(name, value, unit);
                if *calc {
                    if let Some(p) = op.params.iter_mut().find(|p| p.label == *name) {
                        p.calculated = true;
                    }
                }
            }
        }
        page.shapes.push(s);
        sid
    };
    let feed = block(doc, "process/feed", 130.0, 330.0, 1.6, "Feed", &[]);
    let pump = block(doc, "pid/centrifugal-pump", 330.0, 330.0, 1.5, "P-101", &[("outlet_pressure", "5", "bar(g)", false), ("efficiency", "0.75", "-", false)]);
    let heater = block(doc, "pid/fired-heater", 560.0, 330.0, 1.6, "E-101", &[("outlet_temperature", "80", "°C", false), ("duty", "", "kW", true)]);
    let flash = block(doc, "pid/vertical-drum", 830.0, 330.0, 1.8, "V-101", &[("pressure", "1.5", "bar(a)", false), ("duty", "0", "kW", false)]);
    let vapour = block(doc, "process/product", 830.0, 120.0, 2.0, "Vapour", &[]);
    let liquid = block(doc, "process/product", 830.0, 590.0, 2.0, "Liquid", &[]);

    let port = |page: &Page, shape: ItemId, name: &str| page.shape(shape).and_then(|s| s.port_index(name)).expect("typed stencil port");
    let mut n = 0;
    let mut stream = |doc: &mut Document, page: &mut Page, a: ItemId, ap: &str, b: ItemId, bp: &str| -> ItemId {
        n += 1;
        let id = doc.alloc_id();
        let (pa, pb) = (port(page, a, ap), port(page, b, bp));
        let mut c = Connector::new(id, Endpoint::Attached { shape: a, point: pa }, Endpoint::Attached { shape: b, point: pb }, Routing::Orthogonal);
        c.stream = Some(Stream::new(StreamRole::Material, n.to_string()));
        StreamRole::Material.apply_look(&mut c);
        page.connectors.push(c);
        id
    };
    let s1 = stream(doc, &mut page, feed, "out", pump, "suction");
    stream(doc, &mut page, pump, "discharge", heater, "inlet");
    stream(doc, &mut page, heater, "outlet", flash, "feed");
    stream(doc, &mut page, flash, "vapour", vapour, "in");
    stream(doc, &mut page, flash, "liquid", liquid, "in");
    if let Some(st) = page.connector_mut(s1).and_then(|c| c.stream.as_mut()) {
        st.specs.temperature = Some(Quantity::new(25.0, "°C"));
        st.specs.pressure = Some(Quantity::new(1.01325, "bar(a)"));
        st.specs.mass_flow = Some(Quantity::new(1000.0, "kg/h"));
        st.specs.set_fraction("water", 0.7);
        st.specs.set_fraction("ethanol", 0.3);
    }

    let mut text = |doc: &mut Document, x: f32, y: f32, w: f32, t: &str, size: f32| {
        let id = doc.alloc_id();
        let mut s = Shape::new(id, ShapeKind::TextBox, Point::new(x, y));
        s.size = Vec2::new(w, size * 1.8);
        s.text = t.into();
        s.style.font_size = size;
        page.shapes.push(s);
    };
    text(doc, 420.0, 60.0, 560.0, "Unit 100 - Feed preheat (PFD example)", 20.0);
    text(doc, 420.0, 700.0, 640.0, "RiSol tab: Check Flowsheet, Run All. Select a block or stream and open Shape Data for its specs.", 11.0);
    Some(page)
}


// ----------------------------------------------------------------------
// RiSol examples (round 7): typed PFDs with their data filled in, so Execute works at once
// ----------------------------------------------------------------------

/// The two flowsheets of the **Example flowsheets** menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RisolExample {
    /// Feed -> pump -> heater -> flash drum (propane / butane / pentane): the flash really splits.
    FeedPumpHeaterFlash,
    /// A 20-stage depropanizer with the `column` settings.
    Depropanizer,
    /// Lean-oil NGL absorber (T-101) + reboiled stripper (T-102) with lean-oil recycle (R15d).
    AbsorberStripper,
    /// R16b showcase: pipe segment, air cooler, 3-phase separator, orifice meter, expander, multistage compressor, control valve, component splitter.
    R16bEquipment,
    /// Methane / ethane 50:50, 5000 kg/h, compressed from 10 to 30 bar(a) in one compressor (isentropic efficiency 0.75).
    GasCompression,
    /// Two distillation columns in series, each with a condenser, a reflux drum and a kettle reboiler (a drawing).
    TwoColumns,
    /// A gas processing site: two feeds, a mixer, a valve, a separator, a heater, a compressor and tanks (a drawing).
    GasProcessing,
    /// R27: an oil cut into 16 pseudo-components (SimData assay fixture) through a 20-stage column.
    OilColumn,
}

impl RisolExample {
    pub const ALL: [RisolExample; 8] = [RisolExample::FeedPumpHeaterFlash, RisolExample::Depropanizer, RisolExample::AbsorberStripper, RisolExample::R16bEquipment, RisolExample::GasCompression, RisolExample::TwoColumns, RisolExample::GasProcessing, RisolExample::OilColumn];

    pub fn label(&self) -> &'static str {
        match self {
            RisolExample::FeedPumpHeaterFlash => "Feed \u{2192} Pump \u{2192} Heater \u{2192} Flash",
            RisolExample::Depropanizer => "Depropanizer (20 stages)",
            RisolExample::AbsorberStripper => "Absorber + Stripper (with recycle)",
            RisolExample::R16bEquipment => "Equipment train (pipe, expander, 3-phase separator)",
            RisolExample::GasCompression => "Gas compression (CH4 / C2H6, 10 \u{2192} 30 bar)",
            RisolExample::TwoColumns => "Two columns (drawing)",
            RisolExample::GasProcessing => "Gas processing site (drawing)",
            RisolExample::OilColumn => "Oil column (16 pseudo-components)",
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            RisolExample::FeedPumpHeaterFlash => "feed-pump-heater-flash",
            RisolExample::Depropanizer => "depropanizer",
            RisolExample::AbsorberStripper => "absorber-stripper",
            RisolExample::R16bEquipment => "r16b-equipment",
            RisolExample::GasCompression => "gas-compression",
            RisolExample::TwoColumns => "two-columns",
            RisolExample::GasProcessing => "gas-processing-site",
            RisolExample::OilColumn => "oil-column",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.id() == s)
    }

    /// The example as a document, built from the typed stencils of `lib` (None when the library lacks them).
    pub fn document(&self, lib: &StencilLibrary) -> Option<Document> {
        // R31: the examples are written in °C, bar(a) and kg/h; they open in the Metric set so the inputs, the stream
        // tags, the tables and the viewers all show the same units (an SI document showed 303.15 K next to 30 °C)
        let mut doc = self.document_as_written(lib)?;
        if doc.unit_set == crate::contract::UnitSetName::Si {
            doc.unit_set = crate::contract::UnitSetName::Metric;
            doc.apply_unit_set_to_inputs();
        }
        Some(doc)
    }

    fn document_as_written(&self, lib: &StencilLibrary) -> Option<Document> {
        match self {
            RisolExample::FeedPumpHeaterFlash => risol_flash_document(lib),
            RisolExample::Depropanizer => risol_column_document(lib),
            RisolExample::AbsorberStripper => risol_absorber_stripper_document(lib),
            RisolExample::R16bEquipment => risol_r16b_equipment_document(lib),
            RisolExample::GasCompression => risol_compressor_document(lib),
            RisolExample::TwoColumns => risol_two_columns_document(lib),
            RisolExample::GasProcessing => risol_gas_site_document(lib),
            RisolExample::OilColumn => risol_oil_column_document(lib),
        }
    }
}

type PfdParam = (&'static str, &'static str, &'static str, bool);

fn pfd_place(doc: &mut Document, page: &mut Page, lib: &StencilLibrary, id: &str, x: f32, y: f32, scale: f32, tag: &str, params: &[PfdParam]) -> Option<ItemId> {
    let def = lib.get(id)?;
    let sid = doc.alloc_id();
    let mut s = def.make_shape(sid, Point::new(x, y));
    s.size = s.size * scale;
    s.text = tag.into();
    s.set_data("Tag", tag);
    if let Some(op) = s.unit_op.as_mut() {
        for (name, value, unit, calc) in params {
            op.set(name, value, unit);
            if *calc {
                if let Some(p) = op.params.iter_mut().find(|p| p.label == *name) {
                    p.calculated = true;
                }
            }
        }
    }
    page.shapes.push(s);
    Some(sid)
}

fn pfd_stream(doc: &mut Document, page: &mut Page, n: &mut u32, a: ItemId, ap: &str, b: ItemId, bp: &str) -> Option<ItemId> {
    let pa = page.shape(a)?.port_index(ap)?;
    let pb = page.shape(b)?.port_index(bp)?;
    *n += 1;
    let id = doc.alloc_id();
    let mut c = Connector::new(id, Endpoint::Attached { shape: a, point: pa }, Endpoint::Attached { shape: b, point: pb }, Routing::Orthogonal);
    c.stream = Some(Stream::new(StreamRole::Material, n.to_string()));
    StreamRole::Material.apply_look(&mut c);
    page.connectors.push(c);
    Some(id)
}

fn pfd_energy_stub(doc: &mut Document, page: &mut Page, q: &mut u32, s: ItemId, port: &str, dx: f32, dy: f32) -> Option<ItemId> {
    use crate::process::PortDirection;
    let shape = page.shape(s)?;
    let pi = shape.port_index(port)?;
    let dir = shape.port_info.get(pi).map(|p| p.direction).unwrap_or(PortDirection::Inlet);
    let port_pos = shape.connection_point(pi)?;
    let free_pos = port_pos + Vec2::new(dx, dy);
    *q += 1;
    let id = doc.alloc_id();
    let (start, end) = match dir {
        PortDirection::Outlet => (Endpoint::Attached { shape: s, point: pi }, Endpoint::Free { at: free_pos }),
        _ => (Endpoint::Free { at: free_pos }, Endpoint::Attached { shape: s, point: pi }),
    };
    let mut c = Connector::new(id, start, end, Routing::Orthogonal);
    c.stream = Some(Stream::new(StreamRole::Energy, format!("Q-{q}")));
    StreamRole::Energy.apply_look(&mut c);
    page.connectors.push(c);
    Some(id)
}

fn pfd_title(doc: &mut Document, page: &mut Page, x: f32, y: f32, w: f32, t: &str, size: f32) {
    let id = doc.alloc_id();
    let mut s = Shape::new(id, ShapeKind::TextBox, Point::new(x, y));
    s.size = Vec2::new(w, size * 1.8);
    s.text = t.into();
    s.style.font_size = size;
    page.shapes.push(s);
}

fn risol_document(name: &str, components: Vec<Component>, build: impl FnOnce(&mut Document, &mut Page) -> Option<()>) -> Option<Document> {
    let mut doc = Document::new();
    doc.components = components;
    let mut page = doc.new_page(name);
    page.setup = PageSetup::paper("A4", Orientation::Landscape);
    build(&mut doc, &mut page)?;
    doc.pages = vec![page];
    doc.repair_ids();
    Some(doc)
}

fn risol_flash_document(lib: &StencilLibrary) -> Option<Document> {
    let comps = vec![Component::new("propane", "Propane", Some("74-98-6")), Component::new("butane", "n-Butane", Some("106-97-8")), Component::new("pentane", "n-Pentane", Some("109-66-0"))];
    risol_document("Feed-Pump-Heater-Flash", comps, |doc, page| {
        // Block symbols; every stream runs straight or with one bend, and enters its block on the side its port is on.
        let feed = pfd_place(doc, page, lib, "blk/source", 130.0, 330.0, 1.6, "Feed", &[])?;
        let pump = pfd_place(doc, page, lib, "blk/pump", 320.0, 330.0, 1.5, "P-101", &[("outlet_pressure", "20", "bar(g)", false), ("efficiency", "0.75", "-", false)])?;
        let heater = pfd_place(doc, page, lib, "blk/heater", 540.0, 240.0, 1.6, "E-101", &[("outlet_temperature", "60", "\u{b0}C", false), ("duty", "", "kW", true)])?;
        let flash = pfd_place(doc, page, lib, "blk/separator_2phase_vertical", 800.0, 249.0, 1.8, "V-101", &[("pressure", "5", "bar(a)", false), ("duty", "0", "kW", false)])?;
        let vapour = pfd_place(doc, page, lib, "blk/sink", 1000.0, 100.0, 1.6, "Vapour", &[])?;
        let liquid = pfd_place(doc, page, lib, "blk/sink", 1000.0, 470.0, 1.6, "Liquid", &[])?;
        let mut n = 0;
        let s1 = pfd_stream(doc, page, &mut n, feed, "outlet", pump, "inlet")?;
        pfd_stream(doc, page, &mut n, pump, "outlet", heater, "inlet")?;
        pfd_stream(doc, page, &mut n, heater, "outlet", flash, "inlet.1")?;
        pfd_stream(doc, page, &mut n, flash, "vapour", vapour, "inlet")?;
        pfd_stream(doc, page, &mut n, flash, "liquid", liquid, "inlet")?;
        let mut q = 0;
        pfd_energy_stub(doc, page, &mut q, pump, "power", 0.0, 55.0)?;
        pfd_energy_stub(doc, page, &mut q, heater, "duty", 0.0, 55.0)?;
        let st = page.connector_mut(s1)?.stream.as_mut()?;
        st.specs.temperature = Some(Quantity::new(15.0, "\u{b0}C"));
        st.specs.pressure = Some(Quantity::new(10.0, "bar(a)"));
        st.specs.mass_flow = Some(Quantity::new(2000.0, "kg/h"));
        st.specs.set_fraction("propane", 0.40);
        st.specs.set_fraction("butane", 0.35);
        st.specs.set_fraction("pentane", 0.25);
        pfd_title(doc, page, 420.0, 60.0, 560.0, "Feed, pump, heater and flash drum (RiSol example)", 20.0);
        pfd_title(doc, page, 420.0, 700.0, 640.0, "RiSol tab: Run All. The Message Log shows the run; results appear on the streams and blocks.", 11.0);
        Some(())
    })
}

fn risol_compressor_document(lib: &StencilLibrary) -> Option<Document> {
    let comps = vec![Component::new("methane", "Methane", Some("74-82-8")), Component::new("ethane", "Ethane", Some("74-84-0"))];
    risol_document("Gas compression", comps, |doc, page| {
        // One row, left to right: nothing sits above or below the streams except their own tags.
        let feed = pfd_place(doc, page, lib, "blk/source", 150.0, 330.0, 1.6, "Feed", &[])?;
        let comp = pfd_place(doc, page, lib, "blk/compressor", 500.0, 330.0, 1.8, "K-101", &[("outlet_pressure", "30", "bar(a)", false), ("isentropic_efficiency", "0.75", "-", false)])?;
        let product = pfd_place(doc, page, lib, "blk/sink", 850.0, 330.0, 1.6, "Product", &[])?;
        let mut n = 0;
        let s1 = pfd_stream(doc, page, &mut n, feed, "outlet", comp, "inlet")?;
        pfd_stream(doc, page, &mut n, comp, "outlet", product, "inlet")?;
        let mut q = 0;
        pfd_energy_stub(doc, page, &mut q, comp, "power", 0.0, 55.0)?;
        let st = page.connector_mut(s1)?.stream.as_mut()?;
        st.specs.temperature = Some(Quantity::new(30.0, "\u{b0}C"));
        st.specs.pressure = Some(Quantity::new(10.0, "bar(a)"));
        st.specs.mass_flow = Some(Quantity::new(5000.0, "kg/h"));
        st.specs.set_fraction("methane", 0.5);
        st.specs.set_fraction("ethane", 0.5);
        pfd_title(doc, page, 500.0, 70.0, 560.0, "Gas compression (RiSol example)", 20.0);
        pfd_title(doc, page, 500.0, 130.0, 640.0, "Methane / ethane 50:50 (mole), 5000 kg/h, 30 \u{b0}C, 10 bar(a) compressed to 30 bar(a)", 11.0);
        pfd_title(doc, page, 500.0, 640.0, 720.0, "RiSol tab: Run All. Stream tags show T and P; K-101 shows its shaft power. Change K-101's outlet pressure or efficiency in Shape Data.", 11.0);
        Some(())
    })
}

/// Every block symbol (`blk/*`) of the library in a grid of 9 columns on one A3 page, each tagged with its catalogue name.
/// A look-up sheet and the self-test's scratch page.
pub fn blocks_grid_document(lib: &StencilLibrary) -> Document {
    let mut doc = Document::new();
    let mut page = doc.new_page("Process Blocks");
    page.setup = PageSetup::paper("A3", Orientation::Landscape);
    let mut n = 0usize;
    for def in lib.stencils.iter().filter(|d| d.id.starts_with("blk/")) {
        let (col, row) = (n % 9, n / 9);
        let id = doc.alloc_id();
        let mut s = def.make_shape(id, Point::new(110.0 + col as f32 * 165.0, 120.0 + row as f32 * 150.0));
        let k = (80.0 / def.default_size.x.max(def.default_size.y)).min(1.4);
        s.size = s.size * k;
        let name = def.id.trim_start_matches("blk/").to_string();
        s.text = name.clone();
        s.set_data("Tag", &name);
        page.shapes.push(s);
        n += 1;
    }
    doc.pages = vec![page];
    doc.repair_ids();
    // a sheet to look the symbols up on: plain bodies, no "needs data" colours on 51 unconnected blocks
    doc.state_colours = false;
    doc
}

/// Fill in a source stream (temperature, pressure, a mass flow and a mole composition).
fn pfd_feed_spec(page: &mut Page, id: ItemId, t_c: f64, p_bar: f64, kg_h: f64, comp: &[(&str, f64)]) -> Option<()> {
    let st = page.connector_mut(id)?.stream.as_mut()?;
    st.specs.temperature = Some(Quantity::new(t_c, "\u{b0}C"));
    st.specs.pressure = Some(Quantity::new(p_bar, "bar(a)"));
    st.specs.mass_flow = Some(Quantity::new(kg_h, "kg/h"));
    for (c, x) in comp {
        st.specs.set_fraction(c, *x);
    }
    Some(())
}

fn column_settings(stages: u32, feed_stage: u32, p_bar: f64, purity: (&str, f64), reflux: f64) -> ColumnSettings {
    let mut settings = ColumnSettings {
        stages,
        condenser: "total".into(),
        reboiler: true,
        condenser_pressure: Quantity::new(p_bar, "bar(a)"),
        stage_drop: Quantity::new(0.01, "delta_bar"),
        feed_stage,
        specs: vec![ColumnSpec::new("overhead_purity", purity.0, purity.1), ColumnSpec::new("reflux_ratio", "", reflux)],
        ..Default::default()
    };
    settings.specs[0].unit = "-".into();
    settings
}

/// Two columns in series: T-101 splits propane off, its bottoms (heated in a kettle) feed T-102, which splits butane from pentane.
/// Each column has a condenser, a reflux drum and a kettle reboiler. A drawing: the data is complete so the blocks read "ready",
/// but the columns' own condensers and reboilers make this layout a picture of the plant, not a model RiSol solves.
fn risol_two_columns_document(lib: &StencilLibrary) -> Option<Document> {
    let comps = vec![
        Component::new("propane", "Propane", Some("74-98-6")),
        Component::new("butane", "n-Butane", Some("106-97-8")),
        Component::new("pentane", "n-Pentane", Some("109-66-0")),
        Component::new("water", "Water", Some("7732-18-5")),
    ];
    let mut doc = Document::new();
    doc.components = comps;
    let mut page = doc.new_page("Two columns");
    page.setup = PageSetup::paper("A3", Orientation::Landscape);
    let built = (|| -> Option<()> {
        let (doc, page) = (&mut doc, &mut page);
        let mut n = 0;
        // Column 1 (x = 380): feed from the left, overhead up to the condenser and drum, bottoms down to the kettle.
        let feed = pfd_place(doc, page, lib, "blk/source", 150.0, 492.0, 1.5, "Feed", &[])?;
        let t1 = pfd_place(doc, page, lib, "blk/column", 360.0, 560.0, 1.7, "T-101", &[])?;
        page.shape_mut(t1)?.unit_op.as_mut()?.column = Some(column_settings(30, 15, 17.0, ("propane", 0.95), 2.0));
        let c1 = pfd_place(doc, page, lib, "blk/cooler", 520.0, 300.0, 1.5, "E-101", &[("outlet_temperature", "45", "\u{b0}C", false)])?;
        let d1 = pfd_place(doc, page, lib, "blk/separator_2phase_horizontal", 710.0, 300.0, 1.3, "V-101", &[("pressure", "16", "bar(a)", false), ("duty", "0", "kW", false)])?;
        let off1 = pfd_place(doc, page, lib, "blk/sink", 880.0, 200.0, 1.5, "Off-gas", &[])?;
        let dist1 = pfd_place(doc, page, lib, "blk/sink", 880.0, 400.0, 1.5, "Propane", &[])?;
        let k1 = pfd_place(doc, page, lib, "blk/heat_exchanger_2side", 540.0, 810.0, 1.2, "E-102", &[("duty", "800", "kW", false)])?;
        let steam1 = pfd_place(doc, page, lib, "blk/source", 150.0, 810.0, 1.5, "Steam", &[])?;
        let cond1 = pfd_place(doc, page, lib, "blk/sink", 720.0, 810.0, 1.5, "Condensate", &[])?;
        // Column 2 (x = 1100)
        let t2 = pfd_place(doc, page, lib, "blk/column", 1010.0, 560.0, 1.7, "T-102", &[])?;
        page.shape_mut(t2)?.unit_op.as_mut()?.column = Some(column_settings(36, 18, 6.0, ("butane", 0.95), 3.0));
        let c2 = pfd_place(doc, page, lib, "blk/cooler", 1170.0, 300.0, 1.5, "E-103", &[("outlet_temperature", "45", "\u{b0}C", false)])?;
        let d2 = pfd_place(doc, page, lib, "blk/separator_2phase_horizontal", 1360.0, 300.0, 1.3, "V-102", &[("pressure", "5", "bar(a)", false), ("duty", "0", "kW", false)])?;
        let off2 = pfd_place(doc, page, lib, "blk/sink", 1520.0, 200.0, 1.5, "Off-gas", &[])?;
        let dist2 = pfd_place(doc, page, lib, "blk/sink", 1520.0, 400.0, 1.5, "Butane", &[])?;
        let bot2 = pfd_place(doc, page, lib, "blk/sink", 1180.0, 960.0, 1.5, "Pentane", &[])?;
        let s1 = pfd_stream(doc, page, &mut n, feed, "outlet", t1, "feed.1")?;
        pfd_stream(doc, page, &mut n, t1, "overhead", c1, "inlet")?;
        pfd_stream(doc, page, &mut n, c1, "outlet", d1, "inlet.1")?;
        pfd_stream(doc, page, &mut n, d1, "vapour", off1, "inlet")?;
        pfd_stream(doc, page, &mut n, d1, "liquid", dist1, "inlet")?;
        pfd_stream(doc, page, &mut n, t1, "bottoms", k1, "cold_in")?;
        let sst = pfd_stream(doc, page, &mut n, steam1, "outlet", k1, "hot_in")?;
        pfd_stream(doc, page, &mut n, k1, "hot_out", cond1, "inlet")?;
        pfd_stream(doc, page, &mut n, k1, "cold_out", t2, "feed.1")?;
        pfd_stream(doc, page, &mut n, t2, "overhead", c2, "inlet")?;
        pfd_stream(doc, page, &mut n, c2, "outlet", d2, "inlet.1")?;
        pfd_stream(doc, page, &mut n, d2, "vapour", off2, "inlet")?;
        pfd_stream(doc, page, &mut n, d2, "liquid", dist2, "inlet")?;
        pfd_stream(doc, page, &mut n, t2, "bottoms", bot2, "inlet")?;
        let mut q = 0;
        pfd_energy_stub(doc, page, &mut q, c1, "duty", 0.0, -50.0)?;
        pfd_energy_stub(doc, page, &mut q, c2, "duty", 0.0, -50.0)?;
        pfd_feed_spec(page, s1, 60.0, 17.5, 20000.0, &[("propane", 0.30), ("butane", 0.40), ("pentane", 0.30)])?;
        pfd_feed_spec(page, sst, 200.0, 15.0, 1500.0, &[("water", 1.0)])?;
        pfd_title(doc, page, 760.0, 60.0, 640.0, "Two columns in series (RiSol example: a drawing)", 22.0);
        pfd_title(doc, page, 760.0, 1040.0, 900.0, "Each tower has a condenser, a reflux drum and a kettle reboiler. The data is filled in, but the layout is a picture of the plant: RiSol's columns already contain their own condenser and reboiler.", 11.0);
        Some(())
    })();
    built?;
    doc.pages = vec![page];
    doc.repair_ids();
    Some(doc)
}

/// A gas processing site: two feeds meet in a mixer, a valve lets the pressure down, a separator splits gas and liquid, the gas is
/// heated and compressed, the liquid goes to tanks. A drawing: RiSol does not solve tanks yet.
fn risol_gas_site_document(lib: &StencilLibrary) -> Option<Document> {
    let comps = vec![Component::new("methane", "Methane", Some("74-82-8")), Component::new("ethane", "Ethane", Some("74-84-0")), Component::new("propane", "Propane", Some("74-98-6")), Component::new("butane", "n-Butane", Some("106-97-8"))];
    let mut doc = Document::new();
    doc.components = comps;
    let mut page = doc.new_page("Gas processing site");
    page.setup = PageSetup::paper("A3", Orientation::Landscape);
    let built = (|| -> Option<()> {
        let (doc, page) = (&mut doc, &mut page);
        let mut n = 0;
        let f1 = pfd_place(doc, page, lib, "blk/source", 130.0, 380.0, 1.5, "Well A", &[])?;
        let f2 = pfd_place(doc, page, lib, "blk/source", 130.0, 560.0, 1.5, "Well B", &[])?;
        let mixer = pfd_place(doc, page, lib, "blk/mixer", 360.0, 470.0, 1.6, "M-101", &[("pressure_drop", "0", "delta_bar", false)])?;
        let valve = pfd_place(doc, page, lib, "blk/valve_jt", 560.0, 470.0, 1.6, "FV-101", &[("outlet_pressure", "20", "bar(a)", false)])?;
        let sep = pfd_place(doc, page, lib, "blk/separator_2phase_vertical", 780.0, 470.0, 1.8, "V-101", &[("pressure", "20", "bar(a)", false), ("duty", "0", "kW", false)])?;
        let heater = pfd_place(doc, page, lib, "blk/heater", 1010.0, 300.0, 1.6, "E-101", &[("outlet_temperature", "60", "\u{b0}C", false), ("duty", "", "kW", true)])?;
        let comp = pfd_place(doc, page, lib, "blk/compressor", 1250.0, 300.0, 1.6, "K-101", &[("outlet_pressure", "60", "bar(a)", false), ("isentropic_efficiency", "0.75", "-", false)])?;
        let export = pfd_place(doc, page, lib, "blk/sink", 1470.0, 300.0, 1.5, "Sales gas", &[])?;
        let tank1 = pfd_place(doc, page, lib, "blk/storage_tank", 1010.0, 700.0, 1.4, "TK-101", &[("volume", "500", "m\u{b3}", false)])?;
        let tank2 = pfd_place(doc, page, lib, "blk/storage_tank", 1250.0, 700.0, 1.4, "TK-102", &[("volume", "500", "m\u{b3}", false)])?;
        let truck = pfd_place(doc, page, lib, "blk/sink", 1470.0, 735.0, 1.5, "To trucks", &[])?;
        let sa = pfd_stream(doc, page, &mut n, f1, "outlet", mixer, "inlet.1")?;
        let sb = pfd_stream(doc, page, &mut n, f2, "outlet", mixer, "inlet.2")?;
        pfd_stream(doc, page, &mut n, mixer, "outlet", valve, "inlet")?;
        pfd_stream(doc, page, &mut n, valve, "outlet", sep, "inlet.1")?;
        pfd_stream(doc, page, &mut n, sep, "vapour", heater, "inlet")?;
        pfd_stream(doc, page, &mut n, heater, "outlet", comp, "inlet")?;
        pfd_stream(doc, page, &mut n, comp, "outlet", export, "inlet")?;
        pfd_stream(doc, page, &mut n, sep, "liquid", tank1, "inlet")?;
        pfd_stream(doc, page, &mut n, tank1, "outlet", tank2, "inlet")?;
        pfd_stream(doc, page, &mut n, tank2, "outlet", truck, "inlet")?;
        let mut q = 0;
        pfd_energy_stub(doc, page, &mut q, heater, "duty", 0.0, 55.0)?;
        pfd_energy_stub(doc, page, &mut q, comp, "power", 0.0, 55.0)?;
        pfd_feed_spec(page, sa, 35.0, 45.0, 8000.0, &[("methane", 0.70), ("ethane", 0.15), ("propane", 0.10), ("butane", 0.05)])?;
        pfd_feed_spec(page, sb, 30.0, 45.0, 5000.0, &[("methane", 0.55), ("ethane", 0.20), ("propane", 0.15), ("butane", 0.10)])?;
        pfd_title(doc, page, 800.0, 60.0, 640.0, "Gas processing site (RiSol example: a drawing)", 22.0);
        pfd_title(doc, page, 800.0, 1040.0, 900.0, "Two wells, a mixer, a pressure let-down valve, a separator, a heater, a compressor and two tanks. RiSol does not solve tanks yet, so the tank part is a picture.", 11.0);
        Some(())
    })();
    built?;
    doc.pages = vec![page];
    doc.repair_ids();
    Some(doc)
}

fn risol_column_document(lib: &StencilLibrary) -> Option<Document> {
    let comps = vec![
        Component::new("ethane", "Ethane", Some("74-84-0")),
        Component::new("propane", "Propane", Some("74-98-6")),
        Component::new("butane", "n-Butane", Some("106-97-8")),
        Component::new("pentane", "n-Pentane", Some("109-66-0")),
    ];
    risol_document("Depropanizer", comps, |doc, page| {
        let feed = pfd_place(doc, page, lib, "blk/source", 150.0, 330.0, 1.6, "Feed", &[])?;
        let column = pfd_place(doc, page, lib, "blk/column", 520.0, 330.0, 2.2, "T-101", &[])?;
        let top = pfd_place(doc, page, lib, "blk/sink", 860.0, 150.0, 1.6, "Propane", &[])?;
        let bottom = pfd_place(doc, page, lib, "blk/sink", 860.0, 520.0, 1.6, "C4+", &[])?;
        let mut settings = ColumnSettings {
            stages: 20,
            condenser: "total".into(),
            reboiler: true,
            condenser_pressure: Quantity::new(16.0, "bar(a)"),
            stage_drop: Quantity::new(0.01, "delta_bar"),
            feed_stage: 10,
            specs: vec![ColumnSpec::new("overhead_purity", "propane", 0.92), ColumnSpec::new("reflux_ratio", "", 2.5)],
            ..Default::default()
        };
        settings.specs[0].unit = "-".into();
        page.shape_mut(column)?.unit_op.as_mut()?.column = Some(settings);
        let mut n = 0;
        let s1 = pfd_stream(doc, page, &mut n, feed, "outlet", column, "feed.1")?;
        pfd_stream(doc, page, &mut n, column, "overhead", top, "inlet")?;
        pfd_stream(doc, page, &mut n, column, "bottoms", bottom, "inlet")?;
        let mut q = 0;
        pfd_energy_stub(doc, page, &mut q, column, "condenser_duty", 60.0, 0.0)?;
        pfd_energy_stub(doc, page, &mut q, column, "reboiler_duty", 60.0, 0.0)?;
        let st = page.connector_mut(s1)?.stream.as_mut()?;
        st.specs.temperature = Some(Quantity::new(76.85, "\u{b0}C"));
        st.specs.pressure = Some(Quantity::new(17.0, "bar(a)"));
        st.specs.molar_flow = Some(Quantity::new(100.0, "mol/s"));
        st.specs.set_fraction("ethane", 0.02);
        st.specs.set_fraction("propane", 0.38);
        st.specs.set_fraction("butane", 0.35);
        st.specs.set_fraction("pentane", 0.25);
        pfd_title(doc, page, 280.0, 34.0, 560.0, "Depropanizer (RiSol example)", 20.0);
        pfd_title(doc, page, 420.0, 700.0, 700.0, "Select T-101 and open Shape Data > Column settings to change stages, pressure and specifications; then Run All on the RiSol tab.", 11.0);
        Some(())
    })
}

/// R27: the SimData synthetic TBP curve (`components/assay/fixtures/synthetic_tbp.csv`, SG 0.85) cut into 16
/// pseudo-components, 100 mol/s at 420 K and 2 bar into a 20-stage column: distillate 40 mol/s, reflux ratio 3.
/// Same basis as the engine study `studies/r27_column_study.py`.
fn risol_oil_column_document(lib: &StencilLibrary) -> Option<Document> {
    let root = crate::data_prep::find_simdata_root()?;
    let curve = std::fs::read_to_string(root.join("components/assay/fixtures/synthetic_tbp.csv")).ok()?;
    let points: Vec<(f64, f64)> = curve
        .lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split(',').collect();
            Some((f.first()?.trim().parse().ok()?, f.get(1)?.trim().parse().ok()?))
        })
        .collect();
    let assay = crate::assay::Assay { name: "Synthetic".into(), points, sg: 0.85, cuts: 16, method: crate::assay::CritMethod::LeeKesler };
    let cuts = crate::assay::cut(&assay, crate::data_prep::load_component_catalog()).ok()?;
    let comps: Vec<Component> = cuts.iter().map(|c| c.component(&assay.name)).collect();
    let mut doc = risol_document("Oil column", comps, |doc, page| {
        let feed = pfd_place(doc, page, lib, "blk/source", 150.0, 330.0, 1.6, "Oil feed", &[])?;
        let column = pfd_place(doc, page, lib, "blk/column", 520.0, 330.0, 2.2, "T-101", &[])?;
        let top = pfd_place(doc, page, lib, "blk/sink", 860.0, 150.0, 1.6, "Light cut", &[])?;
        let bottom = pfd_place(doc, page, lib, "blk/sink", 860.0, 520.0, 1.6, "Heavy cut", &[])?;
        page.shape_mut(column)?.unit_op.as_mut()?.column = Some(ColumnSettings {
            stages: 20,
            condenser: "total".into(),
            reboiler: true,
            condenser_pressure: Quantity::new(1.5, "bar(a)"),
            stage_drop: Quantity::new(0.007, "delta_bar"),
            feed_stage: 10,
            specs: vec![ColumnSpec::new("distillate_rate", "", 40.0), ColumnSpec::new("reflux_ratio", "", 3.0)],
            ..Default::default()
        });
        let mut n = 0;
        let s1 = pfd_stream(doc, page, &mut n, feed, "outlet", column, "feed.1")?;
        pfd_stream(doc, page, &mut n, column, "overhead", top, "inlet")?;
        pfd_stream(doc, page, &mut n, column, "bottoms", bottom, "inlet")?;
        let mut q = 0;
        pfd_energy_stub(doc, page, &mut q, column, "condenser_duty", 60.0, 0.0)?;
        pfd_energy_stub(doc, page, &mut q, column, "reboiler_duty", 60.0, 0.0)?;
        let st = page.connector_mut(s1)?.stream.as_mut()?;
        st.specs.temperature = Some(Quantity::new(420.0 - 273.15, "\u{b0}C"));
        st.specs.pressure = Some(Quantity::new(2.0, "bar(a)"));
        st.specs.molar_flow = Some(Quantity::new(100.0, "mol/s"));
        for c in &cuts {
            st.specs.set_fraction(&c.id, c.mole_fraction);
        }
        pfd_title(doc, page, 280.0, 34.0, 620.0, "Oil column - 16 pseudo-components (RiSol example)", 20.0);
        pfd_title(doc, page, 380.0, 700.0, 760.0, "Feed: SimData synthetic TBP curve, SG 0.85, cut in Environment > Oil Assay. T-101: distillate 40 mol/s, reflux ratio 3. RiSol tab: Run All.", 11.0);
        Some(())
    })?;
    doc.assays.push(assay);
    Some(doc)
}

fn risol_absorber_stripper_document(lib: &StencilLibrary) -> Option<Document> {
    let comps = vec![
        Component::new("ethane", "Ethane", Some("74-84-0")),
        Component::new("propane", "Propane", Some("74-98-6")),
        Component::new("butane", "n-Butane", Some("106-97-8")),
        Component::new("pentane", "n-Pentane", Some("109-66-0")),
    ];
    risol_document("Absorber + Stripper", comps, |doc, page| {
        let makeup = pfd_place(doc, page, lib, "blk/source", 110.0, 120.0, 1.3, "Lean Oil Makeup", &[])?;
        let rec = pfd_place(doc, page, lib, "blk/recycle", 110.0, 220.0, 1.2, "R-1", &[])?;
        let mix = pfd_place(doc, page, lib, "blk/mixer", 240.0, 165.0, 1.3, "M-101", &[])?;
        let wet_gas = pfd_place(doc, page, lib, "blk/source", 110.0, 410.0, 1.3, "Wet Gas", &[])?;
        let absorber = pfd_place(doc, page, lib, "blk/column", 380.0, 300.0, 1.9, "T-101", &[])?;
        let lean_gas = pfd_place(doc, page, lib, "blk/sink", 540.0, 90.0, 1.3, "Lean Gas", &[])?;
        let e101 = pfd_place(doc, page, lib, "blk/heater", 530.0, 530.0, 1.15, "E-101", &[("outlet_temperature", "57", "\u{b0}C", false)])?;
        let stripper = pfd_place(doc, page, lib, "blk/column", 690.0, 300.0, 1.9, "T-102", &[])?;
        let ngl = pfd_place(doc, page, lib, "blk/sink", 860.0, 90.0, 1.3, "NGL Product", &[])?;
        let e102 = pfd_place(doc, page, lib, "blk/cooler", 840.0, 530.0, 1.15, "E-102", &[("outlet_temperature", "27", "\u{b0}C", false)])?;
        let p101 = pfd_place(doc, page, lib, "blk/pump", 960.0, 530.0, 1.15, "P-101", &[("outlet_pressure", "10", "bar(a)", false), ("efficiency", "0.75", "", false)])?;
        let spl = pfd_place(doc, page, lib, "blk/splitter", 1070.0, 540.0, 1.15, "SPL-1", &[("split_fraction", "0.90", "", false)])?;
        let purge = pfd_place(doc, page, lib, "blk/sink", 1180.0, 580.0, 1.3, "Purge", &[])?;

        // T-101: Absorber (Column only: no condenser, no reboiler; 2 feeds: lean oil top stage 1, wet gas bottom stage 10)
        page.shape_mut(absorber)?.unit_op.as_mut()?.column = Some(ColumnSettings {
            stages: 10,
            condenser: "none".into(),
            reboiler: false,
            condenser_pressure: Quantity::new(10.0, "bar(a)"),
            stage_drop: Quantity::new(0.0, "delta_bar"),
            feed_stage: 1,
            extra_feeds: vec![10],
            specs: Vec::new(),
            ..Default::default()
        });
        // T-102: Stripper (Reboiler only: no condenser, kettle reboiler, 1 DOF)
        page.shape_mut(stripper)?.unit_op.as_mut()?.column = Some(ColumnSettings {
            stages: 8,
            condenser: "none".into(),
            reboiler: true,
            condenser_pressure: Quantity::new(10.0, "bar(a)"),
            stage_drop: Quantity::new(0.0, "delta_bar"),
            feed_stage: 1,
            specs: vec![ColumnSpec::new("boilup_ratio", "", 0.5)],
            ..Default::default()
        });

        let mut n = 0;
        let s_mu = pfd_stream(doc, page, &mut n, makeup, "outlet", mix, "inlet.1")?;
        pfd_stream(doc, page, &mut n, rec, "outlet", mix, "inlet.2")?;
        pfd_stream(doc, page, &mut n, mix, "outlet", absorber, "feed.1")?;
        let s_wg = pfd_stream(doc, page, &mut n, wet_gas, "outlet", absorber, "feed.4")?;
        pfd_stream(doc, page, &mut n, absorber, "overhead", lean_gas, "inlet")?;
        pfd_stream(doc, page, &mut n, absorber, "bottoms", e101, "inlet")?;
        pfd_stream(doc, page, &mut n, e101, "outlet", stripper, "feed.1")?;
        pfd_stream(doc, page, &mut n, stripper, "overhead", ngl, "inlet")?;
        pfd_stream(doc, page, &mut n, stripper, "bottoms", e102, "inlet")?;
        pfd_stream(doc, page, &mut n, e102, "outlet", p101, "inlet")?;
        pfd_stream(doc, page, &mut n, p101, "outlet", spl, "inlet")?;
        let s_rec = pfd_stream(doc, page, &mut n, spl, "outlet.1", rec, "inlet")?;
        page.connector_mut(s_rec)?.routing = Routing::Dynamic;
        pfd_stream(doc, page, &mut n, spl, "outlet.2", purge, "inlet")?;

        let mut q = 0;
        pfd_energy_stub(doc, page, &mut q, e101, "duty", 0.0, 42.0)?;
        pfd_energy_stub(doc, page, &mut q, e102, "duty", 0.0, 42.0)?;
        pfd_energy_stub(doc, page, &mut q, p101, "power", 0.0, 42.0)?;
        pfd_energy_stub(doc, page, &mut q, stripper, "reboiler_duty", 50.0, 0.0)?;

        // Lean oil makeup: 5.0 mol/s n-Pentane (with 10% purge -> ~50 mol/s circulating lean oil)
        let st_mu = page.connector_mut(s_mu)?.stream.as_mut()?;
        st_mu.specs.temperature = Some(Quantity::new(27.0, "\u{b0}C"));
        st_mu.specs.pressure = Some(Quantity::new(10.0, "bar(a)"));
        st_mu.specs.molar_flow = Some(Quantity::new(5.0, "mol/s"));
        st_mu.specs.set_fraction("pentane", 1.0);

        // Wet gas feed: 50 mol/s at 37 °C, 10 bar(a)
        let st_wg = page.connector_mut(s_wg)?.stream.as_mut()?;
        st_wg.specs.temperature = Some(Quantity::new(37.0, "\u{b0}C"));
        st_wg.specs.pressure = Some(Quantity::new(10.0, "bar(a)"));
        st_wg.specs.molar_flow = Some(Quantity::new(50.0, "mol/s"));
        st_wg.specs.set_fraction("ethane", 0.45);
        st_wg.specs.set_fraction("propane", 0.35);
        st_wg.specs.set_fraction("butane", 0.20);

        pfd_title(doc, page, 580.0, 35.0, 620.0, "Lean-Oil Absorber + Stripper with Recycle (RiSol example)", 18.0);
        pfd_title(doc, page, 580.0, 680.0, 760.0, "T-101 is an Absorber (no condenser/reboiler, 0 DOF) and T-102 is a Stripper (reboiler only, 1 DOF); lean oil recycles via R-1.", 11.0);
        Some(())
    })
}

fn risol_r16b_equipment_document(lib: &StencilLibrary) -> Option<Document> {
    let comps = vec![
        Component::new("methane", "Methane", Some("74-82-8")),
        Component::new("ethane", "Ethane", Some("74-84-0")),
        Component::new("propane", "Propane", Some("74-98-6")),
        Component::new("butane", "n-Butane", Some("106-97-8")),
    ];
    risol_document("Equipment train", comps, |doc, page| {
        let feed = pfd_place(doc, page, lib, "blk/source", 100.0, 220.0, 1.3, "Wellhead Gas", &[])?;
        let pipe = pfd_place(doc, page, lib, "blk/pipe_segment", 240.0, 220.0, 1.2, "P-101", &[("length", "200", "m", false), ("diameter", "0.12", "m", false)])?;
        let ac = pfd_place(doc, page, lib, "blk/air_cooler", 400.0, 220.0, 1.2, "AC-101", &[("outlet_temperature", "15", "\u{b0}C", false), ("air_temperature", "10", "\u{b0}C", false), ("fan_power", "4", "kW", false)])?;
        let sep3 = pfd_place(doc, page, lib, "blk/separator_3phase", 560.0, 230.0, 1.3, "V-3PH", &[("pressure_drop", "0", "delta_bar", false)])?;
        let fe = pfd_place(doc, page, lib, "blk/flow_meter_orifice", 720.0, 140.0, 1.2, "FE-101", &[("beta_ratio", "0.5", "", false), ("diameter", "0.15", "m", false)])?;
        let cmp = pfd_place(doc, page, lib, "blk/compressor_multistage", 860.0, 140.0, 1.2, "K-201", &[("stages", "2", "", false), ("outlet_pressure", "50", "bar(a)", false), ("interstage_temperature", "45", "\u{b0}C", false)])?;
        let exp = pfd_place(doc, page, lib, "blk/expander", 1010.0, 140.0, 1.2, "EXP-101", &[("outlet_pressure", "20", "bar(a)", false), ("isentropic_efficiency", "0.80", "", false)])?;
        let sales = pfd_place(doc, page, lib, "blk/sink", 1160.0, 140.0, 1.3, "Sales Gas", &[])?;
        let fcv = pfd_place(doc, page, lib, "blk/control_valve", 720.0, 320.0, 1.2, "FCV-101", &[("pressure_drop", "3", "delta_bar", false)])?;
        let cs = pfd_place(doc, page, lib, "blk/component_splitter", 870.0, 320.0, 1.2, "CS-101", &[("recovery", "0.80", "", false)])?;
        let ngl_a = pfd_place(doc, page, lib, "blk/sink", 1040.0, 280.0, 1.3, "NGL Light", &[])?;
        let ngl_b = pfd_place(doc, page, lib, "blk/sink", 1040.0, 370.0, 1.3, "NGL Heavy", &[])?;
        let w_drn = pfd_place(doc, page, lib, "blk/sink", 720.0, 440.0, 1.3, "Heavy / Water", &[])?;

        let mut n = 0;
        let s1 = pfd_stream(doc, page, &mut n, feed, "outlet", pipe, "inlet")?;
        pfd_stream(doc, page, &mut n, pipe, "outlet", ac, "inlet")?;
        pfd_stream(doc, page, &mut n, ac, "outlet", sep3, "inlet.1")?;
        pfd_stream(doc, page, &mut n, sep3, "vapour", fe, "inlet")?;
        pfd_stream(doc, page, &mut n, fe, "outlet", cmp, "inlet")?;
        pfd_stream(doc, page, &mut n, cmp, "outlet", exp, "inlet")?;
        pfd_stream(doc, page, &mut n, exp, "outlet", sales, "inlet")?;
        pfd_stream(doc, page, &mut n, sep3, "light_liquid", fcv, "inlet")?;
        pfd_stream(doc, page, &mut n, fcv, "outlet", cs, "inlet")?;
        pfd_stream(doc, page, &mut n, cs, "outlet_a", ngl_a, "inlet")?;
        pfd_stream(doc, page, &mut n, cs, "outlet_b", ngl_b, "inlet")?;
        pfd_stream(doc, page, &mut n, sep3, "heavy_liquid", w_drn, "inlet")?;

        let mut q = 0;
        pfd_energy_stub(doc, page, &mut q, ac, "duty", 0.0, 42.0)?;
        pfd_energy_stub(doc, page, &mut q, exp, "power", 0.0, 42.0)?;
        pfd_energy_stub(doc, page, &mut q, cmp, "power", 0.0, 42.0)?;

        let st = page.connector_mut(s1)?.stream.as_mut()?;
        st.specs.temperature = Some(Quantity::new(45.0, "\u{b0}C"));
        st.specs.pressure = Some(Quantity::new(35.0, "bar(a)"));
        st.specs.molar_flow = Some(Quantity::new(50.0, "mol/s"));
        st.specs.set_fraction("methane", 0.45);
        st.specs.set_fraction("ethane", 0.20);
        st.specs.set_fraction("propane", 0.15);
        st.specs.set_fraction("butane", 0.20);

        pfd_title(doc, page, 580.0, 40.0, 680.0, "Equipment train: pipe, air cooler, 3-phase separator, orifice meter, expander and multistage compressor", 16.0);
        pfd_title(doc, page, 580.0, 520.0, 740.0, "V-3PH declares 2-phase VLE limit when VLLE is absent; FE-101 uses ISO 5167; FCV-101 computes IEC 60534 Kv/Cv; P-101 uses Colebrook-White.", 11.0);
        Some(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn risol_examples_are_typed_complete_and_checked() {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stencils");
        let lib = StencilLibrary::load_dir(&dir).library;
        for ex in RisolExample::ALL {
            let doc = ex.document(&lib).unwrap_or_else(|| panic!("{} needs stencils that are missing", ex.id()));
            let issues = crate::check::check_flowsheet(&doc, None);
            assert!(issues.iter().all(|i| i.severity != crate::check::Severity::Error), "{}: {:?}", ex.id(), issues.iter().map(|i| i.message.clone()).collect::<Vec<_>>());
            let model = crate::flowsheet::export_model(&doc, None).unwrap();
            assert!(model.blocks.len() >= 3 && model.streams.len() >= 2);
            assert_eq!(RisolExample::parse(ex.id()), Some(ex));
            assert_eq!(model.blocks.iter().any(|b| b.column.is_some()), matches!(ex, RisolExample::Depropanizer | RisolExample::AbsorberStripper | RisolExample::TwoColumns | RisolExample::OilColumn));
            if ex == RisolExample::GasCompression {
                let k = model.blocks.iter().find(|b| b.kind == crate::process::UnitOpKind::Compressor).expect("a compressor block");
                assert_eq!(k.tag, "K-101");
                assert_eq!(model.streams.len(), 3);
                assert!(model.streams.iter().any(|s| s.name == "Q-1"));
                let p_out = k.params.get("outlet_pressure").and_then(|p| p.value).unwrap();
                assert!((p_out - 3.0e6).abs() < 1.0, "{p_out}");
            }
        }
        let model = crate::flowsheet::export_model(&RisolExample::Depropanizer.document(&lib).unwrap(), None).unwrap();
        let col = model.blocks.iter().find_map(|b| b.column.clone()).unwrap();
        assert_eq!(col["stages"], 20);
        assert_eq!(col["pressure"]["condenser"], 1.6e6);
        assert_eq!(col["specs"][0]["kind"], "overhead_purity");
        assert_eq!(col["specs"][0]["component"], "propane");
        assert_eq!(col["feeds"][0]["stage"], 10);
    }

    #[test]
    fn pid_page_uses_stencils_and_glues_everything() {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stencils");
        let lib = StencilLibrary::load_dir(&dir).library;
        let doc = example_document_with(&lib);
        assert_eq!(doc.pages[1].name, "P&ID");
        let page = &doc.pages[1];
        let symbols = page.shapes.iter().filter(|s| matches!(s.kind, ShapeKind::Stencil(_))).count();
        assert_eq!(symbols, 9);
        for c in &page.connectors {
            for ep in [&c.start, &c.end] {
                if let Some(id) = ep.attached_shape() {
                    let s = page.shape(id).expect("glued to an existing shape");
                    if let Endpoint::Attached { point, .. } = ep {
                        assert!(*point < s.connection_point_count(), "bad port on {}", s.text);
                    }
                }
            }
        }
        // The PFD page follows the P&ID page and is a complete, checked flowsheet.
        assert_eq!(doc.pages[2].name, "PFD");
        let issues = crate::check::check_flowsheet(&doc, Some(2));
        assert!(issues.is_empty(), "{issues:#?}");
        let m = crate::flowsheet::export_model(&doc, Some(2)).unwrap();
        assert_eq!((m.blocks.len(), m.streams.len(), m.components.len()), (6, 5, 2));
        for b in &m.blocks {
            assert!(b.ports.iter().any(|p| p.kind == crate::process::PortKind::Material), "{} has typed ports", b.tag);
        }
        assert!(doc.pages[2].shapes.iter().filter(|s| s.unit_op.is_some()).all(|s| matches!(s.kind, ShapeKind::Stencil(_))));
        // The P&ID page has typed symbols but no process streams (its lines are plain).
        assert_eq!(crate::flowsheet::export_counts(&doc, Some(1)).1, 0);
        // Without stencils there is no P&ID page.
        assert_eq!(example_document_with(&StencilLibrary::default()).pages.len(), 2);
    }

    #[test]
    fn example_is_consistent() {
        let doc = example_document();
        let page = &doc.pages[0];
        for c in &page.connectors {
            for ep in [&c.start, &c.end] {
                if let Some(id) = ep.attached_shape() {
                    assert!(page.shape(id).is_some(), "connector glued to a missing shape");
                }
                assert!(page.endpoint_position(ep).is_some());
            }
        }
        assert!(doc.next_id > page.max_id());
    }
}
