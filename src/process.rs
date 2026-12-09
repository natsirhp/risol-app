//! The process data layer: typed ports, streams on connectors, unit
//! operations on shapes, components. Pure data and rules; no GUI, no
//! thermodynamics. `flowsheet.rs` turns it into the model file a simulator
//! reads.
//!
//! Everything here is optional and defaults to "nothing": a document without
//! process data is an ordinary drawing, and old files load unchanged.

use crate::model::{ArrowHead, Color, Connector, DataField, Document, ItemId, LineStyle, Shape};
use serde::{Deserialize, Serialize};

// ----------------------------------------------------------------------
// Ports
// ----------------------------------------------------------------------

/// Which way a stream flows through a port.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortDirection {
    Inlet,
    Outlet,
    /// Untyped: accepts either end of a stream (the default for old files).
    #[default]
    Bidirectional,
}

/// What a port carries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortKind {
    Material,
    Energy,
    Signal,
    /// Untyped: accepts any stream role (the default for old files).
    #[default]
    Any,
}

impl PortDirection {
    pub const ALL: [PortDirection; 3] = [PortDirection::Inlet, PortDirection::Outlet, PortDirection::Bidirectional];
    pub fn label(&self) -> &'static str {
        match self {
            PortDirection::Inlet => "Inlet",
            PortDirection::Outlet => "Outlet",
            PortDirection::Bidirectional => "Bidirectional",
        }
    }
}

impl PortKind {
    pub const ALL: [PortKind; 4] = [PortKind::Material, PortKind::Energy, PortKind::Signal, PortKind::Any];
    pub fn label(&self) -> &'static str {
        match self {
            PortKind::Material => "Material",
            PortKind::Energy => "Energy",
            PortKind::Signal => "Signal",
            PortKind::Any => "Any",
        }
    }
}

fn is_default<T: Default + PartialEq>(t: &T) -> bool {
    *t == T::default()
}

/// Process meaning of one connection point. Stored in `Shape::port_info`,
/// index-aligned with the connection points; a missing entry is an untyped
/// port.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PortInfo {
    /// Stable id within the shape ("feed", "vapour"); empty = `p<index>`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(skip_serializing_if = "is_default")]
    pub direction: PortDirection,
    #[serde(skip_serializing_if = "is_default")]
    pub kind: PortKind,
    /// Text shown near the port: "Feed", "Vapour", "Liquid", "Duty".
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// What the port is for in the catalogue ("feed", "vapour"); empty when not given.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub role: String,
    /// May several streams connect to this port?
    #[serde(skip_serializing_if = "is_default")]
    pub multi: bool,
    /// Must a stream be connected? `None` = the default (a material inlet or outlet is required).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub required: Option<bool>,
}

impl PortInfo {
    pub fn new(id: &str, direction: PortDirection, kind: PortKind, label: &str) -> Self {
        Self { id: id.into(), direction, kind, label: label.into(), role: String::new(), multi: false, required: None }
    }

    /// A material inlet / outlet.
    pub fn material_in(id: &str, label: &str) -> Self {
        Self::new(id, PortDirection::Inlet, PortKind::Material, label)
    }
    pub fn material_out(id: &str, label: &str) -> Self {
        Self::new(id, PortDirection::Outlet, PortKind::Material, label)
    }
    pub fn energy_in(id: &str, label: &str) -> Self {
        Self::new(id, PortDirection::Inlet, PortKind::Energy, label)
    }
    pub fn energy_out(id: &str, label: &str) -> Self {
        Self::new(id, PortDirection::Outlet, PortKind::Energy, label)
    }

    /// Does this port carry nothing but the default "anything" meaning?
    pub fn is_untyped(&self) -> bool {
        self.direction == PortDirection::Bidirectional && self.kind == PortKind::Any
    }
}

// ----------------------------------------------------------------------
// Streams
// ----------------------------------------------------------------------

/// What a connector is, process-wise.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamRole {
    Material,
    Energy,
    Signal,
    /// A plain drawn line (the default for connectors without a stream).
    Line,
}

impl StreamRole {
    pub const ALL: [StreamRole; 4] = [StreamRole::Material, StreamRole::Energy, StreamRole::Signal, StreamRole::Line];
    pub fn label(&self) -> &'static str {
        match self {
            StreamRole::Material => "Material stream",
            StreamRole::Energy => "Energy stream",
            StreamRole::Signal => "Signal",
            StreamRole::Line => "Plain line",
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            StreamRole::Material => "material",
            StreamRole::Energy => "energy",
            StreamRole::Signal => "signal",
            StreamRole::Line => "line",
        }
    }
    /// Role from its file name.
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.as_str() == s.trim().to_lowercase())
    }
}

/// Line colour of a material stream (blue).
pub const MATERIAL_COLOR: Color = Color::rgb(0, 102, 204);
/// Line colour of an energy stream (red).
pub const ENERGY_COLOR: Color = Color::rgb(204, 36, 36);
/// Line colour of a signal stream (violet).
pub const SIGNAL_COLOR: Color = Color::rgb(107, 63, 160);

impl StreamRole {
    /// Give a connector this role's look: material = solid blue with an
    /// arrow, energy = dashed red with an arrow, signal = dotted violet with an
    /// arrow. A plain line is left alone.
    pub fn apply_look(&self, c: &mut Connector) {
        let colour = match self {
            StreamRole::Material => MATERIAL_COLOR,
            StreamRole::Energy => ENERGY_COLOR,
            StreamRole::Signal => {
                c.style.stroke = SIGNAL_COLOR;
                c.style.stroke_width = 1.25;
                c.style.line_style = LineStyle::Dotted;
                c.start_arrow = ArrowHead::None;
                c.end_arrow = ArrowHead::Filled;
                return;
            }
            StreamRole::Line => return,
        };
        c.style.stroke = colour;
        c.style.stroke_width = if *self == StreamRole::Energy { 1.25 } else { 1.5 };
        // energy streams are drawn dashed, so they read as "not material" on a black-and-white print too
        c.style.line_style = if *self == StreamRole::Energy { LineStyle::Dashed } else { LineStyle::Solid };
        c.start_arrow = ArrowHead::None;
        c.end_arrow = ArrowHead::Filled;
    }
}

/// A number with the unit it was typed in. Converted to SI on export.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Quantity {
    pub value: f64,
    pub unit: String,
}

impl Quantity {
    pub fn new(value: f64, unit: &str) -> Self {
        Self { value, unit: unit.into() }
    }
}

/// Composition basis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Basis {
    #[default]
    Mole,
    Mass,
    StdLiquidVolume,
}

/// One component's share of a stream.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CompositionEntry {
    /// A `Component::id` from the document's component list.
    pub component: String,
    pub fraction: f64,
}

/// What is known about a material stream. Every field may be empty; the
/// simulator decides what is enough.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StreamSpecs {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<Quantity>,
    /// Absolute pressure unless the unit says (g).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pressure: Option<Quantity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub molar_flow: Option<Quantity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mass_flow: Option<Quantity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub std_liquid_vol_flow: Option<Quantity>,
    /// Vapour fraction 0..1 (molar).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vapour_fraction: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enthalpy: Option<Quantity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entropy: Option<Quantity>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub composition: Vec<CompositionEntry>,
    /// Individual component flows (Mode B) in the stream's `basis` (mol/s, kg/s, or m3/s).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub component_flows: Vec<CompositionEntry>,
    #[serde(skip_serializing_if = "is_default")]
    pub basis: Basis,
}

impl StreamSpecs {
    pub fn is_empty(&self) -> bool {
        *self == StreamSpecs::default()
    }

    /// Count of intensive state specs set among T, P, vapour_fraction, enthalpy, entropy.
    pub fn intensive_spec_count(&self) -> usize {
        usize::from(self.temperature.is_some())
            + usize::from(self.pressure.is_some())
            + usize::from(self.vapour_fraction.is_some())
            + usize::from(self.enthalpy.is_some())
            + usize::from(self.entropy.is_some())
    }

    /// Whether an extensive total flow (or individual component flows) is already specified.
    pub fn has_flow_spec(&self) -> bool {
        self.molar_flow.is_some()
            || self.mass_flow.is_some()
            || self.std_liquid_vol_flow.is_some()
            || !self.component_flows.is_empty()
    }

