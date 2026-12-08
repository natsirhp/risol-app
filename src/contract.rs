//! The contract between FlowDraft and the RiSol engine, version 2 (spec §10.10, round 3d stage A).
//!
//! FlowDraft keeps its own in-memory model ([`crate::flowsheet::ModelFile`], [`crate::flowsheet::ResultsFile`]);
//! this module is the **wire format**:
//!
//! * `risol-model` v2: components, `environment`, `unitSet`, `solverOptions`, blocks with a catalogue `unitOp` key,
//!   every value a `{value, siValue, unit, state}` UnitValue, streams with `spec`;
//! * `risol-results` v2: `run{converged, iterations, wallTimeMs, aborted, warnings[]}`, streams and blocks keyed by
//!   FlowDraft's ids, UnitValues, per-object `status` and `messages[]`.
//!
//! Export writes v2 only. Import still reads `flowdraft-model` / `flowdraft-results` v1 (migration), mapping the old
//! flags to states: spec -> `user_specified`, calculated -> `calculated_overwritable`, blank -> `empty`.
//! The engine's draft-07 schemas (`docs/schema/`) are the source of truth for the field list.
//! Values written by FlowDraft are SI (`value == siValue`, `unit` the SI symbol); readers use `siValue`.

use crate::flowsheet::{
    BlockResult, MessageLevel, ModelBlock, ModelComponent, ModelEnd, ModelFile, ModelParam, ModelPort, ModelSpecs, ModelStream, ResultMessage,
    ResultStatus, ResultsFile, StreamResult,
};
use crate::process::{Basis, PortDirection, PortKind, StreamRole, UnitOpKind};
use crate::units;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

pub const MODEL_FORMAT: &str = "risol-model";
pub const MODEL_VERSION: u32 = 2;
pub const RESULTS_FORMAT: &str = "risol-results";
pub const RESULTS_VERSION: u32 = 2;
/// The v1 names, still read.
pub const LEGACY_MODEL_FORMAT: &str = "flowdraft-model";
pub const LEGACY_RESULTS_FORMAT: &str = "flowdraft-results";

// ----------------------------------------------------------------------
// Environment, unit set, solver options (stored in the document too)
// ----------------------------------------------------------------------

/// How the property package was chosen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageMode {
    #[default]
    Predefined,
    Custom,
}

/// The environment options of spec §3.6.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EnvOptions {
    pub check_freeze_out: bool,
    #[serde(rename = "freezeOutDelta_K")]
    pub freeze_out_delta_k: f64,
    pub phase_tolerance_pct: f64,
    pub emulsion_enabled: bool,
}

impl Default for EnvOptions {
    fn default() -> Self {
        Self { check_freeze_out: false, freeze_out_delta_k: 5.0, phase_tolerance_pct: 0.1, emulsion_enabled: false }
    }
}

/// A binary interaction parameter row (`kij`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BinaryInteraction {
    pub a: String,
    pub b: String,
    pub kij: f64,
    pub source: String,
}

impl Default for BinaryInteraction {
    fn default() -> Self {
        Self { a: String::new(), b: String::new(), kij: 0.0, source: "user".into() }
    }
}

/// Reference conditions for standard liquid / vapour volumes (§5.9).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RefConditions {
    /// Standard liquid reference temperature (K): 288.7056 K (60 °F) or 288.15 K (15 °C).
    pub std_liq_temp_k: f64,
    /// Standard vapour reference temperature (K): 288.7056 K (60 °F) or 273.15 K (0 °C).
    pub std_vap_temp_k: f64,
    /// Standard vapour reference pressure (Pa): 101325.0 Pa (1 atm).
    pub std_vap_pressure_pa: f64,
}

impl Default for RefConditions {
    fn default() -> Self {
        Self { std_liq_temp_k: 288.7056, std_vap_temp_k: 288.7056, std_vap_pressure_pa: 101_325.0 }
    }
}

/// A property environment: the package and its options. A new document has one, with Peng-Robinson.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Environment {
    pub id: String,
    pub name: String,
    pub property_package: String,
    pub package_mode: PackageMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_models: Option<Value>,
    pub options: EnvOptions,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub binary_interactions: Vec<BinaryInteraction>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

impl Default for Environment {
    fn default() -> Self {
        Self {
            id: "env-1".into(),
            name: "Environment 1".into(),
            property_package: DEFAULT_PACKAGE.into(),
            package_mode: PackageMode::Predefined,
            custom_models: None,
            options: EnvOptions::default(),
            binary_interactions: Vec::new(),
            notes: String::new(),
        }
    }
}

pub const DEFAULT_PACKAGE: &str = "Peng-Robinson";

/// Property package ids (spec §10.6, public methods) with whether the RiSol engine implements them today.
/// Free text is allowed as well (a `custom` environment); this table feeds the Environment dialog.
pub const PACKAGES: [(&str, bool); 8] = [
    ("Peng-Robinson", true),
    ("SRK", true),
    ("NRTL", true),
    ("Amine - MDEA (equilibrium)", true),
    ("Sour Water (NH3-H2S-H2O)", true),
    ("Electrolyte NRTL", false),
    ("Peng-Robinson Polar", false),
    ("GERG-2008", false),
];

