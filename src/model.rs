//! The document model: documents contain pages, pages contain shapes and
//! connectors. Nothing in here knows about egui or any other GUI toolkit.
//!
//! Pages are paper sheets (`PageSetup`: paper size, orientation, drawing
//! scale, units) and can use another page as a background (title blocks).
//! Shapes carry layers, groups, flips, custom Shape Data fields and text
//! formatting. Connector ends glue to a connection point or to the whole
//! shape (dynamic glue). New fields all have serde defaults so older files
//! still open; `Document::format_version` lets future importers (e.g.
//! `.vsdx`) and migrations recognise older files.

use crate::geometry::{point_in_polygon, Point, Rect, Vec2};
use crate::contract::{Environment, SolverOptions, UnitSetName};
use crate::flowsheet::ResultsFile;
use crate::process::{Component, PortInfo, Stream, UnitOp};
use crate::routing;
use serde::{Deserialize, Serialize};

/// Current JSON file-format version.
/// Version 2 adds the optional process data (port types, streams, unit
/// operations, components); version 1 files open unchanged.
pub const FORMAT_VERSION: u32 = 2;

/// Page units per millimetre on paper (one page unit is one pixel at 100 %
/// zoom on a 96 dpi screen, like Visio's "100 %" view).
pub const UNITS_PER_MM: f32 = 96.0 / 25.4;

fn is_false(b: &bool) -> bool {
    !*b
}
fn is_zero(v: &f32) -> bool {
    *v == 0.0
}
fn is_default<T: Default + PartialEq>(t: &T) -> bool {
    *t == T::default()
}
fn yes() -> bool {
    true
}

/// Identifier unique within a document (shared by shapes and connectors).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ItemId(pub u64);

/// An sRGB colour with straight (un-premultiplied) alpha.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const BLACK: Color = Color::rgb(0, 0, 0);
    pub const WHITE: Color = Color::rgb(255, 255, 255);
    pub const TRANSPARENT: Color = Color::rgba(0, 0, 0, 0);

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
    pub fn is_transparent(&self) -> bool {
        self.a == 0
    }
    /// `#rrggbb` (alpha is written separately in SVG).
    pub fn to_hex(&self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
    pub fn opacity(&self) -> f32 {
        self.a as f32 / 255.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum LineStyle {
    #[default]
    Solid,
    Dashed,
    Dotted,
    /// ISA-5.1 pneumatic signal: solid line with "//" marks along it.
    Pneumatic,
    /// Electrical signal: solid line with "///" marks along it.
    Electrical,
}

impl LineStyle {
    pub const ALL: [LineStyle; 5] =
        [LineStyle::Solid, LineStyle::Dashed, LineStyle::Dotted, LineStyle::Pneumatic, LineStyle::Electrical];
    pub fn label(&self) -> &'static str {
        match self {
            LineStyle::Solid => "Solid",
            LineStyle::Dashed => "Dashed",
            LineStyle::Dotted => "Dotted",
            LineStyle::Pneumatic => "Pneumatic (//)",
            LineStyle::Electrical => "Electrical (///)",
        }
    }
    /// Dash and gap length as multiples of the line width (None = solid).
    pub fn dash_pattern(&self, width: f32) -> Option<(f32, f32)> {
        let w = width.max(1.0);
        match self {
            LineStyle::Solid | LineStyle::Pneumatic | LineStyle::Electrical => None,
            LineStyle::Dashed => Some((6.0 * w, 4.0 * w)),
            LineStyle::Dotted => Some((1.2 * w, 2.5 * w)),
        }
    }
    /// Number of slash marks drawn in each group along a connector (0 = none).
    pub fn hatch_count(&self) -> usize {
        match self {
            LineStyle::Pneumatic => 2,
            LineStyle::Electrical => 3,
            _ => 0,
        }
    }
}

/// Where a shape's text is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum TextPos {
    /// Inside the shape, wrapped to its width (aligned by `Style::h_align`
    /// and `Style::v_align`).
    #[default]
    Center,
    /// Under the shape (equipment tags next to a symbol).
    Below,
    /// Instrument bubble: tag letters on top, loop number below (FIC / 101).
    Instrument,
}

/// Split an instrument tag into letters and loop number:
/// "FIC-101" -> ("FIC", "101"). A newline in the text splits it explicitly.
pub fn split_instrument_tag(text: &str) -> (String, String) {
    let t = text.trim();
    if let Some((a, b)) = t.split_once('\n') {
        return (a.trim().to_string(), b.trim().to_string());
    }
    match t.find(|c: char| c.is_ascii_digit()) {
        Some(i) => (
            t[..i].trim_end_matches(|c: char| c == '-' || c == ' ' || c == '_').to_string(),
            t[i..].trim().to_string(),
        ),
        None => (t.to_string(), String::new()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default, Hash)]
pub enum HAlign {
    Left,
    #[default]
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default, Hash)]
pub enum VAlign {
    Top,
    #[default]
    Middle,
    Bottom,
}

/// Visual style shared by shapes and connectors.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Style {
    pub fill: Color,
    pub stroke: Color,
    pub stroke_width: f32,
    #[serde(default)]
    pub line_style: LineStyle,
    pub font_size: f32,
    pub text_color: Color,
    /// Font family name ("" = the app's default sans-serif).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub font_family: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub bold: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub italic: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub underline: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub h_align: HAlign,
    #[serde(default, skip_serializing_if = "is_default")]
    pub v_align: VAlign,
    /// Extra rotation of the text block, in degrees, on top of the shape's.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub text_angle: f32,
    /// Background behind the text block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_bg: Option<Color>,
    /// Soft drop shadow under the shape.
    #[serde(default, skip_serializing_if = "is_false")]
    pub shadow: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            fill: Color::rgb(222, 235, 250),
            stroke: Color::rgb(46, 84, 130),
            stroke_width: 1.5,
            line_style: LineStyle::Solid,
            font_size: 13.0,
            text_color: Color::rgb(20, 24, 32),
            font_family: String::new(),
            bold: false,
            italic: false,
            underline: false,
            h_align: HAlign::Center,
            v_align: VAlign::Middle,
            text_angle: 0.0,
            text_bg: None,
            shadow: false,
        }
    }
}

impl Style {
    pub fn connector_default() -> Self {
        Self {
            fill: Color::WHITE,
            stroke: Color::rgb(40, 44, 52),
            stroke_width: 1.5,
            font_size: 12.0,
            ..Style::default()
        }
    }

    /// Copy only the text formatting of `other` (used by the Font group).
    pub fn copy_text_format(&mut self, other: &Style) {
        self.font_size = other.font_size;
        self.text_color = other.text_color;
        self.font_family = other.font_family.clone();
        self.bold = other.bold;
        self.italic = other.italic;
        self.underline = other.underline;
        self.h_align = other.h_align;
        self.v_align = other.v_align;
    }
}

/// Field names of the engineering title block (Borders & Titles).
pub const TITLE_BLOCK_FIELDS: [&str; 11] =
    ["Company", "Project", "Title", "Drawing No.", "Revision", "Date", "Scale", "Sheet", "Drawn", "Checked", "Approved"];

/// The built-in shape kinds.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ShapeKind {
    Rectangle,
    RoundedRectangle,
    Ellipse,
    Diamond,
    Triangle,
    TextBox,
    /// A symbol from an SVG stencil library, identified by its stencil id
    /// (e.g. `"pid/centrifugal-pump"`).
    Stencil(String),
    /// A frame with a heading; moving it moves the shapes inside it.
    Container,
    /// A note with a leader line to the shape it explains.
    Callout,
    /// A raster picture (PNG), stored in `Shape::image` as a data URI.
    Picture,
    /// Engineering title block; its fields live in `Shape::data`.
    TitleBlock,
    /// A table of the simulator's stream results (rows = properties,
    /// columns = streams); filled in on screen from `Document::results`.
    StreamTable,
    /// A compact single-value KPI box bound to a stream or block property (R14).
    KpiBox,
}

