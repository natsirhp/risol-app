//! The exchange files between FlowDraft and a process simulator.
//!
//! * the **model file** (`risol-model` v2, see `contract.rs`): what the drawing says, in SI,
//!   with FlowDraft's own stable ids; built by [`export_model`], written by [`ModelFile::to_json`];
//!   the older `flowdraft-model` v1 is still read;
//! * the **results file** (`risol-results` v2): what a simulator answers,
//!   keyed by the same ids; parsed by [`ResultsFile::from_json`] (v1 is still read).
//!
//! [`ModelFile`] and [`ResultsFile`] are FlowDraft's in-memory shapes of those files;
//! `contract.rs` converts them to and from the wire format.
//!
//! `docs/flowsheet-model.md` is the contract; a test keeps its example
//! identical to what this module produces.

use crate::contract::{self, Environment, RunSummary, SolverOptions, UnitSetName};
use crate::unitset::{short_unit, DisplayQuantity, UnitCtx};
use crate::model::{Document, Endpoint, ItemId, Page, Shape};
use crate::process::{Basis, PortDirection, PortKind, Quantity, StreamRole, UnitOpKind};
use crate::units::{self, Dimension};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub use crate::contract::{MODEL_FORMAT, MODEL_VERSION, RESULTS_FORMAT, RESULTS_VERSION};

