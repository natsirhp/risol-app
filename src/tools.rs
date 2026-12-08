//! The tool layer: everything an agent (or script) can do to a diagram, as
//! named tools with JSON arguments and JSON results. The same tools are
//! served three ways: headless by the MCP server (`flowdraft --mcp`), to a
//! running window by the control channel (`--control PORT`), and through
//! `--mcp --connect PORT`, which forwards to that window.
//!
//! Everything here goes through the [`Editor`], so every change is an undo
//! step in the window, and nothing here knows about a GUI.

use crate::check::check_flowsheet;
use crate::export;
use crate::contract::{self, Acceleration, PackageMode, UnitSetName};
use crate::flowsheet::{self, ResultsFile};
use crate::solver_run::{self, RunOutcome, RunState, Scope, SolverSetup};
use crate::geometry::{Point, Vec2};
use crate::io;
use crate::model::{Document, Endpoint, ItemId, ItemRef, Routing, Shape, ShapeKind};
use crate::process::{Component, PortDirection, PortInfo, PortKind, Quantity, StreamRole, StreamSpecs, UnitOp, UnitOpKind, UnitParam};
use crate::stencil::StencilLibrary;
use crate::Editor;
use serde_json::{json, Map, Value};
use std::path::{Component as PathPart, Path, PathBuf};

/// What a tool call works on. A window lends its own editor, stencils and
/// file name; the headless [`Session`] owns them.
pub struct ToolContext<'a> {
    pub editor: &'a mut Editor,
    pub lib: &'a StencilLibrary,
    pub path: &'a mut Option<PathBuf>,
    /// Files may only be read and written below this folder (None = no file
    /// access at all).
    pub allow: Option<&'a Path>,
    /// Set when the whole document was replaced (new, open): the window
    /// then resets its view.
    pub replaced: &'a mut bool,
    /// The solver command and the engine run (the window's, or the session's).
    pub solver: &'a mut SolverSetup,
}

/// A headless working session: one document, the shipped stencils.
pub struct Session {
    pub editor: Editor,
    pub lib: StencilLibrary,
    pub path: Option<PathBuf>,
    pub allow: Option<PathBuf>,
    pub solver: SolverSetup,
}

impl Session {
    pub fn new(allow: Option<PathBuf>) -> Self {
        let lib = StencilLibrary::find_default_dir().map(|d| StencilLibrary::load_dir(&d).library).unwrap_or_default();
        let solver = SolverSetup { command: std::env::var("FLOWDRAFT_SOLVER").unwrap_or_default(), ..Default::default() };
        Self { editor: Editor::default(), lib, path: None, allow, solver }
    }

    pub fn call(&mut self, tool: &str, args: Value) -> Result<Value, String> {
        let mut replaced = false;
        let mut ctx = ToolContext { editor: &mut self.editor, lib: &self.lib, path: &mut self.path, allow: self.allow.as_deref(), replaced: &mut replaced, solver: &mut self.solver };
        call_tool(&mut ctx, tool, &args)
    }
}

// ----------------------------------------------------------------------
// Paths
// ----------------------------------------------------------------------

fn normalise(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in p.components() {
        match part {
            PathPart::ParentDir => {
                out.pop();
            }
            PathPart::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// The real location of `p` as far as it exists (symbolic links resolved),
/// with the not-yet-existing tail appended.
fn resolve_existing(p: &Path) -> PathBuf {
    let mut tail = Vec::new();
    let mut cur = p.to_path_buf();
    loop {
        if let Ok(real) = cur.canonicalize() {
            let mut out = real;
            for t in tail.iter().rev() {
                out.push(t);
            }
            return out;
        }
        match (cur.file_name().map(|n| n.to_os_string()), cur.parent().map(|p| p.to_path_buf())) {
            (Some(name), Some(parent)) => {
                tail.push(name);
                cur = parent;
            }
            _ => return p.to_path_buf(),
        }
    }
}

/// A file path from a tool argument, kept inside the allowed folder:
/// relative paths start there, `..` and links cannot leave it.
pub fn resolve_path(allow: Option<&Path>, given: &str) -> Result<PathBuf, String> {
    let Some(dir) = allow else {
        return Err("File access is not enabled. Start FlowDraft with --allow-path FOLDER to allow files below that folder.".into());
    };
    if given.trim().is_empty() {
        return Err("A file path is needed.".into());
    }
    let root = resolve_existing(&normalise(dir));
    let wanted = Path::new(given);
    let joined = if wanted.is_absolute() { normalise(wanted) } else { normalise(&dir.join(wanted)) };
    let real = resolve_existing(&joined);
    if real.starts_with(&root) {
        Ok(real)
    } else {
        Err(format!("\"{given}\" is outside the allowed folder ({}).", dir.display()))
    }
}

// ----------------------------------------------------------------------
// Argument helpers
// ----------------------------------------------------------------------

fn arg_str<'a>(a: &'a Value, key: &str) -> Option<&'a str> {
    a.get(key).and_then(|v| v.as_str())
}

fn need_str<'a>(a: &'a Value, key: &str) -> Result<&'a str, String> {
    arg_str(a, key).ok_or_else(|| format!("The argument \"{key}\" (text) is required."))
}

fn arg_f32(a: &Value, key: &str) -> Option<f32> {
    a.get(key).and_then(|v| v.as_f64()).map(|v| v as f32)
}

fn item_id(v: &Value) -> Result<ItemId, String> {
    match v {
        Value::Number(n) => n.as_u64().map(ItemId).ok_or_else(|| format!("{n} is not an id.")),
        Value::String(s) => flowsheet::parse_id(s).ok_or_else(|| format!("\"{s}\" is not an id.")),
        other => Err(format!("{other} is not an id.")),
    }
}

fn need_id(a: &Value, key: &str) -> Result<ItemId, String> {
    item_id(a.get(key).ok_or_else(|| format!("The argument \"{key}\" (an id) is required."))?)
}

/// Make `page` (1-based, optional) the current page; returns its index.
fn select_page(ctx: &mut ToolContext, a: &Value) -> Result<usize, String> {
    if let Some(p) = a.get("page").and_then(|v| v.as_u64()) {
        let n = ctx.editor.doc.pages.len();
        if p == 0 || p as usize > n {
            return Err(format!("The diagram has {n} page(s); there is no page {p}."));
        }
        ctx.editor.set_page(p as usize - 1);
    }
    Ok(ctx.editor.page_index())
}

fn page_of(doc: &Document, id: ItemId) -> Option<usize> {
    doc.pages.iter().position(|p| p.contains_item(id))
}

fn page_arg_index(doc: &Document, a: &Value) -> Result<usize, String> {
    match a.get("page").and_then(|v| v.as_u64()) {
        Some(p) if p >= 1 && (p as usize) <= doc.pages.len() => Ok(p as usize - 1),
        Some(p) => Err(format!("The diagram has {} page(s); there is no page {p}.", doc.pages.len())),
        None => Ok(0),
    }
}

/// A quantity from `{"value": 25, "unit": "°C"}`, `[25, "°C"]` or `"25 °C"`.
fn parse_quantity(v: &Value) -> Result<Quantity, String> {
    match v {
        Value::Object(o) => {
            let value = o.get("value").and_then(|v| v.as_f64()).ok_or("A quantity needs a numeric \"value\".")?;
            let unit = o.get("unit").and_then(|u| u.as_str()).ok_or("A quantity needs a \"unit\".")?;
            Ok(Quantity::new(value, unit))
        }
        Value::Array(a) if a.len() == 2 => Ok(Quantity::new(a[0].as_f64().ok_or("The first item must be a number.")?, a[1].as_str().ok_or("The second item must be a unit.")?)),
        Value::String(s) => {
            let (num, unit) = s.trim().split_once(char::is_whitespace).ok_or_else(|| format!("\"{s}\" should look like \"25 °C\"."))?;
            Ok(Quantity::new(num.replace(',', ".").parse::<f64>().map_err(|_| format!("\"{num}\" is not a number."))?, unit.trim()))
        }
        other => Err(format!("{other} is not a quantity (use {{\"value\": 25, \"unit\": \"°C\"}}).")),
    }
}