impl ShapeKind {
    /// Basic shapes offered in the Shapes window, in display order.
    pub const BASIC: [ShapeKind; 6] = [
        ShapeKind::Rectangle,
        ShapeKind::RoundedRectangle,
        ShapeKind::Ellipse,
        ShapeKind::Diamond,
        ShapeKind::Triangle,
        ShapeKind::TextBox,
    ];

    pub fn label(&self) -> String {
        match self {
            ShapeKind::Rectangle => "Rectangle".into(),
            ShapeKind::RoundedRectangle => "Rounded rectangle".into(),
            ShapeKind::Ellipse => "Ellipse".into(),
            ShapeKind::Diamond => "Diamond".into(),
            ShapeKind::Triangle => "Triangle".into(),
            ShapeKind::TextBox => "Text box".into(),
            ShapeKind::Stencil(id) => format!("Stencil {id}"),
            ShapeKind::Container => "Container".into(),
            ShapeKind::Callout => "Callout".into(),
            ShapeKind::Picture => "Picture".into(),
            ShapeKind::TitleBlock => "Title block".into(),
            ShapeKind::StreamTable => "Stream table".into(),
            ShapeKind::KpiBox => "KPI box".into(),
        }
    }

    pub fn default_size(&self) -> Vec2 {
        match self {
            ShapeKind::Rectangle | ShapeKind::RoundedRectangle => Vec2::new(120.0, 70.0),
            ShapeKind::Ellipse => Vec2::new(110.0, 70.0),
            ShapeKind::Diamond => Vec2::new(110.0, 80.0),
            ShapeKind::Triangle => Vec2::new(100.0, 80.0),
            ShapeKind::TextBox => Vec2::new(140.0, 40.0),
            ShapeKind::Stencil(_) => Vec2::new(60.0, 60.0),
            ShapeKind::Container => Vec2::new(320.0, 200.0),
            ShapeKind::Callout => Vec2::new(150.0, 60.0),
            ShapeKind::Picture => Vec2::new(160.0, 120.0),
            ShapeKind::TitleBlock => Vec2::new(430.0, 130.0),
            ShapeKind::StreamTable => Vec2::new(380.0, 150.0),
            ShapeKind::KpiBox => Vec2::new(140.0, 28.0),
        }
    }

    pub fn default_style(&self) -> Style {
        match self {
            ShapeKind::TextBox => Style {
                fill: Color::TRANSPARENT,
                stroke: Color::TRANSPARENT,
                stroke_width: 1.0,
                font_size: 14.0,
                ..Style::default()
            },
            ShapeKind::Stencil(_) => Style {
                fill: Color::TRANSPARENT,
                stroke: Color::BLACK,
                stroke_width: 1.5,
                font_size: 11.0,
                ..Style::default()
            },
            ShapeKind::Container => Style {
                fill: Color::rgba(236, 241, 248, 255),
                stroke: Color::rgb(120, 134, 156),
                stroke_width: 1.0,
                font_size: 12.0,
                bold: true,
                h_align: HAlign::Left,
                v_align: VAlign::Top,
                ..Style::default()
            },
            ShapeKind::Callout => Style {
                fill: Color::rgb(255, 250, 218),
                stroke: Color::rgb(150, 136, 80),
                stroke_width: 1.0,
                font_size: 12.0,
                ..Style::default()
            },
            ShapeKind::Picture => Style {
                fill: Color::TRANSPARENT,
                stroke: Color::TRANSPARENT,
                stroke_width: 1.0,
                ..Style::default()
            },
            ShapeKind::StreamTable | ShapeKind::KpiBox => Style {
                fill: Color::WHITE,
                stroke: Color::rgb(52, 64, 84),
                stroke_width: 1.0,
                font_size: 10.0,
                ..Style::default()
            },
            ShapeKind::TitleBlock => Style {
                fill: Color::WHITE,
                stroke: Color::BLACK,
                stroke_width: 1.0,
                font_size: 10.0,
                text_color: Color::BLACK,
                ..Style::default()
            },
            _ => Style::default(),
        }
    }

    pub fn default_text(&self) -> String {
        match self {
            ShapeKind::TextBox => "Text".into(),
            ShapeKind::Container => "Container".into(),
            ShapeKind::Callout => "Callout".into(),
            _ => String::new(),
        }
    }

    /// Kinds that dynamic connectors route around.
    pub fn is_obstacle(&self) -> bool {
        !matches!(self, ShapeKind::TextBox | ShapeKind::Container | ShapeKind::TitleBlock | ShapeKind::Callout | ShapeKind::StreamTable | ShapeKind::KpiBox)
    }
}

/// One Shape Data field (custom property), e.g. Tag = "P-101".
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataField {
    pub label: String,
    #[serde(default)]
    pub value: String,
}

impl DataField {
    pub fn new(label: impl Into<String>, value: impl Into<String>) -> Self {
        Self { label: label.into(), value: value.into() }
    }
}

/// A shape: a kind, a centre, a size and a rotation, plus text and style.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shape {
    pub id: ItemId,
    pub kind: ShapeKind,
    /// Centre of the shape on the page (Visio's pin).
    pub center: Point,
    /// Width (`x`) and height (`y`) before rotation.
    pub size: Vec2,
    /// Clockwise rotation in degrees around the centre.
    #[serde(default)]
    pub rotation: f32,
    #[serde(default)]
    pub text: String,
    pub style: Style,
    /// The layer this shape belongs to (index into `Page::layers`).
    #[serde(default)]
    pub layer: u32,
    /// The group this shape belongs to, if any.
    #[serde(default)]
    pub group: Option<ItemId>,
    /// Custom connection points (fractions of the size, relative to the
    /// centre). Stencil symbols store theirs here so files stay
    /// self-contained; empty means the kind's default points.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<Point>,
    #[serde(default, skip_serializing_if = "is_center")]
    pub text_pos: TextPos,
    /// Mirrored left-right / top-bottom (Flip Horizontal / Vertical).
    #[serde(default, skip_serializing_if = "is_false")]
    pub flip_x: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub flip_y: bool,
    /// Shape Data (custom properties) shown in the Shape Data window.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub data: Vec<DataField>,
    /// Picture content as a `data:image/png;base64,...` URI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Text block moved with the text handle (page units, shape-local).
    #[serde(default, skip_serializing_if = "is_origin")]
    pub text_offset: Point,
    /// Process meaning of the connection points (direction, kind, id,
    /// label), index-aligned with them; missing entries are untyped.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub port_info: Vec<PortInfo>,
    /// What this shape does in a flowsheet (None = an ordinary shape).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit_op: Option<UnitOp>,
    /// Multi-stream table configuration (R14).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table_config: Option<StreamTableConfig>,
    /// Single-value KPI binding (R14).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kpi: Option<KpiBinding>,
    /// R24-F request 6: this block's result data table is shown on the canvas (right-click "Show data table").
    #[serde(default, skip_serializing_if = "is_false")]
    pub show_callout: bool,
}

/// Configuration for a multi-stream property table (`ShapeKind::StreamTable`, R14).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StreamTableConfig {
    /// Selected stream names (empty = all solved streams).
    pub streams: Vec<String>,
    /// Selected property keys (empty = all TagField::ALL).
    pub fields: Vec<String>,
    pub transposed: bool,
    pub show_border: bool,
}

impl Default for StreamTableConfig {
    fn default() -> Self {
        Self { streams: Vec::new(), fields: Vec::new(), transposed: false, show_border: true }
    }
}