    /// Sum of the composition fractions (1 when complete).
    pub fn composition_sum(&self) -> f64 {
        self.composition.iter().map(|c| c.fraction).sum()
    }

    /// Sum of individual component flows (Mode B).
    pub fn component_flows_sum(&self) -> f64 {
        self.component_flows.iter().map(|c| c.fraction).sum()
    }

    /// Set or replace a component's fraction.
    pub fn set_fraction(&mut self, component: &str, fraction: f64) {
        match self.composition.iter_mut().find(|c| c.component == component) {
            Some(c) => c.fraction = fraction,
            None => self.composition.push(CompositionEntry { component: component.into(), fraction }),
        }
    }

    /// Set or replace an individual component flow (Mode B).
    pub fn set_component_flow(&mut self, component: &str, flow: f64) {
        match self.component_flows.iter_mut().find(|c| c.component == component) {
            Some(c) => c.fraction = flow,
            None => self.component_flows.push(CompositionEntry { component: component.into(), fraction: flow }),
        }
    }

    /// Rescale fractional composition so it sums to 1.0.
    pub fn normalize(&mut self) -> bool {
        let sum = self.composition_sum();
        if sum > 0.0 && sum.is_finite() {
            for e in &mut self.composition {
                e.fraction /= sum;
            }
            true
        } else {
            false
        }
    }
}

/// The stream a connector represents. A connector without one is a plain
/// line (`StreamRole::Line` behaviour).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stream {
    pub role: StreamRole,
    /// Unique within the document ("1", "2", ... or typed text).
    pub name: String,
    #[serde(default, skip_serializing_if = "StreamSpecs::is_empty")]
    pub specs: StreamSpecs,
    /// Free-text user notes displayed in the Project Viewer Notes tab.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

impl Stream {
    pub fn new(role: StreamRole, name: impl Into<String>) -> Self {
        Self { role, name: name.into(), specs: StreamSpecs::default(), notes: String::new() }
    }
}

// ----------------------------------------------------------------------
// Unit operations
// ----------------------------------------------------------------------

/// What a block does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnitOpKind {
    Source,
    Sink,
    Mixer,
    Splitter,
    Flash,
    Heater,
    Cooler,
    HeatExchanger,
    Pump,
    Compressor,
    Expander,
    Valve,
    Column,
    Reactor,
    Recycle,
    Adjust,
    #[default]
    Generic,
}

impl UnitOpKind {
    pub const ALL: [UnitOpKind; 17] = [
        UnitOpKind::Source,
        UnitOpKind::Sink,
        UnitOpKind::Mixer,
        UnitOpKind::Splitter,
        UnitOpKind::Flash,
        UnitOpKind::Heater,
        UnitOpKind::Cooler,
        UnitOpKind::HeatExchanger,
        UnitOpKind::Pump,
        UnitOpKind::Compressor,
        UnitOpKind::Expander,
        UnitOpKind::Valve,
        UnitOpKind::Column,
        UnitOpKind::Reactor,
        UnitOpKind::Recycle,
        UnitOpKind::Adjust,
        UnitOpKind::Generic,
    ];

    /// The name in files and in the model JSON.
    pub fn as_str(&self) -> &'static str {
        match self {
            UnitOpKind::Source => "source",
            UnitOpKind::Sink => "sink",
            UnitOpKind::Mixer => "mixer",
            UnitOpKind::Splitter => "splitter",
            UnitOpKind::Flash => "flash",
            UnitOpKind::Heater => "heater",
            UnitOpKind::Cooler => "cooler",
            UnitOpKind::HeatExchanger => "heat_exchanger",
            UnitOpKind::Pump => "pump",
            UnitOpKind::Compressor => "compressor",
            UnitOpKind::Expander => "expander",
            UnitOpKind::Valve => "valve",
            UnitOpKind::Column => "column",
            UnitOpKind::Reactor => "reactor",
            UnitOpKind::Recycle => "recycle",
            UnitOpKind::Adjust => "adjust",
            UnitOpKind::Generic => "generic",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            UnitOpKind::Source => "Source (feed)",
            UnitOpKind::Sink => "Sink (product)",
            UnitOpKind::Mixer => "Mixer",
            UnitOpKind::Splitter => "Splitter",
            UnitOpKind::Flash => "Flash drum",
            UnitOpKind::Heater => "Heater",
            UnitOpKind::Cooler => "Cooler",
            UnitOpKind::HeatExchanger => "Heat exchanger",
            UnitOpKind::Pump => "Pump",
            UnitOpKind::Compressor => "Compressor",
            UnitOpKind::Expander => "Expander",
            UnitOpKind::Valve => "Valve",
            UnitOpKind::Column => "Column",
            UnitOpKind::Reactor => "Reactor",
            UnitOpKind::Recycle => "Recycle",
            UnitOpKind::Adjust => "Adjust",
            UnitOpKind::Generic => "Generic block",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s.trim().to_lowercase())
    }

    /// What a block of this kind needs the person to specify before it can
    /// be solved: a list of requirements, each a list of alternative
    /// parameter names (any one of them, given as a number and not marked
    /// calculated, satisfies it).
    pub fn required_specs(&self) -> &'static [&'static [&'static str]] {
        match self {
            UnitOpKind::Source | UnitOpKind::Sink | UnitOpKind::Mixer | UnitOpKind::Recycle | UnitOpKind::Generic => &[],
            UnitOpKind::Splitter => &[&["split_fraction"]],
            UnitOpKind::Flash => &[&["pressure", "outlet_pressure", "pressure_drop"], &["temperature", "duty", "vapour_fraction"]],
            UnitOpKind::Heater | UnitOpKind::Cooler => &[&["outlet_temperature", "duty", "outlet_vapour_fraction"]],
            UnitOpKind::HeatExchanger => &[&[
                "duty",
                "outlet_temperature",
                "cold_outlet_temperature",
                "cold_vapour_fraction",
                "cold_outlet_vapour_fraction",
                "hot_vapour_fraction",
                "hot_outlet_vapour_fraction",
                "approach",
                "ua",
            ]],
            UnitOpKind::Pump | UnitOpKind::Compressor | UnitOpKind::Expander => &[&["outlet_pressure", "pressure_rise", "pressure_ratio"]],
            UnitOpKind::Valve => &[&["outlet_pressure", "pressure_drop"]],
            UnitOpKind::Column => &[&["stages"], &["pressure"]],
            UnitOpKind::Reactor => &[], // validated per catalog reactor type in check.rs
            UnitOpKind::Adjust => &[&["target"]],
        }
    }

    /// Parameters a new block of this kind starts with: (name, unit).
    /// A hint for the interface; the simulator defines what it needs.
    pub fn suggested_params(&self) -> &'static [(&'static str, &'static str)] {
        match self {
            UnitOpKind::Source | UnitOpKind::Sink | UnitOpKind::Mixer | UnitOpKind::Recycle | UnitOpKind::Generic => &[],
            UnitOpKind::Splitter => &[("split_fraction", "-")],
            UnitOpKind::Flash => &[("pressure", "bar(a)"), ("temperature", "°C"), ("duty", "kW")],
            UnitOpKind::Heater | UnitOpKind::Cooler => &[("outlet_temperature", "°C"), ("duty", "kW"), ("pressure_drop", "delta_bar")],
            UnitOpKind::HeatExchanger => &[("duty", "kW"), ("pressure_drop_hot", "delta_bar"), ("pressure_drop_cold", "delta_bar")],
            UnitOpKind::Pump => &[("outlet_pressure", "bar(g)"), ("efficiency", "-")],
            UnitOpKind::Compressor => &[("outlet_pressure", "bar(a)"), ("isentropic_efficiency", "-")],
            UnitOpKind::Expander => &[("outlet_pressure", "bar(g)"), ("efficiency", "-")],
            UnitOpKind::Valve => &[("outlet_pressure", "bar(g)"), ("pressure_drop", "delta_bar")],
            UnitOpKind::Column => &[("stages", "-"), ("reflux_ratio", "-"), ("pressure", "bar(a)")],
            UnitOpKind::Reactor => &[("reaction_set", ""), ("conversion", "-"), ("temperature", "°C"), ("duty", "kW"), ("pressure_drop", "delta_bar")],
            UnitOpKind::Adjust => &[("target", "-"), ("tolerance", "-")],
        }
    }
}