/// Stream specs from JSON: temperature (T), pressure (P), molar_flow
/// (flow_molar), mass_flow (flow_mass) as quantities; vapour_fraction;
/// composition as {"water": 0.7}; basis "mole" or "mass".
pub fn specs_from_json(v: &Value) -> Result<StreamSpecs, String> {
    let o = v.as_object().ok_or("specs must be an object.")?;
    let mut s = StreamSpecs::default();
    for (k, val) in o {
        match k.as_str() {
            "temperature" | "T" => s.temperature = Some(parse_quantity(val)?),
            "pressure" | "P" => s.pressure = Some(parse_quantity(val)?),
            "molar_flow" | "flow_molar" => s.molar_flow = Some(parse_quantity(val)?),
            "mass_flow" | "flow_mass" => s.mass_flow = Some(parse_quantity(val)?),
            "vapour_fraction" => s.vapour_fraction = Some(val.as_f64().ok_or("vapour_fraction must be a number.")?),
            "composition" => {
                for (c, f) in val.as_object().ok_or("composition must be an object like {\"water\": 0.7}.")? {
                    s.set_fraction(c, f.as_f64().ok_or_else(|| format!("The fraction of \"{c}\" must be a number."))?);
                }
            }
            "basis" => {
                s.basis = match val.as_str() {
                    Some("mole") => crate::process::Basis::Mole,
                    Some("mass") => crate::process::Basis::Mass,
                    _ => return Err("basis must be \"mole\" or \"mass\".".into()),
                }
            }
            other => return Err(format!("Unknown spec \"{other}\".")),
        }
    }
    Ok(s)
}

/// Parameters from `{"outlet_pressure": {"value": 5, "unit": "bar(g)"}, "efficiency": 0.75,
/// "duty": {"calculated": true, "unit": "kW"}}`.
fn params_from_json(v: &Value) -> Result<Vec<UnitParam>, String> {
    let o = v.as_object().ok_or("params must be an object.")?;
    let mut out = Vec::new();
    for (name, val) in o {
        let p = match val {
            Value::Number(n) => UnitParam::spec(name, &n.to_string(), "-"),
            Value::String(s) => match parse_quantity(val) {
                Ok(q) => UnitParam::spec(name, &q.value.to_string(), &q.unit),
                Err(_) => UnitParam::spec(name, s, ""),
            },
            Value::Object(m) => {
                let value = match m.get("value") {
                    Some(Value::Number(n)) => n.to_string(),
                    Some(Value::String(s)) => s.clone(),
                    _ => String::new(),
                };
                let unit = m.get("unit").and_then(|u| u.as_str()).unwrap_or("-");
                let calc = m.get("calculated").and_then(|c| c.as_bool()).unwrap_or(false);
                UnitParam { label: name.clone(), value, unit: unit.to_string(), calculated: calc }
            }
            other => return Err(format!("The parameter \"{name}\" has an unusable value {other}.")),
        };
        out.push(p);
    }
    Ok(out)
}

fn merge_unit_op(shape: &mut Shape, kind: Option<UnitOpKind>, params: Vec<UnitParam>) {
    let op = shape.unit_op.get_or_insert_with(|| UnitOp::new(kind.unwrap_or_default()));
    if let Some(k) = kind {
        op.kind = k;
    }
    for p in params {
        match op.params.iter_mut().find(|q| q.label == p.label) {
            Some(q) => *q = p,
            None => op.params.push(p),
        }
    }
}

fn parse_kind(s: &str) -> Result<UnitOpKind, String> {
    UnitOpKind::parse(s).ok_or_else(|| format!("Unknown block kind \"{s}\". Kinds: {}.", UnitOpKind::ALL.iter().map(|k| k.as_str()).collect::<Vec<_>>().join(", ")))
}

fn parse_role(s: &str) -> Result<StreamRole, String> {
    StreamRole::parse(s).ok_or_else(|| format!("Unknown stream role \"{s}\" (material, energy, signal or line)."))
}

fn parse_shape_kind(s: &str) -> Result<ShapeKind, String> {
    Ok(match s.to_lowercase().replace([' ', '-'], "_").as_str() {
        "rectangle" => ShapeKind::Rectangle,
        "rounded_rectangle" => ShapeKind::RoundedRectangle,
        "ellipse" => ShapeKind::Ellipse,
        "diamond" => ShapeKind::Diamond,
        "triangle" => ShapeKind::Triangle,
        "text_box" | "textbox" => ShapeKind::TextBox,
        "container" => ShapeKind::Container,
        "callout" => ShapeKind::Callout,
        other => return Err(format!("Unknown shape \"{other}\". Use a stencil id (see list_stencils) or rectangle, rounded_rectangle, ellipse, diamond, triangle, text_box.")),
    })
}

fn port_json(p: &PortInfo) -> Value {
    let mut o = json!({ "id": p.id, "direction": serde_json::to_value(p.direction).unwrap_or(Value::Null), "kind": serde_json::to_value(p.kind).unwrap_or(Value::Null) });
    if !p.label.is_empty() {
        o["label"] = json!(p.label);
    }
    o
}

fn block_json(s: &Shape) -> Value {
    let stencil = match &s.kind {
        ShapeKind::Stencil(id) => Some(id.clone()),
        _ => None,
    };
    json!({
        "id": s.id.0,
        "tag": s.tag(),
        "text": s.text,
        "kind": s.unit_op.as_ref().map(|o| o.kind.as_str()),
        "stencil": stencil,
        "center": [s.center.x, s.center.y],
        "size": [s.size.x, s.size.y],
        "rotation": s.rotation,
        "unit_op": s.unit_op.as_ref().map(|o| serde_json::to_value(o).unwrap_or(Value::Null)),
        "ports": s.port_infos().iter().map(port_json).collect::<Vec<_>>(),
        "data": s.data.iter().map(|d| (d.label.clone(), json!(d.value))).collect::<Map<_, _>>(),
    })
}

fn end_json(doc: &Document, page: usize, ep: &Endpoint) -> Value {
    match ep {
        Endpoint::Free { at } => json!({ "free": [at.x, at.y] }),
        Endpoint::Dynamic { shape } => json!({ "block": shape.0 }),
        Endpoint::Attached { shape, point } => {
            let port = doc.pages[page].shape(*shape).map(|s| s.port_info(*point).id);
            json!({ "block": shape.0, "port": port })
        }
    }
}

fn stream_json(doc: &Document, page: usize, c: &crate::model::Connector) -> Value {
    json!({
        "id": c.id.0,
        "role": c.stream_role().as_str(),
        "stream": c.stream.as_ref().map(|s| serde_json::to_value(s).unwrap_or(Value::Null)),
        "from": end_json(doc, page, &c.start),
        "to": end_json(doc, page, &c.end),
        "text": c.text,
    })
}

/// Find a block by id (number, or text of a number) or by its tag, on
/// `page` first, then anywhere.
fn find_block(doc: &Document, page: usize, v: &Value) -> Result<(usize, ItemId), String> {
    if let Ok(id) = item_id(v) {
        if let Some(p) = page_of(doc, id) {
            if doc.pages[p].shape(id).is_some() {
                return Ok((p, id));
            }
        }
    }
    if let Some(tag) = v.as_str() {
        let order = std::iter::once(page).chain((0..doc.pages.len()).filter(|i| *i != page));
        for p in order {
            if let Some(s) = doc.pages[p].shapes.iter().find(|s| s.tag() == tag && s.unit_op.is_some()).or_else(|| doc.pages[p].shapes.iter().find(|s| s.tag() == tag)) {
                return Ok((p, s.id));
            }
        }
    }
    Err(format!("No block {v} (use its id or its tag)."))
}

/// An endpoint `{block, port}`: port by id or index; no port = glued to the whole shape.
fn endpoint(doc: &Document, page: usize, v: &Value) -> Result<(usize, Endpoint), String> {
    let o = v.as_object().ok_or("An end must be an object like {\"block\": \"P-101\", \"port\": \"suction\"}.")?;
    let (p, id) = find_block(doc, page, o.get("block").ok_or("An end needs a \"block\".")?)?;
    let shape = doc.pages[p].shape(id).ok_or("The block disappeared.")?;
    let ep = match o.get("port") {
        None | Some(Value::Null) => Endpoint::Dynamic { shape: id },
        Some(Value::Number(n)) => {
            let i = n.as_u64().unwrap_or(u64::MAX) as usize;
            if i >= shape.connection_point_count() {
                return Err(format!("{} has no port number {i}.", block_name(shape)));
            }
            Endpoint::Attached { shape: id, point: i }
        }
        Some(Value::String(s)) => match shape.port_index(s) {
            Some(i) => Endpoint::Attached { shape: id, point: i },
            None => {
                let ids: Vec<String> = shape.port_infos().into_iter().map(|p| p.id).collect();
                return Err(format!("{} has no port \"{s}\" (ports: {}).", block_name(shape), ids.join(", ")));
            }
        },
        Some(other) => return Err(format!("{other} is not a port id.")),
    };
    Ok((p, ep))
}