// ----------------------------------------------------------------------
// Model file
// ----------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelFile {
    pub format: String,
    pub version: u32,
    pub components: Vec<ModelComponent>,
    pub environment: Environment,
    /// The active unit set (display only: every number in the file is SI: K, Pa absolute, kg/s, mol/s, W, m ...).
    pub unit_set: UnitSetName,
    /// Units of the Custom set by SimData quantity id; written as `customUnits` when not empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub custom_units: BTreeMap<String, String>,
    pub solver_options: SolverOptions,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub reaction_sets: BTreeMap<String, String>,
    pub blocks: Vec<ModelBlock>,
    pub streams: Vec<ModelStream>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelComponent {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cas: Option<String>,
    /// R26 (optional, v2-compatible): a pseudo-component's properties; absent for real components.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pseudo: Option<crate::process::PseudoProps>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelBlock {
    /// FlowDraft's stable shape id, as text.
    pub id: String,
    /// The tag shown on the drawing ("P-101").
    pub tag: String,
    pub kind: UnitOpKind,
    pub params: BTreeMap<String, ModelParam>,
    pub ports: Vec<ModelPort>,
    /// The structured `column` object of a column block (see `process::ColumnSettings`); absent for every other block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<serde_json::Value>,
    /// The SimData catalogue key of the symbol ("compressor", "separator_2phase_vertical"), when the symbol names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelParam {
    /// In SI when the unit is known; null when not given.
    pub value: Option<f64>,
    pub unit: String,
    /// true = specified by the person (input); false = calculated by the solver.
    pub spec: bool,
    /// The typed text, only when it is not a number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelPort {
    pub id: String,
    pub direction: PortDirection,
    pub kind: PortKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// What the port is for ("feed", "vapour", ...); empty when the stencil does not say.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub role: String,
    /// May several streams connect here?
    #[serde(default)]
    pub multi: bool,
    /// Must a stream be connected? (A material inlet or outlet is required unless the stencil says otherwise.)
    #[serde(default)]
    pub required: bool,
    /// The catalogue port this one is a slot of (`inlet.2` -> `inlet`); empty when the block has no catalogue name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub catalog_port: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelStream {
    /// FlowDraft's stable connector id, as text.
    pub id: String,
    pub name: String,
    pub role: StreamRole,
    /// The block (and port) the stream leaves; null when not glued to a block.
    pub from: Option<ModelEnd>,
    pub to: Option<ModelEnd>,
    pub specs: ModelSpecs,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelEnd {
    pub block: String,
    /// The port id; null when the line is glued to the whole shape.
    pub port: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelSpecs {
    /// Temperature, K.
    #[serde(rename = "T", default, skip_serializing_if = "Option::is_none")]
    pub t: Option<f64>,
    /// Absolute pressure, Pa.
    #[serde(rename = "P", default, skip_serializing_if = "Option::is_none")]
    pub p: Option<f64>,
    /// mol/s
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_molar: Option<f64>,
    /// kg/s
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_mass: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_std_liq_vol: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vapour_fraction: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enthalpy: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entropy: Option<f64>,
    /// Component id -> fraction, on `basis`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub composition: BTreeMap<String, f64>,
    /// Component id -> flow (Mode B), on `basis`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub component_flows: BTreeMap<String, f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis: Option<Basis>,
}

impl ModelFile {
    /// The `risol-model` v2 file text.
    pub fn to_json(&self) -> Result<String, String> {
        serde_json::to_string_pretty(&contract::model_to_value(self)).map_err(|e| format!("Could not encode the model: {e}"))
    }

    /// Read a `risol-model` v2 file, or a `flowdraft-model` v1 file (migrated).
    pub fn from_json(json: &str) -> Result<Self, String> {
        contract::model_from_json(json)
    }
}

/// The id text used for shapes and connectors in the exchange files.
pub fn id_text(id: ItemId) -> String {
    id.0.to_string()
}

/// Parse an id from the exchange files.
pub fn parse_id(s: &str) -> Option<ItemId> {
    s.trim().parse::<u64>().ok().map(ItemId)
}

fn si_checked(q: &Quantity, dim: Dimension, what: &str, stream: &str) -> Result<f64, String> {
    match units::dimension_of(&q.unit) {
        Some(d) if d == dim => units::to_si(q.value, &q.unit),
        Some(_) => Err(format!("Stream \"{stream}\": the {what} unit \"{}\" is not a {what} unit.", q.unit)),
        None => Err(format!("Stream \"{stream}\": unknown {what} unit \"{}\".", q.unit)),
    }
}

fn export_block(s: &Shape) -> Option<ModelBlock> {
    let op = s.unit_op.as_ref()?;
    let mut params = BTreeMap::new();
    for p in &op.params {
        if p.label.trim().is_empty() {
            continue;
        }
        let number = p.number();
        let (value, unit) = match number {
            Some(v) => {
                let (si, u) = units::to_si_or_pass(v, &p.unit);
                (Some(si), u)
            }
            None => (None, units::find(&p.unit).map(|u| u.dimension.si_unit().to_string()).unwrap_or_else(|| p.unit.clone())),
        };
        let text = (number.is_none() && !p.value.trim().is_empty()).then(|| p.value.trim().to_string());
        params.insert(p.label.clone(), ModelParam { value, unit, spec: !p.calculated, text });
    }
    let ports = s
        .port_infos()
        .into_iter()
        .map(|p| {
            let required = p.required.unwrap_or(p.kind == PortKind::Material && p.direction != PortDirection::Bidirectional);
            let catalog_port = if op.catalog.is_some() { crate::blocklook::catalog_port(&p.id).to_string() } else { String::new() };
            ModelPort { id: p.id, direction: p.direction, kind: p.kind, label: p.label, role: p.role, multi: p.multi, required, catalog_port }
        })
        .collect();
    let column = if op.kind == UnitOpKind::Column { op.column.as_ref().map(|c| c.to_engine_value()) } else { None };
    Some(ModelBlock { id: id_text(s.id), tag: s.tag(), kind: op.kind, params, ports, column, catalog: op.catalog.clone() })
}

fn export_end(page: &Page, ep: &Endpoint) -> Option<ModelEnd> {
    let (shape, port) = match ep {
        Endpoint::Attached { shape, point } => (*shape, Some(*point)),
        Endpoint::Dynamic { shape } => (*shape, None),
        Endpoint::Free { .. } => return None,
    };
    let s = page.shape(shape)?;
    s.unit_op.as_ref()?;
    Some(ModelEnd { block: id_text(shape), port: port.map(|i| s.port_info(i).id) })
}

/// The model file for `page` (an index) or for every drawing page (None;
/// background pages are skipped). Only shapes with a unit operation become
/// blocks, and only connectors with a material, energy or signal stream
/// become streams (plain lines are drawing only). Numbers are converted to
/// SI; unknown units in block parameters pass through unchanged, but a bad
/// unit in a stream spec is an error.
pub fn export_model(doc: &Document, page: Option<usize>) -> Result<ModelFile, String> {
    let indices: Vec<usize> = match page {
        Some(i) if i < doc.pages.len() => vec![i],
        Some(i) => return Err(format!("The diagram has {} page(s); there is no page {}.", doc.pages.len(), i + 1)),
        None => (0..doc.pages.len()).filter(|i| !doc.pages[*i].is_background).collect(),
    };
    let mut blocks = Vec::new();
    let mut streams = Vec::new();
    for i in indices {
        let p = &doc.pages[i];
        blocks.extend(p.shapes.iter().filter_map(export_block));
        for c in &p.connectors {
            let Some(st) = c.stream.as_ref().filter(|s| s.role != StreamRole::Line) else { continue };
            let sp = &st.specs;
            let name = st.name.as_str();
            let mut specs = ModelSpecs {
                t: sp.temperature.as_ref().map(|q| si_checked(q, Dimension::Temperature, "temperature", name)).transpose()?,
                p: sp.pressure.as_ref().map(|q| si_checked(q, Dimension::Pressure, "pressure", name)).transpose()?,
                flow_molar: sp.molar_flow.as_ref().map(|q| si_checked(q, Dimension::MolarFlow, "molar flow", name)).transpose()?,
                flow_mass: sp.mass_flow.as_ref().map(|q| si_checked(q, Dimension::MassFlow, "mass flow", name)).transpose()?,
                flow_std_liq_vol: sp.std_liquid_vol_flow.as_ref().map(|q| si_checked(q, Dimension::VolumetricFlow, "std liquid vol flow", name)).transpose()?,
                vapour_fraction: sp.vapour_fraction,
                enthalpy: sp.enthalpy.as_ref().map(|q| si_checked(q, Dimension::MolarEnthalpy, "enthalpy", name)).transpose()?,
                entropy: sp.entropy.as_ref().map(|q| si_checked(q, Dimension::MolarEntropy, "entropy", name)).transpose()?,
                ..Default::default()
            };
            for e in &sp.composition {
                specs.composition.insert(e.component.clone(), e.fraction);
            }
            for e in &sp.component_flows {
                specs.component_flows.insert(e.component.clone(), e.fraction);
            }
            if !specs.composition.is_empty() || !specs.component_flows.is_empty() {
                specs.basis = Some(sp.basis);
            }
            streams.push(ModelStream {
                id: id_text(c.id),
                name: st.name.clone(),
                role: st.role,
                from: export_end(p, &c.start),
                to: export_end(p, &c.end),
                specs,
            });
        }
    }
    Ok(ModelFile {
        format: MODEL_FORMAT.into(),
        version: MODEL_VERSION,
        components: doc.components.iter().map(|c| ModelComponent { id: c.id.clone(), name: c.name.clone(), cas: c.cas.clone(), pseudo: c.pseudo.clone() }).collect(),
        environment: doc.environment.clone(),
        // "Field (default)" is not a contract name: it goes out as Custom with every unit of the set spelled out.
        unit_set: doc.unit_set.engine_name(),
        custom_units: if doc.unit_set == UnitSetName::FieldDefault {
            UnitCtx::new(doc.unit_set, &doc.custom_units).custom_map()
        } else {
            doc.custom_units.clone()
        },
        solver_options: doc.solver_options.clone(),
        reaction_sets: doc.reaction_sets.clone(),
        blocks,
        streams,
    })
}

/// Give the simulator's messages the id of the block or stream they are about, so a click selects it. The v2 results name the object by its
/// label (`B2: ...`, the tag of a block or the name of a stream); a block that failed or was skipped carries its own messages.
pub fn attach_targets(doc: &Document, r: &mut ResultsFile) {
    let mut by_label: BTreeMap<String, String> = BTreeMap::new();
    for p in doc.pages.iter().filter(|p| !p.is_background) {
        for s in p.shapes.iter().filter(|s| s.unit_op.is_some()) {
            by_label.insert(s.tag(), id_text(s.id));
            by_label.entry(id_text(s.id)).or_insert_with(|| id_text(s.id));
        }
        for c in &p.connectors {
            if let Some(st) = c.stream.as_ref().filter(|s| s.role != StreamRole::Line) {
                by_label.entry(st.name.clone()).or_insert_with(|| id_text(c.id));
                by_label.entry(format!("Stream {}", st.name)).or_insert_with(|| id_text(c.id));
            }
        }
    }
    if let Some(run) = r.run.clone() {
        for (m, w) in r.messages.iter_mut().zip(run.warnings.iter()) {
            if m.target.is_none() {
                m.target = by_label.get(w.object.trim()).cloned();
            }
        }
    }
    let mut extra: Vec<ResultMessage> = Vec::new();
    for (id, b) in &r.blocks {
        let failed = matches!(b.status.as_deref(), Some("failed") | Some("skipped"));
        if let Some(list) = b.extra.get("messages").and_then(|m| m.as_array()) {
            for t in list.iter().filter_map(|t| t.as_str()) {
                if !r.messages.iter().any(|m| m.text == t) {
                    extra.push(ResultMessage { level: if failed { MessageLevel::Error } else { MessageLevel::Warning }, text: t.to_string(), target: Some(id.clone()) });
                }
            }
        }
    }
    r.messages.extend(extra);
}

/// How many blocks and streams a model export of `page` would contain.
pub fn export_counts(doc: &Document, page: Option<usize>) -> (usize, usize) {
    let pages: Vec<usize> = match page {
        Some(i) if i < doc.pages.len() => vec![i],
        Some(_) => Vec::new(),
        None => (0..doc.pages.len()).filter(|i| !doc.pages[*i].is_background).collect(),
    };
    let mut blocks = 0;
    let mut streams = 0;
    for i in pages {
        let p = &doc.pages[i];
        blocks += p.shapes.iter().filter(|s| s.unit_op.is_some()).count();
        streams += p.connectors.iter().filter(|c| c.stream.as_ref().is_some_and(|s| s.role != StreamRole::Line)).count();
    }
    (blocks, streams)
}

// ----------------------------------------------------------------------
// Results file
// ----------------------------------------------------------------------

/// How the solve went.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultStatus {
    #[default]
    Converged,
    Warning,
    Error,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageLevel {
    #[default]
    Info,
    Warning,
    Error,
}

/// A message from the simulator, optionally pointing at a block or stream.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResultMessage {
    #[serde(default)]
    pub level: MessageLevel,
    pub text: String,
    /// A block or stream id from the model file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

/// R25: solver messages that say the same thing about several objects, shown once with the list.
#[derive(Clone, Debug, PartialEq)]
pub struct MessageGroup {
    pub level: MessageLevel,
    /// The shared text ("flow is zero or negative"), or the whole message when it stands alone.
    pub text: String,
    /// The objects it is about, in order ("31", "37" for "stream 31", "stream 37").
    pub subjects: Vec<String>,
    /// Model ids of those objects (for "select").
    pub targets: Vec<String>,
}

impl MessageGroup {
    /// One line: the text alone, or "text - 13 streams: 3, 7, 13, ..." for a group.
    pub fn line(&self) -> String {
        if self.subjects.len() <= 1 {
            return self.text.clone();
        }
        let shown: Vec<&str> = self.subjects.iter().take(8).map(String::as_str).collect();
        let more = if self.subjects.len() > 8 { ", ..." } else { "" };
        format!("{} - {} streams/blocks: {}{}", self.text, self.subjects.len(), shown.join(", "), more)
    }
}

/// Group messages of the form "<subject>: <text>" that share level and text (first-seen order).
/// R25: one off-page (sheet) connector and the pair it belongs to.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetLink {
    pub page: usize,
    pub id: ItemId,
    /// Tag shown to the user.
    pub name: String,
    /// Pair key: the `pair_id` / `pair_name` parameter, else the tag (the engine's rule).
    pub key: String,
    /// Its inlet carries a stream: it sends this page's stream to its partner.
    pub sender: bool,
    /// Its outlet carries a stream: it receives the partner's stream.
    pub receiver: bool,
}

/// R25: every sheet connector of the document with its pair key and direction.
pub fn sheet_links(doc: &Document) -> Vec<SheetLink> {
    let mut out = Vec::new();
    for (pi, p) in doc.pages.iter().enumerate().filter(|(_, p)| !p.is_background) {
        for s in &p.shapes {
            let Some(op) = s.unit_op.as_ref().filter(|op| op.catalog.as_deref() == Some("sheet_connector")) else {
                continue;
            };
            let name = if s.tag().is_empty() { format!("connector {}", s.id.0) } else { s.tag().to_string() };
            let key = op
                .params
                .iter()
                .find(|pm| matches!(pm.label.as_str(), "pair_id" | "pair_name") && !pm.value.trim().is_empty())
                .map(|pm| pm.value.trim().to_string())
                .unwrap_or_else(|| name.clone());
            let wired = |port: &str| {
                s.port_index(port).is_some_and(|pt| {
                    p.connectors.iter().any(|c| {
                        c.stream.is_some() && [&c.start, &c.end].iter().any(|e| matches!(e, Endpoint::Attached { shape, point } if *shape == s.id && *point == pt))
                    })
                })
            };
            out.push(SheetLink { page: pi, id: s.id, name, key, sender: wired("inlet"), receiver: wired("outlet") });
        }
    }
    out
}

/// R25: the partners of one sheet connector (same pair key, different connector).
pub fn sheet_partners(links: &[SheetLink], id: ItemId) -> Vec<SheetLink> {
    let Some(me) = links.iter().find(|l| l.id == id) else { return Vec::new() };
    links.iter().filter(|l| l.id != id && l.key == me.key).cloned().collect()
}

pub fn group_result_messages(msgs: &[ResultMessage]) -> Vec<MessageGroup> {
    group_result_messages_named(msgs, &|_| None)
}

/// Like [`group_result_messages`], naming each message's object by `name_of(target)` (its tag or stream
/// name) when it has one, so "single phase liquid: the vapour outlet has zero flow" on four separators
/// groups as one line listing the four tags.
pub fn group_result_messages_named(msgs: &[ResultMessage], name_of: &dyn Fn(&str) -> Option<String>) -> Vec<MessageGroup> {
    let mut out: Vec<MessageGroup> = Vec::new();
    for m in msgs {
        let parsed = match m.text.split_once(": ") {
            Some((subj, rest)) if subj.len() <= 32 && !subj.contains('.') && !rest.trim().is_empty() => Some((subj.trim_start_matches("stream ").trim_start_matches("Stream ").to_string(), rest.to_string())),
            _ => None,
        };
        let named = m.target.as_deref().and_then(name_of).filter(|n| !n.trim().is_empty());
        let (subject, text) = match (named, parsed) {
            (Some(n), Some((subj, rest))) if subj == n || Some(subj.as_str()) == m.target.as_deref() => (Some(n), rest),
            (Some(n), _) => (Some(n), m.text.clone()),
            (None, Some((subj, rest))) => (Some(subj), rest),
            (None, None) => (None, m.text.clone()),
        };
        let found = subject.as_ref().and_then(|_| out.iter_mut().find(|g| g.level == m.level && g.text == text && !g.subjects.is_empty()));
        match found {
            Some(g) => {
                g.subjects.push(subject.unwrap_or_default());
                g.targets.extend(m.target.clone());
            }
            None => out.push(MessageGroup {
                level: m.level,
                text: if subject.is_some() { text } else { m.text.clone() },
                subjects: subject.into_iter().collect(),
                targets: m.target.clone().into_iter().collect(),
            }),
        }
    }
    // a "group" of one keeps its full original wording
    for g in &mut out {
        if g.subjects.len() == 1 {
            if let Some(orig) = msgs.iter().find(|m| m.level == g.level && m.text.ends_with(&g.text) && m.text.contains(&g.subjects[0])) {
                g.text = orig.text.clone();
            }
        }
    }
    out
}

/// Calculated values of one stream. SI, like the model. Unknown extra
/// fields (enthalpy, density ...) are kept in `extra`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StreamResult {
    #[serde(rename = "T", default, skip_serializing_if = "Option::is_none")]
    pub t: Option<f64>,
    #[serde(rename = "P", default, skip_serializing_if = "Option::is_none")]
    pub p: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_molar: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_mass: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vapour_fraction: Option<f64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub composition: BTreeMap<String, f64>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// Calculated values of one block: duty (W, heat added is positive), power
/// (W, shaft power in is positive), status text, and any extras.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BlockResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duty: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResultsFile {
    pub format: String,
    pub version: u32,
    pub status: ResultStatus,
    #[serde(default)]
    pub messages: Vec<ResultMessage>,
    /// Stream id -> results.
    #[serde(default)]
    pub streams: BTreeMap<String, StreamResult>,
    /// Block id -> results.
    #[serde(default)]
    pub blocks: BTreeMap<String, BlockResult>,
    /// How the run went (converged, iterations, time, warnings); absent in results from older files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<RunSummary>,
}