/// One parameter of a unit operation. The `label` / `value` pair is the same
/// shape as a Shape Data field, so the Shape Data pane can list and edit it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UnitParam {
    #[serde(alias = "name")]
    pub label: String,
    /// As typed, in `unit`; empty = not given.
    pub value: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub unit: String,
    /// True when the solver calculates it (a result); false when the person
    /// specifies it (an input).
    #[serde(skip_serializing_if = "is_default")]
    pub calculated: bool,
}

impl UnitParam {
    pub fn spec(label: &str, value: &str, unit: &str) -> Self {
        Self { label: label.into(), value: value.into(), unit: unit.into(), calculated: false }
    }

    pub fn calc(label: &str, unit: &str) -> Self {
        Self { label: label.into(), value: String::new(), unit: unit.into(), calculated: true }
    }

    /// The value as a number, if it is one.
    pub fn number(&self) -> Option<f64> {
        let t = self.value.trim().replace(',', ".");
        if t.is_empty() {
            None
        } else {
            t.parse::<f64>().ok().filter(|v| v.is_finite())
        }
    }

    /// As a Shape Data field (`"80 °C"`), for the Shape Data pane.
    pub fn to_data_field(&self) -> DataField {
        let v = if self.unit.is_empty() || self.unit == "-" || self.value.is_empty() { self.value.clone() } else { format!("{} {}", self.value, self.unit) };
        DataField::new(self.label.clone(), v)
    }
}

/// What a shape does in the flowsheet.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UnitOp {
    pub kind: UnitOpKind,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<UnitParam>,
    /// The structured settings of a column block (written to the model file as its `column` object).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<ColumnSettings>,
    /// The SimData catalogue key of the block ("compressor", "separator_2phase_vertical"), when the symbol says which one
    /// it is; more exact than `kind`, which FlowDraft has fewer values of than the catalogue.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog: Option<String>,
}

impl UnitOp {
    pub fn new(kind: UnitOpKind) -> Self {
        Self { kind, params: Vec::new(), column: None, catalog: None }
    }

    /// A block of `kind` with its suggested parameters, all empty.
    pub fn with_suggested(kind: UnitOpKind) -> Self {
        let params = kind.suggested_params().iter().map(|(n, u)| UnitParam::spec(n, "", u)).collect();
        Self { kind, params, column: None, catalog: None }
    }

    /// Is parameter `label` specified: an input with a numeric value?
    pub fn is_specified(&self, label: &str) -> bool {
        self.param(label).is_some_and(|p| !p.calculated && p.number().is_some())
    }

    /// Is parameter `label` specified as non-empty text or number (e.g. `reaction_set`)?
    pub fn is_text_specified(&self, label: &str) -> bool {
        self.param(label).is_some_and(|p| !p.calculated && !p.value.trim().is_empty())
    }

    pub fn param(&self, label: &str) -> Option<&UnitParam> {
        self.params.iter().find(|p| p.label == label)
    }

    /// Set (or add) an input parameter (as given: it may over-specify the block; see [`set_spec`](Self::set_spec)).
    pub fn set(&mut self, label: &str, value: &str, unit: &str) {
        match self.params.iter_mut().find(|p| p.label == label) {
            Some(p) => {
                p.value = value.into();
                p.unit = unit.into();
                p.calculated = false;
            }
            None => self.params.push(UnitParam::spec(label, value, unit)),
        }
    }

    /// Set an input the way a person typing it does (R24-B): it replaces the inputs that answer the same requirement
    /// (a flash's pressure replaces the default ΔP = 0, its T replaces the duty), so the block keeps DOF 0. Returns them.
    pub fn set_spec(&mut self, label: &str, value: &str, unit: &str) -> Vec<String> {
        self.set(label, value, unit);
        match self.params.iter().position(|p| p.label == label) {
            Some(i) => self.replace_competing_spec(i),
            None => Vec::new(),
        }
    }

    /// Builder form of [`set`](Self::set).
    pub fn with(mut self, label: &str, value: &str, unit: &str) -> Self {
        self.set(label, value, unit);
        self
    }

    /// The inputs that answer the same requirement as parameter `i` (the other members of its `required_specs` group that
    /// are specified now): typing a number into `i` replaces them, so the block keeps DOF 0.
    pub fn competing_specs(&self, i: usize) -> Vec<String> {
        let Some(label) = self.params.get(i).map(|p| p.label.clone()) else { return Vec::new() };
        let mut out = Vec::new();
        for alts in self.kind.required_specs() {
            if !alts.contains(&label.as_str()) {
                continue;
            }
            for (j, p) in self.params.iter().enumerate() {
                if j != i && alts.contains(&p.label.as_str()) && !p.calculated && p.number().is_some() {
                    out.push(p.label.clone());
                }
            }
        }
        out
    }

    /// After a number is typed into parameter `i`: clear the inputs it replaces (a flash's duty when T or VF is typed) and
    /// make `i` an input. Returns the labels that were replaced, for the page to say so.
    pub fn replace_competing_spec(&mut self, i: usize) -> Vec<String> {
        let Some(p) = self.params.get(i) else { return Vec::new() };
        if p.number().is_none() {
            return Vec::new();
        }
        let replaced = self.competing_specs(i);
        for q in self.params.iter_mut().filter(|q| replaced.contains(&q.label)) {
            q.value.clear();
        }
        if let Some(p) = self.params.get_mut(i) {
            p.calculated = false;
        }
        replaced
    }

    /// Defaults of a block just dropped on the page. A flash drum / separator is adiabatic (ΔP = 0 and duty = 0), so it is
    /// born at DOF 0; a heated flash is set up later by typing T or VF, which replaces the duty.
    pub fn apply_drop_defaults(&mut self) {
        if self.kind == UnitOpKind::Flash {
            let has_p = ["pressure", "outlet_pressure", "pressure_drop"].iter().any(|l| self.is_specified(l));
            if !has_p {
                let unit = self.param("pressure_drop").map(|p| p.unit.clone()).filter(|u| !u.is_empty()).unwrap_or_else(|| "delta_bar".into());
                self.set("pressure_drop", "0", &unit);
            }
            let has_e = ["temperature", "duty", "vapour_fraction"].iter().any(|l| self.is_specified(l));
            if !has_e {
                self.set("duty", "0", "kW");
            }
        }
    }
}


// ----------------------------------------------------------------------
// Column settings (the `column` object of the engine, SimData SD-18 catalog/column_settings.csv)
// ----------------------------------------------------------------------

/// The specification kinds of a column: (id, label, unit, takes a component). The ids and meanings are SimData's
/// `catalog/column_settings.csv` (SD-18); the unit is the one FlowDraft offers first.
pub const COLUMN_SPEC_KINDS: &[(&str, &str, &str, bool)] = &[
    ("reflux_ratio", "Reflux ratio", "-", false),
    ("reflux_rate", "Reflux rate", "mol/s", false),
    ("distillate_rate", "Distillate rate", "mol/s", false),
    ("condenser_duty", "Condenser duty (removed)", "kW", false),
    ("overhead_purity", "Overhead purity", "-", true),
    ("distillate_recovery", "Distillate recovery", "-", true),
    ("top_temperature", "Top temperature", "°C", false),
    ("boilup_ratio", "Boil-up ratio", "-", false),
    ("boilup_rate", "Boil-up rate", "mol/s", false),
    ("bottoms_rate", "Bottoms rate", "mol/s", false),
    ("reboiler_duty", "Reboiler duty", "kW", false),
    ("bottoms_purity", "Bottoms purity", "-", true),
    ("bottoms_recovery", "Bottoms recovery", "-", true),
    ("bottom_temperature", "Bottom temperature", "°C", false),
];

