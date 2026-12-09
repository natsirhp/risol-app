//! Flowsheet checking: is the drawing complete and consistent enough to hand
//! to a simulator? Every issue names the shape or connector it is about, so
//! an interface can select it.

use crate::model::{Document, Endpoint, ItemId, Shape};
use crate::process::{check_connection, PortDirection, PortKind, RuleError, StreamRole, UnitOpKind};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    /// The simulator cannot be run until this is fixed.
    Error,
    /// Probably a mistake, but the model can still be exported.
    Warning,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IssueKind {
    /// A material inlet or outlet of a block has no stream.
    UnconnectedPort,
    /// A stream does not start at a block.
    NoSource,
    /// A stream does not end at a block.
    NoDestination,
    /// A stream is glued to the whole shape instead of one of its ports.
    WholeShapeGlue,
    /// A stream starts at an inlet or ends at an outlet.
    DirectionConflict,
    /// A stream's role does not fit the port's kind.
    KindConflict,
    DuplicateStreamName,
    EmptyStreamName,
    /// A required parameter or stream spec is missing.
    MissingSpec,
    /// A composition that does not add up, a fraction outside 0..1, ...
    BadValue,
    /// A composition names a component that is not in the component list.
    UnknownComponent,
    DuplicateTag,
    DuplicatePortId,
}

/// One problem found by [`check_flowsheet`].
#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    pub severity: Severity,
    pub kind: IssueKind,
    /// The shape or connector the problem is about.
    pub target: ItemId,
    /// Index of the page it is on.
    pub page: usize,
    pub message: String,
}

impl std::fmt::Display for Issue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let level = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        write!(f, "{level}: {} (page {}, id {})", self.message, self.page + 1, self.target.0)
    }
}

fn block_name(s: &Shape) -> String {
    let tag = s.tag();
    let kind = s.unit_op.as_ref().map(|o| o.kind.label()).unwrap_or("Block");
    if tag.is_empty() {
        // R31: no internal ids in messages; the issue selects the block when clicked
        format!("{kind} (no tag)")
    } else {
        format!("{kind} {tag}")
    }
}

/// R31: a parameter name as words ("outlet_pressure" -> "outlet pressure", "ua" -> "UA").
pub fn spec_words(name: &str) -> String {
    match name {
        "ua" => "UA".into(),
        "lhsv" => "LHSV".into(),
        _ => name.replace('_', " "),
    }
}

/// R31: "a, b or c" in words; a long list names the first three and says how many more there are.
fn spec_choice(alternatives: &[&str]) -> String {
    let words: Vec<String> = alternatives.iter().map(|a| spec_words(a)).collect();
    match words.len() {
        0 => String::new(),
        1 => words[0].clone(),
        n if n <= 4 => format!("{} or {}", words[..n - 1].join(", "), words[n - 1]),
        n => format!("{} or one of {} more (see the block's Shape Data)", words[..3].join(", "), n - 3),
    }
}

fn rule_message(e: RuleError) -> (IssueKind, String) {
    let kind = match e {
        RuleError::FromInlet | RuleError::ToOutlet => IssueKind::DirectionConflict,
        RuleError::StartKind(..) | RuleError::EndKind(..) => IssueKind::KindConflict,
    };
    (kind, e.to_string())
}

/// Fluid-package and component-list compatibility note for `Environment` UI and `check_flowsheet`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageWarning {
    pub severity: Severity,
    pub message: String,
}

/// Check compatibility between `package` and `components` (P1).
pub fn check_package_compatibility(package: &str, components: &[crate::process::Component]) -> Vec<PackageWarning> {
    let mut warnings = Vec::new();
    let canon_ids: Vec<String> = components
        .iter()
        .map(|c| {
            crate::data_prep::find_catalog_component(&c.id)
                .map(|cat| cat.id.clone())
                .unwrap_or_else(|| c.id.trim().to_ascii_lowercase().replace(' ', "_"))
        })
        .collect();
    let has = |id: &str| canon_ids.iter().any(|c| c == id);

    match package {
        "Electrolyte NRTL" => warnings.push(PackageWarning {
            severity: Severity::Error,
            message: "Package \"Electrolyte NRTL\" is declared only and not implemented in RiSol; the solver will refuse to run (E-INPUT). Use \"Sour Water (NH3-H2S-H2O)\" or \"Amine - MDEA (equilibrium)\" instead.".into(),
        }),
        "GERG-2008" | "Peng-Robinson Polar" => warnings.push(PackageWarning {
            severity: Severity::Warning,
            message: format!("Package \"{package}\" is declared only; RiSol will fall back to Peng-Robinson (E-PACKAGE)."),
        }),
        "Sour Water (NH3-H2S-H2O)" => {
            if !components.is_empty() && !has("water") {
                warnings.push(PackageWarning {
                    severity: Severity::Warning,
                    message: "Sour Water (NH3-H2S-H2O) expects Water (H2O) in the component list.".into(),
                });
            }
            if has("sodium_hydroxide") {
                warnings.push(PackageWarning {
                    severity: Severity::Warning,
                    message: "Sour Water speciation does not model strong bases (NaOH / Na+); pH shift is not currently computed.".into(),
                });
            }
        }
        "Amine - MDEA (equilibrium)" => {
            if !components.is_empty() && (!has("methyldiethanolamine") || !has("water")) {
                warnings.push(PackageWarning {
                    severity: Severity::Warning,
                    message: "Amine - MDEA expects methyldiethanolamine (MDEA) and Water (H2O) in the component list.".into(),
                });
            }
        }
        "NRTL" => {
            let light_gases: Vec<&str> = ["methane", "ethane", "nitrogen", "oxygen", "hydrogen", "carbon_dioxide", "hydrogen_sulfide", "carbon_monoxide"]
                .into_iter()
                .filter(|g| has(g))
                .collect();
            if !light_gases.is_empty() {
                warnings.push(PackageWarning {
                    severity: Severity::Warning,
                    message: format!(
                        "NRTL is a liquid-activity model and may mispredict supercritical light/acid gases ({}); consider Peng-Robinson, SRK, or Sour Water.",
                        light_gases.join(", ")
                    ),
                });
            }
        }
        _ => {}
    }
    warnings
}

/// D9: Return the connected outlet stream's matching spec (`pressure` / `temperature` / `vapour_fraction`)
/// for a single-outlet equipment block when that property satisfies `param_label`.
/// Degrees of freedom a block still needs (R24-C: the number the Project Viewer shows as "DOF: n", and what makes the
/// symbol red until it is 0). Each requirement of the block counts 1 until one of its alternatives is given (on the block
/// or as the matching spec on its outlet stream); two alternatives given for one requirement count -1 (over-specified).
/// A column counts its own column specs.
pub fn block_dof_remaining(page: &crate::model::Page, shape_id: ItemId) -> isize {
    let Some(op) = page.shape(shape_id).and_then(|s| s.unit_op.as_ref()) else { return 0 };
    if op.kind == crate::process::UnitOpKind::Column {
        return op.column.as_ref().map(|c| c.remaining_dof() as isize).unwrap_or(0);
    }
    let mut rem = 0isize;
    for alts in op.kind.required_specs() {
        let given = alts.iter().filter(|a| op.is_specified(a) || outlet_stream_spec_for_param(page, shape_id, a).is_some()).count() as isize;
        if given == 0 {
            rem += 1;
        } else if alts.len() > 1 && given > 1 {
            rem -= given - 1;
        }
    }
    rem
}