impl ResultsFile {
    pub fn new(status: ResultStatus) -> Self {
        Self { format: RESULTS_FORMAT.into(), version: RESULTS_VERSION, status, messages: Vec::new(), streams: BTreeMap::new(), blocks: BTreeMap::new(), run: None }
    }

    /// The `risol-results` v2 file text.
    pub fn to_json(&self) -> Result<String, String> {
        serde_json::to_string_pretty(&contract::results_to_value(self)).map_err(|e| format!("Could not encode the results: {e}"))
    }

    /// Read a `risol-results` v2 file, or a `flowdraft-results` v1 file (migrated).
    pub fn from_json(json: &str) -> Result<Self, String> {
        contract::results_from_json(json)
    }
}

// ----------------------------------------------------------------------
// Showing results: tags, badges, the stream table
// ----------------------------------------------------------------------

/// A value shown in a stream tag or a row of the stream table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TagField {
    Temperature,
    Pressure,
    MassFlow,
    MolarFlow,
    VapourFraction,
}

impl TagField {
    pub const ALL: [TagField; 5] = [TagField::Temperature, TagField::Pressure, TagField::MassFlow, TagField::MolarFlow, TagField::VapourFraction];

    pub fn label(&self) -> &'static str {
        match self {
            TagField::Temperature => "Temperature",
            TagField::Pressure => "Pressure",
            TagField::MassFlow => "Mass flow",
            TagField::MolarFlow => "Molar flow",
            TagField::VapourFraction => "Vapour fraction",
        }
    }

    fn quantity(&self) -> Option<DisplayQuantity> {
        match self {
            TagField::Temperature => Some(DisplayQuantity::Temperature),
            TagField::Pressure => Some(DisplayQuantity::Pressure),
            TagField::MassFlow => Some(DisplayQuantity::MassFlow),
            TagField::MolarFlow => Some(DisplayQuantity::MolarFlow),
            TagField::VapourFraction => None,
        }
    }

    pub fn label_with_unit(&self, ctx: &UnitCtx) -> String {
        let u = self.unit_in(ctx);
        if u.is_empty() {
            self.label().to_string()
        } else {
            format!("{} ({u})", self.label())
        }
    }

    /// The unit results are shown in under the Metric set (they are stored in SI).
    pub fn unit(&self) -> &'static str {
        match self {
            TagField::Temperature => "°C",
            TagField::Pressure => "bar(a)",
            TagField::MassFlow => "kg/h",
            TagField::MolarFlow => "kmol/h",
            TagField::VapourFraction => "-",
        }
    }

    /// The unit shown in the document's unit set.
    pub fn unit_in(&self, ctx: &UnitCtx) -> String {
        self.quantity().map(|q| ctx.unit(q)).unwrap_or_else(|| "-".to_string())
    }

    /// Was this field directly specified by the user on the stream (R14 `*` mark)?
    pub fn is_user_spec(&self, specs: &crate::process::StreamSpecs) -> bool {
        match self {
            TagField::Temperature => specs.temperature.is_some(),
            TagField::Pressure => specs.pressure.is_some(),
            TagField::MassFlow => specs.mass_flow.is_some(),
            TagField::MolarFlow => specs.molar_flow.is_some(),
            TagField::VapourFraction => specs.vapour_fraction.is_some(),
        }
    }

    /// The value of this field in the Metric display unit.
    pub fn value(&self, r: &StreamResult) -> Option<f64> {
        self.value_in(r, &UnitCtx::metric())
    }

    /// The value of this field in the unit of `ctx`.
    pub fn value_in(&self, r: &StreamResult, ctx: &UnitCtx) -> Option<f64> {
        let si = match self {
            TagField::Temperature => r.t,
            TagField::Pressure => r.p,
            TagField::MassFlow => r.flow_mass,
            TagField::MolarFlow => r.flow_molar,
            TagField::VapourFraction => r.vapour_fraction,
        }?;
        match self.quantity() {
            Some(q) => ctx.show(si, q),
            None => Some(si),
        }
    }

    /// Digits after the decimal point for a value shown in `unit`.
    fn decimals(&self, unit: &str) -> usize {
        match unit {
            "Pa" | "W" | "Btu/h" => 0,
            "kg/s" | "mol/s" => 4,
            "Gcal/h" => 3,
            _ => match self {
                TagField::Temperature | TagField::MassFlow => 1,
                TagField::Pressure | TagField::MolarFlow => 2,
                TagField::VapourFraction => 3,
            },
        }
    }

    /// The number as text, without the unit ("80.0"), Metric units.
    pub fn number_text(&self, r: &StreamResult) -> Option<String> {
        self.number_text_in(r, &UnitCtx::metric())
    }

    pub fn number_text_in(&self, r: &StreamResult, ctx: &UnitCtx) -> Option<String> {
        let unit = self.unit_in(ctx);
        self.value_in(r, ctx).map(|v| format!("{v:.*}", self.decimals(&unit)))
    }

    /// One line of a stream tag: "T 80.0 °C" (Metric units).
    pub fn tag_line(&self, r: &StreamResult) -> Option<String> {
        self.tag_line_in(r, &UnitCtx::metric())
    }

    /// One line of a stream tag in the unit of `ctx`: "T 176.0 °F".
    pub fn tag_line_in(&self, r: &StreamResult, ctx: &UnitCtx) -> Option<String> {
        let n = self.number_text_in(r, ctx)?;
        let short = match self {
            TagField::Temperature => "T",
            TagField::Pressure => "P",
            TagField::MassFlow => "m",
            TagField::MolarFlow => "n",
            TagField::VapourFraction => "VF",
        };
        let unit = self.unit_in(ctx);
        Some(if unit == "-" { format!("{short} {n}") } else { format!("{short} {n} {}", short_unit(&unit)) })
    }
}

/// The lines of a stream tag for the chosen fields (fields the simulator
/// did not give are left out), Metric units.
pub fn stream_tag_lines(r: &StreamResult, fields: &[TagField]) -> Vec<String> {
    stream_tag_lines_in(r, fields, &UnitCtx::metric())
}

/// The lines of a stream tag in the unit set of `ctx`.
pub fn stream_tag_lines_in(r: &StreamResult, fields: &[TagField], ctx: &UnitCtx) -> Vec<String> {
    fields.iter().filter_map(|f| f.tag_line_in(r, ctx)).collect()
}

/// R24-F: the energy an energy stream carries after a run, in W - the shaft
/// power or heat duty of the block it is glued to (absolute value; the arrow
/// gives the direction). None before a run or for a material stream.
pub fn energy_stream_duty(page: &Page, res: &ResultsFile, c: &crate::model::Connector) -> Option<f64> {
    if c.stream.as_ref()?.role != StreamRole::Energy {
        return None;
    }
    [&c.start, &c.end].into_iter().filter_map(|ep| ep.attached_shape()).find_map(|sid| {
        page.shape(sid)?.unit_op.as_ref()?;
        let r = res.blocks.get(&id_text(sid))?;
        r.power.or(r.duty).map(f64::abs)
    })
}

/// The result tag of a block that turns shaft power into the fluid (pump, compressor, expander): the power,
/// then what the engine reported besides it. `None` for a block without a power result. Metric units.
pub fn block_tag_lines(r: &BlockResult) -> Option<Vec<String>> {
    block_tag_lines_in(r, &UnitCtx::metric())
}