/// Binding for a single-value KPI box (`ShapeKind::KpiBox`, R14).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KpiBinding {
    pub target_id: Option<ItemId>,
    pub label: String,
    /// Property key: "T", "P", "m", "n", "VF", or "duty".
    pub field: String,
}

impl Default for KpiBinding {
    fn default() -> Self {
        Self { target_id: None, label: "KPI".into(), field: "T".into() }
    }
}

fn is_center(t: &TextPos) -> bool {
    *t == TextPos::Center
}
fn is_origin(p: &Point) -> bool {
    *p == Point::ZERO
}

pub const MIN_SHAPE_SIZE: f32 = 10.0;

impl Shape {
    pub fn new(id: ItemId, kind: ShapeKind, center: Point) -> Self {
        let data = if kind == ShapeKind::TitleBlock {
            TITLE_BLOCK_FIELDS.iter().map(|f| DataField::new(*f, "")).collect()
        } else {
            Vec::new()
        };
        Self {
            id,
            size: kind.default_size(),
            style: kind.default_style(),
            text: kind.default_text(),
            kind,
            center,
            rotation: 0.0,
            layer: 0,
            group: None,
            ports: Vec::new(),
            text_pos: TextPos::Center,
            flip_x: false,
            flip_y: false,
            data,
            image: None,
            text_offset: Point::ZERO,
            port_info: Vec::new(),
            unit_op: None,
            table_config: None,
            kpi: None,
            show_callout: false,
        }
    }

    pub fn rotation_radians(&self) -> f32 {
        self.rotation.to_radians()
    }

    pub fn local_to_world(&self, local: Point) -> Point {
        self.center + local.rotate(self.rotation_radians())
    }

    pub fn world_to_local(&self, world: Point) -> Point {
        (world - self.center).rotate(-self.rotation_radians())
    }

    /// Apply the shape's flips to a local point.
    pub fn flip_point(&self, p: Point) -> Point {
        Point::new(if self.flip_x { -p.x } else { p.x }, if self.flip_y { -p.y } else { p.y })
    }

    /// Shape Data value by label.
    pub fn data_value(&self, label: &str) -> Option<&str> {
        self.data.iter().find(|d| d.label == label).map(|d| d.value.as_str())
    }

    /// Set (or add) a Shape Data field.
    pub fn set_data(&mut self, label: &str, value: &str) {
        match self.data.iter_mut().find(|d| d.label == label) {
            Some(d) => d.value = value.to_string(),
            None => self.data.push(DataField::new(label, value)),
        }
    }

    /// The outline as a closed polygon in local coordinates (centred, unrotated,
    /// flips applied). Curved shapes are approximated with enough segments.
    pub fn outline_local(&self) -> Vec<Point> {
        let (hw, hh) = (self.size.x * 0.5, self.size.y * 0.5);
        let pts = match &self.kind {
            ShapeKind::Rectangle
            | ShapeKind::TextBox
            | ShapeKind::Stencil(_)
            | ShapeKind::Container
            | ShapeKind::Picture
            | ShapeKind::StreamTable
            | ShapeKind::KpiBox
            | ShapeKind::TitleBlock => vec![
                Point::new(-hw, -hh),
                Point::new(hw, -hh),
                Point::new(hw, hh),
                Point::new(-hw, hh),
            ],
            ShapeKind::RoundedRectangle | ShapeKind::Callout => {
                let r = self.corner_radius();
                let mut pts = Vec::with_capacity(36);
                let corners = [
                    (Point::new(hw - r, -hh + r), -90.0f32),
                    (Point::new(hw - r, hh - r), 0.0),
                    (Point::new(-hw + r, hh - r), 90.0),
                    (Point::new(-hw + r, -hh + r), 180.0),
                ];
                for (c, start) in corners {
                    for i in 0..=8 {
                        let a = (start + 90.0 * i as f32 / 8.0).to_radians();
                        pts.push(c + Point::new(a.cos() * r, a.sin() * r));
                    }
                }
                pts
            }
            ShapeKind::Ellipse => (0..64)
                .map(|i| {
                    let a = i as f32 / 64.0 * std::f32::consts::TAU;
                    Point::new(a.cos() * hw, a.sin() * hh)
                })
                .collect(),
            ShapeKind::Diamond => vec![
                Point::new(0.0, -hh),
                Point::new(hw, 0.0),
                Point::new(0.0, hh),
                Point::new(-hw, 0.0),
            ],
            ShapeKind::Triangle => {
                vec![Point::new(0.0, -hh), Point::new(hw, hh), Point::new(-hw, hh)]
            }
        };
        if self.flip_x || self.flip_y {
            pts.into_iter().map(|p| self.flip_point(p)).collect()
        } else {
            pts
        }
    }

    /// Corner radius used by rounded rectangles and callouts.
    pub fn corner_radius(&self) -> f32 {
        (self.size.x.min(self.size.y) * 0.18).min(16.0)
    }

    /// The outline polygon in page coordinates.
    pub fn outline(&self) -> Vec<Point> {
        self.outline_local().into_iter().map(|p| self.local_to_world(p)).collect()
    }

    /// Axis-aligned bounding box on the page (accounts for rotation).
    pub fn bounds(&self) -> Rect {
        Rect::from_points(self.outline()).unwrap_or(Rect::from_center_size(self.center, self.size))
    }

    /// Whether the page point `p` is inside the shape. Text boxes and shapes
    /// without fill are still hit anywhere inside their frame, like Visio.
    pub fn contains(&self, p: Point) -> bool {
        let l = self.flip_point(self.world_to_local(p));
        let (hw, hh) = (self.size.x * 0.5, self.size.y * 0.5);
        match &self.kind {
            ShapeKind::Ellipse => {
                if hw <= 0.0 || hh <= 0.0 {
                    return false;
                }
                (l.x / hw).powi(2) + (l.y / hh).powi(2) <= 1.0
            }
            ShapeKind::Diamond => {
                if hw <= 0.0 || hh <= 0.0 {
                    return false;
                }
                l.x.abs() / hw + l.y.abs() / hh <= 1.0
            }
            ShapeKind::Triangle => {
                point_in_polygon(l, &[Point::new(0.0, -hh), Point::new(hw, hh), Point::new(-hw, hh)])
            }
            _ => l.x.abs() <= hw && l.y.abs() <= hh,
        }
    }

    /// Connection points before flips (what `ports` would hold).
    pub fn ports_unflipped(&self) -> Vec<Point> {
        if !self.ports.is_empty() {
            return self.ports.clone();
        }
        let flipped = self.connection_points_local();
        flipped.into_iter().map(|p| self.flip_point(p)).collect()
    }

    /// Connection points as fractions of the size, relative to the centre
    /// (so `(0.5, 0)` is the middle of the right edge), flips applied.
    pub fn connection_points_local(&self) -> Vec<Point> {
        let pts = if !self.ports.is_empty() {
            self.ports.clone()
        } else {
            match &self.kind {
                ShapeKind::Triangle => vec![
                    Point::new(0.0, -0.5),
                    Point::new(0.25, 0.0),
                    Point::new(0.0, 0.5),
                    Point::new(-0.25, 0.0),
                ],
                _ => vec![
                    Point::new(0.0, -0.5),
                    Point::new(0.5, 0.0),
                    Point::new(0.0, 0.5),
                    Point::new(-0.5, 0.0),
                ],
            }
        };
        if self.flip_x || self.flip_y {
            pts.into_iter().map(|p| self.flip_point(p)).collect()
        } else {
            pts
        }
    }

    pub fn connection_point_count(&self) -> usize {
        self.connection_points_local().len()
    }