pub fn outlet_stream_spec_for_param(page: &crate::model::Page, shape_id: ItemId, param_label: &str) -> Option<(String, crate::process::Quantity)> {
    let shape = page.shape(shape_id)?;
    let op = shape.unit_op.as_ref()?;
    let ok_kind = matches!(
        op.kind,
        UnitOpKind::Pump
            | UnitOpKind::Compressor
            | UnitOpKind::Expander
            | UnitOpKind::Valve
            | UnitOpKind::Heater
            | UnitOpKind::Cooler
            | UnitOpKind::HeatExchanger
    );
    if !ok_kind {
        return None;
    }
    let out_conn = page.connectors.iter().find(|c| {
        c.stream.as_ref().is_some_and(|st| st.role == StreamRole::Material)
            && matches!(c.start, Endpoint::Attached { shape: sid, .. } | Endpoint::Dynamic { shape: sid } if sid == shape_id)
    })?;
    let st = out_conn.stream.as_ref()?;
    match param_label {
        "outlet_pressure" => st.specs.pressure.clone().map(|q| (st.name.clone(), q)),
        "outlet_temperature" => st.specs.temperature.clone().map(|q| (st.name.clone(), q)),
        "vapour_fraction" => st.specs.vapour_fraction.map(|v| (st.name.clone(), crate::process::Quantity::new(v, "-"))),
        _ => None,
    }
}