/// One column specification: what is held (`kind`), of which component, at what value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColumnSpec {
    pub kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub component: String,
    pub value: f64,
    pub unit: String,
    /// Composition basis (`"mole"` or `"mass"` for `wt%` purity/recovery specs).
    #[serde(default = "default_mole_basis", skip_serializing_if = "is_mole_basis")]
    pub basis: String,
    /// Passive monitor spec (checked post-solve without consuming solver DOF).
    #[serde(default, skip_serializing_if = "is_false")]
    pub monitor_only: bool,
    /// Comparison rule for monitor specs (`"=="`, `">"`, `"<"`).
    #[serde(default = "default_eq_op", skip_serializing_if = "is_eq_op")]
    pub op: String,
}

fn default_mole_basis() -> String {
    "mole".into()
}
fn is_mole_basis(s: &String) -> bool {
    s.is_empty() || s == "mole"
}
fn default_eq_op() -> String {
    "==".into()
}
fn is_eq_op(s: &String) -> bool {
    s.is_empty() || s == "=="
}
fn default_model_type() -> String {
    "equilibrium".into()
}
fn is_equilibrium(s: &String) -> bool {
    s.is_empty() || s == "equilibrium"
}

impl ColumnSpec {
    pub fn new(kind: &str, component: &str, value: f64) -> Self {
        let unit = COLUMN_SPEC_KINDS.iter().find(|k| k.0 == kind).map(|k| k.2).unwrap_or("-");
        Self {
            kind: kind.into(),
            component: component.into(),
            value,
            unit: unit.into(),
            basis: "mole".into(),
            monitor_only: false,
            op: "==".into(),
        }
    }

    pub fn takes_component(&self) -> bool {
        COLUMN_SPEC_KINDS.iter().any(|k| k.0 == self.kind && k.3)
    }
}

/// Column tray/packing hardware internals used for % flooding hydraulics & rate-based M&HT (P6).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColumnInternals {
    /// `"sieve_tray"`, `"valve_tray"`, `"structured_packing"`, or `"random_packing"`.
    pub internals_type: String,
    pub diameter: Quantity,
    pub tray_spacing: Quantity,
    pub weir_height: Quantity,
    pub system_factor: f64,
    pub hetp: Quantity,
    pub pass_count: u32,
}

impl Default for ColumnInternals {
    fn default() -> Self {
        Self {
            internals_type: "sieve_tray".into(),
            diameter: Quantity::new(1.2, "m"),
            tray_spacing: Quantity::new(0.6096, "m"),
            weir_height: Quantity::new(0.0508, "m"),
            system_factor: 1.0,
            hetp: Quantity::new(0.5, "m"),
            pass_count: 1,
        }
    }
}

/// A column side-draw stream specification (stage, phase, flow rate).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColumnSideDraw {
    pub stage: u32,
    pub phase: String,
    pub rate: Quantity,
}

/// A column pumparound loop (draw stage, return stage, rate, optional return temperature).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColumnPumparound {
    pub draw_stage: u32,
    pub return_stage: u32,
    pub rate: Quantity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<Quantity>,
}

/// The settings of a column block: the structured `column` object that the engine's stage E2 reads (a column without it falls back to the flat
/// parameters `stages`, `feed_stage`, `reflux_ratio`, `condenser_pressure` ...). Typed values keep the unit they were typed in; the file is SI.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColumnSettings {
    pub stages: u32,
    /// `total`, `partial` or `none`.
    pub condenser: String,
    pub reboiler: bool,
    /// Pressure of stage 1.
    pub condenser_pressure: Quantity,
    /// Pressure drop per tray.
    pub stage_drop: Quantity,
    /// Feed stage of the (first) feed.
    pub feed_stage: u32,
    /// Optional stages for additional feeds (`feed.2`, `feed.3`, `feed.4`) (R15d).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_feeds: Vec<u32>,
    pub specs: Vec<ColumnSpec>,
    /// Optional side draws exported to `column.side_draws`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub side_draws: Vec<ColumnSideDraw>,
    /// Optional pumparounds exported to `column.pumparounds`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pumparounds: Vec<ColumnPumparound>,
    /// Optional Murphree stage efficiency (0..1] exported to `column.efficiency`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub efficiency: Option<f64>,
    /// Optional free-water decant draw (on condenser boot if condenser != "none", or at `water_draw_stage`) (R15b).
    #[serde(default, skip_serializing_if = "is_false")]
    pub water_draw: bool,
    /// Optional 1-based stage for water draw when not on the condenser (R15b).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub water_draw_stage: Option<u32>,
    /// Stage model: `"equilibrium"` (MESH) or `"rate_based"` (M&HT).
    #[serde(default = "default_model_type", skip_serializing_if = "is_equilibrium")]
    pub model_type: String,
    /// Optional tray/packing internals for hydraulic flooding & rate-based efficiency.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub internals: Option<ColumnInternals>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Default for ColumnSettings {
    fn default() -> Self {
        Self {
            stages: 20,
            condenser: "total".into(),
            reboiler: true,
            condenser_pressure: Quantity::new(10.0, "bar(a)"),
            stage_drop: Quantity::new(0.0, "delta_bar"),
            feed_stage: 10,
            extra_feeds: Vec::new(),
            specs: vec![ColumnSpec::new("reflux_ratio", "", 2.5)],
            side_draws: Vec::new(),
            pumparounds: Vec::new(),
            efficiency: None,
            water_draw: false,
            water_draw_stage: None,
            model_type: "equilibrium".into(),
            internals: None,
        }
    }
}

