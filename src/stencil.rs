//! Stencil libraries: P&ID symbols (pumps, valves, vessels, heat exchangers,
//! instruments) loaded from a folder of SVG files.
//!
//! Folder layout: `stencils/<category>/<name>.svg`, each with an optional
//! sidecar `<name>.json`:
//!
//! ```json
//! { "id": "pid/centrifugal-pump", "name": "Centrifugal pump",
//!   "category": "Pumps", "default_size": [60, 60],
//!   "connection_points": [[0, 0.5], [1, 0.1667]], "text": "below" }
//! ```
//!
//! Connection points are fractions of the symbol's box measured from its
//! top-left corner (0..1). `text` is `center`, `below` or `instrument`.
//!
//! Drawing conventions for the SVG files (so symbols can be recoloured):
//! lines use `stroke="currentColor"` (or black, which is converted) and no
//! `stroke-width` (the shape's line width is applied); outlines use
//! `fill="none"` and solid marks `fill="currentColor"` (ISA style: black
//! line, no fill). See `stencils/README.md`.
//!
//! A shape that uses a stencil has `ShapeKind::Stencil(id)` and stores the
//! stencil's connection points and text placement itself, so diagrams open
//! correctly even when the stencil folder is missing (they then show a
//! placeholder box).

use crate::geometry::{Point, Vec2};
use crate::model::{Color, ItemId, LineStyle, Shape, ShapeKind, Style, TextPos};
use crate::process::{PortInfo, UnitOp, UnitOpKind};
use serde::Deserialize;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// The library category of the simulator's block symbols (`blk/*`).
pub const PROCESS_BLOCKS: &str = "Process Blocks";
/// Dedicated shapes grouping for reactor unit operations (`UnitOpKind::Reactor`).
pub const REACTORS_CATEGORY: &str = "Reactors";
/// The four early `process/*` symbols (feed, product, mixer, splitter), kept so old files still open.
pub const PROCESS_BLOCKS_LEGACY: &str = "Process Blocks (legacy)";

/// R24-F: the simulator's palette in RiSol - eight groups of block symbols,
/// then every P&ID symbol under one "Drawing only" group (closed at first).
pub const RISOL_CATEGORIES: [&str; 8] = [
    "Streams & ends",
    "Separators",
    "Pumps & compressors",
    "Heat transfer",
    "Columns",
    "Reactors",
    "Mixers, splitters & valves",
    "Logic",
];
/// Symbols that draw but do not simulate (RiSol palette only).
pub const DRAWING_ONLY: &str = "Drawing only";

/// R31: where a block sits in its RiSol palette group: the blocks a beginner draws first (feed, product, pump, heater,
/// cooler, flash drum, valve, mixer, splitter) lead, then the rest by name. Lower comes first.
pub fn beginner_rank(def: &StencilDef) -> (u8, u8, String) {
    let kind = match def.unit_op.as_ref().map(|o| o.kind) {
        Some(UnitOpKind::Source) => 0,
        Some(UnitOpKind::Sink) => 1,
        Some(UnitOpKind::Pump) => 2,
        Some(UnitOpKind::Heater) => 3,
        Some(UnitOpKind::Cooler) => 4,
        Some(UnitOpKind::Flash) => 5,
        Some(UnitOpKind::Valve) => 6,
        Some(UnitOpKind::Mixer) => 7,
        Some(UnitOpKind::Splitter) => 8,
        Some(UnitOpKind::Compressor) => 9,
        Some(UnitOpKind::HeatExchanger) => 10,
        Some(UnitOpKind::Expander) => 11,
        Some(UnitOpKind::Column) => 12,
        Some(UnitOpKind::Reactor) => 13,
        Some(_) => 20,
        None => 30,
    };
    let name = def.name.to_lowercase();
    // inside a kind, the plain everyday symbol before the special ones ("Flash drum" before "Three-phase separator")
    let plain = ["feed", "product", "pump", "heater", "cooler", "flash", "valve", "mixer", "splitter", "compressor", "heat exchanger", "distillation"]
        .iter()
        .any(|w| name.starts_with(w));
    (kind, if plain { 0 } else { 1 }, name)
}

/// The RiSol palette group of a stencil: one of [`RISOL_CATEGORIES`] for a block
/// the engine can solve, [`DRAWING_ONLY`] for everything else, or None for the
/// legacy symbols (hidden; old files that use them still open and solve).
pub fn risol_category(def: &StencilDef) -> Option<&'static str> {
    if def.category == PROCESS_BLOCKS_LEGACY {
        return None;
    }
    if def.category != PROCESS_BLOCKS {
        return Some(DRAWING_ONLY);
    }
    let name = def.id.rsplit('/').next().unwrap_or(&def.id);
    // solvable blocks whose kind is generic, placed by what they do
    let by_name = match name {
        "sheet_connector" => Some(0),
        "saturator" => Some(1),
        "pipe_segment" | "flow_meter_orifice" => Some(6),
        "makeup_blowdown" => Some(7),
        _ => None,
    };
    let i = match by_name {
        Some(i) => i,
        None => match def.unit_op.as_ref().map(|o| o.kind) {
            Some(UnitOpKind::Source | UnitOpKind::Sink) => 0,
            Some(UnitOpKind::Flash) => 1,
            Some(UnitOpKind::Splitter) if name == "component_splitter" => 1,
            Some(UnitOpKind::Pump | UnitOpKind::Compressor | UnitOpKind::Expander) => 2,
            Some(UnitOpKind::Heater | UnitOpKind::Cooler | UnitOpKind::HeatExchanger) => 3,
            Some(UnitOpKind::Column) => 4,
            Some(UnitOpKind::Reactor) => 5,
            Some(UnitOpKind::Mixer | UnitOpKind::Splitter | UnitOpKind::Valve) => 6,
            Some(UnitOpKind::Recycle | UnitOpKind::Adjust) => 7,
            // the engine has no model for it: drawing only
            _ => return Some(DRAWING_ONLY),
        },
    };
    Some(RISOL_CATEGORIES[i])
}