/// The active unit set, as named by the units module; values stay SI inside the files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnitSetName {
    #[default]
    #[serde(rename = "SI")]
    Si,
    Metric,
    #[serde(rename = "US")]
    Us,
    /// Field / refinery units (SimData `field_refinery`).
    Field,
    Custom,
    /// "Field (default)": the plant set a new RiSol simulation starts in (°C, kg/cm²(g), kg/h, kmol/h, kW, m³/h). The engine
    /// contract has no such name, so the model file sends it as `Custom` with every unit spelled out (see `engine_name`).
    #[serde(rename = "Field (default)")]
    FieldDefault,
}

impl UnitSetName {
    pub const ALL: [UnitSetName; 6] = [UnitSetName::FieldDefault, UnitSetName::Si, UnitSetName::Metric, UnitSetName::Us, UnitSetName::Field, UnitSetName::Custom];
    /// The set a new simulation starts in (R24 user request 3).
    pub const NEW_SIMULATION: UnitSetName = UnitSetName::FieldDefault;
    pub fn as_str(&self) -> &'static str {
        match self {
            UnitSetName::Si => "SI",
            UnitSetName::Metric => "Metric",
            UnitSetName::Us => "US",
            UnitSetName::Field => "Field",
            UnitSetName::Custom => "Custom",
            UnitSetName::FieldDefault => "Field (default)",
        }
    }
    /// The name the engine contract knows (`SI`, `Metric`, `US`, `Field`, `Custom`): "Field (default)" goes out as Custom.
    pub fn engine_name(&self) -> UnitSetName {
        match self {
            UnitSetName::FieldDefault => UnitSetName::Custom,
            other => *other,
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|u| u.as_str().eq_ignore_ascii_case(s.trim()))
    }
}

/// How the engine accelerates recycle loops.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Acceleration {
    #[default]
    Wegstein,
    Direct,
    Broyden,
}

impl Acceleration {
    pub const ALL: [Acceleration; 3] = [Acceleration::Wegstein, Acceleration::Direct, Acceleration::Broyden];
    pub fn as_str(&self) -> &'static str {
        match self {
            Acceleration::Wegstein => "wegstein",
            Acceleration::Direct => "direct",
            Acceleration::Broyden => "broyden",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.as_str().eq_ignore_ascii_case(s.trim()))
    }
}