impl ColumnSettings {
    /// Preset key matching the condenser / reboiler configuration (R15b).
    pub fn column_kind(&self) -> &'static str {
        match (self.condenser != "none", self.reboiler) {
            (true, true) => "distillation",
            (false, false) => "absorber",
            (false, true) => "stripper",
            (true, false) => "rectifier",
        }
    }

    /// Apply a column configuration preset (`distillation`, `absorber`, `stripper`, `rectifier`) (R15b).
    pub fn apply_column_kind(&mut self, kind: &str) {
        match kind {
            "absorber" => {
                self.condenser = "none".into();
                self.reboiler = false;
            }
            "stripper" => {
                self.condenser = "none".into();
                self.reboiler = true;
            }
            "rectifier" => {
                if self.condenser == "none" {
                    self.condenser = "total".into();
                }
                self.reboiler = false;
            }
            _ => {
                if self.condenser == "none" {
                    self.condenser = "total".into();
                }
                self.reboiler = true;
            }
        }
        // drop the specifications the new configuration has no place for, then fill the free degrees of freedom
        const TOP: &[&str] = &["reflux_ratio", "reflux_rate", "distillate_rate", "condenser_duty", "overhead_purity", "distillate_recovery", "top_temperature"];
        const BOTTOM: &[&str] = &["boilup_ratio", "boilup_rate", "bottoms_rate", "reboiler_duty", "bottoms_purity", "bottoms_recovery", "bottom_temperature"];
        let (top, bottom) = (self.condenser != "none", self.reboiler);
        self.specs.retain(|s| s.monitor_only || ((top || !TOP.contains(&s.kind.as_str())) && (bottom || !BOTTOM.contains(&s.kind.as_str()))));
        let active = |c: &Self, side: &[&str]| c.specs.iter().filter(|s| !s.monitor_only && side.contains(&s.kind.as_str())).count();
        if top && active(self, TOP) == 0 && self.remaining_dof() > 0 {
            self.specs.push(ColumnSpec::new("reflux_ratio", "", 2.5));
        }
        if bottom && active(self, BOTTOM) == 0 && self.remaining_dof() > 0 {
            self.specs.push(ColumnSpec::new("boilup_ratio", "", 0.5));
        }
    }
    /// Total degrees of freedom of a column: 1 for a condenser (total/partial) + 1 for a reboiler (R15).
    pub fn n_dof(&self) -> i32 {
        i32::from(self.condenser != "none") + i32::from(self.reboiler)
    }

    /// Remaining degrees of freedom: 0 = fully specified, >0 = under-specified, <0 = over-specified (R15).
    /// Passive monitor specs do not consume solver DOF.
    pub fn remaining_dof(&self) -> i32 {
        self.n_dof() - self.specs.iter().filter(|s| !s.monitor_only).count() as i32
    }

    /// Nearest 1-based stage from a normalized vertical fraction `0.0` (top) .. `1.0` (bottom) (R15).
    pub fn stage_at_fraction(&self, frac_y: f32) -> u32 {
        let n = self.stages.max(2);
        let f = frac_y.clamp(0.0, 1.0);
        (1 + (f * (n - 1) as f32).round() as u32).clamp(1, n)
    }

    /// Problems a person can fix before a run (the engine checks the rest).
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.stages < 2 {
            out.push("A column needs at least 2 stages.".to_string());
        }
        if !["total", "partial", "none"].contains(&self.condenser.as_str()) {
            out.push(format!("Condenser \"{}\" is not total, partial or none.", self.condenser));
        }
        if self.feed_stage < 1 || self.feed_stage > self.stages {
            out.push(format!("The feed stage {} is outside 1..{}.", self.feed_stage, self.stages));
        }
        for s in &self.specs {
            if s.takes_component() && s.component.trim().is_empty() {
                out.push(format!("The specification {} needs a component.", s.kind));
            }
        }
        for (i, d) in self.side_draws.iter().enumerate() {
            if d.stage < 1 || d.stage > self.stages {
                out.push(format!("Side draw {} stage {} is outside 1..{}.", i + 1, d.stage, self.stages));
            }
            if d.rate.value < 0.0 {
                out.push(format!("Side draw {} has a negative flow rate.", i + 1));
            }
        }
        for (i, p) in self.pumparounds.iter().enumerate() {
            if p.draw_stage < 1 || p.draw_stage > self.stages || p.return_stage < 1 || p.return_stage > self.stages {
                out.push(format!("Pumparound {} stages are outside 1..{}.", i + 1, self.stages));
            } else if p.return_stage >= p.draw_stage {
                out.push(format!("Pumparound {} must return above its draw stage ({} < {}).", i + 1, p.return_stage, p.draw_stage));
            }
        }
        out
    }

    /// The `column` object of the model file, in SI.
    pub fn to_engine_value(&self) -> serde_json::Value {
        use serde_json::{json, Map, Value};
        let si = |q: &Quantity| crate::units::to_si_or_pass(q.value, &q.unit).0;
        let mut pressure = Map::new();
        pressure.insert("condenser".into(), json!(si(&self.condenser_pressure)));
        let drop = si(&self.stage_drop);
        if drop != 0.0 {
            pressure.insert("stage_drop".into(), json!(drop));
        }
        let specs: Vec<Value> = self
            .specs
            .iter()
            .map(|s| {
                let mut o = Map::new();
                o.insert("kind".into(), json!(s.kind));
                if s.takes_component() {
                    o.insert("component".into(), json!(s.component));
                    if !is_mole_basis(&s.basis) {
                        o.insert("basis".into(), json!(s.basis));
                    }
                }
                if s.monitor_only {
                    o.insert("active".into(), json!(false));
                    if !is_eq_op(&s.op) {
                        o.insert("op".into(), json!(s.op));
                    }
                }
                o.insert("value".into(), json!(crate::units::to_si_or_pass(s.value, &s.unit).0));
                Value::Object(o)
            })
            .collect();
        let mut feeds = vec![json!({ "stage": self.feed_stage })];
        for &st in &self.extra_feeds {
            feeds.push(json!({ "stage": st }));
        }
        let mut root = json!({
            "stages": self.stages,
            "condenser": self.condenser,
            "reboiler": self.reboiler,
            "pressure": Value::Object(pressure),
            "feeds": feeds,
            "specs": specs,
        });
        if let Some(o) = root.as_object_mut() {
            if !self.side_draws.is_empty() {
                let sd: Vec<Value> = self.side_draws.iter().map(|d| json!({
                    "stage": d.stage,
                    "phase": d.phase,
                    "rate": si(&d.rate),
                })).collect();
                o.insert("side_draws".into(), Value::Array(sd));
            }
            if !self.pumparounds.is_empty() {
                let pa: Vec<Value> = self.pumparounds.iter().map(|p| {
                    let mut m = Map::new();
                    m.insert("from".into(), json!(p.draw_stage));
                    m.insert("to".into(), json!(p.return_stage));
                    m.insert("rate".into(), json!(si(&p.rate)));
                    if let Some(t) = &p.temperature {
                        m.insert("temperature".into(), json!(si(t)));
                    }
                    Value::Object(m)
                }).collect();
                o.insert("pumparounds".into(), Value::Array(pa));
            }
            if let Some(eff) = self.efficiency {
                o.insert("efficiency".into(), json!(eff));
            }
            if self.water_draw {
                o.insert("water_draw".into(), json!(true));
                if let Some(ws) = self.water_draw_stage {
                    o.insert("water_draw_stage".into(), json!(ws));
                }
            }
            if !is_equilibrium(&self.model_type) {
                o.insert("model_type".into(), json!(self.model_type));
            }
            if let Some(intl) = &self.internals {
                o.insert("internals".into(), json!({
                    "type": intl.internals_type,
                    "diameter": si(&intl.diameter),
                    "tray_spacing": si(&intl.tray_spacing),
                    "weir_height": si(&intl.weir_height),
                    "system_factor": intl.system_factor,
                    "hetp": si(&intl.hetp),
                    "pass_count": intl.pass_count,
                }));
            }
        }
        root
    }
}

// ----------------------------------------------------------------------
// Components
// ----------------------------------------------------------------------

/// A chemical component of the flowsheet: just an identity, no properties
/// (the simulator owns those).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Component {
    /// Unique id used in compositions ("water", "C3H8").
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cas: Option<String>,
    /// R26: a pseudo-component cut from an oil assay (absent for real components).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pseudo: Option<PseudoProps>,
}

/// R26: what the engine needs to treat a cut like a component. `proxy` is the SimData hydrocarbon whose
/// Tc / Pc / omega / MW the cut carries (SimData `pseudo_proxy` method) and whose ideal-gas data stand in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PseudoProps {
    pub assay: String,
    pub tb_k: f64,
    pub sg: f64,
    pub mw: f64,
    pub tc_k: f64,
    pub pc_pa: f64,
    pub omega: f64,
    pub proxy: String,
    pub vol_from: f64,
    pub vol_to: f64,
    /// Rackett Z_RA from omega (SimData `pseudo_rackett_z`); absent in files written before R26b.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zra: Option<f64>,
    /// Ideal-gas Cp = cp_a + cp_b*T + cp_c*T^2 [J/(mol K)], T in K (SimData `pseudo_cp_ig`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cp_a: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cp_b: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cp_c: Option<f64>,
    /// "lee_kesler" or "twu" (Tc / Pc method).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub method: String,
}

impl Component {
    pub fn new(id: &str, name: &str, cas: Option<&str>) -> Self {
        Self { id: id.into(), name: name.into(), cas: cas.map(str::to_string), pseudo: None }
    }
}

// ----------------------------------------------------------------------
// Connection rules
// ----------------------------------------------------------------------

/// Why a stream may not join two ports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleError {
    /// A stream starts at a port that only takes streams in.
    FromInlet,
    /// A stream ends at a port that only lets streams out.
    ToOutlet,
    /// The stream's role does not fit the port's kind at its start / end.
    StartKind(PortKind, StreamRole),
    EndKind(PortKind, StreamRole),
}

impl std::fmt::Display for RuleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RuleError::FromInlet => write!(f, "A stream cannot start at an inlet port: start it at an outlet."),
            RuleError::ToOutlet => write!(f, "A stream cannot end at an outlet port: end it at an inlet."),
            RuleError::StartKind(k, r) => write!(f, "A {} port does not accept a {}.", k.label().to_lowercase(), r.label().to_lowercase()),
            RuleError::EndKind(k, r) => write!(f, "A {} port does not accept a {}.", k.label().to_lowercase(), r.label().to_lowercase()),
        }
    }
}

/// Does a port of `kind` accept streams of `role`? Material ports take
/// material, energy ports energy, signal ports signals; untyped ports take
/// everything; a plain line goes anywhere.
pub fn kind_accepts(kind: PortKind, role: StreamRole) -> bool {
    match (kind, role) {
        (_, StreamRole::Line) | (PortKind::Any, _) => true,
        (PortKind::Material, StreamRole::Material) | (PortKind::Energy, StreamRole::Energy) | (PortKind::Signal, StreamRole::Signal) => true,
        _ => false,
    }
}