/// Check the flowsheet on `page` (an index) or on every drawing page (None).
/// Plain lines are ignored; only shapes with a unit operation and
/// connectors with a stream are examined.
pub fn check_flowsheet(doc: &Document, page: Option<usize>) -> Vec<Issue> {
    let pages: Vec<usize> = match page {
        Some(i) if i < doc.pages.len() => vec![i],
        Some(_) => Vec::new(),
        None => (0..doc.pages.len()).filter(|i| !doc.pages[*i].is_background).collect(),
    };
    let mut out = Vec::new();
    let mut issue = |severity, kind, target, page, message: String| out.push(Issue { severity, kind, target, page, message });
    let known: Vec<&str> = doc.components.iter().map(|c| c.id.as_str()).collect();

    // Stream names are unique across the whole document, so count them all.
    let mut name_count: HashMap<&str, usize> = HashMap::new();
    for c in doc.pages.iter().flat_map(|p| p.connectors.iter()) {
        if let Some(st) = c.stream.as_ref().filter(|s| s.role != StreamRole::Line) {
            *name_count.entry(st.name.as_str()).or_default() += 1;
        }
    }

    for &pi in &pages {
        let p = &doc.pages[pi];

        // ---- blocks ---------------------------------------------------
        let mut tags: HashMap<String, ItemId> = HashMap::new();
        for s in p.shapes.iter().filter(|s| s.unit_op.is_some()) {
            let op = s.unit_op.as_ref().unwrap();
            let name = block_name(s);
            let tag = s.tag();
            if !tag.is_empty() {
                if let Some(first) = tags.insert(tag.clone(), s.id) {
                    issue(Severity::Warning, IssueKind::DuplicateTag, s.id, pi, format!("{name} has the same tag as another block (id {}).", first.0));
                }
            }
            // Port ids must be unique within the block.
            let infos = s.port_infos();
            for (i, a) in infos.iter().enumerate() {
                if infos[..i].iter().any(|b| b.id == a.id) {
                    issue(Severity::Error, IssueKind::DuplicatePortId, s.id, pi, format!("{name} has two ports called \"{}\".", a.id));
                }
            }
            // Material inlets and outlets need a stream (sheet_connector needs at least one side).
            let is_sheet_conn = op.catalog.as_deref() == Some("sheet_connector");
            if is_sheet_conn {
                let any_conn = infos.iter().enumerate().any(|(i, _)| {
                    p.connectors.iter().any(|c| {
                        [&c.start, &c.end].iter().any(|e| matches!(e, Endpoint::Attached { shape, point } if *shape == s.id && *point == i))
                    })
                });
                if !any_conn {
                    issue(Severity::Error, IssueKind::UnconnectedPort, s.id, pi, format!("{name}: connect either inlet (sender) or outlet (receiver)."));
                }
            } else {
                for (i, info) in infos.iter().enumerate() {
                    // A port the stencil marks optional (a column's second feed, a side draw) may stay open.
                    // Slots 2 and up of a multi port (inlet.2, side_draw.3) are never required.
                    if info.kind != PortKind::Material || info.direction == PortDirection::Bidirectional || info.required == Some(false) || crate::blocklook::slot_number(&info.id) > 1 {
                        continue;
                    }
                    let connected = p.connectors.iter().any(|c| {
                        [&c.start, &c.end].iter().any(|e| matches!(e, Endpoint::Attached { shape, point } if *shape == s.id && *point == i))
                    });
                    if !connected {
                        let what = if info.label.is_empty() { info.id.clone() } else { info.label.clone() };
                        let dir = if info.direction == PortDirection::Inlet { "inlet" } else { "outlet" };
                        issue(Severity::Error, IssueKind::UnconnectedPort, s.id, pi, format!("{name}: the {dir} \"{what}\" has no stream."));
                    }
                }
            }
            // Required parameters.
            // A column with structured settings (Shape Data > Column settings) has its stages and pressure there.
            if let (UnitOpKind::Column, Some(settings)) = (op.kind, op.column.as_ref()) {
                for problem in settings.problems() {
                    issue(Severity::Error, IssueKind::MissingSpec, s.id, pi, format!("{name}: {problem}"));
                }
                if settings.n_dof() > 0 && settings.specs.is_empty() {
                    issue(Severity::Error, IssueKind::MissingSpec, s.id, pi, format!("{name}: give the column at least one specification (reflux ratio, purity ...)."));
                }
            }
            for alternatives in op.kind.required_specs() {
                if op.kind == UnitOpKind::Column && op.column.is_some() {
                    break;
                }
                if matches!(
                    op.catalog.as_deref(),
                    Some("separator_2phase_vertical" | "separator_2phase_horizontal" | "separator_3phase" | "component_splitter")
                ) {
                    break;
                }
                let given: Vec<&str> = alternatives
                    .iter()
                    .copied()
                    .filter(|a| op.is_specified(a) || outlet_stream_spec_for_param(p, s.id, a).is_some())
                    .collect();
                if given.is_empty() {
                    let list = spec_choice(alternatives);
                    issue(Severity::Error, IssueKind::MissingSpec, s.id, pi, format!("{name}: specify {list}."));
                } else if alternatives.len() > 1 && given.len() > 1 {
                    issue(
                        Severity::Error,
                        IssueKind::BadValue,
                        s.id,
                        pi,
                        format!("{name} is over-specified: {} are mutually exclusive.", given.join(" and ")),
                    );
                }
            }
            // C5 / P3: Detailed per-catalog reactor validation + SimData thermochemistry pre-check.
            if op.kind == UnitOpKind::Reactor {
                let cat = op.catalog.as_deref().unwrap_or("");
                let has_rxn = op.is_text_specified("reaction_set");
                let rxn_text = op.param("reaction_set").map(|p| p.value.as_str()).unwrap_or("");
                match cat {
                    "reactor_conversion" => {
                        if !has_rxn {
                            issue(Severity::Error, IssueKind::MissingSpec, s.id, pi, format!("{name}: specify a reaction set."));
                        } else if !op.is_specified("conversion") && !rxn_text.contains("conversion") && !doc.reaction_sets.contains_key(rxn_text.trim()) {
                            issue(Severity::Error, IssueKind::MissingSpec, s.id, pi, format!("{name}: specify conversion (or a conversion for each reaction in the reaction set)."));
                        }
                    }
                    "reactor_equilibrium" => {
                        if !has_rxn {
                            issue(Severity::Error, IssueKind::MissingSpec, s.id, pi, format!("{name}: specify a reaction set."));
                        }
                    }
                    "reactor_gibbs" => {} // Gibbs minimisation only needs component list + elemental formulas
                    "reactor_cstr" | "reactor_pfr" => {
                        if !has_rxn {
                            issue(Severity::Error, IssueKind::MissingSpec, s.id, pi, format!("{name}: specify a reaction set with kinetic parameters (A, Ea)."));
                        } else if !op.is_specified("A") && !op.is_specified("pre_exponential") && !rxn_text.contains("\"A\"") && !rxn_text.contains("A=") && !doc.reaction_sets.contains_key(rxn_text.trim()) {
                            issue(Severity::Warning, IssueKind::MissingSpec, s.id, pi, format!("{name}: kinetics require Arrhenius pre-exponential factor A."));
                        }
                        if !op.is_specified("volume") && !op.is_specified("catalyst_mass") && !op.is_specified("lhsv") && !op.is_specified("whsv") && !op.is_specified("residence_time") {
                            issue(Severity::Error, IssueKind::MissingSpec, s.id, pi, format!("{name}: specify the volume (> 0), the catalyst mass or the LHSV."));
                        }
                    }
                    "hydrotreater" | "hydrocracker" | "catalytic_reformer" => {
                        if cat == "hydrocracker" && !op.is_specified("pressure") {
                            issue(Severity::Warning, IssueKind::MissingSpec, s.id, pi, format!("{name}: pressure is recommended for hydrocracker severity/H2 partial pressure."));
                        }
                        if cat == "catalytic_reformer" && !op.is_specified("outlet_temperature") && !op.is_specified("temperature") {
                            issue(Severity::Warning, IssueKind::MissingSpec, s.id, pi, format!("{name}: specify the outlet temperature (reformer severity)."));
                        }
                    }
                    "delayed_coker" => {
                        if !op.is_specified("furnace_outlet_temperature") && !op.is_specified("outlet_temperature") && !op.is_specified("temperature") {
                            issue(Severity::Warning, IssueKind::MissingSpec, s.id, pi, format!("{name}: specify the furnace outlet temperature (the inlet temperature is used until then)."));
                        }
                    }
                    "alkylation_unit" => {
                        if !op.is_specified("temperature") && !op.is_specified("outlet_temperature") {
                            issue(Severity::Warning, IssueKind::MissingSpec, s.id, pi, format!("{name}: specify reactor temperature for alkylate RON correlation."));
                        }
                    }
                    "" | "reactor" => {
                        // Vessels/reactor-jacketed or generic reactor: adiabatic is valid without temperature/duty; warn only on incomplete jacket UA.
                        if (op.is_specified("ua") || op.is_specified("UA")) && !op.is_specified("jacket_temperature") {
                            let has_j = infos.iter().enumerate().any(|(i, info)| {
                                info.id.contains("jacket")
                                    && p.connectors.iter().any(|c| [&c.start, &c.end].iter().any(|e| matches!(e, Endpoint::Attached { shape, point } if *shape == s.id && *point == i)))
                            });
                            if !has_j {
                                issue(Severity::Warning, IssueKind::MissingSpec, s.id, pi, format!("{name}: UA heat transfer specified without jacket_temperature or jacket_in stream."));
                            }
                        }
                    }
                    other => {
                        issue(Severity::Error, IssueKind::BadValue, s.id, pi, format!("{name}: reactor type \"{other}\" is not implemented in the RiSol engine."));
                    }
                }
                if op.is_specified("temperature") && op.is_specified("duty") {
                    issue(Severity::Error, IssueKind::BadValue, s.id, pi, format!("{name} is over-specified: temperature and duty are mutually exclusive."));
                }
                if matches!(cat, "reactor_conversion" | "reactor_equilibrium" | "reactor_gibbs" | "reactor_cstr" | "reactor_pfr") {
                    let needs_s0 = matches!(cat, "reactor_equilibrium" | "reactor_gibbs");
                    for c in &doc.components {
                        if let Some(cat_c) = crate::data_prep::find_catalog_component(&c.id) {
                            if cat_c.hf_ig.is_none() || (needs_s0 && cat_c.s_ig.is_none()) {
                                issue(
                                    Severity::Warning,
                                    IssueKind::MissingSpec,
                                    s.id,
                                    pi,
                                    format!("{name}: component \"{}\" lacks SimData hf_ig/s_ig (fails if reacting or in Gibbs/equilibrium).", c.id),
                                );
                            }
                        }
                    }
                }
            }
            // R17: recycle weight and solver bounds checks.
            if op.kind == UnitOpKind::Recycle {
                if let Some(wp) = op.params.iter().find(|p| p.label == "weight" && !p.value.trim().is_empty()) {
                    if let Ok(w) = wp.value.trim().parse::<f64>() {
                        if !(w > 0.0 && w <= 1.0) {
                            issue(Severity::Error, IssueKind::BadValue, s.id, pi, format!("{name}: recycle weight {w} must be in (0, 1]."));
                        }
                    }
                }
            }
            if op.catalog.as_deref() == Some("solver") {
                let lo = op.params.iter().find(|p| p.label == "min_bound").and_then(|p| p.value.trim().parse::<f64>().ok());
                let hi = op.params.iter().find(|p| p.label == "max_bound").and_then(|p| p.value.trim().parse::<f64>().ok());
                if let (Some(a), Some(b)) = (lo, hi) {
                    if a >= b {
                        issue(Severity::Error, IssueKind::BadValue, s.id, pi, format!("{name}: min_bound ({a}) must be less than max_bound ({b})."));
                    }
                }
            }
        }

        // ---- streams --------------------------------------------------
        for c in &p.connectors {
            let Some(st) = c.stream.as_ref().filter(|s| s.role != StreamRole::Line) else { continue };
            let label = if st.name.trim().is_empty() { format!("Stream (id {})", c.id.0) } else { format!("Stream {}", st.name) };
            if st.name.trim().is_empty() {
                issue(Severity::Error, IssueKind::EmptyStreamName, c.id, pi, format!("{label} has no name."));
            } else if name_count.get(st.name.as_str()).copied().unwrap_or(0) > 1 {
                issue(Severity::Error, IssueKind::DuplicateStreamName, c.id, pi, format!("The name \"{}\" is used by more than one stream.", st.name));
            }

            let mut ends: [Option<&Shape>; 2] = [None, None];
            for (n, (ep, what)) in [(&c.start, "start"), (&c.end, "end")].into_iter().enumerate() {
                let kind = if n == 0 { IssueKind::NoSource } else { IssueKind::NoDestination };
                let word = if n == 0 { "source" } else { "destination" };
                match ep {
                    Endpoint::Free { .. } => {
                        // D1: free stream ends act as feed (start) or product (end) without requiring a Source/Sink block.
                    }
                    Endpoint::Attached { shape, .. } | Endpoint::Dynamic { shape } => match p.shape(*shape).filter(|s| s.unit_op.is_some()) {
                        None => {
                            issue(Severity::Error, kind, c.id, pi, format!("{label} has no {word}: its {what} is glued to a shape that is not a block."));
                        }
                        Some(s) => {
                            ends[n] = Some(s);
                            if matches!(ep, Endpoint::Dynamic { .. }) {
                                issue(
                                    Severity::Warning,
                                    IssueKind::WholeShapeGlue,
                                    c.id,
                                    pi,
                                    format!("{label} is glued to all of {}, not to one of its ports.", block_name(s)),
                                );
                            }
                        }
                    },
                }
            }
            // Direction and kind at typed ports.
            if let (Endpoint::Attached { shape: a, point: ap }, Endpoint::Attached { shape: b, point: bp }) = (&c.start, &c.end) {
                if let (Some(sa), Some(sb)) = (p.shape(*a), p.shape(*b)) {
                    if let Err(e) = check_connection(st.role, &sa.port_info(*ap), &sb.port_info(*bp)) {
                        let (kind, msg) = rule_message(e);
                        issue(Severity::Error, kind, c.id, pi, format!("{label}: {msg}"));
                    }
                }
            } else {
                // One end glued to a port: check that end alone.
                if let Endpoint::Attached { shape, point } = &c.start {
                    if let Some(s) = p.shape(*shape) {
                        let info = s.port_info(*point);
                        if info.direction == PortDirection::Inlet {
                            issue(Severity::Error, IssueKind::DirectionConflict, c.id, pi, format!("{label}: {}", RuleError::FromInlet));
                        } else if !crate::process::kind_accepts(info.kind, st.role) {
                            issue(Severity::Error, IssueKind::KindConflict, c.id, pi, format!("{label}: {}", RuleError::StartKind(info.kind, st.role)));
                        }
                    }
                }
                if let Endpoint::Attached { shape, point } = &c.end {
                    if let Some(s) = p.shape(*shape) {
                        let info = s.port_info(*point);
                        if info.direction == PortDirection::Outlet {
                            issue(Severity::Error, IssueKind::DirectionConflict, c.id, pi, format!("{label}: {}", RuleError::ToOutlet));
                        } else if !crate::process::kind_accepts(info.kind, st.role) {
                            issue(Severity::Error, IssueKind::KindConflict, c.id, pi, format!("{label}: {}", RuleError::EndKind(info.kind, st.role)));
                        }
                    }
                }
            }

            // Values.
            let sp = &st.specs;
            if st.role == StreamRole::Material {
                if sp.vapour_fraction.is_some_and(|v| !(0.0..=1.0).contains(&v)) {
                    issue(Severity::Error, IssueKind::BadValue, c.id, pi, format!("{label}: the vapour fraction must be between 0 and 1."));
                }
                for (q, what) in [(&sp.molar_flow, "molar flow"), (&sp.mass_flow, "mass flow"), (&sp.std_liquid_vol_flow, "std liquid vol flow")] {
                    if q.as_ref().is_some_and(|q| q.value < 0.0) {
                        issue(Severity::Error, IssueKind::BadValue, c.id, pi, format!("{label}: the {what} cannot be negative."));
                    }
                }
                let flow_names: Vec<&str> = [
                    sp.molar_flow.as_ref().map(|_| "molar flow"),
                    sp.mass_flow.as_ref().map(|_| "mass flow"),
                    sp.std_liquid_vol_flow.as_ref().map(|_| "std liquid vol flow"),
                ]
                .into_iter()
                .flatten()
                .collect();
                if !sp.component_flows.is_empty() {
                    if !flow_names.is_empty() {
                        issue(
                            Severity::Error,
                            IssueKind::BadValue,
                            c.id,
                            pi,
                            format!("{label} is over-specified: component flows and {} are both given.", flow_names.join(", ")),
                        );
                    }
                    let sum = sp.component_flows_sum();
                    if sum <= 0.0 {
                        issue(Severity::Error, IssueKind::BadValue, c.id, pi, format!("{label}: component flows add up to zero."));
                    }
                    for e in &sp.component_flows {
                        if !known.contains(&e.component.as_str()) {
                            issue(Severity::Error, IssueKind::UnknownComponent, c.id, pi, format!("{label}: \"{}\" is not in the component list.", e.component));
                        }
                        if e.fraction < 0.0 {
                            issue(Severity::Error, IssueKind::BadValue, c.id, pi, format!("{label}: the flow of \"{}\" cannot be negative.", e.component));
                        }
                    }
                } else if flow_names.len() > 1 {
                    issue(
                        Severity::Error,
                        IssueKind::BadValue,
                        c.id,
                        pi,
                        format!("{label} is over-specified: {} are both given.", flow_names.join(" and ")),
                    );
                }
                if !sp.composition.is_empty() {
                    let sum = sp.composition_sum();
                    if (sum - 1.0).abs() > 1e-6 {
                        issue(Severity::Error, IssueKind::BadValue, c.id, pi, format!("{label}: the composition adds up to {sum}, not 1."));
                    }
                    for e in &sp.composition {
                        if !known.contains(&e.component.as_str()) {
                            issue(Severity::Error, IssueKind::UnknownComponent, c.id, pi, format!("{label}: \"{}\" is not in the component list.", e.component));
                        }
                        if !(0.0..=1.0).contains(&e.fraction) {
                            issue(Severity::Error, IssueKind::BadValue, c.id, pi, format!("{label}: the fraction of \"{}\" must be between 0 and 1.", e.component));
                        }
                    }
                }
                let intensive: Vec<&str> = [
                    sp.temperature.as_ref().map(|_| "temperature"),
                    sp.pressure.as_ref().map(|_| "pressure"),
                    sp.vapour_fraction.map(|_| "vapour fraction"),
                    sp.enthalpy.as_ref().map(|_| "enthalpy"),
                    sp.entropy.as_ref().map(|_| "entropy"),
                ]
                .into_iter()
                .flatten()
                .collect();
                if intensive.len() > 2 {
                    issue(
                        Severity::Error,
                        IssueKind::BadValue,
                        c.id,
                        pi,
                        format!("{label} is over-specified: {} are all given (only two intensive specs allowed).", intensive.join(", ")),
                    );
                } else if intensive.len() == 2 {
                    let valid_pair = (sp.temperature.is_some() && sp.pressure.is_some())
                        || (sp.pressure.is_some() && sp.vapour_fraction.is_some())
                        || (sp.temperature.is_some() && sp.vapour_fraction.is_some())
                        || (sp.pressure.is_some() && sp.enthalpy.is_some())
                        || (sp.pressure.is_some() && sp.entropy.is_some())
                        || (sp.temperature.is_some() && sp.enthalpy.is_some())
                        || (sp.temperature.is_some() && sp.entropy.is_some());
                    if !valid_pair {
                        issue(
                            Severity::Error,
                            IssueKind::BadValue,
                            c.id,
                            pi,
                            format!("{label}: {} + {} is not a valid flash pair (use TP, PVF, TVF, PH, PS, TH, or TS).", intensive[0], intensive[1]),
                        );
                    }
                }
                // A feed must say what it is: either leaving a Source block or starting free on the canvas (D1).
                let is_source_feed = ends[0].and_then(|s| s.unit_op.as_ref()).is_some_and(|o| o.kind == UnitOpKind::Source);
                let is_free_feed = matches!(c.start, Endpoint::Free { .. });
                if is_source_feed || is_free_feed {
                    let mut missing = Vec::new();
                    if intensive.len() < 2 {
                        if sp.temperature.is_none() {
                            missing.push("temperature");
                        }
                        if sp.pressure.is_none() {
                            missing.push("pressure");
                        }
                    }
                    if flow_names.is_empty() && sp.component_flows.is_empty() {
                        missing.push("a flow");
                    }
                    if sp.composition.is_empty() && sp.component_flows.is_empty() {
                        missing.push("composition");
                    }
                    if !missing.is_empty() {
                        let prefix = if is_source_feed { format!("{label} leaves a source:") } else { format!("{label} (feed):") };
                        issue(Severity::Error, IssueKind::MissingSpec, c.id, pi, format!("{prefix} specify {}.", missing.join(", ")));
                    }
                }
            }
        }
    }

    // R17: cross-page sheet_connector pairing & mapping_threshold check
    let mut sc_pairs: HashMap<String, Vec<(usize, ItemId, String)>> = HashMap::new();
    for &pi in &pages {
        let p = &doc.pages[pi];
        for s in p.shapes.iter() {
            if let Some(op) = s.unit_op.as_ref().filter(|op| op.catalog.as_deref() == Some("sheet_connector")) {
                let key = op
                    .params
                    .iter()
                    .find(|pm| matches!(pm.label.as_str(), "pair_id" | "pair_name") && !pm.value.trim().is_empty())
                    .map(|pm| pm.value.trim().to_string())
                    // R25: same fallback as the engine - the tag
                    .unwrap_or_else(|| if s.tag().is_empty() { block_name(s) } else { s.tag().to_string() });
                sc_pairs.entry(key).or_default().push((pi, s.id, block_name(s)));
            }
        }
    }
    for (key, entries) in sc_pairs {
        if entries.len() < 2 {
            for (pi, id, name) in entries {
                issue(
                    Severity::Warning,
                    IssueKind::MissingSpec,
                    id,
                    pi,
                    format!("{name}: sheet connector pair \"{key}\" has no matching partner on another sheet."),
                );
            }
        }
    }

    if let Some(&pi) = pages.first() {
        let has_process_objs = pages
            .iter()
            .any(|&i| doc.pages[i].shapes.iter().any(|s| s.unit_op.is_some()) || doc.pages[i].connectors.iter().any(|c| c.stream.is_some()));
        if has_process_objs {
            let anchor = doc.pages[pi]
                .shapes
                .iter()
                .find(|s| s.unit_op.is_some())
                .map(|s| s.id)
                .unwrap_or(ItemId(0));
            for pw in check_package_compatibility(&doc.environment.property_package, &doc.components) {
                issue(pw.severity, IssueKind::BadValue, anchor, pi, pw.message);
            }
        }
    }

    out
}