/// A whole number is written without a fraction (`600`, not `600.0`), the way the engine writes it.
fn whole_number<S: serde::Serializer>(v: &f64, s: S) -> Result<S::Ok, S::Error> {
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e15 {
        s.serialize_i64(*v as i64)
    } else {
        s.serialize_f64(*v)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SolverOptions {
    pub max_iterations: u32,
    pub tolerance: f64,
    pub recycle_acceleration: Acceleration,
    #[serde(serialize_with = "whole_number")]
    pub timeout_seconds: f64,
}

impl Default for SolverOptions {
    fn default() -> Self {
        Self { max_iterations: 100, tolerance: 1e-6, recycle_acceleration: Acceleration::Wegstein, timeout_seconds: 600.0 }
    }
}

impl SolverOptions {
    /// Problems with the values (empty = fine).
    pub fn check(&self) -> Vec<String> {
        let mut v = Vec::new();
        if self.max_iterations == 0 {
            v.push("Maximum iterations must be at least 1.".to_string());
        }
        if !(self.tolerance > 0.0) {
            v.push("Tolerance must be greater than 0.".to_string());
        }
        if !(self.timeout_seconds > 0.0) {
            v.push("Timeout must be greater than 0 seconds.".to_string());
        }
        v
    }
}

// ----------------------------------------------------------------------
// FlowDraft kind <-> catalogue key
// ----------------------------------------------------------------------

/// Every FlowDraft block kind with its SimData catalogue key (`catalog/unitops.yaml`, SD-2).
/// Kinds with no catalogue entry use `generic` (none today except `Generic` itself).
pub const UNITOP_KEYS: [(UnitOpKind, &str); 17] = [
    (UnitOpKind::Source, "source"),
    (UnitOpKind::Sink, "sink"),
    (UnitOpKind::Mixer, "mixer"),
    (UnitOpKind::Splitter, "splitter"),
    (UnitOpKind::Flash, "flash_tank"),
    (UnitOpKind::Heater, "heater"),
    (UnitOpKind::Cooler, "cooler"),
    (UnitOpKind::HeatExchanger, "heat_exchanger_2side"),
    (UnitOpKind::Pump, "pump"),
    (UnitOpKind::Compressor, "compressor"),
    (UnitOpKind::Expander, "expander"),
    (UnitOpKind::Valve, "valve_jt"),
    (UnitOpKind::Column, "column"),
    (UnitOpKind::Reactor, "reactor_conversion"),
    (UnitOpKind::Recycle, "recycle"),
    (UnitOpKind::Adjust, "solver"),
    (UnitOpKind::Generic, "generic"),
];

pub fn unitop_key(kind: UnitOpKind) -> &'static str {
    UNITOP_KEYS.iter().find(|(k, _)| *k == kind).map(|(_, s)| *s).unwrap_or("generic")
}

/// The FlowDraft kind of a catalogue key (`Generic` for keys FlowDraft has no kind for).
pub fn kind_from_unitop(key: &str) -> UnitOpKind {
    UNITOP_KEYS.iter().find(|(_, s)| *s == key).map(|(k, _)| *k).unwrap_or(UnitOpKind::Generic)
}

// ----------------------------------------------------------------------
// Monikers
// ----------------------------------------------------------------------

fn encode_segment(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The address of one value, `risol://<flowsheet>/<object>/<section>/<property>` (spec §10.1 scheme). For display and
/// logs only: events and patches carry `object` and `property` as separate fields.
pub fn moniker(flowsheet: &str, object: &str, section: &str, property: &str) -> String {
    format!("risol://{}/{}/{}/{}", encode_segment(flowsheet), encode_segment(object), encode_segment(section), encode_segment(property))
}

// ----------------------------------------------------------------------
// UnitValue
// ----------------------------------------------------------------------

pub const STATES: [&str; 8] =
    ["empty", "user_specified", "calculated_overwritable", "calculated_locked", "solver_driven", "failed", "extrapolated", "out_of_range"];

fn uv(value: Option<f64>, unit: &str, state: &str) -> Value {
    json!({ "value": value, "siValue": value, "unit": unit, "state": state })
}

/// The SI number of a UnitValue: `siValue`, else `value` (a bare number is accepted too).
fn si_of(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Object(o) => o.get("siValue").and_then(Value::as_f64).or_else(|| o.get("value").and_then(Value::as_f64)),
        _ => None,
    }
}

fn unit_of(v: &Value) -> String {
    v.get("unit").and_then(Value::as_str).unwrap_or("-").to_string()
}

fn state_of(v: &Value) -> &str {
    v.get("state").and_then(Value::as_str).unwrap_or("user_specified")
}

/// A state that means "the person typed this" (an input).
fn is_input_state(state: &str) -> bool {
    matches!(state, "user_specified" | "empty")
}

fn param_value(p: &ModelParam) -> Value {
    let state = if p.spec { if p.value.is_some() || p.text.is_some() { "user_specified" } else { "empty" } } else { "calculated_overwritable" };
    let mut v = uv(p.value, &p.unit, state);
    if let (Some(t), Some(o)) = (&p.text, v.as_object_mut()) {
        o.insert("text".into(), Value::String(t.clone()));
    }
    v
}

// ----------------------------------------------------------------------
// Model file
// ----------------------------------------------------------------------

/// The `risol-model` v2 document for a model.
pub fn model_to_value(m: &ModelFile) -> Value {
    let blocks: Vec<Value> = m
        .blocks
        .iter()
        .map(|b| {
            let params: Map<String, Value> = b.params.iter().map(|(k, p)| (k.clone(), param_value(p))).collect();
            let ports: Vec<Value> = b
                .ports
                .iter()
                .map(|p| {
                    let mut o = Map::new();
                    o.insert("id".into(), json!(p.id));
                    o.insert("direction".into(), serde_json::to_value(p.direction).unwrap_or(Value::Null));
                    o.insert("kind".into(), serde_json::to_value(p.kind).unwrap_or(Value::Null));
                    if !p.label.is_empty() {
                        o.insert("label".into(), json!(p.label));
                    }
                    o.insert("role".into(), json!(p.role));
                    o.insert("multi".into(), json!(p.multi));
                    o.insert("required".into(), json!(p.required));
                    if !p.catalog_port.is_empty() {
                        o.insert("catalog_port".into(), json!(p.catalog_port));
                    }
                    Value::Object(o)
                })
                .collect();
            let ukey = b.catalog.as_deref().filter(|c| !c.is_empty()).unwrap_or_else(|| unitop_key(b.kind));
            let mut o = json!({ "id": b.id, "tag": b.tag, "unitOp": ukey, "params": params, "ports": ports });
            if let (Some(c), Some(m)) = (&b.column, o.as_object_mut()) {
                m.insert("column".into(), c.clone());
            }
            if let (Some(c), Some(m)) = (&b.catalog, o.as_object_mut()) {
                m.insert("catalog".into(), json!(c));
            }
            o
        })
        .collect();
    let streams: Vec<Value> = m.streams.iter().map(stream_to_value).collect();
    let mut file = json!({
        "format": MODEL_FORMAT,
        "version": MODEL_VERSION,
        "components": m.components,
        "environment": m.environment,
        "unitSet": m.unit_set,
        "solverOptions": m.solver_options,
        "blocks": blocks,
        "streams": streams,
    });
    if !m.custom_units.is_empty() {
        if let Some(o) = file.as_object_mut() {
            o.insert("customUnits".into(), json!(m.custom_units));
        }
    }
    if !m.reaction_sets.is_empty() {
        if let Some(o) = file.as_object_mut() {
            o.insert("reactionSets".into(), json!(m.reaction_sets));
        }
    }
    file
}

fn stream_to_value(s: &ModelStream) -> Value {
    let sp = &s.specs;
    let mut spec = Map::new();
    let mut put = |k: &str, v: Option<f64>, unit: &str| {
        if let Some(x) = v {
            spec.insert(k.into(), uv(Some(x), unit, "user_specified"));
        }
    };
    put("temperature", sp.t, "K");
    put("pressure", sp.p, "Pa");
    put("molarFlow", sp.flow_molar, "mol/s");
    put("massFlow", sp.flow_mass, "kg/s");
    put("stdLiquidVolFlow", sp.flow_std_liq_vol, "m3/s");
    put("vapourFraction", sp.vapour_fraction, "-");
    put("molarEnthalpy", sp.enthalpy, "J/mol");
    put("molarEntropy", sp.entropy, "J/(mol*K)");
    if !sp.composition.is_empty() {
        let c: Map<String, Value> = sp.composition.iter().map(|(k, v)| (k.clone(), uv(Some(*v), "-", "user_specified"))).collect();
        spec.insert("composition".into(), Value::Object(c));
    }
    if !sp.component_flows.is_empty() {
        let cf_unit = match sp.basis {
            Some(Basis::Mass) => "kg/s",
            Some(Basis::StdLiquidVolume) => "m3/s",
            _ => "mol/s",
        };
        let c: Map<String, Value> = sp.component_flows.iter().map(|(k, v)| (k.clone(), uv(Some(*v), cf_unit, "user_specified"))).collect();
        spec.insert("componentFlows".into(), Value::Object(c));
    }
    if let Some(b) = sp.basis {
        spec.insert("basis".into(), serde_json::to_value(b).unwrap_or(Value::Null));
    }
    json!({ "id": s.id, "name": s.name, "role": s.role, "from": s.from, "to": s.to, "spec": spec })
}

fn get_str(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

fn parse_end(v: &Value) -> Result<Option<ModelEnd>, String> {
    if v.is_null() {
        return Ok(None);
    }
    let block = v.get("block").and_then(Value::as_str).ok_or("A stream end needs a block id.")?;
    Ok(Some(ModelEnd { block: block.to_string(), port: v.get("port").and_then(Value::as_str).map(str::to_string) }))
}

fn parse_components(v: &Value) -> Vec<ModelComponent> {
    v.get("components")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|c| ModelComponent {
                    id: get_str(c, "id"),
                    name: get_str(c, "name"),
                    cas: c.get("cas").and_then(Value::as_str).map(str::to_string),
                    pseudo: c.get("pseudo").and_then(|p| serde_json::from_value(p.clone()).ok()),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_role(s: &str) -> Result<StreamRole, String> {
    StreamRole::parse(s).ok_or_else(|| format!("Unknown stream role \"{s}\"."))
}

fn parse_port(p: &Value) -> Result<ModelPort, String> {
    let direction: PortDirection =
        serde_json::from_value(p.get("direction").cloned().unwrap_or(Value::Null)).map_err(|_| format!("Port \"{}\" has no valid direction.", get_str(p, "id")))?;
    let kind: PortKind = serde_json::from_value(p.get("kind").cloned().unwrap_or(Value::Null)).map_err(|_| format!("Port \"{}\" has no valid kind.", get_str(p, "id")))?;
    Ok(ModelPort {
        id: get_str(p, "id"),
        direction,
        kind,
        label: get_str(p, "label"),
        role: get_str(p, "role"),
        multi: p.get("multi").and_then(Value::as_bool).unwrap_or(false),
        required: p.get("required").and_then(Value::as_bool).unwrap_or(kind == PortKind::Material && direction != PortDirection::Bidirectional),
        catalog_port: get_str(p, "catalog_port"),
    })
}

fn composition_of(v: Option<&Value>, v2: bool) -> BTreeMap<String, f64> {
    let mut out = BTreeMap::new();
    if let Some(Value::Object(o)) = v {
        for (k, x) in o {
            if let Some(n) = if v2 { si_of(x) } else { x.as_f64() } {
                out.insert(k.clone(), n);
            }
        }
    }
    out
}

fn basis_of(v: Option<&Value>) -> Option<Basis> {
    v.and_then(|b| serde_json::from_value(b.clone()).ok())
}

fn parse_model_v2(v: &Value) -> Result<ModelFile, String> {
    let environment: Environment = match v.get("environment") {
        Some(e) => serde_json::from_value(e.clone()).map_err(|e| format!("The environment is not valid: {e}"))?,
        None => Environment::default(),
    };
    let unit_set = v.get("unitSet").and_then(Value::as_str).map(|s| UnitSetName::parse(s).ok_or_else(|| format!("Unknown unit set \"{s}\"."))).transpose()?.unwrap_or_default();
    let solver_options: SolverOptions = match v.get("solverOptions") {
        Some(o) => serde_json::from_value(o.clone()).map_err(|e| format!("The solver options are not valid: {e}"))?,
        None => SolverOptions::default(),
    };
    let mut blocks = Vec::new();
    for b in v.get("blocks").and_then(Value::as_array).ok_or("The model has no \"blocks\" list.")? {
        let mut params = BTreeMap::new();
        if let Some(Value::Object(o)) = b.get("params") {
            for (name, p) in o {
                let state = state_of(p).to_string();
                let value = si_of(p);
                let unit = {
                    let u = unit_of(p);
                    units::find(&u).map(|d| d.dimension.si_unit().to_string()).unwrap_or(u)
                };
                params.insert(
                    name.clone(),
                    ModelParam { value, unit, spec: is_input_state(&state), text: p.get("text").and_then(Value::as_str).map(str::to_string) },
                );
            }
        }
        let ports = b.get("ports").and_then(Value::as_array).map(|a| a.iter().map(parse_port).collect::<Result<Vec<_>, _>>()).transpose()?.unwrap_or_default();
        blocks.push(ModelBlock {
            id: get_str(b, "id"),
            tag: get_str(b, "tag"),
            kind: kind_from_unitop(&get_str(b, "unitOp")),
            params,
            ports,
            column: b.get("column").filter(|c| c.is_object()).cloned(),
            catalog: b.get("catalog").and_then(Value::as_str).map(str::to_string),
        });
    }
    let mut streams = Vec::new();
    for s in v.get("streams").and_then(Value::as_array).ok_or("The model has no \"streams\" list.")? {
        let spec = s.get("spec").cloned().unwrap_or(Value::Null);
        let g = |k: &str| spec.get(k).and_then(si_of);
        streams.push(ModelStream {
            id: get_str(s, "id"),
            name: get_str(s, "name"),
            role: parse_role(&get_str(s, "role"))?,
            from: parse_end(s.get("from").unwrap_or(&Value::Null))?,
            to: parse_end(s.get("to").unwrap_or(&Value::Null))?,
            specs: ModelSpecs {
                t: g("temperature"),
                p: g("pressure"),
                flow_molar: g("molarFlow"),
                flow_mass: g("massFlow"),
                flow_std_liq_vol: g("stdLiquidVolFlow"),
                vapour_fraction: g("vapourFraction"),
                enthalpy: g("molarEnthalpy"),
                entropy: g("molarEntropy"),
                composition: composition_of(spec.get("composition"), true),
                component_flows: composition_of(spec.get("componentFlows"), true),
                basis: basis_of(spec.get("basis")),
            },
        });
    }
    Ok(ModelFile {
        format: MODEL_FORMAT.into(),
        version: MODEL_VERSION,
        components: parse_components(v),
        environment,
        unit_set,
        custom_units: v.get("customUnits").and_then(Value::as_object).map(|o| o.iter().filter_map(|(k, u)| u.as_str().map(|u| (k.clone(), u.to_string()))).collect()).unwrap_or_default(),
        solver_options,
        reaction_sets: v.get("reactionSets").and_then(Value::as_object).map(|o| {
            o.iter().map(|(k, val)| (k.clone(), val.as_str().map(str::to_string).unwrap_or_else(|| val.to_string()))).collect()
        }).unwrap_or_default(),
        blocks,
        streams,
    })
}

/// A v1 `flowdraft-model` migrated: the old flags become states, `kind` becomes the same FlowDraft kind (the catalogue
/// key is written on export), and the environment, unit set and solver options take their defaults.
fn parse_model_v1(v: &Value) -> Result<ModelFile, String> {
    let mut blocks = Vec::new();
    for b in v.get("blocks").and_then(Value::as_array).ok_or("The model has no \"blocks\" list.")? {
        let kind: UnitOpKind = serde_json::from_value(b.get("kind").cloned().unwrap_or(Value::Null)).unwrap_or(UnitOpKind::Generic);
        let mut params = BTreeMap::new();
        if let Some(Value::Object(o)) = b.get("params") {
            for (name, p) in o {
                params.insert(
                    name.clone(),
                    ModelParam {
                        value: p.get("value").and_then(Value::as_f64),
                        unit: unit_of(p),
                        spec: p.get("spec").and_then(Value::as_bool).unwrap_or(true),
                        text: p.get("text").and_then(Value::as_str).map(str::to_string),
                    },
                );
            }
        }
        let ports = b.get("ports").and_then(Value::as_array).map(|a| a.iter().map(parse_port).collect::<Result<Vec<_>, _>>()).transpose()?.unwrap_or_default();
        blocks.push(ModelBlock { id: get_str(b, "id"), tag: get_str(b, "tag"), kind, params, ports, column: None, catalog: None });
    }
    let mut streams = Vec::new();
    for s in v.get("streams").and_then(Value::as_array).ok_or("The model has no \"streams\" list.")? {
        let sp = s.get("specs").cloned().unwrap_or(Value::Null);
        let g = |k: &str| sp.get(k).and_then(Value::as_f64);
        streams.push(ModelStream {
            id: get_str(s, "id"),
            name: get_str(s, "name"),
            role: parse_role(&get_str(s, "role"))?,
            from: parse_end(s.get("from").unwrap_or(&Value::Null))?,
            to: parse_end(s.get("to").unwrap_or(&Value::Null))?,
            specs: ModelSpecs {
                t: g("T"),
                p: g("P"),
                flow_molar: g("flow_molar"),
                flow_mass: g("flow_mass"),
                vapour_fraction: g("vapour_fraction"),
                composition: composition_of(sp.get("composition"), false),
                basis: basis_of(sp.get("basis")),
                ..Default::default()
            },
        });
    }
    Ok(ModelFile {
        format: MODEL_FORMAT.into(),
        version: MODEL_VERSION,
        components: parse_components(v),
        environment: Environment::default(),
        unit_set: UnitSetName::Si,
        custom_units: BTreeMap::new(),
        solver_options: SolverOptions::default(),
        reaction_sets: BTreeMap::new(),
        blocks,
        streams,
    })
}

/// Read a model file: `risol-model` v2, or `flowdraft-model` v1 (migrated).
pub fn model_from_json(json: &str) -> Result<ModelFile, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("This file is not a flowsheet model: {e}"))?;
    if !v.is_object() {
        return Err("This file is not a flowsheet model: a model is a JSON object.".into());
    }
    let format = v.get("format").and_then(Value::as_str).unwrap_or("");
    let version = v.get("version").and_then(Value::as_u64).unwrap_or(0) as u32;
    match format {
        MODEL_FORMAT if version == MODEL_VERSION => parse_model_v2(&v),
        MODEL_FORMAT if version > MODEL_VERSION => Err(format!("This model is version {version}; this FlowDraft reads up to {MODEL_VERSION}.")),
        LEGACY_MODEL_FORMAT if version == 1 => parse_model_v1(&v),
        LEGACY_MODEL_FORMAT if version > 1 => Err(format!("This model is version {version}; this FlowDraft reads up to {MODEL_VERSION}.")),
        MODEL_FORMAT | LEGACY_MODEL_FORMAT => Err(format!("Unsupported {format} version {version}.")),
        other => Err(format!("This file is not a flowsheet model. Expected format \"{MODEL_FORMAT}\" (or \"{LEGACY_MODEL_FORMAT}\" version 1), found \"{other}\".")),
    }
}

// ----------------------------------------------------------------------
// Results file
// ----------------------------------------------------------------------

/// One warning of the run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunWarning {
    pub code: String,
    pub object: String,
    pub message: String,
    pub severity: MessageLevel,
}

/// How the run went (`run` of the results file).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RunSummary {
    pub converged: bool,
    pub iterations: u32,
    pub wall_time_ms: u64,
    pub aborted: bool,
    #[serde(default)]
    pub residual: f64,
    pub warnings: Vec<RunWarning>,
}