/// One stencil symbol, ready to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct StencilDef {
    /// Stable id stored in documents, e.g. `"pid/centrifugal-pump"`.
    pub id: String,
    pub name: String,
    /// Library category, e.g. "Pumps", "Valves", "Instruments".
    pub category: String,
    /// The SVG's viewBox: x, y, width, height.
    pub view_box: [f32; 4],
    /// The SVG's content (everything inside the root `<svg>`), with black
    /// strokes/fills turned into `currentColor`.
    pub body: String,
    /// `xmlns:prefix="uri"` declarations the body needs.
    pub namespaces: Vec<(String, String)>,
    /// Connection points as fractions of the size, relative to the centre.
    pub connection_points: Vec<Point>,
    /// Shape Data properties a new shape of this master starts with
    /// (Tag, Description, Size, Material, Service ...).
    pub shape_data: Vec<String>,
    /// Process meaning of each connection point (same order); empty = untyped.
    pub port_info: Vec<PortInfo>,
    /// The unit operation a new shape of this master starts with.
    pub unit_op: Option<UnitOp>,
    /// Short text the app draws centred on the symbol ("CONV"); not part of the SVG, not editable.
    pub body_text: Option<String>,
    /// Does the SVG have an element `id="body"`: a fillable region that shows the block state?
    pub has_body: bool,
    pub default_size: Vec2,
    pub text_pos: TextPos,
    /// File the symbol came from.
    pub source: PathBuf,
}

/// Sidecar JSON next to each SVG file.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Sidecar {
    id: Option<String>,
    name: Option<String>,
    category: Option<String>,
    connection_points: Option<Vec<[f32; 2]>>,
    default_size: Option<[f32; 2]>,
    text: Option<TextPos>,
    shape_data: Option<Vec<String>>,
    /// Process meaning of each connection point, same order and length as
    /// `connection_points`.
    ports: Option<Vec<PortInfo>>,
    unit_op: Option<UnitOp>,
    /// Short text drawn centred on the symbol by the app.
    body_text: Option<String>,
}

/// A set of stencils, grouped by category in the library panel.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StencilLibrary {
    pub stencils: Vec<StencilDef>,
    /// Folder the library was loaded from.
    pub root: Option<PathBuf>,
    /// RiSol palette (R24-F): [`RISOL_CATEGORIES`] + [`DRAWING_ONLY`] instead of the folders.
    pub risol_view: bool,
}

/// Result of loading a folder: the library plus a warning per skipped file.
#[derive(Clone, Debug, Default)]
pub struct LoadReport {
    pub library: StencilLibrary,
    pub warnings: Vec<String>,
}

impl StencilLibrary {
    pub fn get(&self, id: &str) -> Option<&StencilDef> {
        self.stencils.iter().find(|s| s.id == id)
    }

    pub fn is_empty(&self) -> bool {
        self.stencils.is_empty()
    }

    /// Category names in display order (as found on disk, sorted).
    pub fn categories(&self) -> Vec<&str> {
        if self.risol_view {
            let mut cats: Vec<&str> = RISOL_CATEGORIES.iter().copied().filter(|c| self.stencils.iter().any(|s| risol_category(s) == Some(*c))).collect();
            if self.stencils.iter().any(|s| risol_category(s) == Some(DRAWING_ONLY)) {
                cats.push(DRAWING_ONLY);
            }
            return cats;
        }
        let mut cats: Vec<&str> = Vec::new();
        for s in &self.stencils {
            if !cats.contains(&s.category.as_str()) {
                cats.push(&s.category);
            }
        }
        if self.stencils.iter().any(|s| s.unit_op.as_ref().is_some_and(|o| o.kind == UnitOpKind::Reactor))
            && !cats.contains(&REACTORS_CATEGORY)
        {
            cats.push(REACTORS_CATEGORY);
        }
        // The process blocks come first, Reactors second, the old four-symbol set last.
        cats.sort_by_key(|c| match *c {
            PROCESS_BLOCKS => 0,
            REACTORS_CATEGORY => 1,
            PROCESS_BLOCKS_LEGACY => 3,
            _ => 2,
        });
        cats
    }