fn block_name(s: &Shape) -> String {
    let t = s.tag();
    if t.is_empty() {
        format!("shape {}", s.id.0)
    } else {
        t
    }
}

fn ports_from_json(v: &Value) -> Result<(Vec<Point>, Vec<PortInfo>), String> {
    let list = v.as_array().ok_or("ports must be a list.")?;
    let mut pts = Vec::new();
    let mut info = Vec::new();
    for p in list {
        let o = p.as_object().ok_or("Each port must be an object.")?;
        let at = o.get("at").and_then(|a| a.as_array()).filter(|a| a.len() == 2).ok_or("Each port needs \"at\": [x, y] as fractions of the shape (0..1 from the top-left).")?;
        pts.push(Point::new(at[0].as_f64().unwrap_or(0.5) as f32 - 0.5, at[1].as_f64().unwrap_or(0.5) as f32 - 0.5));
        let direction = match o.get("direction").and_then(|d| d.as_str()) {
            Some("inlet") => PortDirection::Inlet,
            Some("outlet") => PortDirection::Outlet,
            Some("bidirectional") | None => PortDirection::Bidirectional,
            Some(d) => return Err(format!("Unknown port direction \"{d}\".")),
        };
        let kind = match o.get("kind").and_then(|d| d.as_str()) {
            Some("material") => PortKind::Material,
            Some("energy") => PortKind::Energy,
            Some("signal") => PortKind::Signal,
            Some("any") | None => PortKind::Any,
            Some(k) => return Err(format!("Unknown port kind \"{k}\".")),
        };
        info.push(PortInfo::new(o.get("id").and_then(|i| i.as_str()).unwrap_or(""), direction, kind, o.get("label").and_then(|l| l.as_str()).unwrap_or("")));
    }
    Ok((pts, info))
}

// ----------------------------------------------------------------------
// The tools
// ----------------------------------------------------------------------