fn level_str(l: MessageLevel) -> &'static str {
    match l {
        MessageLevel::Error => "error",
        MessageLevel::Warning => "warning",
        MessageLevel::Info => "info",
    }
}

fn status_of_run(run: &RunSummary) -> ResultStatus {
    if run.warnings.iter().any(|w| w.severity == MessageLevel::Error) {
        ResultStatus::Error
    } else if !run.converged || run.warnings.iter().any(|w| w.severity == MessageLevel::Warning) {
        ResultStatus::Warning
    } else {
        ResultStatus::Converged
    }
}

const STREAM_KEYS: [(&str, &str, &str); 5] = [
    ("temperature", "T", "K"),
    ("pressure", "P", "Pa"),
    ("molarFlow", "flow_molar", "mol/s"),
    ("massFlow", "flow_mass", "kg/s"),
    ("vapourFraction", "vapour_fraction", "-"),
];

fn stream_result_from_v2(o: &Map<String, Value>) -> StreamResult {
    let mut r = StreamResult::default();
    for (k, v) in o {
        match k.as_str() {
            "temperature" => r.t = si_of(v),
            "pressure" => r.p = si_of(v),
            "molarFlow" => r.flow_molar = si_of(v),
            "massFlow" => r.flow_mass = si_of(v),
            "vapourFraction" => r.vapour_fraction = si_of(v),
            "composition" => r.composition = composition_of(Some(v), true),
            "status" | "messages" => {
                r.extra.insert(k.clone(), v.clone());
            }
            _ => {
                // an extra: a UnitValue becomes its SI number, text stays text
                let val = if v.is_object() { si_of(v).map(|n| json!(n)).unwrap_or_else(|| v.clone()) } else { v.clone() };
                r.extra.insert(k.clone(), val);
            }
        }
    }
    r
}