    /// Stencils in `category` whose name or id contains `filter` (any case).
    pub fn search<'a>(&'a self, category: &'a str, filter: &'a str) -> impl Iterator<Item = &'a StencilDef> + 'a {
        let f = filter.trim().to_lowercase();
        let risol = self.risol_view;
        self.stencils.iter().filter(move |s| {
            let in_cat = if risol {
                risol_category(s) == Some(category)
            } else if category == REACTORS_CATEGORY {
                s.unit_op.as_ref().is_some_and(|o| o.kind == UnitOpKind::Reactor)
            } else {
                s.category == category
            };
            in_cat && (f.is_empty() || s.name.to_lowercase().contains(&f) || s.id.to_lowercase().contains(&f))
        })
    }

    /// Load every `<category>/<name>.svg` under `root`. Files that can't be
    /// read or parsed are skipped and reported in `warnings`.
    pub fn load_dir(root: &Path) -> LoadReport {
        let mut report = LoadReport::default();
        report.library.root = Some(root.to_path_buf());
        let mut dirs: Vec<PathBuf> = match std::fs::read_dir(root) {
            Ok(rd) => rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_dir()).collect(),
            Err(e) => {
                report.warnings.push(format!("Cannot read stencil folder {}: {e}", root.display()));
                return report;
            }
        };
        dirs.sort();
        for dir in dirs {
            let folder_name = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let mut files: Vec<PathBuf> = match std::fs::read_dir(&dir) {
                Ok(rd) => rd
                    .filter_map(|e| e.ok())
                    .map(|e| e.path())
                    .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("svg")))
                    .collect(),
                Err(e) => {
                    report.warnings.push(format!("Cannot read {}: {e}", dir.display()));
                    continue;
                }
            };
            files.sort();
            for file in files {
                match load_symbol(&file, &folder_name) {
                    Ok(def) => {
                        if report.library.get(&def.id).is_some() {
                            report.warnings.push(format!("Skipped {}: duplicate id \"{}\"", file.display(), def.id));
                        } else {
                            report.library.stencils.push(def);
                        }
                    }
                    Err(e) => report.warnings.push(format!("Skipped {}: {e}", file.display())),
                }
            }
        }
        report
    }

    /// Find the stencil folder: `$FLOWDRAFT_STENCILS`, then a `stencils`
    /// folder next to the program or in one of its parent folders, then in
    /// the current folder.
    pub fn find_default_dir() -> Option<PathBuf> {
        if let Ok(p) = std::env::var("FLOWDRAFT_STENCILS") {
            let p = PathBuf::from(p);
            if p.is_dir() {
                return Some(p);
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            for dir in exe.ancestors().skip(1).take(6) {
                let c = dir.join("stencils");
                if c.is_dir() {
                    return Some(c);
                }
            }
        }
        let c = std::env::current_dir().ok()?.join("stencils");
        c.is_dir().then_some(c)
    }
}

fn parse_view_box(s: &str) -> Option<[f32; 4]> {
    let v: Vec<f32> = s
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|t| !t.is_empty())
        .map(|t| t.parse::<f32>())
        .collect::<Result<_, _>>()
        .ok()?;
    (v.len() == 4 && v[2] > 0.0 && v[3] > 0.0).then(|| [v[0], v[1], v[2], v[3]])
}

fn parse_length(s: &str) -> Option<f32> {
    s.trim().trim_end_matches("px").parse::<f32>().ok().filter(|v| *v > 0.0)
}

/// Turn black strokes and fills into `currentColor` so symbols can be recoloured.
fn to_current_color(body: &str) -> String {
    let mut out = body.to_string();
    for attr in ["stroke", "fill"] {
        for black in ["#000000", "#000", "black", "rgb(0,0,0)"] {
            out = out.replace(&format!("{attr}=\"{black}\""), &format!("{attr}=\"currentColor\""));
            out = out.replace(&format!("{attr}:{black}"), &format!("{attr}:currentColor"));
        }
    }
    out
}

/// Load one symbol (SVG + optional sidecar JSON).
pub fn load_symbol(svg_path: &Path, folder: &str) -> Result<StencilDef, String> {
    let text = std::fs::read_to_string(svg_path).map_err(|e| format!("cannot read file ({e})"))?;
    let sidecar_path = svg_path.with_extension("json");
    let meta: Sidecar = if sidecar_path.is_file() {
        let j = std::fs::read_to_string(&sidecar_path).map_err(|e| format!("cannot read sidecar ({e})"))?;
        serde_json::from_str(&j).map_err(|e| format!("bad sidecar {}: {e}", sidecar_path.display()))?
    } else {
        Sidecar::default()
    };
    let stem = svg_path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    parse_symbol(&text, meta, folder, &stem, svg_path)
}