/// The rule for joining two ports with a stream of `role`: outlet to inlet
/// (bidirectional matches either), and the kinds must fit the role. Plain
/// lines ignore direction too.
pub fn check_connection(role: StreamRole, from: &PortInfo, to: &PortInfo) -> Result<(), RuleError> {
    if role != StreamRole::Line {
        if from.direction == PortDirection::Inlet {
            return Err(RuleError::FromInlet);
        }
        if to.direction == PortDirection::Outlet {
            return Err(RuleError::ToOutlet);
        }
    }
    if !kind_accepts(from.kind, role) {
        return Err(RuleError::StartKind(from.kind, role));
    }
    if !kind_accepts(to.kind, role) {
        return Err(RuleError::EndKind(to.kind, role));
    }
    Ok(())
}

// ----------------------------------------------------------------------
// Helpers on the model types
// ----------------------------------------------------------------------

impl Shape {
    /// The process meaning of connection point `index` (untyped when the
    /// shape has none stored), with the default id `p<index>` filled in.
    pub fn port_info(&self, index: usize) -> PortInfo {
        let mut p = self.port_info.get(index).cloned().unwrap_or_default();
        if p.id.is_empty() {
            p.id = format!("p{index}");
        }
        p
    }

    /// All connection points' process meaning, in order.
    pub fn port_infos(&self) -> Vec<PortInfo> {
        (0..self.connection_point_count()).map(|i| self.port_info(i)).collect()
    }

    /// The index of the connection point with this port id.
    pub fn port_index(&self, id: &str) -> Option<usize> {
        (0..self.connection_point_count()).find(|i| self.port_info(*i).id == id)
    }

    /// The block's tag: the Shape Data "Tag", else the first line of its text.
    pub fn tag(&self) -> String {
        match self.data_value("Tag").map(str::trim).filter(|t| !t.is_empty()) {
            Some(t) => t.to_string(),
            None => self.text.lines().next().unwrap_or("").trim().to_string(),
        }
    }
}

impl Connector {
    /// The stream role (a connector without a stream is a plain line).
    pub fn stream_role(&self) -> StreamRole {
        self.stream.as_ref().map(|s| s.role).unwrap_or(StreamRole::Line)
    }
}

impl Document {
    /// Every stream name in use, across all pages.
    pub fn stream_names(&self) -> Vec<&str> {
        self.pages.iter().flat_map(|p| p.connectors.iter()).filter_map(|c| c.stream.as_ref()).map(|s| s.name.as_str()).collect()
    }

    /// The next automatic stream name: the smallest positive whole number
    /// not used by any stream.
    pub fn next_stream_name(&self) -> String {
        self.next_stream_name_for(StreamRole::Material)
    }

    /// Unused stream name for `role`: `"Q-1"`.. for energy, `"Sig-1"`.. for signal, `"1"`.. for material.
    pub fn next_stream_name_for(&self, role: StreamRole) -> String {
        let used: std::collections::HashSet<&str> = self.stream_names().into_iter().collect();
        match role {
            StreamRole::Energy => (1u64..).map(|n| format!("Q-{n}")).find(|n| !used.contains(n.as_str())).unwrap_or_default(),
            StreamRole::Signal => (1u64..).map(|n| format!("Sig-{n}")).find(|n| !used.contains(n.as_str())).unwrap_or_default(),
            _ => (1u64..).map(|n| n.to_string()).find(|n| !used.contains(n.as_str())).unwrap_or_default(),
        }
    }

    /// Show every input in the unit set (R24-A): stream specs and block parameters are converted to the set's units, so the
    /// per-cell unit choices reset when the set changes. SI meaning is unchanged; the model file is written in SI as before.
    pub fn apply_unit_set_to_inputs(&mut self) {
        let custom = self.custom_units.clone();
        let ctx = crate::unitset::UnitCtx::new(self.unit_set, &custom);
        for page in &mut self.pages {
            for s in &mut page.shapes {
                if let Some(op) = s.unit_op.as_mut() {
                    for p in &mut op.params {
                        crate::unitset::convert_param_to_set(p, &ctx);
                    }
                }
            }
            for c in &mut page.connectors {
                if let Some(st) = c.stream.as_mut() {
                    let sp = &mut st.specs;
                    for q in [&mut sp.temperature, &mut sp.pressure, &mut sp.molar_flow, &mut sp.mass_flow, &mut sp.std_liquid_vol_flow].into_iter().flatten() {
                        crate::unitset::convert_quantity_to_set(q, &ctx);
                    }
                }
            }
        }
    }

    /// The energy stream name `wanted` (`Q-P101`) when no stream uses it yet, else the next free `Q-1xx`.
    pub fn next_energy_stream_name(&self, wanted: &str) -> String {
        let used: std::collections::HashSet<&str> = self.stream_names().into_iter().collect();
        if !wanted.is_empty() && !used.contains(wanted) && self.validate_object_name(wanted, None).is_ok() {
            return wanted.to_string();
        }
        (101u64..).map(|n| format!("Q-{n}")).find(|n| !used.contains(n.as_str())).unwrap_or_default()
    }

    /// Unused default block tag (`P-101`, `K-101`, `E-101`, `V-101`, `T-101`, ...).
    pub fn next_block_tag(&self, kind: UnitOpKind) -> String {
        let used: std::collections::HashSet<String> = self.pages.iter().flat_map(|p| p.shapes.iter()).filter(|s| s.unit_op.is_some()).map(|s| s.tag()).collect();
        let prefix = match kind {
            UnitOpKind::Pump => "P",
            UnitOpKind::Compressor => "K",
            UnitOpKind::Expander => "EX",
            UnitOpKind::Heater | UnitOpKind::Cooler | UnitOpKind::HeatExchanger => "E",
            UnitOpKind::Flash => "V",
            UnitOpKind::Column => "T",
            UnitOpKind::Valve => "FV",
            UnitOpKind::Reactor => "R",
            UnitOpKind::Mixer => "M",
            UnitOpKind::Splitter => "S",
            UnitOpKind::Source => "Feed",
            UnitOpKind::Sink => "Prod",
            UnitOpKind::Recycle => "RCY",
            UnitOpKind::Adjust => "ADJ",
            UnitOpKind::Generic => "U",
        };
        (101u64..).map(|n| format!("{prefix}-{n}")).find(|t| !used.contains(t.as_str())).unwrap_or_default()
    }