fn block_result_from_v2(o: &Map<String, Value>) -> BlockResult {
    let mut r = BlockResult::default();
    for (k, v) in o {
        match k.as_str() {
            "duty" => r.duty = si_of(v),
            "power" => r.power = si_of(v),
            "status" => r.status = v.as_str().map(str::to_string),
            "messages" => {
                r.extra.insert(k.clone(), v.clone());
            }
            _ => {
                let val = if v.is_object() { si_of(v).map(|n| json!(n)).unwrap_or_else(|| v.clone()) } else { v.clone() };
                r.extra.insert(k.clone(), val);
            }
        }
    }
    r
}

fn parse_results_v2(v: &Value) -> Result<ResultsFile, String> {
    let run: RunSummary = match v.get("run") {
        Some(r) => serde_json::from_value(r.clone()).map_err(|e| format!("The run summary is not valid: {e}"))?,
        None => return Err("The results have no \"run\" summary.".into()),
    };
    let mut out = ResultsFile::new(status_of_run(&run));
    out.messages = run.warnings.iter().map(|w| ResultMessage { level: w.severity, text: w.message.clone(), target: None }).collect();
    out.run = Some(run);
    if let Some(Value::Object(o)) = v.get("streams") {
        for (id, s) in o {
            if let Some(m) = s.as_object() {
                out.streams.insert(id.clone(), stream_result_from_v2(m));
            }
        }
    }
    if let Some(Value::Object(o)) = v.get("blocks") {
        for (id, b) in o {
            if let Some(m) = b.as_object() {
                out.blocks.insert(id.clone(), block_result_from_v2(m));
            }
        }
    }
    Ok(out)
}