/// The block tag in the unit set of `ctx` (`W` power and/or `Q` heat duty, plus compressor/column metrics).
pub fn block_tag_lines_in(r: &BlockResult, ctx: &UnitCtx) -> Option<Vec<String>> {
    let mut lines = Vec::new();
    let num = |k: &str| r.extra.get(k).and_then(|v| v.as_f64());
    if let Some(w) = r.power {
        let unit = ctx.unit(DisplayQuantity::Power);
        if let Some(shown) = ctx.show(w, DisplayQuantity::Power) {
            let digits = if unit == "W" || unit == "Btu/h" { 0 } else { 1 };
            lines.push(format!("W {shown:.digits$} {unit}"));
        }
    }
    if let Some(q) = r.duty {
        let unit = ctx.unit(DisplayQuantity::Duty);
        if let Some(shown) = ctx.show(q, DisplayQuantity::Duty) {
            let digits = if unit == "W" || unit == "Btu/h" { 0 } else { 1 };
            lines.push(format!("Q {shown:.digits$} {unit}"));
        }
    }
    if r.duty.is_none() {
        let unit = ctx.unit(DisplayQuantity::Duty);
        let digits = if unit == "W" || unit == "Btu/h" { 0 } else { 1 };
        if let Some(qc) = num("condenser_duty").and_then(|q| ctx.show(q, DisplayQuantity::Duty)) {
            lines.push(format!("Qc {qc:.digits$} {unit}"));
        }
        if let Some(qr) = num("reboiler_duty").and_then(|q| ctx.show(q, DisplayQuantity::Duty)) {
            lines.push(format!("Qr {qr:.digits$} {unit}"));
        }
    }
    if let Some(pr) = num("pressure_ratio") {
        lines.push(format!("PR {pr:.2}"));
    }
    if let Some(eta) = num("isentropic_efficiency") {
        lines.push(format!("\u{3b7}s {eta:.3}"));
    }
    (!lines.is_empty()).then_some(lines)
}

/// How a block's result status looks on its badge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Badge {
    Ok,
    Warning,
    Error,
}

/// The badge for a block result: its `status` text decides ("ok",
/// "converged" are fine; anything with "warn" is a warning; "error",
/// "fail" or "not converged" are errors). A result without a status is ok.
pub fn block_badge(r: &BlockResult) -> Badge {
    let t = r.status.as_deref().unwrap_or("ok").trim().to_lowercase();
    if t.contains("error") || t.contains("fail") || t.contains("not converged") || t.contains("infeasible") {
        Badge::Error
    } else if t.contains("warn") || t.contains("approximate") || t.contains("skipped") {
        Badge::Warning
    } else {
        Badge::Ok
    }
}

/// The stream table: a header of stream names and one row per property.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StreamTable {
    /// Stream names, left to right.
    pub columns: Vec<String>,
    /// (row title with unit, one cell per column).
    pub rows: Vec<(String, Vec<String>)>,
}

fn natural_key(name: &str) -> (u8, u64, String) {
    match name.trim().parse::<u64>() {
        Ok(n) => (0, n, String::new()),
        Err(_) => (1, 0, name.to_lowercase()),
    }
}

/// The stream table of the stored results: one column per stream that has
/// a result (numbered names first, in number order), one row per property
/// that any stream has, then one per component in any composition.
pub fn stream_table(doc: &Document) -> StreamTable {
    let Some(res) = doc.results.as_ref() else { return StreamTable::default() };
    let mut cols: Vec<(String, &StreamResult)> = Vec::new();
    for c in doc.pages.iter().flat_map(|p| p.connectors.iter()) {
        if let (Some(st), Some(r)) = (c.stream.as_ref(), res.streams.get(&id_text(c.id))) {
            cols.push((st.name.clone(), r));
        }
    }
    cols.sort_by_key(|(n, _)| natural_key(n));
    let mut table = StreamTable { columns: cols.iter().map(|(n, _)| n.clone()).collect(), rows: Vec::new() };
    let ctx = UnitCtx::new(doc.unit_set, &doc.custom_units);
    for f in TagField::ALL {
        let cells: Vec<String> = cols.iter().map(|(_, r)| f.number_text_in(r, &ctx).unwrap_or_else(|| "-".into())).collect();
        if cols.iter().any(|(_, r)| f.value_in(r, &ctx).is_some()) {
            let unit = f.unit_in(&ctx);
            let title = if unit == "-" { f.label().to_string() } else { format!("{} ({})", f.label(), unit) };
            table.rows.push((title, cells));
        }
    }
    let extra_num = |r: &StreamResult, key: &str| {
        r.extra.get(key).and_then(|v| {
            v.as_f64().or_else(|| {
                let si = v.get("siValue").and_then(|x| x.as_f64())?;
                Some(if key == "molecular_weight" { si * 1000.0 } else { si })
            })
        })
    };
    let extra_rows: [(&str, &str, Option<DisplayQuantity>); 4] = [
        ("Molecular Weight (g/mol)", "molecular_weight", None),
        ("Mass Density", "mass_density", Some(DisplayQuantity::Density)),
        ("Std Liq Vol Flow", "std_liquid_vol_flow", Some(DisplayQuantity::StdLiquidVolFlow)),
        ("Std Vap Vol Flow", "std_vapour_vol_flow", Some(DisplayQuantity::StdVapourVolFlow)),
    ];
    for (base_title, key, dq) in extra_rows {
        if cols.iter().any(|(_, r)| extra_num(r, key).is_some()) {
            let title = if let Some(q) = dq {
                format!("{base_title} ({})", ctx.unit(q))
            } else {
                base_title.to_string()
            };
            let cells = cols
                .iter()
                .map(|(_, r)| match extra_num(r, key) {
                    Some(v) => {
                        let shown = dq.and_then(|q| ctx.show(v, q)).unwrap_or(v);
                        if shown.abs() >= 1000.0 || (shown.abs() > 0.0 && shown.abs() < 1e-2) {
                            format!("{shown:.4}")
                        } else {
                            format!("{shown:.3}")
                        }
                    }
                    None => "-".into(),
                })
                .collect();
            table.rows.push((title, cells));
        }
    }
    let mut comps: Vec<&str> = Vec::new();
    for (_, r) in &cols {
        for k in r.composition.keys() {
            if !comps.contains(&k.as_str()) {
                comps.push(k);
            }
        }
    }
    for c in comps {
        let cells = cols.iter().map(|(_, r)| r.composition.get(c).map(|v| format!("{v:.3}")).unwrap_or_else(|| "-".into())).collect();
        let name = doc.components.iter().find(|x| x.id == c).map(|x| x.name.as_str()).unwrap_or(c);
        table.rows.push((format!("x {name}"), cells));
    }
    table
}

/// Property | Value | Unit rows for a stream callout, marking user-specified values with `*` (R14).
pub fn stream_callout_cells(r: &StreamResult, specs: &crate::process::StreamSpecs, fields: &[TagField], ctx: &UnitCtx) -> Vec<(String, String, String, bool)> {
    fields
        .iter()
        .filter_map(|f| {
            let num = f.number_text_in(r, ctx)?;
            let is_user = f.is_user_spec(specs);
            let val = if is_user { format!("{num}*") } else { num };
            let unit = short_unit(&f.unit_in(ctx));
            let key = match f {
                TagField::Temperature => "T",
                TagField::Pressure => "P",
                TagField::MassFlow => "m",
                TagField::MolarFlow => "n",
                TagField::VapourFraction => "VF",
            };
            Some((key.to_string(), val, if unit == "-" { String::new() } else { unit }, is_user))
        })
        .collect()
}