fn parse_symbol(text: &str, meta: Sidecar, folder: &str, stem: &str, path: &Path) -> Result<StencilDef, String> {
    let doc = roxmltree::Document::parse(text).map_err(|e| format!("not valid SVG/XML ({e})"))?;
    let root = doc.root_element();
    if root.tag_name().name() != "svg" {
        return Err("the root element is not <svg>".into());
    }
    let view_box = root
        .attribute("viewBox")
        .and_then(parse_view_box)
        .or_else(|| {
            let w = parse_length(root.attribute("width")?)?;
            let h = parse_length(root.attribute("height")?)?;
            Some([0.0, 0.0, w, h])
        })
        .ok_or("no usable viewBox or width/height")?;
    let body: String = root.children().map(|c| &text[c.range()]).collect();
    let namespaces = root
        .namespaces()
        .filter_map(|ns| ns.name().map(|n| (n.to_string(), ns.uri().to_string())))
        .collect();

    let default_size = meta
        .default_size
        .map(|[w, h]| Vec2::new(w, h))
        .unwrap_or(Vec2::new(view_box[2], view_box[3]));
    if default_size.x <= 0.0 || default_size.y <= 0.0 {
        return Err("default_size must be positive".into());
    }
    let connection_points = match meta.connection_points {
        Some(pts) => pts.into_iter().map(|[x, y]| Point::new(x - 0.5, y - 0.5)).collect(),
        None => vec![Point::new(0.0, -0.5), Point::new(0.5, 0.0), Point::new(0.0, 0.5), Point::new(-0.5, 0.0)],
    };
    let port_info = meta.ports.unwrap_or_default();
    if !port_info.is_empty() && port_info.len() != connection_points.len() {
        return Err(format!("\"ports\" lists {} entries but there are {} connection_points", port_info.len(), connection_points.len()));
    }
    let mut seen = std::collections::HashSet::new();
    for p in port_info.iter().filter(|p| !p.id.is_empty()) {
        if !seen.insert(p.id.as_str()) {
            return Err(format!("port id \"{}\" is used twice", p.id));
        }
    }
    let def = StencilDef {
        id: meta.id.unwrap_or_else(|| format!("{}/{}", folder.to_lowercase(), stem)),
        name: meta.name.unwrap_or_else(|| stem.replace(['-', '_'], " ")),
        category: meta.category.unwrap_or_else(|| folder.to_string()),
        view_box,
        body: to_current_color(&body),
        namespaces,
        connection_points,
        default_size,
        text_pos: meta.text.unwrap_or(TextPos::Below),
        shape_data: meta.shape_data.unwrap_or_default(),
        port_info,
        unit_op: meta.unit_op,
        body_text: meta.body_text.filter(|t| !t.trim().is_empty()),
        has_body: body.contains("id=\"body\""),
        source: path.to_path_buf(),
    };
    // Make sure the symbol really renders before accepting it.
    let probe = def.svg_document(64, 64, &Style { stroke: Color::BLACK, ..Style::default() }, def.default_size);
    usvg::Tree::from_str(&probe.svg, &usvg::Options::default()).map_err(|e| format!("cannot be drawn ({e})"))?;
    Ok(def)
}

use resvg::usvg;

/// A stencil prepared for drawing into a box.
pub struct StencilRender {
    /// Standalone SVG document.
    pub svg: String,
    /// Extra room around the box (as a fraction of the box size, per side)
    /// so thick lines at the symbol's edge are not cut off.
    pub pad: Vec2,
}