    /// Validate a stream name or block tag across the whole project.
    pub fn validate_object_name(&self, name: &str, except: Option<ItemId>) -> Result<String, String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("Name cannot be empty.".into());
        }
        if let Some(bad) = ['.', '!', '[', ']'].into_iter().find(|c| trimmed.contains(*c)) {
            return Err(format!("Names cannot contain '{bad}' ('!' is the moniker separator)."));
        }
        let dup_stream = self.pages.iter().flat_map(|p| p.connectors.iter()).any(|c| Some(c.id) != except && c.stream.as_ref().is_some_and(|s| s.name == trimmed));
        let dup_block = self.pages.iter().flat_map(|p| p.shapes.iter()).any(|s| Some(s.id) != except && s.unit_op.is_some() && s.tag() == trimmed);
        if dup_stream || dup_block {
            return Err(format!("The name \"{trimmed}\" is already used in this project."));
        }
        Ok(trimmed.to_string())
    }

    /// Is `name` free to use for a stream (other than the connector `except`)?
    pub fn stream_name_is_free(&self, name: &str, except: Option<ItemId>) -> bool {
        !name.trim().is_empty()
            && !self.pages.iter().flat_map(|p| p.connectors.iter()).any(|c| Some(c.id) != except && c.stream.as_ref().is_some_and(|s| s.name == name))
    }

    /// Does any shape carry process data (a unit operation) or any connector
    /// a stream?
    pub fn has_process_data(&self) -> bool {
        self.pages.iter().any(|p| p.shapes.iter().any(|s| s.unit_op.is_some()) || p.connectors.iter().any(|c| c.stream.is_some()))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn energy_streams_are_dashed_and_material_streams_solid() {
        use crate::geometry::Point;
        use crate::model::{Connector, Endpoint, ItemId, LineStyle, Routing};
        let mk = || Connector::new(ItemId(1), Endpoint::Free { at: Point::new(0.0, 0.0) }, Endpoint::Free { at: Point::new(10.0, 0.0) }, Routing::Straight);
        let (mut e, mut m) = (mk(), mk());
        super::StreamRole::Energy.apply_look(&mut e);
        super::StreamRole::Material.apply_look(&mut m);
        assert_eq!(e.style.line_style, LineStyle::Dashed);
        assert_eq!(m.style.line_style, LineStyle::Solid);
    }

    #[test]
    fn compressor_suggests_pressure_and_isentropic_efficiency() {
        let names: Vec<&str> = super::UnitOpKind::Compressor.suggested_params().iter().map(|p| p.0).collect();
        assert_eq!(names, ["outlet_pressure", "isentropic_efficiency"]);
    }

    use super::*;
    use crate::geometry::Point;
    use crate::model::{Endpoint, Routing, ShapeKind};

    #[test]
    fn column_settings_become_the_engine_object_in_si() {
        let mut c = ColumnSettings { stages: 24, feed_stage: 12, condenser_pressure: Quantity::new(15.0, "bar(a)"), stage_drop: Quantity::new(0.02, "delta_bar"), ..ColumnSettings::default() };
        c.specs = vec![ColumnSpec::new("overhead_purity", "propane", 0.95), ColumnSpec::new("reboiler_duty", "", 1200.0), ColumnSpec::new("top_temperature", "", 40.0)];
        let v = c.to_engine_value();
        assert_eq!(v["stages"], 24);
        assert_eq!(v["condenser"], "total");
        assert_eq!(v["feeds"][0]["stage"], 12);
        assert_eq!(v["pressure"]["condenser"], 1.5e6);
        assert!((v["pressure"]["stage_drop"].as_f64().unwrap() - 2000.0).abs() < 1e-9);
        assert_eq!(v["specs"][0], serde_json::json!({ "kind": "overhead_purity", "component": "propane", "value": 0.95 }));
        assert_eq!(v["specs"][1], serde_json::json!({ "kind": "reboiler_duty", "value": 1.2e6 })); // kW -> W, no component for a duty
        assert!((v["specs"][2]["value"].as_f64().unwrap() - 313.15).abs() < 1e-9); // degC -> K
        assert!(c.problems().is_empty());
        // problems a person can fix: feed stage outside the column, a purity without a component
        c.feed_stage = 30;
        c.specs.push(ColumnSpec::new("bottoms_purity", "", 0.9));
        let p = c.problems();
        assert!(p.iter().any(|m| m.contains("feed stage")) && p.iter().any(|m| m.contains("needs a component")), "{p:?}");
        // every spec kind of SimData SD-18 has a unit the units module knows (or is a plain ratio / fraction)
        for (kind, _, unit, _) in COLUMN_SPEC_KINDS {
            assert!(crate::units::find(unit).is_some() || *unit == "-", "{kind}: {unit}");
        }
        // the settings survive a save and load of the document
        let op = UnitOp { kind: UnitOpKind::Column, params: vec![], column: Some(ColumnSettings::default()), catalog: None };
        let back: UnitOp = serde_json::from_str(&serde_json::to_string(&op).unwrap()).unwrap();
        assert_eq!(back, op);
        assert!(!serde_json::to_string(&UnitOp::new(UnitOpKind::Pump)).unwrap().contains("column"));
    }

    #[test]
    fn untyped_ports_are_bidirectional_any() {
        let p = PortInfo::default();
        assert!(p.is_untyped());
        assert_eq!(p.direction, PortDirection::Bidirectional);
        assert_eq!(p.kind, PortKind::Any);
        // An untyped port serialises to nothing, so old files are unchanged.
        assert_eq!(serde_json::to_string(&p).unwrap(), "{}");
        assert_eq!(serde_json::from_str::<PortInfo>("{}").unwrap(), p);
    }

    /// The whole port rule table: every role x direction x kind pair.
    #[test]
    fn port_rule_table() {
        use PortDirection::*;
        use PortKind::*;
        use StreamRole as R;
        // (role, start kind, end kind) -> allowed when directions are right
        let kinds_ok = |role: R, k: PortKind| match (role, k) {
            (R::Line, _) | (_, Any) => true,
            (R::Material, Material) | (R::Energy, Energy) | (R::Signal, Signal) => true,
            _ => false,
        };
        for role in R::ALL {
            for kk in PortKind::ALL {
                assert_eq!(kind_accepts(kk, role), kinds_ok(role, kk), "{kk:?} {role:?}");
            }
        }
        let mk = |d, k| PortInfo::new("x", d, k, "");
        // Material outlet -> material inlet works for a material stream only.
        assert_eq!(check_connection(R::Material, &mk(Outlet, Material), &mk(Inlet, Material)), Ok(()));
        assert_eq!(check_connection(R::Energy, &mk(Outlet, Material), &mk(Inlet, Material)), Err(RuleError::StartKind(Material, R::Energy)));
        assert_eq!(check_connection(R::Material, &mk(Outlet, Energy), &mk(Inlet, Material)), Err(RuleError::StartKind(Energy, R::Material)));
        assert_eq!(check_connection(R::Material, &mk(Outlet, Material), &mk(Inlet, Signal)), Err(RuleError::EndKind(Signal, R::Material)));
        // Direction: outlet -> inlet only; bidirectional fits both ends.
        assert_eq!(check_connection(R::Material, &mk(Inlet, Material), &mk(Inlet, Material)), Err(RuleError::FromInlet));
        assert_eq!(check_connection(R::Material, &mk(Outlet, Material), &mk(Outlet, Material)), Err(RuleError::ToOutlet));
        assert_eq!(check_connection(R::Material, &mk(Bidirectional, Material), &mk(Bidirectional, Material)), Ok(()));
        assert_eq!(check_connection(R::Material, &mk(Outlet, Any), &mk(Inlet, Any)), Ok(()));
        // Energy and signal streams follow the same rules with their own kind.
        assert_eq!(check_connection(R::Energy, &mk(Outlet, Energy), &mk(Inlet, Energy)), Ok(()));
        assert_eq!(check_connection(R::Signal, &mk(Outlet, Signal), &mk(Inlet, Signal)), Ok(()));
        assert_eq!(check_connection(R::Signal, &mk(Outlet, Energy), &mk(Inlet, Signal)), Err(RuleError::StartKind(Energy, R::Signal)));
        // A plain line goes anywhere, in any direction.
        assert_eq!(check_connection(R::Line, &mk(Inlet, Material), &mk(Outlet, Energy)), Ok(()));
        // Messages are readable.
        assert!(RuleError::FromInlet.to_string().contains("outlet"));
        assert!(RuleError::StartKind(Material, R::Energy).to_string().contains("material port"));
    }

    #[test]
    fn port_info_resolves_defaults_and_finds_ids() {
        let mut s = Shape::new(ItemId(1), ShapeKind::Rectangle, Point::ZERO);
        // Untyped shape: four default points named p0..p3.
        assert_eq!(s.port_infos().len(), 4);
        assert_eq!(s.port_info(2).id, "p2");
        assert!(s.port_info(2).is_untyped());
        s.port_info = vec![PortInfo::material_in("feed", "Feed"), PortInfo::material_out("", "Product")];
        assert_eq!(s.port_info(0).id, "feed");
        assert_eq!(s.port_info(1).id, "p1", "empty id falls back to the index");
        assert_eq!(s.port_info(1).label, "Product");
        assert_eq!(s.port_index("feed"), Some(0));
        assert_eq!(s.port_index("p3"), Some(3), "points beyond the typed ones stay untyped");
        assert_eq!(s.port_index("nope"), None);
        assert_eq!(s.port_info(9).id, "p9");
    }

    #[test]
    fn stream_names_are_automatic_and_unique() {
        let mut doc = Document::new();
        assert_eq!(doc.next_stream_name(), "1");
        let mut add = |doc: &mut Document, name: &str| {
            let id = doc.alloc_id();
            let mut c = Connector::new(id, Endpoint::Free { at: Point::ZERO }, Endpoint::Free { at: Point::new(1.0, 0.0) }, Routing::Straight);
            c.stream = Some(Stream::new(StreamRole::Material, name));
            doc.pages[0].connectors.push(c);
            id
        };
        let a = add(&mut doc, "1");
        add(&mut doc, "2");
        assert_eq!(doc.next_stream_name(), "3");
        // Typed names do not use up numbers; gaps are refilled.
        add(&mut doc, "feed");
        add(&mut doc, "4");
        assert_eq!(doc.next_stream_name(), "3");
        add(&mut doc, "3");
        assert_eq!(doc.next_stream_name(), "5");
        // Uniqueness check, ignoring the stream itself.
        assert!(!doc.stream_name_is_free("feed", None));
        assert!(doc.stream_name_is_free("1", Some(a)));
        assert!(!doc.stream_name_is_free("2", Some(a)));
        assert!(!doc.stream_name_is_free("  ", None));
        // Streams on other pages count too.
        let mut p2 = doc.new_page("Page-2");
        let id = doc.alloc_id();
        let mut c = Connector::new(id, Endpoint::Free { at: Point::ZERO }, Endpoint::Free { at: Point::new(1.0, 0.0) }, Routing::Straight);
        c.stream = Some(Stream::new(StreamRole::Energy, "5"));
        p2.connectors.push(c);
        doc.pages.push(p2);
        assert_eq!(doc.next_stream_name(), "6");
        assert!(doc.has_process_data());
    }

    #[test]
    fn plain_connectors_are_lines() {
        let c = Connector::new(ItemId(1), Endpoint::Free { at: Point::ZERO }, Endpoint::Free { at: Point::new(1.0, 0.0) }, Routing::Straight);
        assert_eq!(c.stream_role(), StreamRole::Line);
        assert!(!Document::new().has_process_data());
        assert_eq!(StreamRole::parse("Energy"), Some(StreamRole::Energy));
        assert_eq!(StreamRole::parse("pipe"), None);
    }

    #[test]
    fn unit_ops_and_params() {
        assert_eq!(UnitOpKind::ALL.len(), 17);
        for k in UnitOpKind::ALL {
            assert_eq!(UnitOpKind::parse(k.as_str()), Some(k), "{k:?}");
            // The file name round-trips through serde as well.
            let j = serde_json::to_string(&k).unwrap();
            assert_eq!(j, format!("\"{}\"", k.as_str()));
        }
        let mut op = UnitOp::with_suggested(UnitOpKind::Heater);
        assert_eq!(op.params.len(), 3);
        op.set("outlet_temperature", "80", "°C");
        assert_eq!(op.param("outlet_temperature").unwrap().number(), Some(80.0));
        assert!(!op.param("outlet_temperature").unwrap().calculated);
        op.set("brand_new", "1,5", "kW");
        assert_eq!(op.param("brand_new").unwrap().number(), Some(1.5), "decimal comma");
        assert_eq!(op.param("duty").unwrap().number(), None);
        let calc = UnitParam::calc("duty", "kW");
        assert!(calc.calculated && calc.number().is_none());
        // Shape Data compatibility: label + value text.
        let f = op.param("outlet_temperature").unwrap().to_data_field();
        assert_eq!((f.label.as_str(), f.value.as_str()), ("outlet_temperature", "80 °C"));
        // "name" is accepted for "label" when reading (sidecars, hand-written files).
        let p: UnitParam = serde_json::from_str(r#"{"name":"efficiency","value":"0.75","unit":"-"}"#).unwrap();
        assert_eq!(p.label, "efficiency");
    }

    #[test]
    fn stream_specs_round_trip_and_stay_small() {
        let mut s = Stream::new(StreamRole::Material, "1");
        assert!(s.specs.is_empty());
        assert_eq!(serde_json::to_string(&s).unwrap(), r#"{"role":"material","name":"1"}"#);
        s.specs.temperature = Some(Quantity::new(25.0, "°C"));
        s.specs.set_fraction("water", 0.7);
        s.specs.set_fraction("ethanol", 0.3);
        s.specs.set_fraction("water", 0.6);
        assert!((s.specs.composition_sum() - 0.9).abs() < 1e-12);
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Stream>(&json).unwrap(), s);
    }

    #[test]
    fn r15_column_dof_and_stage_at_fraction() {
        let mut c = ColumnSettings::default();
        assert_eq!(c.n_dof(), 2);
        assert_eq!(c.remaining_dof(), 1); // default includes reflux_ratio = 2.0
        c.specs.push(ColumnSpec::new("distillate_rate", "mol/s", 10.0));
        assert_eq!(c.remaining_dof(), 0);
        c.specs.push(ColumnSpec::new("condenser_duty", "W", -1e5));
        assert_eq!(c.remaining_dof(), -1);
        c.condenser = "none".into();
        c.reboiler = false;
        assert_eq!(c.n_dof(), 0);
        assert_eq!(c.stage_at_fraction(0.0), 1);
        assert_eq!(c.stage_at_fraction(1.0), 20);
        assert_eq!(c.stage_at_fraction(0.5), 11);
    }

    #[test]
    fn r15b_column_presets_and_water_draw() {
        let mut c = ColumnSettings::default();
        assert_eq!(c.column_kind(), "distillation");
        c.apply_column_kind("absorber");
        assert_eq!((c.column_kind(), c.condenser.as_str(), c.reboiler, c.n_dof()), ("absorber", "none", false, 0));
        c.apply_column_kind("stripper");
        assert_eq!((c.column_kind(), c.condenser.as_str(), c.reboiler, c.n_dof()), ("stripper", "none", true, 1));
        c.apply_column_kind("rectifier");
        assert_eq!((c.column_kind(), c.condenser.as_str(), c.reboiler, c.n_dof()), ("rectifier", "total", false, 1));
        // switching the type keeps the column fully specified (R33)
        for (kind, specs) in [("absorber", vec![]), ("stripper", vec!["boilup_ratio"]), ("rectifier", vec!["reflux_ratio"]), ("distillation", vec!["reflux_ratio", "boilup_ratio"])] {
            c.apply_column_kind(kind);
            assert_eq!(c.specs.iter().map(|s| s.kind.as_str()).collect::<Vec<_>>(), specs, "{kind}");
            assert_eq!(c.remaining_dof(), 0, "{kind}");
        }
        c.water_draw = true;
        c.water_draw_stage = Some(3);
        c.model_type = "rate_based".into();
        c.internals = Some(ColumnInternals::default());
        let mut s = ColumnSpec::new("overhead_purity", "propane", 0.92);
        s.basis = "mass".into();
        let mut m = ColumnSpec::new("top_temperature", "", 300.0);
        m.monitor_only = true;
        m.op = "<".into();
        c.specs = vec![s, m];
        assert_eq!(c.remaining_dof(), c.n_dof() - 1); // monitor spec consumes 0 DOF
        c.pumparounds.push(ColumnPumparound {
            draw_stage: 6,
            return_stage: 3,
            rate: Quantity::new(10.0, "mol/s"),
            temperature: Some(Quantity::new(310.0, "K")),
        });
        let v = c.to_engine_value();
        assert_eq!(v["water_draw"], serde_json::json!(true));
        assert_eq!(v["water_draw_stage"], serde_json::json!(3));
        assert_eq!(v["model_type"], serde_json::json!("rate_based"));
        assert_eq!(v["pumparounds"][0]["from"], serde_json::json!(6));
        assert_eq!(v["pumparounds"][0]["to"], serde_json::json!(3));
        assert_eq!(v["specs"][0]["basis"], serde_json::json!("mass"));
        assert_eq!(v["specs"][1]["active"], serde_json::json!(false));
    }

    #[test]
    fn r23c_stream_dof_counting() {
        let mut s = StreamSpecs::default();
        assert_eq!(s.intensive_spec_count(), 0);
        assert!(!s.has_flow_spec());
        s.temperature = Some(Quantity::new(30.0, "°C"));
        s.pressure = Some(Quantity::new(10.0, "bar(a)"));
        assert_eq!(s.intensive_spec_count(), 2);
        s.mass_flow = Some(Quantity::new(5000.0, "kg/h"));
        assert!(s.has_flow_spec());
    }
}