    /// Page position of connection point `index`.
    pub fn connection_point(&self, index: usize) -> Option<Point> {
        let n = *self.connection_points_local().get(index)?;
        Some(self.local_to_world(Point::new(n.x * self.size.x, n.y * self.size.y)))
    }

    /// All connection points on the page.
    pub fn connection_points(&self) -> Vec<Point> {
        (0..self.connection_point_count()).filter_map(|i| self.connection_point(i)).collect()
    }

    /// Unit direction pointing out of the shape at connection point `index`
    /// (used by elbow routing so lines leave shapes perpendicularly).
    pub fn connection_direction(&self, index: usize) -> Option<Vec2> {
        let n = *self.connection_points_local().get(index)?;
        let d = if n.x.abs() > n.y.abs() {
            Point::new(n.x.signum(), 0.0)
        } else {
            Point::new(0.0, n.y.signum())
        };
        Some(d.rotate(self.rotation_radians()))
    }

    /// Index of the connection point a dynamic connector should use to
    /// reach `toward`: the point facing it most directly.
    pub fn best_connection_point(&self, toward: Point) -> Option<usize> {
        let n = self.connection_point_count();
        (0..n).min_by(|&a, &b| self.port_score(a, toward).total_cmp(&self.port_score(b, toward)))
    }

    fn port_score(&self, i: usize, toward: Point) -> f32 {
        let (Some(p), Some(d)) = (self.connection_point(i), self.connection_direction(i)) else {
            return f32::MAX;
        };
        let v = toward - p;
        // Distance, with a penalty for points facing away from the target.
        v.length() - v.normalized().dot(d) * self.size.x.max(self.size.y) * 0.5
    }
}

/// One end of a connector: glued to a shape's connection point (point
/// glue), glued to the whole shape (dynamic glue: uses the side nearest the
/// other end, re-chosen as shapes move), or free on the page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Endpoint {
    Free { at: Point },
    Attached { shape: ItemId, point: usize },
    Dynamic { shape: ItemId },
}

impl Endpoint {
    pub fn attached_shape(&self) -> Option<ItemId> {
        match self {
            Endpoint::Attached { shape, .. } | Endpoint::Dynamic { shape } => Some(*shape),
            Endpoint::Free { .. } => None,
        }
    }

    /// The same glue to another shape id (used when copying).
    pub fn with_shape(&self, id: ItemId) -> Endpoint {
        match self {
            Endpoint::Attached { point, .. } => Endpoint::Attached { shape: id, point: *point },
            Endpoint::Dynamic { .. } => Endpoint::Dynamic { shape: id },
            Endpoint::Free { at } => Endpoint::Free { at: *at },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Routing {
    #[default]
    Straight,
    /// Orthogonal (elbow) routing with horizontal and vertical segments.
    Orthogonal,
    /// Dynamic connector: orthogonal and routed around other shapes.
    Dynamic,
}

impl Routing {
    pub const ALL: [Routing; 3] = [Routing::Straight, Routing::Orthogonal, Routing::Dynamic];
    pub fn label(&self) -> &'static str {
        match self {
            Routing::Straight => "Straight",
            Routing::Orthogonal => "Elbow",
            Routing::Dynamic => "Dynamic",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ArrowHead {
    #[default]
    None,
    /// Solid filled triangle.
    Filled,
    /// Open "V" arrow.
    Open,
}

impl ArrowHead {
    pub const ALL: [ArrowHead; 3] = [ArrowHead::None, ArrowHead::Filled, ArrowHead::Open];
    pub fn label(&self) -> &'static str {
        match self {
            ArrowHead::None => "None",
            ArrowHead::Filled => "Filled arrow",
            ArrowHead::Open => "Open arrow",
        }
    }
}

/// Ready-made connector styles for P&ID line types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectorPreset {
    /// Major process line: solid, heavier, filled arrow.
    Process,
    /// Instrument signal: thin dashed line, no arrow.
    Signal,
    /// Pneumatic signal: thin line with "//" marks.
    Pneumatic,
    /// Electrical signal: thin line with "///" marks.
    Electrical,
}

impl ConnectorPreset {
    pub const ALL: [ConnectorPreset; 4] =
        [ConnectorPreset::Process, ConnectorPreset::Signal, ConnectorPreset::Pneumatic, ConnectorPreset::Electrical];

    pub fn label(&self) -> &'static str {
        match self {
            ConnectorPreset::Process => "Process line",
            ConnectorPreset::Signal => "Instrument signal",
            ConnectorPreset::Pneumatic => "Pneumatic signal",
            ConnectorPreset::Electrical => "Electrical signal",
        }
    }

    /// Give `c` this line type's look (colour, width, pattern, arrows).
    pub fn apply(&self, c: &mut Connector) {
        let (width, style, end_arrow) = match self {
            ConnectorPreset::Process => (2.0, LineStyle::Solid, ArrowHead::Filled),
            ConnectorPreset::Signal => (1.0, LineStyle::Dashed, ArrowHead::None),
            ConnectorPreset::Pneumatic => (1.0, LineStyle::Pneumatic, ArrowHead::None),
            ConnectorPreset::Electrical => (1.0, LineStyle::Electrical, ArrowHead::None),
        };
        c.style.stroke = Color::BLACK;
        c.style.stroke_width = width;
        c.style.line_style = style;
        c.start_arrow = ArrowHead::None;
        c.end_arrow = end_arrow;
    }

    /// Which preset a connector currently looks like, if any.
    pub fn detect(c: &Connector) -> Option<ConnectorPreset> {
        ConnectorPreset::ALL.into_iter().find(|p| {
            let mut probe = c.clone();
            p.apply(&mut probe);
            probe.style == c.style && probe.end_arrow == c.end_arrow && probe.start_arrow == c.start_arrow
        })
    }
}

/// Which end of a connector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Start,
    End,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Connector {
    pub id: ItemId,
    pub start: Endpoint,
    pub end: Endpoint,
    #[serde(default)]
    pub routing: Routing,
    #[serde(default)]
    pub start_arrow: ArrowHead,
    #[serde(default)]
    pub end_arrow: ArrowHead,
    #[serde(default)]
    pub text: String,
    pub style: Style,
    /// The layer this connector belongs to.
    #[serde(default)]
    pub layer: u32,
    /// Shape Data (e.g. line number, size, spec).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub data: Vec<DataField>,
    /// The group this connector belongs to, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<ItemId>,
    /// The process stream this connector represents (None = a plain line).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<Stream>,
    /// Label offset from the stream midpoint (page units, draggable).
    #[serde(default, skip_serializing_if = "is_origin")]
    pub text_offset: Point,
    /// Per-stream result callout toggle (off by default in R10b).
    #[serde(default, skip_serializing_if = "is_false")]
    pub show_callout: bool,
    /// Plain-text one-line boxed result value when true.
    #[serde(default, skip_serializing_if = "is_false")]
    pub callout_plain: bool,
    /// Offset of the floating stream callout box from the stream midpoint (R14).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub callout_offset: Option<Point>,
}

impl Connector {
    pub fn new(id: ItemId, start: Endpoint, end: Endpoint, routing: Routing) -> Self {
        Self {
            id,
            start,
            end,
            routing,
            start_arrow: ArrowHead::None,
            end_arrow: ArrowHead::Filled,
            text: String::new(),
            style: Style::connector_default(),
            layer: 0,
            data: Vec::new(),
            group: None,
            stream: None,
            text_offset: Point::ZERO,
            show_callout: false,
            callout_plain: false,
            callout_offset: None,
        }
    }

    pub fn endpoint(&self, which: End) -> &Endpoint {
        match which {
            End::Start => &self.start,
            End::End => &self.end,
        }
    }

    pub fn endpoint_mut(&mut self, which: End) -> &mut Endpoint {
        match which {
            End::Start => &mut self.start,
            End::End => &mut self.end,
        }
    }
}

/// A named layer. Every page has at least one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub name: String,
    pub visible: bool,
    pub locked: bool,
    /// Included when printing / exporting.
    #[serde(default = "yes")]
    pub print: bool,
    /// Overrides the line and text colour of everything on the layer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
}

impl Default for Layer {
    fn default() -> Self {
        Self::named("Layer 1")
    }
}

impl Layer {
    pub fn named(name: &str) -> Self {
        Self { name: name.into(), visible: true, locked: false, print: true, color: None }
    }
}

fn default_layers() -> Vec<Layer> {
    vec![Layer::default()]
}

/// Measurement units for rulers and dimensions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Units {
    #[default]
    Mm,
    Inch,
}