/// v1 `flowdraft-results`, migrated: the flat SI fields keep their meaning; `status` and `messages` stay as they were.
fn parse_results_v1(v: &Value) -> Result<ResultsFile, String> {
    #[derive(Deserialize)]
    struct Legacy {
        status: ResultStatus,
        #[serde(default)]
        messages: Vec<ResultMessage>,
        #[serde(default)]
        streams: BTreeMap<String, StreamResult>,
        #[serde(default)]
        blocks: BTreeMap<String, BlockResult>,
    }
    let l: Legacy = serde_json::from_value(v.clone()).map_err(|e| format!("This file is not a results file: {e}"))?;
    let mut out = ResultsFile::new(l.status);
    out.messages = l.messages;
    out.streams = l.streams;
    out.blocks = l.blocks;
    Ok(out)
}

/// Read a results file: `risol-results` v2, or `flowdraft-results` v1 (migrated).
pub fn results_from_json(json: &str) -> Result<ResultsFile, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("This file is not a results file: {e}"))?;
    if !v.is_object() {
        return Err("This file is not a results file: results are a JSON object.".into());
    }
    let format = v.get("format").and_then(Value::as_str).unwrap_or("");
    let version = v.get("version").and_then(Value::as_u64).unwrap_or(0) as u32;
    match format {
        RESULTS_FORMAT if version == RESULTS_VERSION => parse_results_v2(&v),
        RESULTS_FORMAT if version > RESULTS_VERSION => Err(format!("These results are version {version}; this FlowDraft reads up to {RESULTS_VERSION}.")),
        LEGACY_RESULTS_FORMAT if version == 1 => parse_results_v1(&v),
        LEGACY_RESULTS_FORMAT if version > 1 => Err(format!("These results are version {version}; this FlowDraft reads up to {RESULTS_VERSION}.")),
        RESULTS_FORMAT | LEGACY_RESULTS_FORMAT => Err(format!("Unsupported {format} version {version}.")),
        other => Err(format!("This file is not a results file. Expected format \"{RESULTS_FORMAT}\" (or \"{LEGACY_RESULTS_FORMAT}\" version 1), found \"{other}\".")),
    }
}