fn color_attrs(style: &Style) -> String {
    let mut s = format!(r#"color="{}""#, style.stroke.to_hex());
    if style.stroke.a < 255 {
        let _ = write!(s, r#" opacity="{:.3}""#, style.stroke.opacity());
    }
    s
}

impl StencilDef {
    /// Make a shape that uses this stencil.
    pub fn make_shape(&self, id: ItemId, center: Point) -> Shape {
        let mut s = Shape::new(id, ShapeKind::Stencil(self.id.clone()), center);
        s.size = self.default_size;
        s.ports = self.connection_points.clone();
        s.port_info = self.port_info.clone();
        s.unit_op = self.unit_op.clone();
        s.text_pos = self.text_pos;
        for label in &self.shape_data {
            s.set_data(label, "");
        }
        s
    }

    fn group_open(&self, style: &Style, stroke_units: f32) -> String {
        let fill = if style.fill.is_transparent() {
            "fill=\"none\"".to_string()
        } else if style.fill.a < 255 {
            format!(r#"fill="{}" fill-opacity="{:.3}""#, style.fill.to_hex(), style.fill.opacity())
        } else {
            format!(r#"fill="{}""#, style.fill.to_hex())
        };
        let mut g = format!(
            r#"<g {fill} stroke="currentColor" stroke-width="{stroke_units:.4}" stroke-linecap="round" stroke-linejoin="round""#
        );
        if let Some((d, gap)) = style.line_style.dash_pattern(style.stroke_width) {
            let _ = write!(g, r#" stroke-dasharray="{:.3} {:.3}""#, d / style.stroke_width.max(1.0) * stroke_units, gap / style.stroke_width.max(1.0) * stroke_units);
        }
        g.push('>');
        g
    }

    fn ns_attrs(&self) -> String {
        self.namespaces.iter().map(|(p, u)| format!(r#" xmlns:{p}="{u}""#)).collect()
    }

    /// Stroke width in viewBox units for a box of `size` page units.
    fn stroke_units(&self, size: Vec2, width: f32) -> (f32, f32, f32) {
        let [_, _, vw, vh] = self.view_box;
        let sx = size.x.max(1e-3) / vw;
        let sy = size.y.max(1e-3) / vh;
        (width / (sx * sy).sqrt(), sx, sy)
    }

    /// A standalone SVG of this symbol stretched into a `size` box (page
    /// units), recoloured with the style's line colour and width, rendered
    /// at `px_w` x `px_h` pixels (including the padding).
    pub fn svg_document(&self, px_w: u32, px_h: u32, style: &Style, size: Vec2) -> StencilRender {
        self.svg_document_filled(px_w, px_h, style, size, None)
    }

    /// The symbol's SVG content with its `id="body"` element filled (when the symbol has one and `fill` is given).
    pub fn body_filled(&self, fill: Option<&crate::blocklook::BodyFill>) -> String {
        match fill {
            Some(f) if self.has_body => crate::blocklook::fill_body(&self.body, f),
            _ => self.body.clone(),
        }
    }

    /// Like [`svg_document`](Self::svg_document), with the body region filled with a block-state colour.
    pub fn svg_document_filled(&self, px_w: u32, px_h: u32, style: &Style, size: Vec2, fill: Option<&crate::blocklook::BodyFill>) -> StencilRender {
        let [vx, vy, vw, vh] = self.view_box;
        let (su, sx, sy) = self.stroke_units(size, style.stroke_width);
        let pad_x = (style.stroke_width + 2.0) / sx;
        let pad_y = (style.stroke_width + 2.0) / sy;
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg"{ns} width="{px_w}" height="{px_h}" viewBox="{} {} {} {}" preserveAspectRatio="none" {col}>{g}{body}</g></svg>"#,
            vx - pad_x,
            vy - pad_y,
            vw + 2.0 * pad_x,
            vh + 2.0 * pad_y,
            ns = self.ns_attrs(),
            col = color_attrs(style),
            g = self.group_open(style, su),
            body = self.body_filled(fill),
        );
        StencilRender { svg, pad: Vec2::new(pad_x / vw, pad_y / vh) }
    }

    /// A nested `<svg>` element for embedding in a page export, filling the
    /// box from (`x`, `y`) with size `size` in the parent's coordinates.
    pub fn svg_element(&self, x: f32, y: f32, size: Vec2, style: &Style) -> String {
        let [vx, vy, vw, vh] = self.view_box;
        let (su, _, _) = self.stroke_units(size, style.stroke_width);
        format!(
            r#"<svg{ns} x="{x}" y="{y}" width="{w}" height="{h}" viewBox="{vx} {vy} {vw} {vh}" preserveAspectRatio="none" overflow="visible" {col}>{g}{body}</g></svg>"#,
            ns = self.ns_attrs(),
            w = size.x,
            h = size.y,
            col = color_attrs(style),
            g = self.group_open(style, su),
            body = self.body,
        )
    }
}

/// Rasterise an SVG document to premultiplied RGBA pixels.
pub fn rasterize(svg: &str, width: u32, height: u32) -> Option<Vec<u8>> {
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).ok()?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width.max(1), height.max(1))?;
    let size = tree.size();
    let t = resvg::tiny_skia::Transform::from_scale(width as f32 / size.width(), height as f32 / size.height());
    resvg::render(&tree, t, &mut pixmap.as_mut());
    Some(pixmap.take())
}

/// Line style used by stencil shapes ignores connector-only hatch styles.
pub fn symbol_line_style(style: LineStyle) -> LineStyle {
    match style {
        LineStyle::Pneumatic | LineStyle::Electrical => LineStyle::Solid,
        s => s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io;
    use crate::model::Document;

    fn shipped_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stencils")
    }

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("flowdraft-stencil-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    const GOOD: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 20"><path d="M0 10 H40" fill="none" stroke="#000"/></svg>"##;

    #[test]
    fn process_blocks_load_with_catalog_names_body_and_matching_ports() {
        let lib = StencilLibrary::load_dir(&shipped_dir()).library;
        let blocks: Vec<&StencilDef> = lib.stencils.iter().filter(|s| s.id.starts_with("blk/")).collect();
        assert!(blocks.len() >= 51, "only {} blk/* symbols", blocks.len());
        for b in &blocks {
            let stem = b.source.file_stem().unwrap().to_string_lossy().to_string();
            // the column variants (absorber, stripper, rectifier) are presets of the one catalogue column
            let stem = if stem.starts_with("column_") { "column".to_string() } else { stem };
            assert_eq!(b.category, PROCESS_BLOCKS, "{}", b.id);
            assert_eq!(b.port_info.len(), b.connection_points.len(), "{}: ports vs connection points", b.id);
            assert_eq!(b.unit_op.as_ref().and_then(|u| u.catalog.as_deref()), Some(stem.as_str()), "{}: catalog", b.id);
            assert!(b.has_body, "{} has no fillable body", b.id);
            let svg = std::fs::read_to_string(&b.source).unwrap();
            assert_eq!(svg.matches("id=\"body\"").count(), 1, "{}: exactly one body element", b.id);
            let shape = b.make_shape(crate::model::ItemId(1), Point::new(0.0, 0.0));
            assert_eq!(shape.unit_op.as_ref().unwrap().catalog.as_deref(), Some(stem.as_str()), "the shape carries the catalogue name");
        }
        // a symbol's body text reaches the definition
        assert_eq!(lib.get("blk/reactor_conversion").and_then(|d| d.body_text.as_deref()), Some("CONV"));
        // slots of a multi port and optional ports come through
        let col = lib.get("blk/column").unwrap();
        assert!(col.port_info.iter().any(|p| p.id == "feed.2" && p.required == Some(false)));
        // R33: the column types each have a symbol that starts with its settings
        for (id, cond, reb) in [("blk/column_absorber", "none", false), ("blk/column_stripper", "none", true), ("blk/column_rectifier", "total", false)] {
            let c = lib.get(id).unwrap().unit_op.as_ref().unwrap().column.clone().unwrap();
            assert_eq!((c.condenser.as_str(), c.reboiler, c.remaining_dof()), (cond, reb, 0), "{id}");
        }
    }

    #[test]
    fn r24_risol_palette_has_eight_groups_and_drawing_only() {
        let mut lib = StencilLibrary::load_dir(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stencils")).library;
        let flowdraft_cats: Vec<String> = lib.categories().iter().map(|c| c.to_string()).collect();
        lib.risol_view = true;
        let cats = lib.categories();
        assert_eq!(cats.len(), 9, "{cats:?}");
        assert_eq!(&cats[..8], &RISOL_CATEGORIES[..]);
        assert_eq!(cats[8], DRAWING_ONLY);
        assert!(!cats.iter().any(|c| c.contains("legacy")));
        // every symbol is in at most one group, every block symbol in one of the eight
        let mut seen = std::collections::HashSet::new();
        for c in &cats {
            for d in lib.search(c, "") {
                assert!(seen.insert(d.id.clone()), "{} listed twice", d.id);

            }
        }
        assert!(lib.stencils.iter().filter(|s| s.id.starts_with("blk/")).all(|s| seen.contains(&s.id)));
        // one feed and one product shape in Streams & ends
        let ends: Vec<String> = lib.search("Streams & ends", "").map(|d| d.id.clone()).collect();
        assert_eq!(ends.iter().filter(|i| i.contains("source")).count(), 1, "{ends:?}");
        assert_eq!(ends.iter().filter(|i| i.contains("sink")).count(), 1, "{ends:?}");
        assert!(lib.search("Pumps & compressors", "").any(|d| d.id == "blk/pump"));
        assert!(lib.search("Heat transfer", "").any(|d| d.id == "blk/fired_heater"));
        assert!(lib.search(DRAWING_ONLY, "").any(|d| d.id == "blk/storage_tank"), "no engine model: drawing only");
        assert!(lib.search("Separators", "").any(|d| d.id == "blk/separator_2phase_vertical"));
        // legacy symbols are hidden but still resolve for old files
        assert!(lib.get("process/feed").is_some());
        // FlowDraft keeps its full list
        lib.risol_view = false;
        assert_eq!(lib.categories().iter().map(|c| c.to_string()).collect::<Vec<_>>(), flowdraft_cats);
    }

    #[test]
    fn process_blocks_are_listed_first_and_the_old_set_last() {
        let lib = StencilLibrary::load_dir(&shipped_dir()).library;
        let cats = lib.categories();
        assert_eq!(cats.first().copied(), Some(PROCESS_BLOCKS));
        assert!(cats.contains(&REACTORS_CATEGORY), "{cats:?}");
        assert_eq!(cats.last().copied(), Some(PROCESS_BLOCKS_LEGACY));
        assert!(lib.search(REACTORS_CATEGORY, "").count() >= 10);
        for id in ["process/feed", "process/product", "process/mixer", "process/splitter"] {
            assert_eq!(lib.get(id).unwrap().category, PROCESS_BLOCKS_LEGACY);
        }
    }

    #[test]
    fn filled_body_renders_with_the_state_colour() {
        let lib = StencilLibrary::load_dir(&shipped_dir()).library;
        let def = lib.get("blk/pump").unwrap();
        let fill = crate::blocklook::BodyFill::for_state(crate::blocklook::BlockState::Solved, crate::blocklook::BlockStyle::Flat);
        let r = def.svg_document_filled(60, 60, &Style { stroke: Color::BLACK, ..Style::default() }, def.default_size, Some(&fill));
        let px = rasterize(&r.svg, 60, 60).unwrap();
        // some opaque pixel has the fill colour (E7F4EC)
        assert!(px.chunks(4).any(|p| p[3] == 255 && (p[0], p[1], p[2]) == (0xE7, 0xF4, 0xEC)), "no fill-coloured pixel");
        let plain = def.svg_document(60, 60, &Style { stroke: Color::BLACK, ..Style::default() }, def.default_size);
        assert!(!rasterize(&plain.svg, 60, 60).unwrap().chunks(4).any(|p| p[3] == 255 && (p[0], p[1], p[2]) == (0xE7, 0xF4, 0xEC)));
    }

    #[test]
    fn shipped_library_loads_completely() {
        let report = StencilLibrary::load_dir(&shipped_dir());
        assert!(report.warnings.is_empty(), "warnings: {:?}", report.warnings);
        let lib = report.library;
        assert!(lib.stencils.len() >= 60, "only {} stencils", lib.stencils.len());
        for cat in ["Equipment - General", "Pumps", "Compressors", "Valves and Fittings", "Vessels", "Heat Exchangers", "Instruments", "Piping"] {
            assert!(lib.categories().contains(&cat), "missing category {cat}");
        }
        for s in &lib.stencils {
            assert!(!s.connection_points.is_empty(), "{} has no connection points", s.id);
            for p in &s.connection_points {
                assert!(p.x.abs() <= 0.5 + 1e-4 && p.y.abs() <= 0.5 + 1e-4, "{} point {:?} outside box", s.id, p);
            }
            assert!(s.body.contains("currentColor"), "{} cannot be recoloured", s.id);
            let r = s.svg_document(48, 48, &Style::default(), s.default_size);
            let px = rasterize(&r.svg, 48, 48).unwrap();
            assert!(px.chunks(4).any(|p| p[3] > 0), "{} draws nothing", s.id);
        }
        assert!(lib.get("pid/centrifugal-pump").is_some());
        assert_eq!(lib.get("pid/field-instrument").unwrap().text_pos, TextPos::Instrument);
        assert_eq!(lib.search("Valves and Fittings", "gLoBe").count(), 2);
        let pump = lib.get("pid/centrifugal-pump").unwrap();
        assert!(pump.shape_data.iter().any(|d| d == "Tag"));
        assert_eq!(pump.make_shape(ItemId(1), Point::ZERO).data_value("Material"), Some(""));
    }

    #[test]
    fn bad_files_are_skipped_with_a_warning() {
        let root = temp_dir("bad");
        let cat = root.join("Test");
        std::fs::create_dir_all(&cat).unwrap();
        std::fs::write(cat.join("good.svg"), GOOD).unwrap();
        std::fs::write(cat.join("broken.svg"), "<svg><path d=").unwrap();
        std::fs::write(cat.join("notsvg.svg"), "<html></html>").unwrap();
        std::fs::write(cat.join("badmeta.svg"), GOOD).unwrap();
        std::fs::write(cat.join("badmeta.json"), "{ not json").unwrap();
        std::fs::write(cat.join("readme.txt"), "ignored").unwrap();
        let report = StencilLibrary::load_dir(&root);
        assert_eq!(report.library.stencils.len(), 1);
        assert_eq!(report.library.stencils[0].id, "test/good");
        assert_eq!(report.library.stencils[0].category, "Test");
        assert_eq!(report.warnings.len(), 3, "{:?}", report.warnings);
        assert!(report.warnings.iter().any(|w| w.contains("broken.svg")));
        let missing = StencilLibrary::load_dir(&root.join("nope"));
        assert!(missing.library.is_empty() && missing.warnings.len() == 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sidecar_fields_are_used() {
        let root = temp_dir("meta");
        let cat = root.join("Valves");
        std::fs::create_dir_all(&cat).unwrap();
        std::fs::write(cat.join("v.svg"), GOOD).unwrap();
        std::fs::write(
            cat.join("v.json"),
            r#"{"id":"x/v","name":"My valve","category":"Special","default_size":[50,25],"connection_points":[[0,0.5],[1,0.5]],"text":"instrument"}"#,
        )
        .unwrap();
        let lib = StencilLibrary::load_dir(&root).library;
        let v = lib.get("x/v").unwrap();
        assert_eq!(v.name, "My valve");
        assert_eq!(v.category, "Special");
        assert_eq!(v.default_size, Vec2::new(50.0, 25.0));
        assert_eq!(v.connection_points, vec![Point::new(-0.5, 0.0), Point::new(0.5, 0.0)]);
        assert_eq!(v.text_pos, TextPos::Instrument);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn shipped_process_symbols_are_typed() {
        let report = StencilLibrary::load_dir(&shipped_dir());
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        let lib = report.library;
        let typed: Vec<_> = lib.stencils.iter().filter(|d| d.unit_op.is_some()).collect();
        assert!(typed.len() >= 40, "only {} typed symbols", typed.len());
        for d in &typed {
            // One port entry per connection point; ids unique (checked when loading).
            assert_eq!(d.port_info.len(), d.connection_points.len(), "{}", d.id);
            // Every typed block has at least one typed port (material, energy or signal; the energy recycle and the instrument are not material blocks).
            assert!(d.port_info.iter().any(|p| p.kind != crate::process::PortKind::Any), "{}", d.id);
        }
        // Sources only have outlets, sinks only inlets.
        let feed = lib.get("process/feed").unwrap();
        assert!(feed.port_info.iter().all(|p| p.direction == crate::process::PortDirection::Outlet));
        let product = lib.get("process/product").unwrap();
        assert!(product.port_info.iter().all(|p| p.direction == crate::process::PortDirection::Inlet));
        // A shape made from a typed master carries ports and unit operation, and checks as a block.
        let s = lib.get("pid/centrifugal-pump").unwrap().make_shape(ItemId(1), Point::ZERO);
        assert_eq!(s.port_info(0).id, "suction");
        assert_eq!(s.unit_op.as_ref().unwrap().kind, crate::process::UnitOpKind::Pump);
        assert!(s.unit_op.as_ref().unwrap().param("outlet_pressure").is_some());
    }

    #[test]
    fn sidecar_ports_and_unit_op_reach_the_shape() {
        let root = temp_dir("ports");
        let cat = root.join("Equipment");
        std::fs::create_dir_all(&cat).unwrap();
        std::fs::write(cat.join("h.svg"), GOOD).unwrap();
        std::fs::write(
            cat.join("h.json"),
            r#"{"id":"x/heater","connection_points":[[0,0.5],[1,0.5],[0.5,1]],
                "ports":[{"id":"in","direction":"inlet","kind":"material","label":"Inlet"},
                         {"id":"out","direction":"outlet","kind":"material"},
                         {"id":"duty","direction":"inlet","kind":"energy","label":"Duty"}],
                "unit_op":{"kind":"heater","params":[{"name":"outlet_temperature","unit":"°C"},{"name":"duty","unit":"kW","calculated":true}]}}"#,
        )
        .unwrap();
        // No ports in the sidecar: untyped, exactly as before.
        std::fs::write(cat.join("p.svg"), GOOD).unwrap();
        let report = StencilLibrary::load_dir(&root);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        let lib = report.library;
        let h = lib.get("x/heater").unwrap();
        assert_eq!(h.port_info.len(), 3);
        let s = h.make_shape(ItemId(5), Point::ZERO);
        assert_eq!(s.port_info(0).id, "in");
        assert_eq!(s.port_info(1).label, "", "labels are optional");
        assert_eq!(s.port_info(2).kind, crate::process::PortKind::Energy);
        assert_eq!(s.port_index("duty"), Some(2));
        let op = s.unit_op.as_ref().unwrap();
        assert_eq!(op.kind, crate::process::UnitOpKind::Heater);
        assert!(op.param("duty").unwrap().calculated && !op.param("outlet_temperature").unwrap().calculated);
        let p = lib.get("equipment/p").unwrap();
        assert!(p.port_info.is_empty() && p.unit_op.is_none());
        assert!(p.make_shape(ItemId(6), Point::ZERO).port_info(0).is_untyped());
        // A wrong number of ports, or a repeated id, skips the symbol with a warning.
        std::fs::write(cat.join("bad.svg"), GOOD).unwrap();
        std::fs::write(cat.join("bad.json"), r#"{"connection_points":[[0,0.5],[1,0.5]],"ports":[{"id":"a"}]}"#).unwrap();
        std::fs::write(cat.join("dup.svg"), GOOD).unwrap();
        std::fs::write(cat.join("dup.json"), r#"{"connection_points":[[0,0.5],[1,0.5]],"ports":[{"id":"a"},{"id":"a"}]}"#).unwrap();
        let report = StencilLibrary::load_dir(&root);
        assert_eq!(report.warnings.len(), 2, "{:?}", report.warnings);
        assert!(report.warnings.iter().any(|w| w.contains("bad.svg") && w.contains("connection_points")));
        assert!(report.warnings.iter().any(|w| w.contains("dup.svg") && w.contains("twice")));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn stencil_connection_points_survive_save_and_reopen() {
        let lib = StencilLibrary::load_dir(&shipped_dir()).library;
        let mut doc = Document::new();
        let pump = lib.get("pid/centrifugal-pump").unwrap();
        let id = doc.alloc_id();
        let mut shape = pump.make_shape(id, Point::new(100.0, 100.0));
        shape.rotation = 30.0;
        doc.pages[0].shapes.push(shape.clone());
        let json = io::document_to_json(&doc).unwrap();
        let back = io::document_from_json(&json).unwrap();
        let s = back.pages[0].shape(id).unwrap();
        assert_eq!(s.ports, pump.connection_points);
        assert_eq!(s.connection_points(), shape.connection_points());
        assert_eq!(s.kind, ShapeKind::Stencil("pid/centrifugal-pump".into()));
        assert_eq!(s.text_pos, TextPos::Below);
        // Even with no stencil library at all, the points are still there.
        assert_eq!(s.connection_point_count(), pump.connection_points.len());
    }

    #[test]
    fn recolouring_uses_line_colour_and_width() {
        let lib = StencilLibrary::load_dir(&shipped_dir()).library;
        let v = lib.get("pid/gate-valve").unwrap();
        let style = Style { stroke: Color::rgb(200, 0, 0), stroke_width: 3.0, ..Style::default() };
        let r = v.svg_document(100, 50, &style, v.default_size);
        assert!(r.svg.contains(r##"color="#c80000""##));
        let px = rasterize(&r.svg, 100, 50).unwrap();
        // Some pixels are red, none are black.
        assert!(px.chunks(4).any(|p| p[3] > 200 && p[0] > 150 && p[1] < 40));
        assert!(!px.chunks(4).any(|p| p[3] > 200 && p[0] < 40 && p[1] < 40 && p[2] < 40));
        let el = v.svg_element(-10.0, -5.0, Vec2::new(20.0, 10.0), &style);
        assert!(el.starts_with("<svg") && el.contains("preserveAspectRatio=\"none\""));
    }
}