impl Units {
    pub fn label(&self) -> &'static str {
        match self {
            Units::Mm => "mm",
            Units::Inch => "in",
        }
    }
    pub fn mm(&self) -> f32 {
        match self {
            Units::Mm => 1.0,
            Units::Inch => 25.4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Orientation {
    Portrait,
    #[default]
    Landscape,
}

/// How connectors are drawn where they cross earlier connectors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum LineJumps {
    None,
    #[default]
    Arc,
    Gap,
}

impl LineJumps {
    pub const ALL: [LineJumps; 3] = [LineJumps::None, LineJumps::Arc, LineJumps::Gap];
    pub fn label(&self) -> &'static str {
        match self {
            LineJumps::None => "None",
            LineJumps::Arc => "Arc",
            LineJumps::Gap => "Gap",
        }
    }
}

/// Paper sizes in millimetres (portrait: width < height).
pub const PAPER_SIZES: [(&str, f32, f32); 7] = [
    ("A4", 210.0, 297.0),
    ("A3", 297.0, 420.0),
    ("A2", 420.0, 594.0),
    ("A1", 594.0, 841.0),
    ("A0", 841.0, 1189.0),
    ("Letter", 215.9, 279.4),
    ("Tabloid", 279.4, 431.8),
];

/// Page Setup: the paper sheet, drawing scale, units and line jumps.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PageSetup {
    /// "A4" ... "Tabloid", or "Custom".
    pub paper: String,
    pub orientation: Orientation,
    /// Sheet size in mm as laid out (orientation applied).
    pub width_mm: f32,
    pub height_mm: f32,
    /// Drawing scale `page : real`, e.g. 1 : 10.
    pub scale_page: f32,
    pub scale_real: f32,
    pub units: Units,
    /// Grow the page in whole sheets when shapes go past its edge.
    pub auto_size: bool,
    pub line_jumps: LineJumps,
}

impl Default for PageSetup {
    fn default() -> Self {
        PageSetup::paper("A4", Orientation::Landscape)
    }
}

impl PageSetup {
    pub fn paper(name: &str, orientation: Orientation) -> Self {
        let mut s = PageSetup {
            paper: "Custom".into(),
            orientation,
            width_mm: 297.0,
            height_mm: 210.0,
            scale_page: 1.0,
            scale_real: 1.0,
            units: Units::Mm,
            auto_size: true,
            line_jumps: LineJumps::Arc,
        };
        s.set_paper(name);
        s
    }

    /// Choose a named paper size (keeps the orientation).
    pub fn set_paper(&mut self, name: &str) {
        if let Some((n, w, h)) = PAPER_SIZES.iter().find(|p| p.0.eq_ignore_ascii_case(name)) {
            self.paper = n.to_string();
            let (a, b) = (w.min(*h), w.max(*h));
            (self.width_mm, self.height_mm) = match self.orientation {
                Orientation::Portrait => (a, b),
                Orientation::Landscape => (b, a),
            };
        } else {
            self.paper = "Custom".into();
        }
    }

    pub fn set_orientation(&mut self, o: Orientation) {
        if o != self.orientation {
            self.orientation = o;
            std::mem::swap(&mut self.width_mm, &mut self.height_mm);
        }
    }

    pub fn set_custom_size(&mut self, w_mm: f32, h_mm: f32) {
        self.paper = "Custom".into();
        self.width_mm = w_mm.max(10.0);
        self.height_mm = h_mm.max(10.0);
        self.orientation = if self.width_mm >= self.height_mm { Orientation::Landscape } else { Orientation::Portrait };
    }

    /// Sheet size in page units.
    pub fn size(&self) -> Vec2 {
        Vec2::new(self.width_mm * UNITS_PER_MM, self.height_mm * UNITS_PER_MM)
    }

    /// Real-world length (in `units`) of `len` page units at the drawing scale.
    pub fn to_real(&self, len: f32) -> f32 {
        len / UNITS_PER_MM * self.scale() / self.units.mm()
    }

    /// Page units for a real-world length in `units`.
    pub fn from_real(&self, real: f32) -> f32 {
        real * self.units.mm() / self.scale() * UNITS_PER_MM
    }

    pub fn scale(&self) -> f32 {
        if self.scale_page > 0.0 {
            self.scale_real / self.scale_page
        } else {
            1.0
        }
    }

    pub fn scale_label(&self) -> String {
        format!("{}:{}", trim_num(self.scale_page), trim_num(self.scale_real))
    }

    pub fn paper_label(&self) -> String {
        format!(
            "{} {} ({} x {} mm)",
            self.paper,
            if self.orientation == Orientation::Landscape { "landscape" } else { "portrait" },
            trim_num(self.width_mm),
            trim_num(self.height_mm)
        )
    }

    /// The drawing page: one sheet, or - with auto-size - as many whole
    /// sheets (to the right and down) as needed to hold `content`.
    pub fn extent(&self, content: Option<Rect>) -> Rect {
        let sheet = self.size();
        let (mut cols, mut rows) = (1.0f32, 1.0f32);
        if self.auto_size {
            if let Some(c) = content {
                cols = (c.max.x / sheet.x).ceil().max(1.0);
                rows = (c.max.y / sheet.y).ceil().max(1.0);
            }
        }
        Rect::from_min_max(Point::ZERO, Point::new(sheet.x * cols, sheet.y * rows))
    }
}

fn trim_num(v: f32) -> String {
    let r = (v * 10.0).round() / 10.0;
    if r == r.trunc() {
        format!("{}", r as i64)
    } else {
        format!("{r}")
    }
}

/// A guide line dragged out of a ruler; shapes snap to it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Guide {
    /// True for a vertical guide (dragged from the left ruler).
    pub vertical: bool,
    /// x (vertical guide) or y (horizontal guide) in page units.
    pub pos: f32,
}