fn extra_to_v2(k: &str, v: &Value, o: &mut Map<String, Value>) {
    if let Some(n) = v.as_f64() {
        o.insert(k.into(), uv(Some(n), "-", "calculated_locked"));
    } else {
        o.insert(k.into(), v.clone());
    }
}

fn messages_of(extra: &BTreeMap<String, Value>) -> Value {
    extra.get("messages").cloned().filter(Value::is_array).unwrap_or_else(|| json!([]))
}

/// The `risol-results` v2 document for stored results (what an engine would write; used by the fake engine and tests).
pub fn results_to_value(r: &ResultsFile) -> Value {
    let run = r.run.clone().unwrap_or_else(|| {
        let mut warnings: Vec<RunWarning> = r
            .messages
            .iter()
            .map(|m| RunWarning { code: String::new(), object: m.target.clone().unwrap_or_default(), message: m.text.clone(), severity: m.level })
            .collect();
        if r.status == ResultStatus::Error && !warnings.iter().any(|w| w.severity == MessageLevel::Error) {
            warnings.push(RunWarning { code: "E-STATUS".into(), object: String::new(), message: "The simulator reported an error.".into(), severity: MessageLevel::Error });
        }
        // v2 has no separate status: "converged" and the warning severities say it (see `status_of_run`).
        RunSummary { converged: r.status == ResultStatus::Converged, iterations: 0, wall_time_ms: 0, aborted: false, residual: 0.0, warnings }
    });
    let warnings: Vec<Value> =
        run.warnings.iter().map(|w| json!({ "code": w.code, "object": w.object, "message": w.message, "severity": level_str(w.severity) })).collect();
    let mut streams = Map::new();
    for (id, s) in &r.streams {
        let mut o = Map::new();
        let vals = [s.t, s.p, s.flow_molar, s.flow_mass, s.vapour_fraction];
        for ((name, _, unit), v) in STREAM_KEYS.iter().zip(vals) {
            if let Some(x) = v {
                o.insert((*name).into(), uv(Some(x), unit, "calculated_locked"));
            }
        }
        if !s.composition.is_empty() {
            let c: Map<String, Value> = s.composition.iter().map(|(k, v)| (k.clone(), uv(Some(*v), "-", "calculated_locked"))).collect();
            o.insert("composition".into(), Value::Object(c));
        }
        for (k, v) in &s.extra {
            if k != "status" && k != "messages" {
                extra_to_v2(k, v, &mut o);
            }
        }
        o.insert("status".into(), s.extra.get("status").cloned().filter(Value::is_string).unwrap_or_else(|| json!("solved")));
        o.insert("messages".into(), messages_of(&s.extra));
        streams.insert(id.clone(), Value::Object(o));
    }
    let mut blocks = Map::new();
    for (id, b) in &r.blocks {
        let mut o = Map::new();
        if let Some(x) = b.duty {
            o.insert("duty".into(), uv(Some(x), "W", "calculated_locked"));
        }
        if let Some(x) = b.power {
            o.insert("power".into(), uv(Some(x), "W", "calculated_locked"));
        }
        for (k, v) in &b.extra {
            if k != "messages" {
                extra_to_v2(k, v, &mut o);
            }
        }
        o.insert("status".into(), json!(b.status.clone().unwrap_or_else(|| "solved".into())));
        o.insert("messages".into(), messages_of(&b.extra));
        blocks.insert(id.clone(), Value::Object(o));
    }
    json!({
        "format": RESULTS_FORMAT,
        "version": RESULTS_VERSION,
        "run": { "converged": run.converged, "iterations": run.iterations, "wallTimeMs": run.wall_time_ms, "aborted": run.aborted, "warnings": warnings },
        "streams": streams,
        "blocks": blocks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_flowdraft_kind_has_exactly_one_catalogue_key_and_back() {
        let mut keys: Vec<&str> = UNITOP_KEYS.iter().map(|(_, k)| *k).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), UnitOpKind::ALL.len(), "keys are unique");
        for k in UnitOpKind::ALL {
            assert_eq!(kind_from_unitop(unitop_key(k)), k, "{k:?}");
        }
        assert_eq!(unitop_key(UnitOpKind::Flash), "flash_tank");
        assert_eq!(unitop_key(UnitOpKind::Valve), "valve_jt");
        assert_eq!(kind_from_unitop("sulfur_condenser"), UnitOpKind::Generic, "a catalogue key FlowDraft has no kind for");
    }

    #[test]
    fn monikers_follow_the_scheme_and_escape_segments() {
        assert_eq!(moniker("Case 1", "P-101", "params", "outlet_pressure"), "risol://Case%201/P-101/params/outlet_pressure");
        assert_eq!(moniker("f", "7", "spec", "temperature"), "risol://f/7/spec/temperature");
        assert_eq!(moniker("a/b", "ü", "s", "p"), "risol://a%2Fb/%C3%BC/s/p");
    }

    #[test]
    fn defaults_match_the_engine() {
        let e = Environment::default();
        assert_eq!((e.property_package.as_str(), e.package_mode), ("Peng-Robinson", PackageMode::Predefined));
        let s = SolverOptions::default();
        assert_eq!((s.max_iterations, s.tolerance, s.recycle_acceleration, s.timeout_seconds), (100, 1e-6, Acceleration::Wegstein, 600.0));
        assert_eq!(serde_json::to_value(&e).unwrap()["options"]["freezeOutDelta_K"], json!(5.0));
        assert_eq!(serde_json::to_value(UnitSetName::Us).unwrap(), json!("US"));
        assert_eq!(UnitSetName::parse("metric"), Some(UnitSetName::Metric));
        assert!(SolverOptions { max_iterations: 0, tolerance: 0.0, timeout_seconds: -1.0, ..Default::default() }.check().len() == 3);
        assert!(PACKAGES.iter().any(|(id, ready)| *id == DEFAULT_PACKAGE && *ready));
    }

    #[test]
    fn unit_values_use_si_value_first() {
        assert_eq!(si_of(&json!({"value": 5.0, "siValue": 601325.0, "unit": "bar(g)", "state": "user_specified"})), Some(601325.0));
        assert_eq!(si_of(&json!({"value": 5.0, "siValue": null, "unit": "-", "state": "empty"})), Some(5.0));
        assert_eq!(si_of(&json!(3.0)), Some(3.0));
        assert_eq!(si_of(&json!({"value": null, "siValue": null})), None);
    }

    #[test]
    fn results_v2_parse_and_status() {
        let r = results_from_json(
            r#"{"format":"risol-results","version":2,"run":{"converged":true,"iterations":3,"wallTimeMs":12,"aborted":false,
                "warnings":[{"code":"W-RANGE","object":"environment","message":"approximate","severity":"warning"}]},
                "streams":{"5":{"temperature":{"value":330.5,"siValue":330.5,"unit":"K","state":"calculated_locked"},
                  "composition":{"water":{"value":1.0,"siValue":1.0,"unit":"-","state":"calculated_locked"}},
                  "enthalpy_molar":{"value":-1.0,"siValue":-1.0,"unit":"J/mol","state":"calculated_locked"},"phases":"liquid","status":"approximate","messages":["m"]}},
                "blocks":{"3":{"duty":{"value":5.2e4,"siValue":5.2e4,"unit":"W","state":"calculated_locked"},"status":"solved","messages":[]}}}"#,
        )
        .unwrap();
        assert_eq!(r.status, ResultStatus::Warning);
        assert_eq!(r.run.as_ref().unwrap().iterations, 3);
        assert_eq!(r.messages[0].text, "approximate");
        let s = &r.streams["5"];
        assert_eq!((s.t, s.composition["water"]), (Some(330.5), 1.0));
        assert_eq!(s.extra["enthalpy_molar"], json!(-1.0));
        assert_eq!(s.extra["phases"], json!("liquid"));
        assert_eq!(r.blocks["3"].duty, Some(52_000.0));
        assert_eq!(r.blocks["3"].status.as_deref(), Some("solved"));
        // a second trip through the writer changes nothing that matters
        assert_eq!(results_from_json(&serde_json::to_string(&results_to_value(&r)).unwrap()).unwrap(), r);
    }

    #[test]
    fn bad_headers_are_refused_with_a_reason() {
        assert!(model_from_json("{}").unwrap_err().contains("Expected format"));
        assert!(model_from_json(r#"{"format":"risol-model","version":3}"#).unwrap_err().contains("up to 2"));
        assert!(model_from_json(r#"{"format":"flowdraft-model","version":2}"#).unwrap_err().contains("up to 2"));
        assert!(model_from_json("[]").is_err() && model_from_json("not json").is_err());
        assert!(results_from_json(r#"{"format":"risol-results","version":2}"#).unwrap_err().contains("no \"run\""));
        assert!(results_from_json(r#"{"format":"x","version":1}"#).unwrap_err().contains("Expected format"));
    }
}