/// Run a tool. Errors are plain sentences meant for the agent to read.
pub fn call_tool(ctx: &mut ToolContext, tool: &str, a: &Value) -> Result<Value, String> {
    match tool {
        "new" => {
            ctx.editor.load(Document::new());
            *ctx.path = None;
            *ctx.replaced = true;
            Ok(json!({ "ok": true }))
        }
        "open" => {
            let p = resolve_path(ctx.allow, need_str(a, "path")?)?;
            let doc = io::load_document(&p)?;
            ctx.editor.load(doc);
            *ctx.path = Some(p.clone());
            *ctx.replaced = true;
            Ok(json!({ "ok": true, "path": p.display().to_string(), "pages": ctx.editor.doc.pages.len() }))
        }
        "save" => {
            let target = match arg_str(a, "path") {
                Some(p) => resolve_path(ctx.allow, p)?,
                None => ctx.path.clone().ok_or("The diagram has no file yet: give a path.")?,
            };
            io::save_document(&ctx.editor.doc, &target)?;
            ctx.editor.dirty = false;
            *ctx.path = Some(target.clone());
            Ok(json!({ "ok": true, "path": target.display().to_string() }))
        }
        "export_svg" | "export_png" | "render_page" => {
            let p = resolve_path(ctx.allow, need_str(a, "path")?)?;
            let page = page_arg_index_current(ctx, a)?;
            if tool == "export_svg" {
                export::export_sheet_svg(&ctx.editor.doc, page, ctx.lib, &p)?;
            } else {
                let scale = arg_f32(a, "scale").unwrap_or(if tool == "render_page" { 1.0 } else { 2.0 }).clamp(0.25, 8.0);
                export::export_sheet_png(&ctx.editor.doc, page, ctx.lib, &p, scale)?;
            }
            Ok(json!({ "ok": true, "path": p.display().to_string(), "page": page + 1 }))
        }
        "list_stencils" => {
            let cat = arg_str(a, "category").map(|c| c.to_lowercase());
            let q = arg_str(a, "search").unwrap_or("").to_lowercase();
            let list: Vec<Value> = ctx
                .lib
                .stencils
                .iter()
                .filter(|d| cat.as_ref().is_none_or(|c| d.category.to_lowercase() == *c))
                .filter(|d| q.is_empty() || d.name.to_lowercase().contains(&q) || d.id.to_lowercase().contains(&q))
                .map(|d| {
                    json!({
                        "id": d.id, "name": d.name, "category": d.category,
                        "size": [d.default_size.x, d.default_size.y],
                        "kind": d.unit_op.as_ref().map(|o| o.kind.as_str()),
                        "ports": d.port_info.iter().enumerate().map(|(i, p)| { let mut q = p.clone(); if q.id.is_empty() { q.id = format!("p{i}"); } port_json(&q) }).collect::<Vec<_>>(),
                    })
                })
                .collect();
            Ok(json!({ "categories": ctx.lib.categories(), "stencils": list }))
        }
        "add_block" => add_block(ctx, a),
        "add_stream" => add_stream(ctx, a),
        "set_properties" => set_properties(ctx, a),
        "get_properties" => {
            let id = need_id(a, "id")?;
            let page = page_of(&ctx.editor.doc, id).ok_or_else(|| format!("No item with id {}.", id.0))?;
            let p = &ctx.editor.doc.pages[page];
            let mut v = match p.item(id) {
                Some(ItemRef::Shape(s)) => {
                    let mut v = block_json(s);
                    v["type"] = json!("shape");
                    v["result"] = ctx.editor.doc.block_result(id).map(|r| serde_json::to_value(r).unwrap_or(Value::Null)).unwrap_or(Value::Null);
                    v
                }
                Some(ItemRef::Connector(c)) => {
                    let mut v = stream_json(&ctx.editor.doc, page, c);
                    v["type"] = json!("connector");
                    v["result"] = ctx.editor.doc.stream_result(id).map(|r| serde_json::to_value(r).unwrap_or(Value::Null)).unwrap_or(Value::Null);
                    v
                }
                None => return Err(format!("No item with id {}.", id.0)),
            };
            v["page"] = json!(page + 1);
            Ok(v)
        }
        "delete" => {
            let ids: Vec<ItemId> = match a.get("ids") {
                Some(Value::Array(l)) => l.iter().map(item_id).collect::<Result<_, _>>()?,
                _ => vec![need_id(a, "id").map_err(|_| "Give \"ids\": [..] (or \"id\").".to_string())?],
            };
            let mut deleted = 0;
            for id in ids {
                let page = page_of(&ctx.editor.doc, id).ok_or_else(|| format!("No item with id {}.", id.0))?;
                ctx.editor.set_page(page);
                ctx.editor.set_selection(vec![id]);
                if ctx.editor.delete_selection() {
                    deleted += 1;
                }
            }
            Ok(json!({ "deleted": deleted }))
        }
        "move" => {
            let id = need_id(a, "id")?;
            let page = page_of(&ctx.editor.doc, id).ok_or_else(|| format!("No item with id {}.", id.0))?;
            let s = ctx.editor.doc.pages[page].shape(id).cloned().ok_or("Only shapes can be moved (streams follow their blocks).")?;
            ctx.editor.set_page(page);
            let centre = match (arg_f32(a, "x"), arg_f32(a, "y"), arg_f32(a, "dx"), arg_f32(a, "dy")) {
                (Some(x), Some(y), None, None) => Point::new(x, y),
                (None, None, dx, dy) if dx.is_some() || dy.is_some() => Point::new(s.center.x + dx.unwrap_or(0.0), s.center.y + dy.unwrap_or(0.0)),
                _ => return Err("Give x and y (the new centre) or dx and dy (how far to move).".into()),
            };
            ctx.editor.set_geometry("move", id, centre, s.size, s.rotation);
            ctx.editor.history.break_merge();
            Ok(json!({ "id": id.0, "center": [centre.x, centre.y] }))
        }
        "check_flowsheet" => {
            let page = match a.get("page").and_then(|v| v.as_u64()) {
                Some(p) if p >= 1 => Some(p as usize - 1),
                _ => None,
            };
            let issues = check_flowsheet(&ctx.editor.doc, page);
            let list: Vec<Value> = issues
                .iter()
                .map(|i| json!({ "severity": format!("{:?}", i.severity).to_lowercase(), "kind": format!("{:?}", i.kind), "target": i.target.0, "page": i.page + 1, "message": i.message }))
                .collect();
            Ok(json!({ "ok": issues.is_empty(), "issues": list }))
        }
        "export_model" => {
            let page = match a.get("page").and_then(|v| v.as_u64()) {
                Some(p) if p >= 1 => Some(p as usize - 1),
                _ => None,
            };
            let model = flowsheet::export_model(&ctx.editor.doc, page)?;
            match arg_str(a, "path") {
                Some(p) => {
                    let p = resolve_path(ctx.allow, p)?;
                    std::fs::write(&p, model.to_json()?).map_err(|e| format!("Could not write {}: {e}", p.display()))?;
                    Ok(json!({ "ok": true, "path": p.display().to_string(), "blocks": model.blocks.len(), "streams": model.streams.len() }))
                }
                None => Ok(contract::model_to_value(&model)),
            }
        }
        "apply_results" => {
            let results: ResultsFile = match (arg_str(a, "path"), a.get("results")) {
                (Some(p), _) => {
                    let p = resolve_path(ctx.allow, p)?;
                    ResultsFile::from_json(&std::fs::read_to_string(&p).map_err(|e| format!("Could not open {}: {e}", p.display()))?)?
                }
                (None, Some(r)) => ResultsFile::from_json(&r.to_string())?,
                _ => return Err("Give \"path\" (a results file) or \"results\" (the results object).".into()),
            };
            let r = ctx.editor.apply_results(&results);
            Ok(json!({ "status": format!("{:?}", r.status).to_lowercase(), "streams": r.streams, "blocks": r.blocks, "unknown_ids": r.unknown, "messages": r.messages.iter().map(|m| m.text.clone()).collect::<Vec<_>>() }))
        }
        "clear_results" => Ok(json!({ "cleared": ctx.editor.clear_results() })),
        "set_components" => {
            let list = a.get("components").and_then(|c| c.as_array()).ok_or("\"components\" must be a list of {id, name, cas?}.")?;
            let mut out = Vec::new();
            for c in list {
                let id = c.get("id").and_then(|i| i.as_str()).map(str::trim).filter(|i| !i.is_empty()).ok_or("Every component needs an id.")?;
                if out.iter().any(|x: &Component| x.id == id) {
                    return Err(format!("The component id \"{id}\" is used twice."));
                }
                out.push(Component::new(id, c.get("name").and_then(|n| n.as_str()).unwrap_or(id), c.get("cas").and_then(|n| n.as_str())));
            }
            let n = out.len();
            ctx.editor.set_components(out);
            Ok(json!({ "components": n }))
        }
        "set_environment" => set_environment(ctx, a),
        "set_unit_set" => {
            let name = need_str(a, "name")?;
            let u = UnitSetName::parse(name).ok_or_else(|| format!("Unknown unit set \"{name}\" (use SI, Metric, US, Field or Custom)."))?;
            ctx.editor.set_unit_set(u);
            Ok(json!({ "unitSet": u.as_str() }))
        }
        "set_solver_options" => set_solver_options(ctx, a),
        "run_solver" => {
            start_run(ctx, a)?;
            loop {
                ctx.solver.run.poll();
                if let Some(o) = ctx.solver.run.take_outcome() {
                    return Ok(finish_run(ctx.editor, &ctx.solver.run.state, o));
                }
                if !ctx.solver.run.is_running() {
                    return Err("The engine run ended without an outcome.".into());
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        "get_run_log" => Ok(run_log(ctx, a)),
        "abort_run" => {
            let sent = ctx.solver.run.abort();
            Ok(json!({ "aborted": sent, "running": ctx.solver.run.is_running(), "reason": if sent { Value::Null } else { json!("no run is in progress (or an abort was already sent)") } }))
        }
        "inspect_document" => Ok(inspect(ctx)),
        "generate_report" => {
            let kind_str = a.get("kind").and_then(|v| v.as_str()).unwrap_or("stream");
            let kind = crate::reports::ReportKind::from_key(kind_str).ok_or_else(|| format!("Unknown report kind \"{kind_str}\""))?;
            let fmt = a.get("format").and_then(|v| v.as_str()).unwrap_or("csv");
            let tbl = crate::reports::build_report(&ctx.editor.doc, 0, kind);
            let hdr = crate::reports::ReportHeader::default();
            let content = match fmt.to_ascii_lowercase().as_str() {
                "html" => crate::reports::to_html(&tbl, &hdr),
                _ => crate::reports::to_csv(&tbl, &hdr),
            };
            if let Some(path) = a.get("path").and_then(|v| v.as_str()) {
                let p = resolve_path(ctx.allow.as_deref(), path)?;
                std::fs::write(&p, &content).map_err(|e| format!("Could not write {}: {e}", p.display()))?;
                Ok(json!({ "ok": true, "path": p.to_string_lossy(), "rows": tbl.rows.len() }))
            } else {
                Ok(json!({ "title": tbl.title, "headers": tbl.headers, "rows": tbl.rows, "content": content }))
            }
        }
        "get_moniker" => {
            let obj = arg_str(a, "object").ok_or_else(|| "Missing \"object\" argument.".to_string())?;
            let section = a.get("section").and_then(|v| v.as_str()).unwrap_or("params");
            let prop = a.get("property").and_then(|v| v.as_str()).unwrap_or("");
            let page = &ctx.editor.doc.pages[0].name;
            Ok(json!({ "moniker": crate::contract::moniker(page, obj, section, prop) }))
        }
        other => Err(format!("Unknown tool \"{other}\".")),
    }
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

fn set_environment(ctx: &mut ToolContext, a: &Value) -> Result<Value, String> {
    let mut env = ctx.editor.doc.environment.clone();
    if let Some(p) = a.get("propertyPackage").or_else(|| a.get("property_package")).and_then(Value::as_str) {
        if p.trim().is_empty() {
            return Err("The property package must not be empty.".into());
        }
        env.property_package = p.trim().to_string();
        // a package FlowDraft does not list is a custom one unless the caller says otherwise
        env.package_mode = if contract::PACKAGES.iter().any(|(id, _)| *id == env.property_package) { PackageMode::Predefined } else { PackageMode::Custom };
    }
    if let Some(m) = a.get("packageMode").or_else(|| a.get("package_mode")).and_then(Value::as_str) {
        env.package_mode = match m {
            "predefined" => PackageMode::Predefined,
            "custom" => PackageMode::Custom,
            other => return Err(format!("packageMode must be \"predefined\" or \"custom\", not \"{other}\".")),
        };
    }
    if let Some(n) = a.get("name").and_then(Value::as_str) {
        env.name = n.to_string();
    }
    if let Some(cm) = a.get("customModels") {
        env.custom_models = (!cm.is_null()).then(|| cm.clone());
    }
    if let Some(Value::Object(o)) = a.get("options") {
        for (k, v) in o {
            match k.as_str() {
                "checkFreezeOut" => env.options.check_freeze_out = v.as_bool().ok_or("checkFreezeOut must be true or false.")?,
                "emulsionEnabled" => env.options.emulsion_enabled = v.as_bool().ok_or("emulsionEnabled must be true or false.")?,
                "freezeOutDelta_K" => env.options.freeze_out_delta_k = num(v).ok_or("freezeOutDelta_K must be a number.")?,
                "phaseTolerancePct" => {
                    env.options.phase_tolerance_pct = num(v).filter(|x| *x >= 0.0).ok_or("phaseTolerancePct must be a number, 0 or more.")?;
                }
                other => return Err(format!("Unknown environment option \"{other}\".")),
            }
        }
    }
    let unit_set = ctx.editor.doc.unit_set;
    ctx.editor.set_environment(env.clone(), unit_set);
    Ok(json!({ "environment": env }))
}

fn set_solver_options(ctx: &mut ToolContext, a: &Value) -> Result<Value, String> {
    let mut o = ctx.editor.doc.solver_options.clone();
    if let Some(v) = a.get("maxIterations").and_then(num) {
        o.max_iterations = v as u32;
    }
    if let Some(v) = a.get("tolerance").and_then(num) {
        o.tolerance = v;
    }
    if let Some(v) = a.get("timeoutSeconds").and_then(num) {
        o.timeout_seconds = v;
    }
    if let Some(v) = a.get("recycleAcceleration").and_then(Value::as_str) {
        o.recycle_acceleration = Acceleration::parse(v).ok_or_else(|| format!("recycleAcceleration must be wegstein, direct or broyden, not \"{v}\"."))?;
    }
    if let Some(p) = o.check().into_iter().next() {
        return Err(p);
    }
    ctx.editor.set_solver_options(o.clone());
    if let Some(c) = a.get("command").and_then(Value::as_str) {
        ctx.solver.command = c.trim().to_string();
    }
    Ok(json!({ "solverOptions": o, "command": ctx.solver.command }))
}

/// Start the engine run for the current document (does not wait). Used by `run_solver` and by a window, which
/// answers the tool call when the run ends.
pub fn start_run(ctx: &mut ToolContext, a: &Value) -> Result<(), String> {
    let scope = Scope::parse(arg_str(a, "scope").unwrap_or("project"), arg_str(a, "target"))?;
    let command = arg_str(a, "command").map(str::to_string).unwrap_or_else(|| ctx.solver.command.clone());
    if command.trim().is_empty() {
        return Err("No solver command is set: call set_solver_options with \"command\" (or pass \"command\" to run_solver).".into());
    }
    let options = ctx.editor.doc.solver_options.clone();
    ctx.solver.run.start(&command, &ctx.editor.doc, &options, scope, &solver_run::run_dir())
}

/// Apply a finished run's results (not an aborted run's) and describe the run.
pub fn finish_run(editor: &mut Editor, state: &RunState, mut outcome: RunOutcome) -> Value {
    let mut v = outcome.summary(state);
    if let Some(results) = outcome.results.take() {
        let r = editor.apply_results(&results);
        v["applied"] = json!({ "status": format!("{:?}", r.status).to_lowercase(), "streams": r.streams, "blocks": r.blocks, "unknown_ids": r.unknown });
    } else {
        v["applied"] = Value::Null;
    }
    let n = state.log.len();
    v["log_tail"] = json!(state.log[n.saturating_sub(5)..].iter().map(|l| l.text.clone()).collect::<Vec<_>>());
    v
}

fn level_name(l: flowsheet::MessageLevel) -> &'static str {
    match l {
        flowsheet::MessageLevel::Info => "info",
        flowsheet::MessageLevel::Warning => "warning",
        flowsheet::MessageLevel::Error => "error",
    }
}

fn run_log(ctx: &ToolContext, a: &Value) -> Value {
    let st = &ctx.solver.run.state;
    let since = a.get("since").and_then(Value::as_u64).unwrap_or(0) as usize;
    let lines: Vec<Value> = st.log.iter().enumerate().skip(since).map(|(i, l)| json!({ "index": i, "t_ms": l.t_ms, "level": level_name(l.level), "text": l.text })).collect();
    json!({
        "running": ctx.solver.run.is_running(),
        "lines": lines,
        "total": st.log.len(),
        "warnings": st.warnings,
        "errors": st.errors,
        "running_blocks": st.running,
        "last_run": ctx.solver.run.last_summary,
    })
}

fn page_arg_index_current(ctx: &ToolContext, a: &Value) -> Result<usize, String> {
    if a.get("page").is_some() {
        page_arg_index(&ctx.editor.doc, a)
    } else {
        Ok(ctx.editor.page_index())
    }
}

fn add_block(ctx: &mut ToolContext, a: &Value) -> Result<Value, String> {
    select_page(ctx, a)?;
    let x = arg_f32(a, "x").ok_or("x (the centre, in page units) is required.")?;
    let y = arg_f32(a, "y").ok_or("y (the centre, in page units) is required.")?;
    let centre = Point::new(x, y);
    let kind = match arg_str(a, "kind") {
        Some(k) => Some(parse_kind(k)?),
        None => None,
    };
    let params = match a.get("unit_op").or_else(|| a.get("params")) {
        Some(Value::Object(o)) if o.contains_key("params") || o.contains_key("kind") => params_from_json(o.get("params").unwrap_or(&json!({})))?,
        Some(p @ Value::Object(_)) => params_from_json(p)?,
        _ => Vec::new(),
    };
    let op_kind = match a.get("unit_op").and_then(|o| o.get("kind")).and_then(|k| k.as_str()) {
        Some(k) => Some(parse_kind(k)?),
        None => kind,
    };
    let ports = match a.get("ports") {
        Some(p) => Some(ports_from_json(p)?),
        None => None,
    };
    let id = match arg_str(a, "stencil") {
        Some(sid) => {
            let def = ctx.lib.get(sid).ok_or_else(|| format!("No stencil \"{sid}\". Use list_stencils to see the ids."))?;
            let template = def.make_shape(ItemId(0), Point::ZERO);
            ctx.editor.add_shape_template(&template, centre, 0.0)
        }
        None => {
            let shape = parse_shape_kind(arg_str(a, "shape").unwrap_or("rounded_rectangle"))?;
            ctx.editor.add_shape(shape, centre)
        }
    };
    let tag = arg_str(a, "tag").map(str::to_string);
    let text = arg_str(a, "text").map(str::to_string);
    let size = a.get("size").and_then(|s| s.as_array()).filter(|s| s.len() == 2).map(|s| Vec2::new(s[0].as_f64().unwrap_or(60.0) as f32, s[1].as_f64().unwrap_or(60.0) as f32));
    ctx.editor.edit_process_shape(id, "agent-block", |s| {
        if let Some(sz) = size {
            s.size = sz;
        }
        if let Some((pts, info)) = ports {
            s.ports = pts;
            s.port_info = info;
        }
        if op_kind.is_some() || !params.is_empty() {
            merge_unit_op(s, op_kind, params);
        }
        if let Some(t) = &tag {
            s.set_data("Tag", t);
            s.text = text.clone().unwrap_or_else(|| t.clone());
        } else if let Some(t) = &text {
            s.text = t.clone();
        }
    });
    ctx.editor.history.break_merge();
    let s = ctx.editor.page().shape(id).ok_or("The block was not created.")?;
    Ok(block_json(s))
}

fn add_stream(ctx: &mut ToolContext, a: &Value) -> Result<Value, String> {
    let cur = select_page(ctx, a)?;
    let doc = &ctx.editor.doc;
    let (pa, from) = endpoint(doc, cur, a.get("from").ok_or("\"from\" is required.")?)?;
    let (pb, to) = endpoint(doc, pa, a.get("to").ok_or("\"to\" is required.")?)?;
    if pa != pb {
        return Err("Both ends of a stream must be on the same page.".into());
    }
    let role = parse_role(arg_str(a, "role").unwrap_or("material"))?;
    let routing = match arg_str(a, "routing") {
        Some("straight") => Routing::Straight,
        Some("dynamic") => Routing::Dynamic,
        _ => Routing::Orthogonal,
    };
    let specs = match a.get("specs") {
        Some(s) => Some(specs_from_json(s)?),
        None => None,
    };
    ctx.editor.set_page(pa);
    let id = ctx.editor.add_stream(from, to, routing, role)?;
    if let Some(sp) = specs {
        ctx.editor.edit_stream(id, "agent-specs", move |st| st.specs = sp);
    }
    if let Some(name) = arg_str(a, "name") {
        let mut st = ctx.editor.page().connector(id).and_then(|c| c.stream.clone()).ok_or("The stream was not created.")?;
        st.name = name.to_string();
        if let Err(e) = ctx.editor.set_stream(id, Some(st)) {
            // Do not leave a half-made stream behind.
            ctx.editor.set_selection(vec![id]);
            ctx.editor.delete_selection();
            return Err(e);
        }
    }
    if let Some(text) = arg_str(a, "text") {
        ctx.editor.set_text(id, text);
    }
    ctx.editor.history.break_merge();
    let c = ctx.editor.page().connector(id).ok_or("The stream was not created.")?;
    Ok(stream_json(&ctx.editor.doc, pa, c))
}

fn set_properties(ctx: &mut ToolContext, a: &Value) -> Result<Value, String> {
    let id = need_id(a, "id")?;
    let props = a.get("properties").and_then(|p| p.as_object()).ok_or("\"properties\" (an object) is required.")?;
    let page = page_of(&ctx.editor.doc, id).ok_or_else(|| format!("No item with id {}.", id.0))?;
    ctx.editor.set_page(page);
    let is_shape = ctx.editor.page().shape(id).is_some();
    for (k, v) in props {
        match (k.as_str(), is_shape) {
            ("text", _) => ctx.editor.set_text(id, v.as_str().ok_or("text must be text.")?),
            ("tag", true) => {
                let t = v.as_str().ok_or("tag must be text.")?;
                ctx.editor.edit_process_shape(id, "agent-tag", |s| {
                    let was_text = s.tag() == s.text.lines().next().unwrap_or("");
                    s.set_data("Tag", t);
                    if was_text {
                        s.text = t.to_string();
                    }
                });
            }
            ("data", true) => {
                for (label, value) in v.as_object().ok_or("data must be an object.")? {
                    let text = match value {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    };
                    ctx.editor.set_shape_data(id, label, &text);
                }
            }
            ("size", true) | ("rotation", true) => {
                let s = ctx.editor.page().shape(id).cloned().ok_or("not a shape")?;
                let (mut size, mut rot) = (s.size, s.rotation);
                if k == "size" {
                    let l = v.as_array().filter(|l| l.len() == 2).ok_or("size must be [width, height].")?;
                    size = Vec2::new(l[0].as_f64().unwrap_or(0.0) as f32, l[1].as_f64().unwrap_or(0.0) as f32);
                } else {
                    rot = v.as_f64().ok_or("rotation must be a number (degrees).")? as f32;
                }
                ctx.editor.set_geometry("agent-geometry", id, s.center, size, rot);
            }
            ("unit_op", true) => {
                let kind = match v.get("kind").and_then(|k| k.as_str()) {
                    Some(k) => Some(parse_kind(k)?),
                    None => None,
                };
                let params = match v.get("params") {
                    Some(p) => params_from_json(p)?,
                    None => Vec::new(),
                };
                ctx.editor.edit_process_shape(id, "agent-unit-op", |s| merge_unit_op(s, kind, params));
            }
            ("ports", true) => {
                let (pts, info) = ports_from_json(v)?;
                ctx.editor.edit_process_shape(id, "agent-ports", |s| {
                    s.ports = pts;
                    s.port_info = info;
                });
            }
            ("stream", false) => {
                let c = ctx.editor.page().connector(id).cloned().ok_or("not a connector")?;
                let mut st = c.stream.clone().unwrap_or_else(|| crate::process::Stream::new(StreamRole::Material, ctx.editor.doc.next_stream_name()));
                if let Some(r) = v.get("role").and_then(|r| r.as_str()) {
                    st.role = parse_role(r)?;
                }
                if let Some(n) = v.get("name").and_then(|n| n.as_str()) {
                    st.name = n.to_string();
                }
                if let Some(sp) = v.get("specs") {
                    st.specs = specs_from_json(sp)?;
                }
                let st = (st.role != StreamRole::Line).then_some(st);
                ctx.editor.set_stream(id, st)?;
            }
            (other, true) => return Err(format!("A shape has no property \"{other}\" (text, tag, data, size, rotation, unit_op, ports).")),
            (other, false) => return Err(format!("A stream has no property \"{other}\" (text, stream).")),
        }
    }
    ctx.editor.history.break_merge();
    call_tool(ctx, "get_properties", &json!({ "id": id.0 }))
}

fn inspect(ctx: &ToolContext) -> Value {
    let doc = &ctx.editor.doc;
    let pages: Vec<Value> = doc
        .pages
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let blocks: Vec<Value> = p
                .shapes
                .iter()
                .filter(|s| s.unit_op.is_some())
                .map(|s| {
                    let mut v = block_json(s);
                    v["result"] = doc.block_result(s.id).map(|r| serde_json::to_value(r).unwrap_or(Value::Null)).unwrap_or(Value::Null);
                    v
                })
                .collect();
            let streams: Vec<Value> = p
                .connectors
                .iter()
                .filter(|c| c.stream.is_some())
                .map(|c| {
                    let mut v = stream_json(doc, i, c);
                    v["result"] = doc.stream_result(c.id).map(|r| serde_json::to_value(r).unwrap_or(Value::Null)).unwrap_or(Value::Null);
                    v
                })
                .collect();
            let other = p.shapes.iter().filter(|s| s.unit_op.is_none()).count();
            json!({ "page": i + 1, "name": p.name, "background": p.is_background, "blocks": blocks, "streams": streams, "other_shapes": other, "plain_lines": p.connectors.iter().filter(|c| c.stream.is_none()).count() })
        })
        .collect();
    json!({
        "path": ctx.path.as_ref().map(|p| p.display().to_string()),
        "dirty": ctx.editor.dirty,
        "current_page": ctx.editor.page_index() + 1,
        "components": doc.components.iter().map(|c| serde_json::to_value(c).unwrap_or(Value::Null)).collect::<Vec<_>>(),
        "environment": doc.environment,
        "unitSet": doc.unit_set,
        "solverOptions": doc.solver_options,
        "run": {
            "command": ctx.solver.command,
            "running": ctx.solver.run.is_running(),
            "warnings": ctx.solver.run.state.warnings,
            "errors": ctx.solver.run.state.errors,
            "log_lines": ctx.solver.run.state.log.len(),
            "last_run": ctx.solver.run.last_summary,
        },
        "pages": pages,
        "results": doc.results.as_ref().map(|r| json!({ "status": format!("{:?}", r.status).to_lowercase(), "streams": r.streams.len(), "blocks": r.blocks.len(), "messages": r.messages.iter().map(|m| m.text.clone()).collect::<Vec<_>>() })),
    })
}

// ----------------------------------------------------------------------
// Tool descriptions (for MCP tools/list)
// ----------------------------------------------------------------------

fn tool(name: &str, description: &str, props: Value, required: &[&str]) -> Value {
    json!({ "name": name, "description": description, "inputSchema": { "type": "object", "properties": props, "required": required } })
}

/// The tools with their arguments, as MCP `tools/list` reports them.
pub fn tool_definitions() -> Vec<Value> {
    let page = json!({ "type": "integer", "description": "Page number, starting at 1 (default: the current page)." });
    let path = |what: &str| json!({ "type": "string", "description": what });
    let quantity = json!({ "description": "A number with its unit: {\"value\": 25, \"unit\": \"°C\"} or \"25 °C\"." });
    let specs = json!({
        "type": "object",
        "description": "What is known about a material stream.",
        "properties": {
            "temperature": quantity, "pressure": quantity, "molar_flow": quantity, "mass_flow": quantity,
            "vapour_fraction": { "type": "number" },
            "composition": { "type": "object", "description": "Component id to fraction, e.g. {\"water\": 0.7, \"ethanol\": 0.3}." },
            "basis": { "type": "string", "enum": ["mole", "mass"] }
        }
    });
    let end = json!({ "type": "object", "description": "{\"block\": id or tag, \"port\": port id or index}. Without a port the line is glued to the whole shape.", "properties": { "block": {}, "port": {} }, "required": ["block"] });
    vec![
        tool("new", "Start a new empty diagram (unsaved changes are discarded).", json!({}), &[]),
        tool("open", "Open a diagram file (JSON) from the allowed folder.", json!({ "path": path("File path, relative to the allowed folder.") }), &["path"]),
        tool("save", "Save the diagram. Without a path it is saved to the file it was opened from.", json!({ "path": path("File path, relative to the allowed folder.") }), &[]),
        tool("export_svg", "Write a page as an SVG picture.", json!({ "path": path("Output file (.svg)."), "page": page }), &["path"]),
        tool("export_png", "Write a page as a PNG picture.", json!({ "path": path("Output file (.png)."), "page": page, "scale": { "type": "number", "description": "Pixels per page unit (default 2)." } }), &["path"]),
        tool("render_page", "Draw a page to a PNG file you can look at.", json!({ "path": path("Output file (.png)."), "page": page, "scale": { "type": "number", "description": "Default 1." } }), &["path"]),
        tool("list_stencils", "List the symbols that can be placed (with their ports and block kind).", json!({ "category": { "type": "string" }, "search": { "type": "string", "description": "Part of a name or id." } }), &[]),
        tool(
            "add_block",
            "Place a block (a symbol or a plain shape) with a tag and process parameters. Returns the new block, including its port ids.",
            json!({
                "stencil": { "type": "string", "description": "A stencil id from list_stencils, e.g. \"pid/centrifugal-pump\"." },
                "shape": { "type": "string", "description": "Without a stencil: rectangle, rounded_rectangle, ellipse, diamond, triangle, text_box." },
                "x": { "type": "number", "description": "Centre, in page units (96 per inch on screen)." }, "y": { "type": "number" },
                "tag": { "type": "string", "description": "Tag such as P-101; also shown as the text." }, "text": { "type": "string" },
                "kind": { "type": "string", "description": "Block kind: source, sink, mixer, splitter, flash, heater, cooler, heat_exchanger, pump, compressor, expander, valve, column, reactor, recycle, adjust, generic." },
                "unit_op": { "type": "object", "description": "{\"kind\": ..., \"params\": {\"outlet_pressure\": {\"value\": 5, \"unit\": \"bar(g)\"}, \"duty\": {\"calculated\": true, \"unit\": \"kW\"}}}" },
                "size": { "type": "array", "items": { "type": "number" }, "description": "[width, height]." },
                "ports": { "type": "array", "description": "Custom ports for a plain shape: [{\"id\", \"at\": [0..1, 0..1], \"direction\": inlet|outlet|bidirectional, \"kind\": material|energy|signal|any, \"label\"}]." },
                "page": page
            }),
            &["x", "y"],
        ),
        tool(
            "add_stream",
            "Connect two blocks with a stream (outlet port to inlet port). A wrong connection is refused with the reason.",
            json!({
                "from": end, "to": end,
                "role": { "type": "string", "enum": ["material", "energy", "signal", "line"], "description": "Default material." },
                "name": { "type": "string", "description": "Stream name; default is the next free number." },
                "specs": specs, "routing": { "type": "string", "enum": ["orthogonal", "straight", "dynamic"] }, "text": { "type": "string" }, "page": page
            }),
            &["from", "to"],
        ),
        tool(
            "set_properties",
            "Change a block or stream. Shapes: text, tag, data {label: value}, size, rotation, unit_op {kind, params}, ports. Streams: text, stream {role, name, specs}.",
            json!({ "id": { "type": "integer" }, "properties": { "type": "object" } }),
            &["id", "properties"],
        ),
        tool("get_properties", "Read one block or stream (including its results, if any).", json!({ "id": { "type": "integer" } }), &["id"]),
        tool("delete", "Delete blocks or streams by id.", json!({ "ids": { "type": "array", "items": { "type": "integer" } } }), &["ids"]),
        tool("move", "Move a block: to a new centre (x, y) or by (dx, dy). Its streams follow.", json!({ "id": { "type": "integer" }, "x": { "type": "number" }, "y": { "type": "number" }, "dx": { "type": "number" }, "dy": { "type": "number" } }), &["id"]),
        tool("check_flowsheet", "Look for unconnected ports, streams without source or destination, direction conflicts, duplicate names and missing specs.", json!({ "page": page }), &[]),
        tool("export_model", "The flowsheet model (SI units, for a simulator). With a path it is written to a file, otherwise returned.", json!({ "path": path("Output file."), "page": page }), &[]),
        tool("apply_results", "Store a simulator's results in the diagram (from a file, or inline).", json!({ "path": path("Results file."), "results": { "type": "object", "description": "A flowdraft-results object." } }), &[]),
        tool("clear_results", "Remove the stored results.", json!({}), &[]),
        tool("set_components", "Replace the component list: [{id, name, cas?}].", json!({ "components": { "type": "array", "items": { "type": "object" } } }), &["components"]),
        tool(
            "set_environment",
            "Set the property environment the engine uses: propertyPackage (e.g. \"Peng-Robinson\", \"SRK\"; other names are custom), packageMode, name, customModels, options {checkFreezeOut, freezeOutDelta_K, phaseTolerancePct, emulsionEnabled}. Only the fields given change.",
            json!({
                "propertyPackage": { "type": "string" }, "packageMode": { "type": "string", "enum": ["predefined", "custom"] }, "name": { "type": "string" },
                "customModels": { "type": "object" }, "options": { "type": "object" }
            }),
            &[],
        ),
        tool("set_unit_set", "Choose the active unit set: SI, Metric, US, Field or Custom (files stay SI; this is what the engine shows its results in).", json!({ "name": { "type": "string", "enum": ["SI", "Metric", "US", "Field", "Custom"] } }), &["name"]),
        tool(
            "set_solver_options",
            "Set how the engine iterates (maxIterations, tolerance, recycleAcceleration wegstein|direct|broyden, timeoutSeconds) and, optionally, the solver command (\"command\": e.g. \"python -m risol solve {model} {results}\").",
            json!({
                "maxIterations": { "type": "integer" }, "tolerance": { "type": "number" }, "recycleAcceleration": { "type": "string", "enum": ["wegstein", "direct", "broyden"] },
                "timeoutSeconds": { "type": "number" }, "command": { "type": "string" }
            }),
            &[],
        ),
        tool(
            "run_solver",
            "Export the model, run the configured engine command (`<engine> solve <model> <results> --events ndjson`), wait for it and apply its results. Returns converged, aborted, exit code, iterations, warning count and the end of the log.",
            json!({ "scope": { "type": "string", "enum": ["project", "flowsheet", "block"], "description": "Default project." }, "target": { "type": "string", "description": "Block id for scope block." }, "command": { "type": "string", "description": "Overrides the configured command for this run." } }),
            &[],
        ),
        tool("get_run_log", "The message log of the last run: lines (time, level, text), warning and error counts, whether a run is in progress. \"since\" skips the first lines.", json!({ "since": { "type": "integer" } }), &[]),
        tool("abort_run", "Ask the running engine to stop. Its results are not applied.", json!({}), &[]),
        tool("inspect_document", "Everything about the diagram: pages, blocks with ports and parameters, streams with specs, components, environment, unit set, solver options, run status and results.", json!({}), &[]),
        tool("generate_report", "Generate a RiSol engineering report (stream, block, environment, column, hmb, utility, equipment, warnings) as HTML or CSV.", json!({ "kind": { "type": "string" }, "format": { "type": "string" }, "path": { "type": "string" } }), &[]),
        tool("get_moniker", "Build a risol:// moniker URI for a flowsheet object and optional section/property.", json!({ "object": { "type": "string" }, "section": { "type": "string" }, "property": { "type": "string" } }), &["object"]),
    ]
}

/// Names of the tools.
pub fn tool_names() -> Vec<String> {
    tool_definitions().iter().filter_map(|t| t["name"].as_str().map(str::to_string)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(name: &str) -> (Session, PathBuf) {
        let dir = std::env::temp_dir().join(format!("flowdraft-tools-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        (Session::new(Some(dir.clone())), dir)
    }

    #[test]
    fn every_tool_has_a_description_and_is_implemented() {
        let defs = tool_definitions();
        assert_eq!(defs.len(), 27);
        let (mut s, dir) = session("all");
        for d in &defs {
            assert!(d["description"].as_str().is_some_and(|t| t.len() > 10), "{}", d["name"]);
            assert_eq!(d["inputSchema"]["type"], "object");
            let name = d["name"].as_str().unwrap();
            // Calling with no arguments may fail, but never as "Unknown tool".
            if let Err(e) = s.call(name, json!({})) {
                assert!(!e.starts_with("Unknown tool"), "{name}: {e}");
            }
        }
        assert!(s.call("nonsense", json!({})).unwrap_err().starts_with("Unknown tool"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn paths_stay_inside_the_allowed_folder() {
        let (_s, dir) = session("paths");
        let ok = resolve_path(Some(&dir), "a/b.json").unwrap();
        assert!(ok.starts_with(dir.canonicalize().unwrap()));
        assert!(resolve_path(Some(&dir), "../escape.json").unwrap_err().contains("outside"));
        assert!(resolve_path(Some(&dir), "a/../../escape.json").unwrap_err().contains("outside"));
        let outside = std::env::temp_dir().join("flowdraft-elsewhere.json");
        assert!(resolve_path(Some(&dir), &outside.display().to_string()).unwrap_err().contains("outside"));
        // An absolute path inside is fine.
        assert!(resolve_path(Some(&dir), &dir.join("x.json").display().to_string()).is_ok());
        assert!(resolve_path(None, "x.json").unwrap_err().contains("--allow-path"));
        assert!(resolve_path(Some(&dir), " ").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn quantities_and_specs_parse_in_every_form() {
        assert_eq!(parse_quantity(&json!({"value": 25, "unit": "°C"})).unwrap(), Quantity::new(25.0, "°C"));
        assert_eq!(parse_quantity(&json!([1.5, "bar(g)"])).unwrap(), Quantity::new(1.5, "bar(g)"));
        assert_eq!(parse_quantity(&json!("1000 kg/h")).unwrap(), Quantity::new(1000.0, "kg/h"));
        assert_eq!(parse_quantity(&json!("2,5 kW")).unwrap(), Quantity::new(2.5, "kW"));
        assert!(parse_quantity(&json!("hot")).is_err() && parse_quantity(&json!(true)).is_err());
        let s = specs_from_json(&json!({"T": "25 °C", "P": {"value": 1, "unit": "bar(a)"}, "composition": {"water": 0.7, "ethanol": 0.3}, "basis": "mass"})).unwrap();
        assert_eq!(s.temperature, Some(Quantity::new(25.0, "°C")));
        assert_eq!(s.composition.len(), 2);
        assert_eq!(s.basis, crate::process::Basis::Mass);
        assert!(specs_from_json(&json!({"colour": 1})).unwrap_err().contains("Unknown spec"));
    }

    #[test]
    fn the_worked_example_through_the_tools() {
        let (mut s, dir) = session("example");
        let c = s.call("set_components", json!({"components": [{"id": "water", "name": "Water"}, {"id": "ethanol", "name": "Ethanol"}]})).unwrap();
        assert_eq!(c["components"], 2);
        let feed = s.call("add_block", json!({"stencil": "process/feed", "x": 100, "y": 200, "tag": "Feed"})).unwrap();
        let pump = s.call("add_block", json!({"stencil": "pid/centrifugal-pump", "x": 260, "y": 200, "tag": "P-101", "unit_op": {"params": {"outlet_pressure": {"value": 5, "unit": "bar(g)"}, "efficiency": 0.75}}})).unwrap();
        let heater = s.call("add_block", json!({"stencil": "pid/air-cooler", "x": 440, "y": 200, "tag": "E-101", "kind": "heater", "unit_op": {"params": {"outlet_temperature": "80 °C"}}})).unwrap();
        let flash = s.call("add_block", json!({"stencil": "pid/vertical-drum", "x": 640, "y": 200, "tag": "V-101", "unit_op": {"params": {"pressure": {"value": 1.5, "unit": "bar(a)"}, "duty": {"value": 0, "unit": "kW"}}}})).unwrap();
        let vapour = s.call("add_block", json!({"stencil": "process/product", "x": 640, "y": 60, "tag": "Vapour"})).unwrap();
        let liquid = s.call("add_block", json!({"stencil": "process/product", "x": 640, "y": 360, "tag": "Liquid"})).unwrap();
        assert_eq!(pump["kind"], "pump");
        assert_eq!(pump["ports"][0]["id"], "suction");
        assert_eq!(heater["kind"], "heater", "an explicit kind wins over the symbol's");
        assert_eq!(feed["tag"], "Feed");
        assert_eq!(flash["kind"], "flash");
        // Streams: by tag, port ids.
        let st1 = s
            .call("add_stream", json!({"from": {"block": "Feed", "port": "out"}, "to": {"block": "P-101", "port": "suction"}, "specs": {"T": "25 °C", "P": "1.01325 bar(a)", "mass_flow": "1000 kg/h", "composition": {"water": 0.7, "ethanol": 0.3}}}))
            .unwrap();
        assert_eq!(st1["stream"]["name"], "1");
        assert_eq!(st1["to"]["port"], "suction");
        s.call("add_stream", json!({"from": {"block": "P-101", "port": "discharge"}, "to": {"block": "E-101", "port": 0}})).unwrap();
        s.call("add_stream", json!({"from": {"block": "E-101", "port": 1}, "to": {"block": "V-101", "port": "feed"}})).unwrap();
        s.call("add_stream", json!({"from": {"block": "V-101", "port": "vapour"}, "to": {"block": vapour["id"].clone(), "port": "in"}})).unwrap();
        s.call("add_stream", json!({"from": {"block": "V-101", "port": "liquid"}, "to": {"block": liquid["id"].clone(), "port": "in"}, "name": "liq"})).unwrap();
        // Rules are enforced with a reason.
        let e = s.call("add_stream", json!({"from": {"block": "P-101", "port": "suction"}, "to": {"block": "E-101", "port": 0}})).unwrap_err();
        assert!(e.contains("cannot start at an inlet"), "{e}");
        let e = s.call("add_stream", json!({"from": {"block": "P-101", "port": "nope"}, "to": {"block": "E-101", "port": 0}})).unwrap_err();
        assert!(e.contains("no port \"nope\"") && e.contains("suction"), "{e}");
        let e = s.call("add_stream", json!({"from": {"block": "Nobody"}, "to": {"block": "E-101"}})).unwrap_err();
        assert!(e.contains("No block"), "{e}");
        // The check, then the model.
        let check = s.call("check_flowsheet", json!({})).unwrap();
        let msgs: Vec<String> = check["issues"].as_array().unwrap().iter().map(|i| i["message"].as_str().unwrap().to_string()).collect();
        assert!(msgs.iter().all(|m| !m.contains("Stream 1")), "{msgs:?}");
        let model = s.call("export_model", json!({})).unwrap();
        assert_eq!(model["format"], "risol-model");
        assert_eq!(model["blocks"].as_array().unwrap().len(), 6);
        assert_eq!(model["streams"].as_array().unwrap().len(), 5);
        let p = model["blocks"].as_array().unwrap().iter().find(|b| b["tag"] == "P-101").unwrap();
        assert!((p["params"]["outlet_pressure"]["value"].as_f64().unwrap() - 601_325.0).abs() < 1e-6);
        let to_file = s.call("export_model", json!({"path": "m.model.json"})).unwrap();
        assert_eq!(to_file["blocks"], 6);
        assert!(dir.join("m.model.json").is_file());
        // inspect, get, move, set, delete.
        let inspect = s.call("inspect_document", json!({})).unwrap();
        assert_eq!(inspect["pages"][0]["blocks"].as_array().unwrap().len(), 6);
        assert_eq!(inspect["components"].as_array().unwrap().len(), 2);
        let pid = pump["id"].clone();
        let moved = s.call("move", json!({"id": pid.clone(), "dx": 10, "dy": -20})).unwrap();
        assert_eq!(moved["center"], json!([270.0, 180.0]));
        let got = s.call("set_properties", json!({"id": pid.clone(), "properties": {"tag": "P-102", "data": {"Service": "Feed pump"}, "unit_op": {"params": {"efficiency": 0.8}}}})).unwrap();
        assert_eq!(got["tag"], "P-102");
        assert_eq!(got["data"]["Service"], "Feed pump");
        assert_eq!(got["unit_op"]["params"].as_array().unwrap().iter().find(|p| p["label"] == "efficiency").unwrap()["value"], "0.8");
        let sid = st1["id"].clone();
        let renamed = s.call("set_properties", json!({"id": sid.clone(), "properties": {"stream": {"name": "feed"}}})).unwrap();
        assert_eq!(renamed["stream"]["name"], "feed");
        let dup = s.call("set_properties", json!({"id": sid.clone(), "properties": {"stream": {"name": "liq"}}})).unwrap_err();
        assert!(dup.contains("already used"), "{dup}");
        assert_eq!(s.call("delete", json!({"ids": [sid.clone()]})).unwrap()["deleted"], 1);
        assert!(s.call("get_properties", json!({"id": sid})).is_err());
        // Results.
        let streams = s.call("inspect_document", json!({})).unwrap()["pages"][0]["streams"].clone();
        let first = streams[0]["id"].to_string();
        let applied = s
            .call("apply_results", json!({"results": {"format": "flowdraft-results", "version": 1, "status": "converged", "streams": {first.clone(): {"T": 300.0}}, "blocks": {}}}))
            .unwrap();
        assert_eq!(applied["streams"], 1);
        assert_eq!(s.call("get_properties", json!({"id": streams[0]["id"].clone()})).unwrap()["result"]["T"], 300.0);
        assert_eq!(s.call("clear_results", json!({})).unwrap()["cleared"], true);
        // Files: save, new, open, render.
        s.call("save", json!({"path": "d.json"})).unwrap();
        s.call("new", json!({})).unwrap();
        assert_eq!(s.call("inspect_document", json!({})).unwrap()["pages"][0]["blocks"].as_array().unwrap().len(), 0);
        s.call("open", json!({"path": "d.json"})).unwrap();
        assert_eq!(s.call("inspect_document", json!({})).unwrap()["pages"][0]["blocks"].as_array().unwrap().len(), 6);
        s.call("render_page", json!({"path": "page.png"})).unwrap();
        s.call("export_svg", json!({"path": "page.svg"})).unwrap();
        assert!(std::fs::metadata(dir.join("page.png")).unwrap().len() > 1000);
        assert!(std::fs::read_to_string(dir.join("page.svg")).unwrap().contains("<svg"));
        assert!(s.call("save", json!({"path": "../x.json"})).unwrap_err().contains("outside"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plain_shapes_with_custom_ports_and_no_file_access() {
        let mut s = Session::new(None);
        let b = s
            .call("add_block", json!({"shape": "rectangle", "x": 100, "y": 100, "tag": "T-1", "kind": "generic", "ports": [{"id": "in", "at": [0, 0.5], "direction": "inlet", "kind": "material"}, {"id": "out", "at": [1, 0.5], "direction": "outlet", "kind": "material"}]}))
            .unwrap();
        assert_eq!(b["ports"][0]["id"], "in");
        assert_eq!(b["ports"][1]["direction"], "outlet");
        assert!(s.call("save", json!({"path": "x.json"})).unwrap_err().contains("--allow-path"));
        assert!(s.call("add_block", json!({"stencil": "nope/none", "x": 1, "y": 1})).unwrap_err().contains("list_stencils"));
        assert!(s.call("add_block", json!({"x": 1})).unwrap_err().contains("y"));
        let l = s.call("list_stencils", json!({"search": "pump"})).unwrap();
        assert!(l["stencils"].as_array().unwrap().len() >= 5);
        assert!(l["categories"].as_array().unwrap().iter().any(|c| c == "Process Blocks"));
        let none = s.call("list_stencils", json!({"category": "Pumps", "search": "zzz"})).unwrap();
        assert!(none["stencils"].as_array().unwrap().is_empty());
    }
}