/// Anything that can be selected on a page.
#[derive(Clone, Copy, Debug)]
pub enum ItemRef<'a> {
    Shape(&'a Shape),
    Connector(&'a Connector),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub name: String,
    /// Shapes in z-order (first is at the back).
    pub shapes: Vec<Shape>,
    /// Connectors are drawn above all shapes.
    pub connectors: Vec<Connector>,
    #[serde(default = "default_layers")]
    pub layers: Vec<Layer>,
    #[serde(default)]
    pub setup: PageSetup,
    /// Stable page id (used to refer to background pages).
    #[serde(default)]
    pub uid: u64,
    /// A background page (title block, border) other pages can show under them.
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_background: bool,
    /// `uid` of the background page shown under this page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guides: Vec<Guide>,
    /// R24-F request 6: T/P/F data tables beside streams and blocks are shown on this page (off by default after a run;
    /// the ribbon "Stream tags" / "Tag values" turn it on). Saved per page.
    #[serde(default, skip_serializing_if = "is_false")]
    pub show_data_tables: bool,
}

impl Page {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            shapes: Vec::new(),
            connectors: Vec::new(),
            layers: default_layers(),
            setup: PageSetup::default(),
            uid: 0,
            is_background: false,
            background: None,
            guides: Vec::new(),
            show_data_tables: false,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty() && self.connectors.is_empty()
    }

    pub fn shape(&self, id: ItemId) -> Option<&Shape> {
        self.shapes.iter().find(|s| s.id == id)
    }
    pub fn shape_mut(&mut self, id: ItemId) -> Option<&mut Shape> {
        self.shapes.iter_mut().find(|s| s.id == id)
    }
    pub fn connector(&self, id: ItemId) -> Option<&Connector> {
        self.connectors.iter().find(|c| c.id == id)
    }
    pub fn connector_mut(&mut self, id: ItemId) -> Option<&mut Connector> {
        self.connectors.iter_mut().find(|c| c.id == id)
    }
    pub fn item(&self, id: ItemId) -> Option<ItemRef<'_>> {
        self.shape(id)
            .map(ItemRef::Shape)
            .or_else(|| self.connector(id).map(ItemRef::Connector))
    }
    pub fn contains_item(&self, id: ItemId) -> bool {
        self.item(id).is_some()
    }

    pub fn layer(&self, index: u32) -> Option<&Layer> {
        self.layers.get(index as usize)
    }
    /// Whether things on layer `index` are drawn.
    pub fn layer_visible(&self, index: u32) -> bool {
        self.layer(index).is_none_or(|l| l.visible)
    }
    /// Whether things on layer `index` can be selected.
    pub fn layer_editable(&self, index: u32) -> bool {
        self.layer(index).is_none_or(|l| l.visible && !l.locked)
    }
    pub fn layer_printable(&self, index: u32) -> bool {
        self.layer(index).is_none_or(|l| l.visible && l.print)
    }
    pub fn layer_color(&self, index: u32) -> Option<Color> {
        self.layer(index).and_then(|l| l.color)
    }

    /// The paper sheet in page coordinates. With auto-size on, it grows in
    /// whole sheets to cover every shape.
    pub fn sheet(&self) -> Rect {
        let size = self.setup.size();
        let base = Rect::from_min_max(Point::ZERO, size);
        if !self.setup.auto_size {
            return base;
        }
        let Some(c) = self.content_bounds() else { return base };
        let tile = |lo: f32, step: f32| (lo / step).floor() * step;
        let min = Point::new(tile(c.min.x.min(0.0), size.x), tile(c.min.y.min(0.0), size.y));
        let max = Point::new(
            ((c.max.x.max(size.x)) / size.x).ceil() * size.x,
            ((c.max.y.max(size.y)) / size.y).ceil() * size.y,
        );
        Rect::from_min_max(min, max)
    }

    /// Page position of a point-glued or free endpoint, plus the outward
    /// direction when glued. Dynamic glue reports the shape centre (use
    /// [`connector_ends`](Self::connector_ends) for the side actually used).
    pub fn endpoint_position(&self, ep: &Endpoint) -> Option<(Point, Option<Vec2>)> {
        match ep {
            Endpoint::Free { at } => Some((*at, None)),
            Endpoint::Attached { shape, point } => {
                let s = self.shape(*shape)?;
                Some((s.connection_point(*point)?, s.connection_direction(*point)))
            }
            Endpoint::Dynamic { shape } => Some((self.shape(*shape)?.center, None)),
        }
    }

    fn resolve_end(&self, ep: &Endpoint, toward: Point) -> (Point, Option<Vec2>) {
        match ep {
            Endpoint::Dynamic { shape } => match self.shape(*shape) {
                Some(s) => match s.best_connection_point(toward) {
                    Some(i) => (s.connection_point(i).unwrap_or(s.center), s.connection_direction(i)),
                    None => (s.center, None),
                },
                None => (Point::ZERO, None),
            },
            other => self.endpoint_position(other).unwrap_or((Point::ZERO, None)),
        }
    }

    /// Where a connector's two ends are (dynamic glue resolved to the side
    /// facing the other end) and the outward direction at each.
    pub fn connector_ends(&self, c: &Connector) -> ((Point, Option<Vec2>), (Point, Option<Vec2>)) {
        let hint = |ep: &Endpoint| self.endpoint_position(ep).map(|p| p.0).unwrap_or(Point::ZERO);
        let a = self.resolve_end(&c.start, hint(&c.end));
        let b = self.resolve_end(&c.end, a.0);
        (a, b)
    }

    /// The polyline a connector is drawn along.
    pub fn connector_path(&self, c: &Connector) -> Vec<Point> {
        let ((a, da), (b, db)) = self.connector_ends(c);
        if c.routing == Routing::Dynamic {
            let obstacles: Vec<Rect> = self
                .shapes
                .iter()
                .filter(|s| s.kind.is_obstacle() && self.layer_visible(s.layer))
                .map(|s| s.bounds())
                .collect();
            routing::route_avoiding(a, da, b, db, &obstacles)
        } else {
            routing::route(a, da, b, db, c.routing)
        }
    }

    /// The drawing page as shown and printed (one sheet, or the auto-sized extent).
    pub fn page_rect(&self) -> Rect {
        self.setup.extent(self.content_bounds())
    }

    /// Bounds of every shape and connector that reaches outside the page.
    pub fn off_page_items(&self) -> Vec<(ItemId, Rect)> {
        let page = self.page_rect().expand(0.5);
        let inside = |b: &Rect| b.min.x >= page.min.x && b.min.y >= page.min.y && b.max.x <= page.max.x && b.max.y <= page.max.y;
        let mut out: Vec<(ItemId, Rect)> = self.shapes.iter().map(|s| (s.id, s.bounds())).filter(|(_, b)| !inside(b)).collect();
        for c in &self.connectors {
            if let Some(b) = Rect::from_points(self.connector_path(c)) {
                if !inside(&b) {
                    out.push((c.id, b));
                }
            }
        }
        out
    }

    /// Make the page hold everything: drawing left of or above the sheet is
    /// moved onto it, then the sheet grows in whole sheets (a custom size when
    /// auto-size is off). Returns false when nothing had to change.
    pub fn enlarge_to_fit(&mut self) -> bool {
        let Some(c) = self.content_bounds() else { return false };
        let margin = 10.0 * UNITS_PER_MM;
        let shift = Vec2::new(if c.min.x < 0.0 { margin - c.min.x } else { 0.0 }, if c.min.y < 0.0 { margin - c.min.y } else { 0.0 });
        let mut changed = false;
        if shift.x != 0.0 || shift.y != 0.0 {
            for s in &mut self.shapes {
                s.center += shift;
            }
            for k in &mut self.connectors {
                for ep in [&mut k.start, &mut k.end] {
                    if let Endpoint::Free { at } = ep {
                        *at += shift;
                    }
                }
            }
            for g in &mut self.guides {
                g.pos += if g.vertical { shift.x } else { shift.y };
            }
            changed = true;
        }
        if !self.setup.auto_size {
            let Some(c) = self.content_bounds() else { return changed };
            let sheet = self.setup.size();
            let cols = ((c.max.x + margin) / sheet.x).ceil().max(1.0);
            let rows = ((c.max.y + margin) / sheet.y).ceil().max(1.0);
            if cols > 1.0 || rows > 1.0 {
                self.setup.set_custom_size(self.setup.width_mm * cols, self.setup.height_mm * rows);
                changed = true;
            }
        }
        changed
    }

    /// Bounding box of everything on the page, including connectors.
    pub fn content_bounds(&self) -> Option<Rect> {
        let shapes = self.shapes.iter().map(|s| s.bounds());
        let conns = self
            .connectors
            .iter()
            .filter_map(|c| Rect::from_points(self.connector_path(c)));
        shapes.chain(conns).reduce(|a, b| a.union(&b))
    }

    /// Remove items by id. Connectors glued to a removed shape are kept but
    /// become free at their current position (Visio behaves the same way).
    pub fn remove_items(&mut self, ids: &[ItemId]) {
        let removed_shapes: Vec<ItemId> =
            self.shapes.iter().filter(|s| ids.contains(&s.id)).map(|s| s.id).collect();
        for i in 0..self.connectors.len() {
            let ((a, _), (b, _)) = self.connector_ends(&self.connectors[i]);
            for (which, at) in [(End::Start, a), (End::End, b)] {
                let ep = self.connectors[i].endpoint(which).clone();
                if let Some(sid) = ep.attached_shape() {
                    if removed_shapes.contains(&sid) {
                        *self.connectors[i].endpoint_mut(which) = Endpoint::Free { at };
                    }
                }
            }
        }
        self.shapes.retain(|s| !ids.contains(&s.id));
        self.connectors.retain(|c| !ids.contains(&c.id));
    }

    /// Ids of connectors glued to the shape `id`.
    pub fn connectors_attached_to(&self, id: ItemId) -> Vec<ItemId> {
        self.connectors
            .iter()
            .filter(|c| c.start.attached_shape() == Some(id) || c.end.attached_shape() == Some(id))
            .map(|c| c.id)
            .collect()
    }

    /// Shapes and connectors that belong to `group`.
    pub fn group_members(&self, group: ItemId) -> Vec<ItemId> {
        self.shapes
            .iter()
            .filter(|s| s.group == Some(group))
            .map(|s| s.id)
            .chain(self.connectors.iter().filter(|c| c.group == Some(group)).map(|c| c.id))
            .collect()
    }

    /// The group an item belongs to.
    pub fn group_of(&self, id: ItemId) -> Option<ItemId> {
        match self.item(id)? {
            ItemRef::Shape(s) => s.group,
            ItemRef::Connector(c) => c.group,
        }
    }

    /// Shapes lying fully inside container `id` (they move with it).
    pub fn container_members(&self, id: ItemId) -> Vec<ItemId> {
        let Some(c) = self.shape(id) else { return Vec::new() };
        if c.kind != ShapeKind::Container {
            return Vec::new();
        }
        let b = c.bounds();
        self.shapes.iter().filter(|s| s.id != id && b.contains_rect(&s.bounds())).map(|s| s.id).collect()
    }

    /// Largest id used on this page (0 when empty).
    pub fn max_id(&self) -> u64 {
        self.shapes
            .iter()
            .map(|s| s.id.0.max(s.group.map_or(0, |g| g.0)))
            .chain(self.connectors.iter().map(|c| c.id.0))
            .chain(std::iter::once(self.uid))
            .max()
            .unwrap_or(0)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub format_version: u32,
    pub pages: Vec<Page>,
    /// Next free item id.
    pub next_id: u64,
    /// Stencil categories open in the Shapes window (None = all).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_stencils: Option<Vec<String>>,
    /// The chemical components compositions refer to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<Component>,
    /// What a simulator last calculated, keyed by block and stream id. Kept
    /// apart from the inputs; removed with `flowsheet::clear_results`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub results: Option<ResultsFile>,
    /// The property environment the engine uses (package and options); written to the model file.
    #[serde(default, skip_serializing_if = "is_default_value")]
    pub environment: Environment,
    /// The active unit set (display); written to the model file.
    #[serde(default, skip_serializing_if = "is_default_value")]
    pub unit_set: UnitSetName,
    /// Units chosen for the "Custom" set, by SimData quantity id (`temperature` -> `°C`); written to the model as `customUnits`.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub custom_units: std::collections::BTreeMap<String, String>,
    /// Reference conditions for standard liquid/vapour volumes (§5.9).
    #[serde(default, skip_serializing_if = "is_default_value")]
    pub ref_conditions: crate::contract::RefConditions,
    /// Significant figures for display formatting (default 4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sig_figs: Option<u8>,
    /// True when the document has been edited since the last solve.
    #[serde(default, skip_serializing_if = "is_default_value")]
    pub results_stale: bool,
    /// How the engine iterates (limits, tolerance, recycle acceleration).
    #[serde(default, skip_serializing_if = "is_default_value")]
    pub solver_options: SolverOptions,
    /// Process > State colours: block outlines and bodies show the block's state (view setting, saved with the diagram).
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub state_colours: bool,
    /// Named reusable reaction sets stored at document level (M5), referenced by reactor `reaction_set`.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub reaction_sets: std::collections::BTreeMap<String, String>,
    /// View > Block style: shaded (default) or flat block bodies (view setting, saved with the diagram).
    #[serde(default, skip_serializing_if = "is_default_value")]
    pub block_style: crate::blocklook::BlockStyle,
    /// R26: oil assays (TBP curve + SG) the pseudo-components were cut from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assays: Vec<crate::assay::Assay>,
}