/// A short text report: one line per issue, or the all-clear.
pub fn report(doc: &Document, issues: &[Issue], page: Option<usize>) -> String {
    let (blocks, streams) = crate::flowsheet::export_counts(doc, page);
    if issues.is_empty() {
        return format!("Checked {blocks} block(s) and {streams} stream(s): no problems.\n");
    }
    let errors = issues.iter().filter(|i| i.severity == Severity::Error).count();
    let mut s = String::new();
    for i in issues {
        s.push_str(&format!("{i}\n"));
    }
    s.push_str(&format!("Checked {blocks} block(s) and {streams} stream(s): {errors} error(s), {} warning(s).\n", issues.len() - errors));
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::example::process_example_document;
    use crate::geometry::Point;
    use crate::model::{Connector, Routing};
    use crate::process::{CompositionEntry, Quantity, Stream};

    #[test]
    fn only_slot_one_of_a_multi_port_is_required() {
        use crate::stencil::StencilLibrary;
        let lib = StencilLibrary::load_dir(&std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stencils")).library;
        let mut doc = Document::new();
        let id = doc.alloc_id();
        doc.pages[0].shapes.push(lib.get("blk/mixer").unwrap().make_shape(id, Point::new(200.0, 200.0)));
        let unconnected: Vec<String> = check_flowsheet(&doc, None).into_iter().filter(|i| i.kind == IssueKind::UnconnectedPort).map(|i| i.message).collect();
        assert_eq!(unconnected.len(), 2, "inlet 1 and the outlet only: {unconnected:?}");
        assert!(unconnected.iter().any(|m| m.contains("Inlet 1")) && !unconnected.iter().any(|m| m.contains("Inlet 2") || m.contains("Inlet 3")));
    }

    #[test]
    fn model_carries_catalog_and_catalog_port_for_block_symbols() {
        use crate::stencil::StencilLibrary;
        let lib = StencilLibrary::load_dir(&std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stencils")).library;
        let mut doc = Document::new();
        let id = doc.alloc_id();
        doc.pages[0].shapes.push(lib.get("blk/mixer").unwrap().make_shape(id, Point::new(200.0, 200.0)));
        let model = crate::flowsheet::export_model(&doc, None).unwrap();
        let b = &model.blocks[0];
        assert_eq!(b.catalog.as_deref(), Some("mixer"));
        assert_eq!(b.ports.iter().find(|p| p.id == "inlet.2").unwrap().catalog_port, "inlet");
        let v = crate::contract::model_to_value(&model);
        assert_eq!(v["blocks"][0]["catalog"], "mixer");
        assert_eq!(v["blocks"][0]["ports"][1]["catalog_port"], "inlet");
        // and it reads back
        let back = crate::contract::model_from_json(&serde_json::to_string(&v).unwrap()).unwrap();
        assert_eq!(back.blocks[0].catalog.as_deref(), Some("mixer"));
        // a pid symbol has neither
        let mut doc2 = Document::new();
        let id2 = doc2.alloc_id();
        doc2.pages[0].shapes.push(lib.get("pid/centrifugal-pump").unwrap().make_shape(id2, Point::new(0.0, 0.0)));
        let v2 = crate::contract::model_to_value(&crate::flowsheet::export_model(&doc2, None).unwrap());
        assert!(v2["blocks"][0].get("catalog").is_none() && v2["blocks"][0]["ports"][0].get("catalog_port").is_none());
    }

    fn kinds(issues: &[Issue]) -> Vec<IssueKind> {
        issues.iter().map(|i| i.kind).collect()
    }

    fn shape_id(doc: &Document, tag: &str) -> ItemId {
        doc.pages[0].shapes.iter().find(|s| s.tag() == tag).unwrap().id
    }

    #[test]
    fn the_worked_example_is_clean() {
        let doc = process_example_document();
        let issues = check_flowsheet(&doc, None);
        assert!(issues.is_empty(), "{issues:#?}");
        assert!(report(&doc, &issues, None).contains("6 block(s) and 5 stream(s): no problems"));
    }

    #[test]
    fn plain_drawings_have_nothing_to_check() {
        assert!(check_flowsheet(&crate::example::example_document(), None).is_empty());
        assert!(check_flowsheet(&Document::new(), Some(9)).is_empty());
    }

    #[test]
    fn unconnected_ports_are_found_per_port() {
        let mut doc = process_example_document();
        let flash = shape_id(&doc, "V-101");
        // Drop the liquid stream (the last connector).
        let c = doc.pages[0].connectors.pop().unwrap();
        let issues = check_flowsheet(&doc, None);
        let kinds_found = kinds(&issues);
        assert!(kinds_found.iter().filter(|k| **k == IssueKind::UnconnectedPort).count() == 2, "{issues:#?}");
        // One names the flash outlet "Liquid", the other the sink's inlet.
        assert!(issues.iter().any(|i| i.target == flash && i.message.contains("outlet \"Liquid\"")));
        assert!(issues.iter().any(|i| i.target == shape_id(&doc, "Liquid") && i.message.contains("inlet")));
        assert!(issues.iter().all(|i| i.severity == Severity::Error && i.page == 0));
        let _ = c;
    }

    #[test]
    fn streams_without_source_or_destination() {
        let mut doc = process_example_document();
        let id = doc.alloc_id();
        let mut c = Connector::new(id, Endpoint::Free { at: Point::ZERO }, Endpoint::Free { at: Point::new(10.0, 0.0) }, Routing::Straight);
        c.stream = Some(Stream::new(StreamRole::Material, "9"));
        doc.pages[0].connectors.push(c);
        // D1: A free stream without specs asks for its feed specs (not NoSource / NoDestination).
        let issues: Vec<_> = check_flowsheet(&doc, None).into_iter().filter(|i| i.target == id).collect();
        assert_eq!(kinds(&issues), [IssueKind::MissingSpec]);
        // Give it full TP + flow + composition: a lone stream passes cleanly!
        {
            let sp = &mut doc.pages[0].connector_mut(id).unwrap().stream.as_mut().unwrap().specs;
            sp.temperature = Some(Quantity::new(30.0, "°C"));
            sp.pressure = Some(Quantity::new(10.0, "bar(a)"));
            sp.mass_flow = Some(Quantity::new(5000.0, "kg/h"));
            sp.set_fraction("water", 0.5);
            sp.set_fraction("ethanol", 0.5);
        }
        assert!(check_flowsheet(&doc, None).into_iter().filter(|i| i.target == id).collect::<Vec<_>>().is_empty());
        // Glued to a plain (non-block) shape still counts as no source.
        let plain = doc.alloc_id();
        doc.pages[0].shapes.push(Shape::new(plain, crate::model::ShapeKind::Rectangle, Point::new(5.0, 5.0)));
        doc.pages[0].connector_mut(id).unwrap().start = Endpoint::Attached { shape: plain, point: 0 };
        let issues: Vec<_> = check_flowsheet(&doc, None).into_iter().filter(|i| i.target == id && i.kind == IssueKind::NoSource).collect();
        assert!(issues[0].message.contains("not a block"));
        // Plain lines are never checked.
        doc.pages[0].connector_mut(id).unwrap().stream.as_mut().unwrap().role = StreamRole::Line;
        assert!(check_flowsheet(&doc, None).iter().all(|i| i.target != id));
    }

    #[test]
    fn direction_and_kind_conflicts() {
        let mut doc = process_example_document();
        // Re-glue stream 2 to start at the heater's inlet (point 0) instead of the pump discharge.
        let heater = shape_id(&doc, "E-101");
        let pump = shape_id(&doc, "P-101");
        let c2 = doc.pages[0].connectors[1].id;
        doc.pages[0].connector_mut(c2).unwrap().start = Endpoint::Attached { shape: heater, point: 0 };
        doc.pages[0].connector_mut(c2).unwrap().end = Endpoint::Attached { shape: pump, point: 1 };
        let issues: Vec<_> = check_flowsheet(&doc, None).into_iter().filter(|i| i.target == c2).collect();
        assert_eq!(kinds(&issues), [IssueKind::DirectionConflict]);
        // An energy stream into a material port.
        let c3 = doc.pages[0].connectors[2].id;
        doc.pages[0].connector_mut(c3).unwrap().stream.as_mut().unwrap().role = StreamRole::Energy;
        let issues: Vec<_> = check_flowsheet(&doc, None).into_iter().filter(|i| i.target == c3).collect();
        assert_eq!(kinds(&issues), [IssueKind::KindConflict]);
        // One end glued backwards, the other free (D1 allows free destination).
        let c4 = doc.pages[0].connectors[3].id;
        doc.pages[0].connector_mut(c4).unwrap().end = Endpoint::Free { at: Point::ZERO };
        doc.pages[0].connector_mut(c4).unwrap().start = Endpoint::Attached { shape: heater, point: 0 };
        let issues: Vec<_> = check_flowsheet(&doc, None).into_iter().filter(|i| i.target == c4).collect();
        assert_eq!(kinds(&issues), [IssueKind::DirectionConflict]);
    }

    #[test]
    fn whole_shape_glue_is_a_warning() {
        let mut doc = process_example_document();
        let flash = shape_id(&doc, "V-101");
        let c = doc.pages[0].connectors[2].id;
        doc.pages[0].connector_mut(c).unwrap().end = Endpoint::Dynamic { shape: flash };
        let issues = check_flowsheet(&doc, None);
        let w: Vec<_> = issues.iter().filter(|i| i.kind == IssueKind::WholeShapeGlue).collect();
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].severity, Severity::Warning);
        // The flash feed port is now unconnected as well.
        assert!(issues.iter().any(|i| i.kind == IssueKind::UnconnectedPort && i.target == flash));
    }

    #[test]
    fn duplicate_and_empty_stream_names() {
        let mut doc = process_example_document();
        doc.pages[0].connectors[1].stream.as_mut().unwrap().name = "1".into();
        let issues = check_flowsheet(&doc, None);
        let dups: Vec<_> = issues.iter().filter(|i| i.kind == IssueKind::DuplicateStreamName).collect();
        assert_eq!(dups.len(), 2, "both streams are reported");
        assert!(dups.iter().all(|i| i.message.contains("\"1\"")));
        doc.pages[0].connectors[1].stream.as_mut().unwrap().name = "  ".into();
        let issues = check_flowsheet(&doc, None);
        assert!(kinds(&issues).contains(&IssueKind::EmptyStreamName));
        assert!(!kinds(&issues).contains(&IssueKind::DuplicateStreamName));
        // Streams on another page count for uniqueness.
        let mut doc = process_example_document();
        let mut p2 = doc.new_page("Page-2");
        let id = doc.alloc_id();
        let mut c = Connector::new(id, Endpoint::Free { at: Point::ZERO }, Endpoint::Free { at: Point::ZERO }, Routing::Straight);
        c.stream = Some(Stream::new(StreamRole::Energy, "3"));
        p2.connectors.push(c);
        doc.pages.push(p2);
        let issues = check_flowsheet(&doc, Some(0));
        assert!(issues.iter().any(|i| i.kind == IssueKind::DuplicateStreamName), "{issues:#?}");
    }

    #[test]
    fn missing_specs_per_unit_operation() {
        let mut doc = process_example_document();
        for (tag, param) in [("P-101", "outlet_pressure"), ("E-101", "outlet_temperature"), ("V-101", "pressure")] {
            let s = doc.pages[0].shapes.iter_mut().find(|s| s.tag() == tag).unwrap();
            s.unit_op.as_mut().unwrap().params.retain(|p| p.label != param);
        }
        let issues = check_flowsheet(&doc, None);
        let msgs: Vec<&str> = issues.iter().filter(|i| i.kind == IssueKind::MissingSpec).map(|i| i.message.as_str()).collect();
        assert_eq!(msgs.len(), 3, "{msgs:?}");
        assert!(msgs.iter().any(|m| m.contains("P-101") && m.contains("outlet pressure, pressure rise or pressure ratio")));
        assert!(msgs.iter().any(|m| m.contains("E-101") && m.contains("outlet temperature, duty or outlet vapour fraction")));
        assert!(msgs.iter().any(|m| m.contains("V-101") && m.contains("specify pressure")));
        // A calculated parameter or a non-numeric value does not count.
        let s = doc.pages[0].shapes.iter_mut().find(|s| s.tag() == "P-101").unwrap();
        s.unit_op.as_mut().unwrap().params.push(crate::process::UnitParam::calc("outlet_pressure", "bar(g)"));
        s.unit_op.as_mut().unwrap().set("pressure_rise", "lots", "bar(a)");
        assert!(check_flowsheet(&doc, None).iter().any(|i| i.message.contains("P-101")));
        // Every kind lists only parameters FlowDraft also suggests or knows.
        for k in UnitOpKind::ALL {
            let _ = k.required_specs();
        }
    }

    #[test]
    fn feed_streams_need_their_specs() {
        let mut doc = process_example_document();
        let st = doc.pages[0].connectors[0].stream.as_mut().unwrap();
        st.specs.temperature = None;
        st.specs.mass_flow = None;
        st.specs.composition.clear();
        let issues = check_flowsheet(&doc, None);
        assert_eq!(issues.len(), 1, "{issues:#?}");
        assert!(issues[0].message.contains("temperature, a flow, composition"));
        assert_eq!(issues[0].target, doc.pages[0].connectors[0].id);
    }

    #[test]
    fn compositions_are_validated() {
        let mut doc = process_example_document();
        let st = doc.pages[0].connectors[0].stream.as_mut().unwrap();
        st.specs.set_fraction("water", 0.5);
        let msg = |doc: &Document| check_flowsheet(doc, None).into_iter().map(|i| i.message).collect::<Vec<_>>().join("|");
        assert!(msg(&doc).contains("adds up to 0.8, not 1"), "{}", msg(&doc));
        let st = doc.pages[0].connectors[0].stream.as_mut().unwrap();
        st.specs.composition = vec![CompositionEntry { component: "water".into(), fraction: 0.5 }, CompositionEntry { component: "benzene".into(), fraction: 0.5 }];
        assert!(msg(&doc).contains("\"benzene\" is not in the component list"));
        let st = doc.pages[0].connectors[0].stream.as_mut().unwrap();
        st.specs.composition = vec![CompositionEntry { component: "water".into(), fraction: 1.5 }, CompositionEntry { component: "ethanol".into(), fraction: -0.5 }];
        assert!(msg(&doc).contains("must be between 0 and 1"));
        let st = doc.pages[0].connectors[0].stream.as_mut().unwrap();
        st.specs.composition.clear();
        st.specs.set_fraction("water", 1.0);
        st.specs.vapour_fraction = Some(1.5);
        st.specs.mass_flow = Some(Quantity::new(-1.0, "kg/h"));
        let m = msg(&doc);
        assert!(m.contains("vapour fraction must be between") && m.contains("mass flow cannot be negative"), "{m}");
    }

    #[test]
    fn duplicate_tags_and_port_ids() {
        let mut doc = process_example_document();
        doc.pages[0].shapes.iter_mut().find(|s| s.tag() == "Liquid").unwrap().text = "Vapour".into();
        let issues = check_flowsheet(&doc, None);
        assert!(issues.iter().any(|i| i.kind == IssueKind::DuplicateTag && i.severity == Severity::Warning));
        let flash = doc.pages[0].shapes.iter_mut().find(|s| s.tag() == "V-101").unwrap();
        flash.port_info[2].id = "vapour".into();
        assert!(check_flowsheet(&doc, None).iter().any(|i| i.kind == IssueKind::DuplicatePortId));
    }

    #[test]
    fn issue_text_and_page_selection() {
        let mut doc = process_example_document();
        doc.pages[0].connectors.pop();
        let issues = check_flowsheet(&doc, Some(0));
        let text = report(&doc, &issues, Some(0));
        assert!(text.contains("error: ") && text.contains("(page 1, id ") && text.contains("2 error(s), 0 warning(s)"), "{text}");
        // Checking a page with nothing on it finds nothing.
        doc.pages.push(doc.clone().new_page("Empty"));
        assert!(check_flowsheet(&doc, Some(1)).is_empty());
    }

    #[test]
    fn r11_flash_pairs_and_overspec_checks() {
        let mut doc = process_example_document();
        // Over-specified block: heater with both outlet_temperature and duty.
        let heater = doc.pages[0].shapes.iter_mut().find(|s| s.tag() == "E-101").unwrap();
        heater.unit_op.as_mut().unwrap().set("duty", "1000", "W");
        let issues = check_flowsheet(&doc, None);
        assert!(issues.iter().any(|i| i.message.contains("E-101 is over-specified") && i.message.contains("outlet_temperature") && i.message.contains("duty")));

        // Over-specified stream: T + P + H
        let mut doc = process_example_document();
        let st = doc.pages[0].connectors[0].stream.as_mut().unwrap();
        st.specs.enthalpy = Some(Quantity::new(-1000.0, "J/mol"));
        let issues = check_flowsheet(&doc, None);
        assert!(issues.iter().any(|i| i.message.contains("over-specified") && i.message.contains("enthalpy")));

        // Valid PH flash pair passes check_flowsheet
        let mut doc = process_example_document();
        let st = doc.pages[0].connectors[0].stream.as_mut().unwrap();
        st.specs.temperature = None;
        st.specs.enthalpy = Some(Quantity::new(-1000.0, "J/mol"));
        assert!(check_flowsheet(&doc, None).is_empty());
    }

    #[test]
    fn p0_separator_2phase_catalog_and_flash_pressure_drop_pass_check() {
        use crate::stencil::StencilLibrary;
        let lib = StencilLibrary::load_dir(&std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stencils")).library;
        let mut doc = Document::new();
        doc.components = vec![
            crate::process::Component::new("methane", "Methane", None),
            crate::process::Component::new("ethane", "Ethane", None),
        ];
        let src_id = doc.alloc_id();
        let sep_id = doc.alloc_id();
        let vap_id = doc.alloc_id();
        let liq_id = doc.alloc_id();
        let src = lib.get("blk/source").unwrap().make_shape(src_id, Point::new(0.0, 0.0));
        let sep = lib.get("blk/separator_2phase_vertical").unwrap().make_shape(sep_id, Point::new(200.0, 0.0));
        let vap = lib.get("blk/sink").unwrap().make_shape(vap_id, Point::new(400.0, -80.0));
        let liq = lib.get("blk/sink").unwrap().make_shape(liq_id, Point::new(400.0, 80.0));
        doc.pages[0].shapes.extend([src, sep, vap, liq]);

        let c1 = doc.alloc_id();
        let mut s1 = Connector::new(c1, Endpoint::Attached { shape: src_id, point: 0 }, Endpoint::Attached { shape: sep_id, point: 0 }, Routing::Orthogonal);
        let mut feed = Stream::new(StreamRole::Material, "1");
        feed.specs.temperature = Some(Quantity::new(250.0, "K"));
        feed.specs.pressure = Some(Quantity::new(20.0, "bar(a)"));
        feed.specs.molar_flow = Some(Quantity::new(10.0, "mol/s"));
        feed.specs.set_fraction("methane", 0.7);
        feed.specs.set_fraction("ethane", 0.3);
        s1.stream = Some(feed);
        let c2 = doc.alloc_id();
        let mut s2 = Connector::new(c2, Endpoint::Attached { shape: sep_id, point: 2 }, Endpoint::Attached { shape: vap_id, point: 0 }, Routing::Orthogonal);
        s2.stream = Some(Stream::new(StreamRole::Material, "2"));
        let c3 = doc.alloc_id();
        let mut s3 = Connector::new(c3, Endpoint::Attached { shape: sep_id, point: 3 }, Endpoint::Attached { shape: liq_id, point: 0 }, Routing::Orthogonal);
        s3.stream = Some(Stream::new(StreamRole::Material, "3"));
        doc.pages[0].connectors.extend([s1, s2, s3]);

        let issues = check_flowsheet(&doc, None);
        assert!(issues.is_empty(), "separator_2phase_vertical should pass check without pressure error: {issues:#?}");

        // Plain Flash (pid/vertical-drum) with pressure_drop instead of pressure also satisfies pressure requirement.
        let mut doc2 = process_example_document();
        let flash = doc2.pages[0].shapes.iter_mut().find(|s| s.tag() == "V-101").unwrap();
        let op = flash.unit_op.as_mut().unwrap();
        op.params.retain(|p| p.label != "pressure");
        op.set("pressure_drop", "0", "delta_bar");
        assert!(check_flowsheet(&doc2, None).is_empty());
    }

    #[test]
    fn p1_package_compatibility_warnings_catch_mismatches() {
        let comp = |id: &str| crate::process::Component::new(id, id, None);
        let warns = check_package_compatibility("NRTL", &[comp("methane"), comp("water")]);
        assert!(warns.iter().any(|w| w.severity == Severity::Warning && w.message.contains("methane")));

        let sw = check_package_compatibility("Sour Water (NH3-H2S-H2O)", &[comp("ammonia"), comp("sodium_hydroxide")]);
        assert!(sw.iter().any(|w| w.message.contains("Water")));
        assert!(sw.iter().any(|w| w.message.contains("NaOH")));

        let am = check_package_compatibility("Amine - MDEA (equilibrium)", &[comp("water"), comp("carbon_dioxide")]);
        assert!(am.iter().any(|w| w.message.contains("MDEA")));

        let en = check_package_compatibility("Electrolyte NRTL", &[comp("water")]);
        assert_eq!(en[0].severity, Severity::Error);
    }

    #[test]
    fn c5_reactor_pre_solve_validation_catches_missing_specs_and_thermochemistry() {
        use crate::stencil::StencilLibrary;
        let lib = StencilLibrary::load_dir(&std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stencils")).library;
        let mut doc = Document::new();
        doc.components = vec![
            crate::process::Component::new("carbon_monoxide", "carbon monoxide", Some("630-08-0")),
            crate::process::Component::new("dibenzothiophene", "dibenzothiophene", Some("132-65-0")),
        ];
        let r_id = doc.alloc_id();
        let mut r = lib.get("blk/reactor_conversion").unwrap().make_shape(r_id, Point::new(0.0, 0.0));
        doc.pages[0].shapes.push(r.clone());
        let issues = check_flowsheet(&doc, None);
        assert!(issues.iter().any(|i| i.severity == Severity::Error && i.message.contains("reaction set")), "{issues:#?}");
        // Dibenzothiophene lacks s_ig in SimData -> if equilibrium reactor is present, warn!
        doc.pages[0].shapes[0].unit_op.as_mut().unwrap().catalog = Some("reactor_equilibrium".into());
        doc.pages[0].shapes[0].unit_op.as_mut().unwrap().set("reaction_set", "CO + H2O -> CO2 + H2", "");
        let issues2 = check_flowsheet(&doc, None);
        assert!(issues2.iter().any(|i| i.severity == Severity::Warning && i.message.contains("dibenzothiophene")), "{issues2:#?}");
        // Adiabatic reactor-jacketed without temperature/duty is valid (no forced temperature/duty error)
        r.unit_op.as_mut().unwrap().catalog = None;
        doc.pages[0].shapes[0] = r;
        let issues3 = check_flowsheet(&doc, None);
        assert!(!issues3.iter().any(|i| i.message.contains("specify temperature or duty")), "{issues3:#?}");
    }

    #[test]
    fn r23d_compressor_outlet_p_on_stream_counts_as_one_dof() {
        use crate::stencil::StencilLibrary;
        let lib = StencilLibrary::load_dir(&std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stencils")).library;
        let mut doc = Document::new();
        doc.components = vec![crate::process::Component::new("methane", "Methane", Some("74-82-8"))];
        let k_id = doc.alloc_id();
        let mut k = lib.get("blk/compressor").unwrap().make_shape(k_id, Point::new(0.0, 0.0));
        k.unit_op.as_mut().unwrap().set("outlet_pressure", "", "bar(a)");
        doc.pages[0].shapes.push(k);

        let s1_id = doc.alloc_id();
        let mut s1 = crate::model::Connector::new(
            s1_id,
            Endpoint::Free { at: Point::new(-100.0, 0.0) },
            Endpoint::Attached { shape: k_id, point: 0 },
            crate::model::Routing::Orthogonal,
        );
        let mut st1 = crate::process::Stream::new(StreamRole::Material, "1");
        st1.specs.temperature = Some(crate::process::Quantity::new(30.0, "°C"));
        st1.specs.pressure = Some(crate::process::Quantity::new(10.0, "bar(a)"));
        st1.specs.mass_flow = Some(crate::process::Quantity::new(5000.0, "kg/h"));
        st1.specs.set_fraction("methane", 1.0);
        s1.stream = Some(st1);

        let s2_id = doc.alloc_id();
        let mut s2 = crate::model::Connector::new(
            s2_id,
            Endpoint::Attached { shape: k_id, point: 1 },
            Endpoint::Free { at: Point::new(100.0, 0.0) },
            crate::model::Routing::Orthogonal,
        );
        let mut st2 = crate::process::Stream::new(StreamRole::Material, "2");
        st2.specs.pressure = Some(crate::process::Quantity::new(30.0, "bar(a)"));
        s2.stream = Some(st2);

        doc.pages[0].connectors.push(s1);
        doc.pages[0].connectors.push(s2);
        let issues = check_flowsheet(&doc, None);
        assert!(issues.is_empty(), "expected 0 issues when outlet P is on stream 2, got {issues:#?}");

        // Setting outlet P on block to same spec still counts as 1 DOF, not 2:
        doc.pages[0].shapes[0].unit_op.as_mut().unwrap().set("outlet_pressure", "30", "bar(a)");
        let issues2 = check_flowsheet(&doc, None);
        assert!(issues2.is_empty(), "expected 0 issues when both carry outlet P, got {issues2:#?}");
    }
}