/// Configurable multi-stream property table (R14): filters streams/fields and optionally transposes.
pub fn stream_table_configured(doc: &Document, cfg: Option<&crate::model::StreamTableConfig>) -> StreamTable {
    let mut table = stream_table(doc);
    let Some(cfg) = cfg else { return table };
    if cfg.fields.iter().any(|f| f.eq_ignore_ascii_case("ppm")) {
        if let Some(res) = doc.results.as_ref() {
            let col_ids: Vec<String> = table.columns.iter().filter_map(|name| {
                doc.pages.iter().flat_map(|p| p.connectors.iter()).find(|c| c.stream.as_ref().is_some_and(|s| &s.name == name)).map(|c| id_text(c.id))
            }).collect();
            for (title, cells) in &mut table.rows {
                if title.starts_with("x ") {
                    let comp_name = title.trim_start_matches("x ");
                    if let Some(comp_id) = doc.components.iter().find(|c| c.name == comp_name || c.id == comp_name).map(|c| c.id.as_str()) {
                        *title = format!("x {comp_name} (ppm)");
                        for (ci, sid) in col_ids.iter().enumerate() {
                            if let Some(v) = res.streams.get(sid).and_then(|r| r.composition.get(comp_id)) {
                                if let Some(cell) = cells.get_mut(ci) {
                                    *cell = format!("{:.1}", v * 1e6);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if !cfg.streams.is_empty() {
        let keep_idx: Vec<usize> = table.columns.iter().enumerate().filter(|(_, c)| cfg.streams.contains(*c)).map(|(i, _)| i).collect();
        table.columns = keep_idx.iter().map(|&i| table.columns[i].clone()).collect();
        for (_, cells) in &mut table.rows {
            *cells = keep_idx.iter().map(|&i| cells.get(i).cloned().unwrap_or_else(|| "-".into())).collect();
        }
    }
    if !cfg.fields.is_empty() {
        let non_ppm: Vec<&String> = cfg.fields.iter().filter(|f| !f.eq_ignore_ascii_case("ppm")).collect();
        if !non_ppm.is_empty() {
            table.rows.retain(|(title, _)| {
                non_ppm.iter().any(|f| title.starts_with(f.as_str()) || title.contains(f.as_str()))
            });
        }
    }
    if cfg.transposed {
        table = table.transpose();
    }
    table
}

impl StreamTable {
    /// Transpose rows and columns (streams as rows, properties as columns, R14).
    pub fn transpose(&self) -> Self {
        let mut columns = Vec::with_capacity(self.rows.len());
        for (title, _) in &self.rows {
            columns.push(title.clone());
        }
        let mut rows = Vec::with_capacity(self.columns.len());
        for (ci, stream_name) in self.columns.iter().enumerate() {
            let cells = self.rows.iter().map(|(_, r)| r.get(ci).cloned().unwrap_or_else(|| "-".into())).collect();
            rows.push((stream_name.clone(), cells));
        }
        Self { columns, rows }
    }

    /// Export stream table as CSV (R14).
    pub fn to_csv(&self) -> String {
        let mut out = String::from("Property");
        for c in &self.columns {
            out.push(',');
            out.push_str(&csv_escape(c));
        }
        out.push('\n');
        for (title, cells) in &self.rows {
            out.push_str(&csv_escape(title));
            for cell in cells {
                out.push(',');
                out.push_str(&csv_escape(cell));
            }
            out.push('\n');
        }
        out
    }

    /// Tab-separated text for pasting straight into a spreadsheet (R25).
    pub fn to_tsv(&self) -> String {
        let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
        let mut out = String::from("Property");
        for c in &self.columns {
            out.push('\t');
            out.push_str(&clean(c));
        }
        out.push('\n');
        for (title, cells) in &self.rows {
            out.push_str(&clean(title));
            for cell in cells {
                out.push('\t');
                out.push_str(&clean(cell));
            }
            out.push('\n');
        }
        out
    }

    /// Export stream table as a valid uncompressed OOXML `.xlsx` workbook (R14, no extra crates).
    pub fn to_xlsx(&self) -> Vec<u8> {
        let mut sheet_rows = String::new();
        let mut row_xml = |r_idx: usize, vals: &[&str]| {
            sheet_rows.push_str(&format!("<row r=\"{r_idx}\">"));
            for (c_idx, v) in vals.iter().enumerate() {
                let col_ref = xlsx_col(c_idx);
                if let Ok(num) = v.trim_end_matches('*').parse::<f64>() {
                    if !v.ends_with('*') && num.is_finite() {
                        sheet_rows.push_str(&format!("<c r=\"{col_ref}{r_idx}\"><v>{num}</v></c>"));
                        continue;
                    }
                }
                let esc = v.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
                sheet_rows.push_str(&format!("<c r=\"{col_ref}{r_idx}\" t=\"inlineStr\"><is><t>{esc}</t></is></c>"));
            }
            sheet_rows.push_str("</row>");
        };
        let mut header: Vec<&str> = Vec::with_capacity(1 + self.columns.len());
        header.push("Property");
        for c in &self.columns {
            header.push(c.as_str());
        }
        row_xml(1, &header);
        for (i, (title, cells)) in self.rows.iter().enumerate() {
            let mut row: Vec<&str> = Vec::with_capacity(1 + cells.len());
            row.push(title.as_str());
            for cell in cells {
                row.push(cell.as_str());
            }
            row_xml(i + 2, &row);
        }
        let sheet_xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>{sheet_rows}</sheetData></worksheet>"
        );
        let entries: [(&str, &[u8]); 5] = [
            ("[Content_Types].xml", b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/></Types>"),
            ("_rels/.rels", b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>"),
            ("xl/workbook.xml", b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets><sheet name=\"Stream Table\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>"),
            ("xl/_rels/workbook.xml.rels", b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/></Relationships>"),
            ("xl/worksheets/sheet1.xml", sheet_xml.as_bytes()),
        ];
        build_stored_zip(&entries)
    }
}

fn csv_escape(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn xlsx_col(mut idx: usize) -> String {
    let mut s = String::new();
    loop {
        s.insert(0, (b'A' + (idx % 26) as u8) as char);
        if idx < 26 {
            break;
        }
        idx = idx / 26 - 1;
    }
    s
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

fn build_stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut cd = Vec::new();
    for &(name, data) in entries {
        let offset = out.len() as u32;
        let crc = crc32(data);
        let len = data.len() as u32;
        let nbytes = name.as_bytes();
        let nlen = nbytes.len() as u16;
        // Local file header
        out.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // STORED
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&nlen.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(nbytes);
        out.extend_from_slice(data);
        // Central directory header
        cd.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&crc.to_le_bytes());
        cd.extend_from_slice(&len.to_le_bytes());
        cd.extend_from_slice(&len.to_le_bytes());
        cd.extend_from_slice(&nlen.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u32.to_le_bytes());
        cd.extend_from_slice(&offset.to_le_bytes());
        cd.extend_from_slice(nbytes);
    }
    let cd_offset = out.len() as u32;
    let cd_size = cd.len() as u32;
    out.extend_from_slice(&cd);
    let count = entries.len() as u16;
    out.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

// ----------------------------------------------------------------------
// Running an external solver
// ----------------------------------------------------------------------

/// The shell command for `template`: `{model}` and `{results}` become the
/// quoted file paths; a template with neither gets both appended.
pub fn expand_command(template: &str, model: &std::path::Path, results: &std::path::Path) -> String {
    let m = format!("\"{}\"", model.display());
    let r = format!("\"{}\"", results.display());
    if template.contains("{model}") || template.contains("{results}") {
        template.replace("{model}", &m).replace("{results}", &r)
    } else {
        format!("{} {m} {r}", template.trim())
    }
}

/// Run the solver command (through the system shell) and return what it
/// printed. It must write the results file; no results file, or a failing
/// exit status, is an error that includes the solver's output.
pub fn run_solver(template: &str, model: &std::path::Path, results: &std::path::Path) -> Result<String, String> {
    if template.trim().is_empty() {
        return Err("No solver command is set. Choose Process > Solver settings first.".into());
    }
    let _ = std::fs::remove_file(results);
    let cmd = expand_command(template, model, results);
    let mut c;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c = std::process::Command::new("cmd");
        c.raw_arg(format!("/C \"{cmd}\""));
    }
    #[cfg(not(windows))]
    {
        c = std::process::Command::new("sh");
        c.arg("-c").arg(&cmd);
    }
    let out = c.output().map_err(|e| format!("Could not start the solver: {e}"))?;
    let mut text = String::from_utf8_lossy(&out.stdout).to_string();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    let text = text.trim().to_string();
    if !out.status.success() {
        return Err(format!("The solver stopped with {}.\n{text}", out.status));
    }
    if !results.is_file() {
        return Err(format!("The solver finished but wrote no results file ({}).\n{text}", results.display()));
    }
    Ok(text)
}

// ----------------------------------------------------------------------
// Applying results to a document
// ----------------------------------------------------------------------

/// What [`apply_results`] did.
#[derive(Clone, Debug, PartialEq)]
pub struct ApplyReport {
    pub status: ResultStatus,
    /// Stream and block results stored.
    pub streams: usize,
    pub blocks: usize,
    /// Ids in the results that are not in the document (not stored).
    pub unknown: Vec<String>,
    pub messages: Vec<ResultMessage>,
}

/// Store a simulator's results in the document, replacing earlier ones.
/// The results live in `Document::results`, apart from every input; ids
/// that do not belong to a stream or block of the document are dropped and
/// reported.
pub fn apply_results(doc: &mut Document, results: &ResultsFile) -> ApplyReport {
    let stream_ids: std::collections::HashSet<String> =
        doc.pages.iter().flat_map(|p| p.connectors.iter()).filter(|c| c.stream.is_some()).map(|c| id_text(c.id)).collect();
    let block_ids: std::collections::HashSet<String> =
        doc.pages.iter().flat_map(|p| p.shapes.iter()).filter(|s| s.unit_op.is_some()).map(|s| id_text(s.id)).collect();
    let mut stored = ResultsFile::new(results.status);
    stored.messages = results.messages.clone();
    stored.run = results.run.clone();
    let mut unknown = Vec::new();
    for (id, r) in &results.streams {
        if stream_ids.contains(id) {
            stored.streams.insert(id.clone(), r.clone());
        } else {
            unknown.push(format!("stream {id}"));
        }
    }
    for (id, r) in &results.blocks {
        if block_ids.contains(id) {
            stored.blocks.insert(id.clone(), r.clone());
        } else {
            unknown.push(format!("block {id}"));
        }
    }
    let report = ApplyReport { status: results.status, streams: stored.streams.len(), blocks: stored.blocks.len(), unknown, messages: results.messages.clone() };
    doc.results = Some(stored);
    report
}

/// Take the stored results away. Returns whether there were any.
pub fn clear_results(doc: &mut Document) -> bool {
    doc.results.take().is_some()
}

impl Document {
    /// The stored result of a stream (connector id), if any.
    pub fn stream_result(&self, id: ItemId) -> Option<&StreamResult> {
        self.results.as_ref()?.streams.get(&id_text(id))
    }

    /// The stored result of a block (shape id), if any.
    pub fn block_result(&self, id: ItemId) -> Option<&BlockResult> {
        self.results.as_ref()?.blocks.get(&id_text(id))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn r25_repeated_messages_are_grouped() {
        let m = |t: &str, id: &str| ResultMessage { level: MessageLevel::Info, text: t.into(), target: Some(id.into()) };
        let msgs = vec![
            m("stream 31: flow is zero or negative", "S31"),
            m("stream 37: flow is zero or negative", "S37"),
            m("V-101: single phase liquid", "B1"),
            m("stream 38: flow is zero or negative", "S38"),
        ];
        let g = group_result_messages(&msgs);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].subjects, ["31", "37", "38"]);
        assert_eq!(g[0].targets, ["S31", "S37", "S38"]);
        assert_eq!(g[0].line(), "flow is zero or negative - 3 streams/blocks: 31, 37, 38");
        assert_eq!(g[1].line(), "V-101: single phase liquid");
        // named: the object's tag replaces a prefix that is not a name, and identical texts group
        let msgs = vec![
            m("single phase liquid: the vapour outlet has zero flow", "B1"),
            m("single phase liquid: the vapour outlet has zero flow", "B2"),
            m("zero flow", "B3"),
            m("zero flow", "B4"),
            m("stream 38: flow is zero or negative", "S38"),
        ];
        let names = |t: &str| match t {
            "B1" => Some("V-101".to_string()),
            "B2" => Some("V-102".to_string()),
            "B3" => Some("E-101".to_string()),
            "B4" => Some("E-102".to_string()),
            "S38" => Some("38".to_string()),
            _ => None,
        };
        let g = group_result_messages_named(&msgs, &names);
        assert_eq!(g.len(), 3, "{g:?}");
        assert_eq!(g[0].subjects, ["V-101", "V-102"]);
        assert_eq!(g[0].text, "single phase liquid: the vapour outlet has zero flow");
        assert_eq!(g[1].line(), "zero flow - 2 streams/blocks: E-101, E-102");
        assert_eq!(g[2].line(), "stream 38: flow is zero or negative");
    }

    use super::*;
    use crate::example::process_example_document;
    use crate::model::Shape;
    use crate::process::{CompositionEntry, UnitOp, UnitParam};

    #[test]
    fn power_tag_shows_power_ratio_and_efficiency_only_when_there_is_power() {
        let mut r = BlockResult { power: Some(233_970.0), ..Default::default() };
        assert_eq!(block_tag_lines(&r).unwrap(), vec!["W 234.0 kW".to_string()]);
        r.extra.insert("pressure_ratio".into(), serde_json::json!(3.0));
        r.extra.insert("isentropic_efficiency".into(), serde_json::json!(0.75));
        assert_eq!(block_tag_lines(&r).unwrap(), vec!["W 234.0 kW".to_string(), "PR 3.00".into(), "\u{3b7}s 0.750".into()]);
        assert_eq!(block_tag_lines(&BlockResult { duty: Some(1000.0), ..Default::default() }).unwrap(), vec!["Q 1.0 kW".to_string()]);
        assert!(block_tag_lines(&BlockResult::default()).is_none());
    }

    fn example_model() -> ModelFile {
        export_model(&process_example_document(), None).unwrap()
    }

    #[test]
    fn exports_the_feed_pump_heater_flash_example() {
        let m = example_model();
        assert_eq!((m.format.as_str(), m.version, m.unit_set), ("risol-model", 2, UnitSetName::Si));
        assert_eq!(m.environment.property_package, "Peng-Robinson");
        assert_eq!(m.solver_options, SolverOptions::default());
        assert_eq!(m.components.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["water", "ethanol"]);
        let kinds: Vec<_> = m.blocks.iter().map(|b| (b.tag.as_str(), b.kind)).collect();
        assert_eq!(
            kinds,
            [
                ("Feed", UnitOpKind::Source),
                ("P-101", UnitOpKind::Pump),
                ("E-101", UnitOpKind::Heater),
                ("V-101", UnitOpKind::Flash),
                ("Vapour", UnitOpKind::Sink),
                ("Liquid", UnitOpKind::Sink),
            ]
        );
        // The pump: 5 bar(g) -> Pa, efficiency stays a plain number.
        let pump = &m.blocks[1];
        let p = &pump.params["outlet_pressure"];
        assert!((p.value.unwrap() - 601_325.0).abs() < 1e-6 && p.unit == "Pa" && p.spec);
        assert_eq!(pump.params["efficiency"].value, Some(0.75));
        assert_eq!(pump.params["efficiency"].unit, "-");
        // The heater: 80 °C -> K; its duty is calculated and empty.
        let heater = &m.blocks[2];
        assert!((heater.params["outlet_temperature"].value.unwrap() - 353.15).abs() < 1e-9);
        assert!(!heater.params["duty"].spec && heater.params["duty"].value.is_none());
        // Typed ports come out with their ids, directions and kinds.
        let flash = &m.blocks[3];
        let ports: Vec<_> = flash.ports.iter().map(|p| (p.id.as_str(), p.direction, p.kind)).collect();
        assert_eq!(
            ports,
            [("feed", PortDirection::Inlet, PortKind::Material), ("vapour", PortDirection::Outlet, PortKind::Material), ("liquid", PortDirection::Outlet, PortKind::Material)]
        );
        // Five streams named 1..5, glued port to port.
        assert_eq!(m.streams.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["1", "2", "3", "4", "5"]);
        let s1 = &m.streams[0];
        assert_eq!(s1.role, StreamRole::Material);
        assert_eq!(s1.from.as_ref().unwrap().block, m.blocks[0].id);
        assert_eq!(s1.to.as_ref().unwrap(), &ModelEnd { block: m.blocks[1].id.clone(), port: Some("suction".into()) });
        assert_eq!(m.streams[3].from.as_ref().unwrap().port.as_deref(), Some("vapour"));
        assert_eq!(m.streams[4].from.as_ref().unwrap().port.as_deref(), Some("liquid"));
        // Stream 1 carries the feed specs in SI.
        let sp = &s1.specs;
        assert!((sp.t.unwrap() - 298.15).abs() < 1e-9);
        assert!((sp.p.unwrap() - 101_325.0).abs() < 1e-9, "1.01325 bar(a)");
        assert!((sp.flow_mass.unwrap() - 1000.0 / 3600.0).abs() < 1e-12);
        assert_eq!(sp.composition["water"], 0.7);
        assert_eq!(sp.basis, Some(Basis::Mole));
        assert!(m.streams[1].specs == ModelSpecs::default(), "unspecified streams export empty specs");
    }

    #[test]
    fn model_json_round_trips_and_checks_its_header() {
        let m = example_model();
        let json = m.to_json().unwrap();
        assert_eq!(ModelFile::from_json(&json).unwrap(), m);
        assert!(json.contains("\"format\": \"risol-model\"") && json.contains("\"temperature\":") && json.contains("\"unitOp\": \"flash_tank\""));
        assert!(ModelFile::from_json(&json.replace("risol-model", "other")).unwrap_err().contains("Expected"));
        assert!(ModelFile::from_json(&json.replace("\"version\": 2", "\"version\": 9")).unwrap_err().contains("up to 2"));
        assert!(ModelFile::from_json("[]").is_err());
    }

    #[test]
    fn plain_drawings_export_nothing_and_lines_are_skipped() {
        let doc = crate::example::example_document();
        let m = export_model(&doc, None).unwrap();
        assert!(m.blocks.is_empty() && m.streams.is_empty());
        // A plain-line stream on a process drawing is not exported either.
        let mut doc = process_example_document();
        for c in &mut doc.pages[0].connectors {
            c.stream.as_mut().unwrap().role = StreamRole::Line;
        }
        assert!(export_model(&doc, None).unwrap().streams.is_empty());
        assert!(export_model(&doc, Some(7)).unwrap_err().contains("no page 8"));
    }

    #[test]
    fn bad_stream_units_are_errors_block_units_pass_through() {
        let mut doc = process_example_document();
        doc.pages[0].connectors[0].stream.as_mut().unwrap().specs.temperature = Some(Quantity::new(1.0, "bar(a)"));
        assert!(export_model(&doc, None).unwrap_err().contains("not a temperature unit"));
        doc.pages[0].connectors[0].stream.as_mut().unwrap().specs.temperature = Some(Quantity::new(1.0, "furlong"));
        assert!(export_model(&doc, None).unwrap_err().contains("unknown temperature unit"));
        let mut doc = process_example_document();
        let shape = doc.pages[0].shapes.iter_mut().find(|s| s.tag() == "V-101").unwrap();
        let op = shape.unit_op.as_mut().unwrap();
        op.params.push(UnitParam::spec("residence", "5", "furlong"));
        op.params.push(UnitParam::spec("note", "see drawing", ""));
        let m = export_model(&doc, None).unwrap();
        let flash = m.blocks.iter().find(|b| b.tag == "V-101").unwrap();
        assert_eq!((flash.params["residence"].value, flash.params["residence"].unit.as_str()), (Some(5.0), "furlong"));
        assert_eq!(flash.params["note"].value, None);
        assert_eq!(flash.params["note"].text.as_deref(), Some("see drawing"));
    }

    #[test]
    fn ids_are_the_documents_own() {
        let doc = process_example_document();
        let m = export_model(&doc, None).unwrap();
        let shape_ids: Vec<String> = doc.pages[0].shapes.iter().map(|s| id_text(s.id)).collect();
        assert_eq!(m.blocks.iter().map(|b| b.id.clone()).collect::<Vec<_>>(), shape_ids);
        assert_eq!(parse_id(&m.streams[0].id), Some(doc.pages[0].connectors[0].id));
        assert_eq!(parse_id("x"), None);
    }

    #[test]
    fn composition_basis_only_with_composition() {
        let mut doc = process_example_document();
        let st = doc.pages[0].connectors[1].stream.as_mut().unwrap();
        st.specs.vapour_fraction = Some(0.0);
        let m = export_model(&doc, None).unwrap();
        assert_eq!(m.streams[1].specs.vapour_fraction, Some(0.0));
        assert_eq!(m.streams[1].specs.basis, None);
        let st = doc.pages[0].connectors[1].stream.as_mut().unwrap();
        st.specs.basis = Basis::Mass;
        st.specs.composition.push(CompositionEntry { component: "water".into(), fraction: 1.0 });
        assert_eq!(export_model(&doc, None).unwrap().streams[1].specs.basis, Some(Basis::Mass));
        let _ = UnitOp::default();
    }

    #[test]
    fn results_parse_with_extras_and_messages() {
        let json = r#"{
            "format": "flowdraft-results", "version": 1, "status": "warning",
            "messages": [{"level": "warning", "text": "Vapour fraction is 0", "target": "7"}, {"text": "done"}],
            "streams": {"5": {"T": 330.5, "P": 150000, "flow_mass": 0.2, "enthalpy": -1234.5, "composition": {"water": 1.0}}},
            "blocks": {"3": {"duty": 52000, "status": "ok", "iterations": 4}}
        }"#;
        let r = ResultsFile::from_json(json).unwrap();
        assert_eq!(r.status, ResultStatus::Warning);
        assert_eq!(r.messages[0].level, MessageLevel::Warning);
        assert_eq!(r.messages[1].level, MessageLevel::Info, "level defaults to info");
        let s = &r.streams["5"];
        assert_eq!((s.t, s.p, s.flow_mass), (Some(330.5), Some(150_000.0), Some(0.2)));
        assert_eq!(s.extra["enthalpy"], serde_json::json!(-1234.5));
        assert_eq!(r.blocks["3"].duty, Some(52_000.0));
        assert_eq!(r.blocks["3"].extra["iterations"], serde_json::json!(4));
        // Writing (v2) and reading again keeps every number; only the message targets (not part of v2) are gone.
        let back = ResultsFile::from_json(&r.to_json().unwrap()).unwrap();
        assert_eq!(back.status, r.status);
        let (bs, rs) = (&back.streams["5"], &r.streams["5"]);
        assert_eq!((bs.t, bs.p, bs.flow_mass, &bs.composition, &bs.extra["enthalpy"]), (rs.t, rs.p, rs.flow_mass, &rs.composition, &rs.extra["enthalpy"]));
        assert_eq!((back.blocks["3"].duty, back.blocks["3"].status.as_deref(), back.blocks["3"].extra["iterations"].as_f64()), (Some(52_000.0), Some("ok"), Some(4.0)));
        assert_eq!(back.messages.iter().map(|m| (m.level, m.text.as_str())).collect::<Vec<_>>(), [(MessageLevel::Warning, "Vapour fraction is 0"), (MessageLevel::Info, "done")]);
        assert!(ResultsFile::from_json(&json.replace("flowdraft-results", "x")).is_err());
        assert!(ResultsFile::from_json(&json.replace("\"version\": 1", "\"version\": 9")).unwrap_err().contains("up to 2"));
    }

    fn example_results(doc: &Document) -> ResultsFile {
        let mut r = ResultsFile::new(ResultStatus::Converged);
        for c in &doc.pages[0].connectors {
            r.streams.insert(id_text(c.id), StreamResult { t: Some(300.0), p: Some(2e5), flow_mass: Some(0.1), ..Default::default() });
        }
        let heater = doc.pages[0].shapes.iter().find(|s| s.tag() == "E-101").unwrap();
        r.blocks.insert(id_text(heater.id), BlockResult { duty: Some(57_400.0), status: Some("ok".into()), ..Default::default() });
        r.messages.push(ResultMessage { level: MessageLevel::Info, text: "done".into(), target: None });
        r
    }

    #[test]
    fn results_are_stored_apart_from_the_inputs() {
        let mut doc = process_example_document();
        let model_before = export_model(&doc, None).unwrap();
        let drawing_before: Vec<_> = doc.pages[0].shapes.iter().map(|s| (s.id, s.unit_op.clone(), s.text.clone())).collect();
        let r = example_results(&doc);
        let report = apply_results(&mut doc, &r);
        assert_eq!((report.streams, report.blocks, report.unknown.len()), (5, 1, 0));
        assert_eq!(report.status, ResultStatus::Converged);
        // Stored and retrievable by id...
        let heater = doc.pages[0].shapes.iter().find(|s| s.tag() == "E-101").unwrap().id;
        assert_eq!(doc.block_result(heater).unwrap().duty, Some(57_400.0));
        assert_eq!(doc.stream_result(doc.pages[0].connectors[0].id).unwrap().t, Some(300.0));
        assert!(doc.block_result(ItemId(9999)).is_none());
        // ... and nothing about the inputs changed, so the model export is identical.
        assert_eq!(export_model(&doc, None).unwrap(), model_before);
        let drawing_after: Vec<_> = doc.pages[0].shapes.iter().map(|s| (s.id, s.unit_op.clone(), s.text.clone())).collect();
        assert_eq!(drawing_before, drawing_after);
        // The document round-trips with its results.
        let json = crate::io::document_to_json(&doc).unwrap();
        assert!(json.contains("\"results\""));
        assert_eq!(crate::io::document_from_json(&json).unwrap(), doc);
        // A second apply replaces the first.
        let mut r2 = ResultsFile::new(ResultStatus::Warning);
        r2.streams.insert(id_text(doc.pages[0].connectors[0].id), StreamResult { t: Some(1.0), ..Default::default() });
        apply_results(&mut doc, &r2);
        assert_eq!(doc.results.as_ref().unwrap().streams.len(), 1);
        assert_eq!(doc.results.as_ref().unwrap().status, ResultStatus::Warning);
        assert!(doc.block_result(heater).is_none());
    }

    #[test]
    fn unknown_ids_are_dropped_and_reported() {
        let mut doc = process_example_document();
        let mut r = example_results(&doc);
        r.streams.insert("777".into(), StreamResult::default());
        r.blocks.insert("778".into(), BlockResult::default());
        // A shape without a unit operation is not a block.
        let plain = doc.alloc_id();
        doc.pages[0].shapes.push(Shape::new(plain, crate::model::ShapeKind::Rectangle, crate::geometry::Point::ZERO));
        r.blocks.insert(id_text(plain), BlockResult::default());
        let report = apply_results(&mut doc, &r);
        let mut want = vec!["stream 777".to_string(), format!("block {}", plain.0), "block 778".to_string()];
        want.sort();
        let mut got = report.unknown.clone();
        got.sort();
        assert_eq!(got, want);
        assert_eq!((report.streams, report.blocks), (5, 1));
        assert!(doc.results.as_ref().unwrap().streams.get("777").is_none());
    }

    #[test]
    fn clearing_results_drops_them_and_the_json_key() {
        let mut doc = process_example_document();
        assert!(!clear_results(&mut doc), "nothing to clear");
        let r = example_results(&doc);
        apply_results(&mut doc, &r);
        assert!(clear_results(&mut doc));
        assert!(doc.results.is_none() && doc.stream_result(doc.pages[0].connectors[0].id).is_none());
        assert!(!crate::io::document_to_json(&doc).unwrap().contains("results"));
        assert_eq!(doc, process_example_document(), "clearing returns the document to its input-only state");
    }

    #[test]
    fn tags_badges_and_the_stream_table() {
        let mut r = StreamResult { t: Some(353.15), p: Some(150_000.0), flow_mass: Some(1000.0 / 3600.0), vapour_fraction: Some(0.25), ..Default::default() };
        r.composition.insert("water".into(), 0.5);
        assert_eq!(TagField::Temperature.tag_line(&r).unwrap(), "T 80.0 °C");
        assert_eq!(TagField::Pressure.tag_line(&r).unwrap(), "P 1.50 bar");
        assert_eq!(TagField::MassFlow.tag_line(&r).unwrap(), "m 1000.0 kg/h");
        assert_eq!(TagField::VapourFraction.tag_line(&r).unwrap(), "VF 0.250");
        assert!(TagField::MolarFlow.tag_line(&r).is_none(), "fields the solver left out are skipped");
        assert_eq!(stream_tag_lines(&r, &[TagField::Temperature, TagField::MolarFlow, TagField::Pressure]), ["T 80.0 °C", "P 1.50 bar"]);
        // Badges follow the status text.
        let b = |s: Option<&str>| block_badge(&BlockResult { status: s.map(str::to_string), ..Default::default() });
        assert_eq!(b(None), Badge::Ok);
        assert_eq!(b(Some("OK")), Badge::Ok);
        assert_eq!(b(Some("converged")), Badge::Ok);
        assert_eq!(b(Some("Warning: low flow")), Badge::Warning);
        assert_eq!(b(Some("not converged")), Badge::Error);
        assert_eq!(b(Some("error")), Badge::Error);
        // The table: columns by stream name in number order, rows only for known properties.
        let mut doc = process_example_document();
        assert_eq!(stream_table(&doc), StreamTable::default(), "no results, no table");
        let mut res = ResultsFile::new(ResultStatus::Converged);
        let ids: Vec<ItemId> = doc.pages[0].connectors.iter().map(|c| c.id).collect();
        res.streams.insert(id_text(ids[4]), r.clone());
        res.streams.insert(id_text(ids[1]), StreamResult { t: Some(300.0), ..Default::default() });
        apply_results(&mut doc, &res);
        // the unit set decides what the table shows: SI by default
        let si = stream_table(&doc);
        assert_eq!(si.rows.iter().find(|r| r.0.starts_with("Temperature")).unwrap().0, "Temperature (K)");
        assert_eq!(si.rows.iter().find(|r| r.0.starts_with("Pressure")).unwrap().0, "Pressure (Pa)");
        doc.unit_set = UnitSetName::Us;
        let us = stream_table(&doc);
        let t_us = us.rows.iter().find(|r| r.0.starts_with("Temperature")).unwrap();
        assert_eq!((t_us.0.as_str(), t_us.1[0].as_str()), ("Temperature (\u{b0}F)", "80.3"));
        doc.unit_set = UnitSetName::Metric;
        let t = stream_table(&doc);
        assert_eq!(t.columns, ["2", "5"]);
        let temp = t.rows.iter().find(|r| r.0.starts_with("Temperature")).unwrap();
        assert_eq!(temp.0, "Temperature (°C)");
        assert_eq!(temp.1, ["26.9", "80.0"]);
        let vf = t.rows.iter().find(|r| r.0 == "Vapour fraction").unwrap();
        assert_eq!(vf.1, ["-", "0.250"]);
        assert!(t.rows.iter().all(|r| !r.0.starts_with("Molar flow")), "a property nobody has gets no row");
        let x = t.rows.last().unwrap();
        assert_eq!((x.0.as_str(), x.1.as_slice()), ("x Water", ["-".to_string(), "0.500".to_string()].as_slice()));
    }

    #[test]
    fn solver_commands_expand_and_run() {
        let m = std::path::Path::new("m.json");
        let r = std::path::Path::new("r.json");
        assert_eq!(expand_command("py solve.py {model} -o {results}", m, r), "py solve.py \"m.json\" -o \"r.json\"");
        assert_eq!(expand_command("solver.exe", m, r), "solver.exe \"m.json\" \"r.json\"");
        // A command that writes the results file, and one that does not.
        let dir = std::env::temp_dir().join(format!("flowdraft-solver-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (model, results) = (dir.join("m.json"), dir.join("r.json"));
        std::fs::write(&model, "{}").unwrap();
        let out = run_solver("echo solving> {results}", &model, &results).unwrap();
        assert!(results.is_file(), "{out}");
        let e = run_solver("echo nothing written", &model, &results).unwrap_err();
        assert!(e.contains("wrote no results file") && e.contains("nothing written"), "{e}");
        let e = run_solver("exit 3", &model, &results).unwrap_err();
        assert!(e.contains("stopped with"), "{e}");
        assert!(run_solver("  ", &model, &results).unwrap_err().contains("No solver command"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn counts_match_the_export() {
        let doc = process_example_document();
        assert_eq!(export_counts(&doc, None), (6, 5));
        assert_eq!(export_counts(&doc, Some(0)), (6, 5));
        assert_eq!(export_counts(&doc, Some(3)), (0, 0));
    }

    /// The example in docs/flowsheet-model.md is exactly what the exporter
    /// writes, and its results example parses.
    #[test]
    fn the_documentation_example_is_current() {
        let doc = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/flowsheet-model.md")).expect("docs/flowsheet-model.md").lines().collect::<Vec<_>>().join("\n");
        let block = |tag: &str| -> String {
            let start = doc.find(&format!("```json {tag}\n")).unwrap_or_else(|| panic!("no ```json {tag} block")) + tag.len() + 9;
            let end = doc[start..].find("\n```").unwrap() + start;
            doc[start..end].to_string()
        };
        let written: serde_json::Value = serde_json::from_str(&block("model")).unwrap();
        let produced = crate::contract::model_to_value(&example_model());
        assert_eq!(written, produced, "regenerate the model example in docs/flowsheet-model.md (cargo test print_example -- --ignored --nocapture)");
        let results = ResultsFile::from_json(&block("results")).unwrap();
        // Every id in the results example exists in the model example.
        let m = example_model();
        for id in results.streams.keys() {
            assert!(m.streams.iter().any(|s| &s.id == id), "stream {id}");
        }
        for id in results.blocks.keys() {
            assert!(m.blocks.iter().any(|b| &b.id == id), "block {id}");
        }
    }

    #[test]
    #[ignore]
    fn print_example() {
        println!("{}", example_model().to_json().unwrap());
    }

    #[test]
    fn r14_callout_user_stars_and_table_transpose_csv_xlsx() {
        let mut r = StreamResult { t: Some(353.15), p: Some(150_000.0), flow_mass: Some(1000.0 / 3600.0), ..Default::default() };
        let mut specs = crate::process::StreamSpecs::default();
        specs.temperature = Some(crate::process::Quantity::new(80.0, "°C"));
        let cells = stream_callout_cells(&r, &specs, &[TagField::Temperature, TagField::Pressure], &UnitCtx::metric());
        assert_eq!(cells[0], ("T".into(), "80.0*".into(), "°C".into(), true));
        assert_eq!(cells[1], ("P".into(), "1.50".into(), "bar".into(), false));

        r.composition.insert("water".into(), 1.0);
        let t = StreamTable {
            columns: vec!["1".into(), "2".into()],
            rows: vec![("Temperature (°C)".into(), vec!["80.0".into(), "90.0".into()])],
        };
        let tr = t.transpose();
        assert_eq!(tr.columns, vec!["Temperature (°C)"]);
        assert_eq!(tr.rows, vec![("1".into(), vec!["80.0".into()]), ("2".into(), vec!["90.0".into()])]);

        let csv = t.to_csv();
        assert!(csv.starts_with("Property,1,2\nTemperature (°C),80.0,90.0\n"));

        let xlsx = t.to_xlsx();
        assert!(xlsx.starts_with(b"PK\x03\x04") && xlsx.len() > 200);
    }

    #[test]
    fn p3_block_tag_lines_shows_duty_and_power() {
        let mut h = BlockResult { duty: Some(125_000.0), ..Default::default() };
        h.status = Some("solved".into());
        let h_lines = block_tag_lines(&h).expect("heater Q tag");
        assert!(h_lines.iter().any(|l| l.starts_with("Q ") && l.contains("125.0") && l.contains("kW")), "{h_lines:?}");

        let mut k = BlockResult { power: Some(42_000.0), ..Default::default() };
        k.extra.insert("pressure_ratio".into(), serde_json::json!(2.5));
        let k_lines = block_tag_lines(&k).expect("compressor W tag");
        assert!(k_lines[0].starts_with("W 42.0 kW"), "{k_lines:?}");
        assert!(k_lines.iter().any(|l| l == "PR 2.50"), "{k_lines:?}");

        let mut col = BlockResult::default();
        col.extra.insert("condenser_duty".into(), serde_json::json!(-50_000.0));
        col.extra.insert("reboiler_duty".into(), serde_json::json!(75_000.0));
        let c_lines = block_tag_lines(&col).expect("column Qc/Qr tags");
        assert!(c_lines.iter().any(|l| l.starts_with("Qc ")), "{c_lines:?}");
        assert!(c_lines.iter().any(|l| l.starts_with("Qr ")), "{c_lines:?}");
    }

    #[test]
    fn p4_stream_table_ppm_and_vol_flows() {
        let mut doc = process_example_document();
        let ids: Vec<ItemId> = doc.pages[0].connectors.iter().map(|c| c.id).collect();
        let mut r = StreamResult { t: Some(300.0), p: Some(101_325.0), flow_molar: Some(10.0), ..Default::default() };
        r.composition.insert("water".into(), 0.0025);
        r.extra.insert("molecular_weight".into(), serde_json::json!(18.015));
        r.extra.insert("mass_density".into(), serde_json::json!(997.0));
        r.extra.insert("std_liquid_vol_flow".into(), serde_json::json!(0.001));
        r.extra.insert("std_vapour_vol_flow".into(), serde_json::json!(0.24));
        let mut res = ResultsFile::new(ResultStatus::Converged);
        res.streams.insert(id_text(ids[0]), r);
        apply_results(&mut doc, &res);

        let tbl = stream_table(&doc);
        assert!(tbl.rows.iter().any(|(k, _)| k.starts_with("Molecular Weight")), "{:?}", tbl.rows);
        assert!(tbl.rows.iter().any(|(k, _)| k.starts_with("Mass Density")), "{:?}", tbl.rows);
        assert!(tbl.rows.iter().any(|(k, _)| k.starts_with("Std Liq Vol Flow")), "{:?}", tbl.rows);
        assert!(tbl.rows.iter().any(|(k, _)| k.starts_with("Std Vap Vol Flow")), "{:?}", tbl.rows);

        let cfg = crate::model::StreamTableConfig { fields: vec!["ppm".into()], ..Default::default() };
        let ppm = stream_table_configured(&doc, Some(&cfg));
        let row = ppm.rows.iter().find(|(k, _)| k.starts_with("x ") && k.contains("ppm")).expect("ppm row");
        assert!(row.1.iter().any(|v| v == "2500.0"), "0.0025 mole frac -> 2500.0 ppm: {:?}", row.1);
    }
}