fn default_true() -> bool {
    true
}

fn is_true(b: &bool) -> bool {
    *b
}

fn is_default_value<T: Default + PartialEq>(t: &T) -> bool {
    *t == T::default()
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        let mut doc = Self { format_version: FORMAT_VERSION, pages: vec![Page::new("Page-1")], next_id: 1, open_stencils: None, components: Vec::new(), results: None, environment: Environment::default(), unit_set: UnitSetName::default(), custom_units: Default::default(), ref_conditions: Default::default(), sig_figs: None, results_stale: false, solver_options: SolverOptions::default(), state_colours: true, reaction_sets: Default::default(), block_style: crate::blocklook::BlockStyle::default(), assays: Vec::new() };
        doc.pages[0].uid = doc.alloc_id().0;
        doc
    }

    pub fn alloc_id(&mut self) -> ItemId {
        let id = ItemId(self.next_id);
        self.next_id += 1;
        id
    }

    /// A new empty page with its own uid and the given name.
    pub fn new_page(&mut self, name: impl Into<String>) -> Page {
        let mut p = Page::new(name);
        p.uid = self.alloc_id().0;
        p
    }

    /// Make sure `next_id` is above every id in use and every page has a
    /// uid and a layer (after loading a file).
    pub fn repair_ids(&mut self) {
        let max = self.pages.iter().map(|p| p.max_id()).max().unwrap_or(0);
        if self.next_id <= max {
            self.next_id = max + 1;
        }
        if self.pages.is_empty() {
            self.pages.push(Page::new("Page-1"));
        }
        for i in 0..self.pages.len() {
            if self.pages[i].uid == 0 {
                self.pages[i].uid = self.alloc_id().0;
            }
            if self.pages[i].layers.is_empty() {
                self.pages[i].layers = default_layers();
            }
        }
    }

    pub fn page_by_uid(&self, uid: u64) -> Option<&Page> {
        self.pages.iter().find(|p| p.uid == uid)
    }

    /// The background page shown under page `index`, if any.
    pub fn background_of(&self, index: usize) -> Option<&Page> {
        let uid = self.pages.get(index)?.background?;
        self.page_by_uid(uid).filter(|p| p.is_background && p.uid != self.pages[index].uid)
    }

    /// A page name not used yet, like "Page-3".
    pub fn unique_page_name(&self, base: &str) -> String {
        let mut n = self.pages.len() + 1;
        loop {
            let name = format!("{base}-{n}");
            if !self.pages.iter().any(|p| p.name == name) {
                return name;
            }
            n += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect_at(id: u64, x: f32, y: f32) -> Shape {
        Shape::new(ItemId(id), ShapeKind::Rectangle, Point::new(x, y))
    }

    #[test]
    fn shape_contains_respects_kind() {
        let mut s = rect_at(1, 0.0, 0.0);
        s.size = Vec2::new(100.0, 100.0);
        assert!(s.contains(Point::new(45.0, 45.0)));
        s.kind = ShapeKind::Ellipse;
        assert!(!s.contains(Point::new(45.0, 45.0)));
        assert!(s.contains(Point::new(0.0, 45.0)));
        s.kind = ShapeKind::Diamond;
        assert!(!s.contains(Point::new(30.0, 30.0)));
        assert!(s.contains(Point::new(20.0, 20.0)));
    }

    #[test]
    fn rotated_shape_bounds_and_hits() {
        let mut s = rect_at(1, 0.0, 0.0);
        s.size = Vec2::new(100.0, 20.0);
        s.rotation = 90.0;
        let b = s.bounds();
        assert!((b.width() - 20.0).abs() < 0.01);
        assert!((b.height() - 100.0).abs() < 0.01);
        assert!(s.contains(Point::new(0.0, 45.0)));
        assert!(!s.contains(Point::new(45.0, 0.0)));
    }

    #[test]
    fn connection_points_follow_rotation() {
        let mut s = rect_at(1, 100.0, 100.0);
        s.size = Vec2::new(100.0, 50.0);
        // Right-edge midpoint.
        assert!(s.connection_point(1).unwrap().approx_eq(Point::new(150.0, 100.0), 1e-3));
        assert!(s.connection_direction(1).unwrap().approx_eq(Point::new(1.0, 0.0), 1e-5));
        s.rotation = 90.0;
        assert!(s.connection_point(1).unwrap().approx_eq(Point::new(100.0, 150.0), 1e-3));
        assert!(s.connection_direction(1).unwrap().approx_eq(Point::new(0.0, 1.0), 1e-5));
        assert!(s.connection_point(99).is_none());
    }

    #[test]
    fn connectors_follow_attached_shapes() {
        let mut page = Page::new("P");
        page.shapes.push(rect_at(1, 0.0, 0.0));
        page.shapes.push(rect_at(2, 300.0, 0.0));
        let c = Connector::new(
            ItemId(3),
            Endpoint::Attached { shape: ItemId(1), point: 1 },
            Endpoint::Attached { shape: ItemId(2), point: 3 },
            Routing::Straight,
        );
        page.connectors.push(c.clone());
        let before = page.connector_path(&c);
        assert!(before[0].approx_eq(Point::new(60.0, 0.0), 1e-3));
        page.shape_mut(ItemId(2)).unwrap().center = Point::new(300.0, 200.0);
        let after = page.connector_path(&c);
        assert!(after.last().unwrap().approx_eq(Point::new(240.0, 200.0), 1e-3));
    }

    #[test]
    fn removing_a_shape_frees_glued_connectors() {
        let mut page = Page::new("P");
        page.shapes.push(rect_at(1, 0.0, 0.0));
        page.shapes.push(rect_at(2, 300.0, 0.0));
        page.connectors.push(Connector::new(
            ItemId(3),
            Endpoint::Attached { shape: ItemId(1), point: 1 },
            Endpoint::Attached { shape: ItemId(2), point: 3 },
            Routing::Orthogonal,
        ));
        page.remove_items(&[ItemId(2)]);
        assert_eq!(page.shapes.len(), 1);
        let c = page.connector(ItemId(3)).unwrap();
        assert_eq!(c.end, Endpoint::Free { at: Point::new(240.0, 0.0) });
        assert_eq!(c.start.attached_shape(), Some(ItemId(1)));
    }

    #[test]
    fn r24_off_page_items_and_enlarge_to_fit() {
        let mut p = Page::new("P");
        p.setup.auto_size = false;
        let size = p.setup.size();
        let mut a = Shape::new(ItemId(1), ShapeKind::Rectangle, Point::new(100.0, 100.0));
        a.size = Vec2::new(40.0, 40.0);
        p.shapes.push(a.clone());
        assert!(p.off_page_items().is_empty());
        a.id = ItemId(2);
        a.center = Point::new(size.x + 200.0, 100.0);
        p.shapes.push(a.clone());
        a.id = ItemId(3);
        a.center = Point::new(-80.0, 50.0);
        p.shapes.push(a);
        assert_eq!(p.off_page_items().len(), 2);
        assert!(p.enlarge_to_fit());
        assert!(p.off_page_items().is_empty(), "{:?}", p.off_page_items());
        assert!(p.shapes.iter().all(|s| s.bounds().min.x >= 0.0));
        // auto-size: only the left-of-sheet drawing needs moving
        let mut q = Page::new("Q");
        let s = Shape::new(ItemId(1), ShapeKind::Rectangle, Point::new(size.x * 1.5, 100.0));
        q.shapes.push(s);
        assert!(q.off_page_items().is_empty());
        assert!(!q.enlarge_to_fit());
    }

    #[test]
    fn page_setup_extent_and_auto_size() {
        use crate::geometry::Rect;
        let mut s = PageSetup::paper("A3", Orientation::Landscape);
        assert!(s.width_mm > s.height_mm, "landscape is wider than tall");
        let one = s.extent(None);
        assert!((one.width() - s.width_mm * UNITS_PER_MM).abs() < 0.01);
        assert!((one.height() - s.height_mm * UNITS_PER_MM).abs() < 0.01);
        // Auto-size grows the page in whole sheets.
        s.auto_size = true;
        let two = s.extent(Some(Rect::from_min_max(Point::ZERO, Point::new(one.width() * 1.5, one.height() * 2.2))));
        assert!((two.width() - 2.0 * one.width()).abs() < 0.5);
        assert!((two.height() - 3.0 * one.height()).abs() < 0.5);
    }

    #[test]
    fn repair_ids_moves_next_id_past_existing() {
        let mut doc = Document::new();
        doc.pages[0].shapes.push(rect_at(41, 0.0, 0.0));
        doc.next_id = 3;
        doc.repair_ids();
        assert_eq!(doc.next_id, 42);
        assert_eq!(doc.alloc_id(), ItemId(42));
    }

    #[test]
    fn custom_ports_replace_default_points() {
        let mut s = rect_at(1, 0.0, 0.0);
        s.size = Vec2::new(100.0, 50.0);
        s.ports = vec![Point::new(-0.5, 0.25), Point::new(0.5, -0.4)];
        assert_eq!(s.connection_point_count(), 2);
        assert!(s.connection_point(0).unwrap().approx_eq(Point::new(-50.0, 12.5), 1e-4));
        assert!(s.connection_direction(0).unwrap().approx_eq(Point::new(-1.0, 0.0), 1e-5));
        assert!(s.connection_direction(1).unwrap().approx_eq(Point::new(1.0, 0.0), 1e-5));
    }

    #[test]
    fn instrument_tags_split() {
        assert_eq!(split_instrument_tag("FIC-101"), ("FIC".into(), "101".into()));
        assert_eq!(split_instrument_tag("TT 205A"), ("TT".into(), "205A".into()));
        assert_eq!(split_instrument_tag("PSV\n12"), ("PSV".into(), "12".into()));
        assert_eq!(split_instrument_tag("I"), ("I".into(), String::new()));
    }

    #[test]
    fn connector_presets() {
        let mut c = Connector::new(
            ItemId(1),
            Endpoint::Free { at: Point::ZERO },
            Endpoint::Free { at: Point::new(1.0, 0.0) },
            Routing::Straight,
        );
        for p in ConnectorPreset::ALL {
            p.apply(&mut c);
            assert_eq!(ConnectorPreset::detect(&c), Some(p));
        }
        assert_eq!(LineStyle::Pneumatic.hatch_count(), 2);
        assert_eq!(LineStyle::Electrical.hatch_count(), 3);
    }

    #[test]
    fn unique_page_names() {
        let mut doc = Document::new();
        assert_eq!(doc.unique_page_name("Page"), "Page-2");
        doc.pages.push(Page::new("Page-2"));
        assert_eq!(doc.unique_page_name("Page"), "Page-3");
    }
}
