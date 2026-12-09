//! The process side of the interface: the Shape Data pane's PROCESS and
//! STREAM sections, the Flowsheet Check pane, the Components and Solver
//! dialogs, and the commands behind the Process tab (check, export model,
//! import results, run a solver).

use super::app::DiagramApp;
use super::commands::{Command, Pane};
use super::panels::remember;
use super::theme::{ACCENT, CAPTION, HAIRLINE};
use eframe::egui::{self, vec2, Color32, Id, RichText, Ui};
use flowdraft::check::{check_flowsheet, Severity};
use flowdraft::contract::{self, Acceleration, Environment, PackageMode, SolverOptions, UnitSetName};
use flowdraft::flowsheet::{self, MessageLevel, ResultStatus, ResultsFile};
use flowdraft::solver_run::{self, run_dir, EngineKind, Scope};
use flowdraft::model::{ItemId, Shape};
use flowdraft::process::{Basis, ColumnSettings, ColumnSpec, Component, PortDirection, PortKind, PortInfo, Quantity, Stream, StreamRole, UnitOp, UnitOpKind, COLUMN_SPEC_KINDS};
use flowdraft::units::{self, Dimension};

/// The Solver settings dialog while it is open: the command and the engine's iteration options, with the number
/// boxes as text so that half-typed numbers survive.
pub struct SolverDraft {
    pub command: String,
    pub options: SolverOptions,
    pub max_iterations: String,
    pub tolerance: String,
    pub timeout: String,
}

impl SolverDraft {
    pub fn new(command: String, options: SolverOptions) -> Self {
        Self { max_iterations: options.max_iterations.to_string(), tolerance: format!("{:e}", options.tolerance), timeout: options.timeout_seconds.to_string(), command, options }
    }

    /// The options as typed, or what is wrong with them.
    pub fn parsed(&self) -> Result<SolverOptions, String> {
        let mut o = self.options.clone();
        o.max_iterations = self.max_iterations.trim().parse().map_err(|_| "Maximum iterations must be a whole number.".to_string())?;
        o.tolerance = self.tolerance.trim().parse().map_err(|_| "Tolerance must be a number, like 1e-6.".to_string())?;
        o.timeout_seconds = self.timeout.trim().parse().map_err(|_| "Timeout must be a number of seconds.".to_string())?;
        match o.check().into_iter().next() {
            Some(e) => Err(e),
            None => Ok(o),
        }
    }
}

/// Which tab is active in the Environment dialog (R12).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EnvTab {
    #[default]
    Package,
    Components,
    BinaryInteractions,
    Options,
    Notes,
    /// R26: oil assay -> pseudo-components.
    Assay,
}

/// R26: the Oil Assay tab while the Environment dialog is open.
#[derive(Clone, Debug)]
pub struct AssayDraft {
    pub name: String,
    /// (volume % distilled, TBP temperature in °C) as typed.
    pub rows: Vec<(String, String)>,
    pub sg: String,
    pub cuts: String,
    pub preview: Option<Result<Vec<flowdraft::assay::Cut>, String>>,
    /// Feed stream (page, connector id) whose composition the cuts' mole fractions fill on OK.
    pub feed: Option<(usize, ItemId)>,
    /// false = from a TBP curve, true = pseudo-components typed by their properties.
    pub by_props: bool,
    pub manual_count: String,
    pub manual: Vec<ManualPseudo>,
    pub manual_msg: Option<Result<String, String>>,
    /// Tc/Pc correlation for both modes (MW by Riazi-Daubert, omega by Kesler-Lee either way).
    pub method: flowdraft::assay::CritMethod,
    /// true = the curve rows are ASTM D86 (converted to TBP point by point; the 100 % row is a TBP end point).
    pub d86: bool,
}

/// R26: one pseudo-component typed by its properties. Text as typed; `est` marks fields filled by "Estimate others".
#[derive(Clone, Debug, Default)]
pub struct ManualPseudo {
    pub name: String,
    /// NBP °C, SG, MW, Tc °C, Pc bar(a), omega.
    pub f: [String; 6],
    pub est: [bool; 6],
}

pub const MANUAL_FIELDS: [(&str, &str); 6] = [("NBP", "\u{b0}C"), ("SG", ""), ("MW", ""), ("Tc", "\u{b0}C"), ("Pc", "bar(a)"), ("\u{3c9}", "")];

impl ManualPseudo {
    fn num(&self, i: usize) -> Result<Option<f64>, String> {
        let t = self.f[i].trim();
        if t.is_empty() {
            return Ok(None);
        }
        let v: f64 = t.parse().map_err(|_| format!("{}: \"{t}\" is not a number", MANUAL_FIELDS[i].0))?;
        Ok(Some(match i {
            0 | 3 => flowdraft::units::convert(v, "\u{b0}C", "K")?,
            4 => flowdraft::units::convert(v, "bar(a)", "Pa")?,
            _ => v,
        }))
    }

    /// Fill the blank fields from the given ones (SimData correlations).
    pub fn estimate_blanks(&mut self, method: flowdraft::assay::CritMethod) -> Result<flowdraft::assay::Estimate, String> {
        // fields filled by an earlier estimate count as blank again
        for i in 0..6 {
            if self.est[i] {
                self.f[i].clear();
                self.est[i] = false;
            }
        }
        let e = flowdraft::assay::estimate_with(method, self.num(0)?, self.num(1)?, self.num(2)?, self.num(3)?, self.num(4)?, self.num(5)?)?;
        let shown = [
            flowdraft::units::convert(e.tb_k, "K", "\u{b0}C")?,
            e.sg,
            e.mw,
            flowdraft::units::convert(e.tc_k, "K", "\u{b0}C")?,
            flowdraft::units::convert(e.pc_pa, "Pa", "bar(a)")?,
            e.omega,
        ];
        let dec = [2usize, 4, 2, 2, 3, 4];
        for i in 0..6 {
            if self.f[i].trim().is_empty() {
                self.f[i] = format!("{:.*}", dec[i], shown[i]);
                self.est[i] = true;
            }
        }
        Ok(e)
    }

    /// The component, once all six values are known.
    pub fn component(&self, index: usize, method: flowdraft::assay::CritMethod) -> Result<flowdraft::process::Component, String> {
        let mut vals = [0.0; 6];
        for (i, v) in vals.iter_mut().enumerate() {
            *v = self.num(i)?.ok_or_else(|| format!("{}: {} is blank - press Estimate others", self.label(index), MANUAL_FIELDS[i].0))?;
        }
        // all six are known here; the estimate only adds the Rackett Z and ideal-gas Cp
        let e = flowdraft::assay::estimate_with(method, Some(vals[0]), Some(vals[1]), Some(vals[2]), Some(vals[3]), Some(vals[4]), Some(vals[5]))?;
        let proxy = flowdraft::assay::nearest_hydrocarbon(flowdraft::data_prep::load_component_catalog(), vals[0]).ok_or("SimData has no hydrocarbon to supply ideal-gas data")?;
        let id = format!("pseudo_{}", flowdraft::assay::id_tag(&self.label(index)));
        let mut c = flowdraft::process::Component::new(&id, &self.label(index), None);
        c.pseudo = Some(flowdraft::process::PseudoProps {
            assay: "(by properties)".into(),
            tb_k: vals[0],
            sg: vals[1],
            mw: vals[2],
            tc_k: vals[3],
            pc_pa: vals[4],
            omega: vals[5],
            proxy: proxy.id.clone(),
            vol_from: 0.0,
            vol_to: 0.0,
            zra: Some(e.zra),
            cp_a: Some(e.cp[0]),
            cp_b: Some(e.cp[1]),
            cp_c: Some(e.cp[2]),
            method: method.key().to_string(),
        });
        Ok(c)
    }

    fn label(&self, index: usize) -> String {
        if self.name.trim().is_empty() { format!("NBP{}", index + 1) } else { self.name.trim().to_string() }
    }
}

/// Split pasted spreadsheet text into rows of cells (lines, then tabs). Decimal commas ("0,85") become points;
/// trailing blank lines are dropped. `None` when the text is a single cell (normal typing / paste).
pub fn split_block_paste(text: &str) -> Option<Vec<Vec<String>>> {
    let t = text.replace("\r\n", "\n").replace('\r', "\n");
    let t = t.trim_end_matches(['\n', ' ']);
    if !t.contains('\n') && !t.contains('\t') {
        return None;
    }
    let cell = |c: &str| {
        let c = c.trim();
        if c.contains(',') && !c.contains('.') && c.matches(',').count() == 1 { c.replace(',', ".") } else { c.replace(',', "") }
    };
    Some(t.split('\n').map(|l| l.split('\t').map(cell).collect()).collect())
}

/// R26d: a block paste (a column copied from a spreadsheet) into one of the grid cells `cells` (id, row, col).
/// Consumes the paste event when the focused cell is one of them, so the text box does not get it, and
/// returns (row, col, rows of cells) to fill down / right from that cell.
pub fn take_block_paste(ctx: &egui::Context, cells: &[(Id, usize, usize)]) -> Option<(usize, usize, Vec<Vec<String>>)> {
    let focus = ctx.memory(|m| m.focused())?;
    let &(_, row, col) = cells.iter().find(|c| c.0 == focus)?;
    let mut got = None;
    ctx.input_mut(|i| {
        i.events.retain(|e| match e {
            egui::Event::Paste(t) if got.is_none() => match split_block_paste(t) {
                Some(b) => {
                    got = Some(b);
                    false
                }
                None => true,
            },
            _ => true,
        })
    });
    got.map(|b| (row, col, b))
}

impl Default for AssayDraft {
    fn default() -> Self {
        // volume points of SimData components/assay/tbp_template.csv
        let rows = flowdraft::data_prep::find_simdata_root()
            .and_then(|r| std::fs::read_to_string(r.join("components/assay/tbp_template.csv")).ok())
            .map(|t| t.lines().skip(1).filter_map(|l| l.split(',').next().map(|v| (v.trim().to_string(), String::new()))).filter(|r| !r.0.is_empty()).collect())
            .unwrap_or_default();
        Self { name: "Crude-1".into(), rows, sg: String::new(), cuts: "8".into(), preview: None, feed: None, by_props: false, manual_count: "3".into(), manual: vec![ManualPseudo::default(); 3], manual_msg: None, method: Default::default(), d86: false }
    }
}

impl AssayDraft {
    /// The assay as typed (temperatures to K through the unit table).
    pub fn assay(&self) -> Result<flowdraft::assay::Assay, String> {
        let mut points = Vec::new();
        for (v, t) in &self.rows {
            if t.trim().is_empty() {
                continue;
            }
            let vol: f64 = v.trim().parse().map_err(|_| format!("\"{v}\" is not a volume %"))?;
            let tc: f64 = t.trim().parse().map_err(|_| format!("\"{t}\" is not a temperature"))?;
            let mut tk = flowdraft::units::convert(tc, "\u{b0}C", "K")?;
            // D86 rows go to TBP; a 100 % row is taken as the TBP end point (the conversion has no 100 % point)
            if self.d86 && vol < 100.0 {
                tk = flowdraft::assay::d86_to_tbp_k(vol, tk)?;
            }
            points.push((vol, tk));
        }
        let sg: f64 = self.sg.trim().parse().map_err(|_| "Give the oil's specific gravity (e.g. 0.85).".to_string())?;
        let cuts: usize = self.cuts.trim().parse().map_err(|_| "The number of cuts must be a whole number.".to_string())?;
        if !(1..=50).contains(&cuts) {
            return Err("Use 1 to 50 cuts.".into());
        }
        Ok(flowdraft::assay::Assay { name: self.name.trim().to_string(), points, sg, cuts, method: self.method })
    }
}

/// The Environment dialog while it is open.
pub struct EnvironmentDraft {
    pub env: Environment,
    pub unit_set: UnitSetName,
    pub freeze_delta: String,
    pub phase_tolerance: String,
    pub tab: EnvTab,
    pub pkg_filter: &'static str,
    pub comp_search: String,
    pub comp_family: &'static str,
    pub components: Vec<Component>,
    pub selected_avail_id: Option<String>,
    /// Component table sort: (column, ascending). Column 0 = Name … 7 = ω; the Selected list's order is its own.
    pub comp_sort: (u8, bool),
    /// The Selected list's last header sort (applied to the list order when clicked).
    pub sel_sort: (u8, bool),
    pub focus_comp_search: bool,
    pub kij_a: String,
    pub kij_b: String,
    pub kij_val: String,
    pub assay: AssayDraft,
    /// Assays to store in the document on OK.
    pub assays: Vec<flowdraft::assay::Assay>,
}

impl EnvironmentDraft {
    pub fn new(env: Environment, unit_set: UnitSetName) -> Self {
        Self {
            freeze_delta: env.options.freeze_out_delta_k.to_string(),
            phase_tolerance: env.options.phase_tolerance_pct.to_string(),
            env,
            unit_set,
            tab: EnvTab::Package,
            pkg_filter: "All",
            comp_search: String::new(),
            comp_family: "All",
            components: Vec::new(),
            selected_avail_id: None,
            comp_sort: (0, true),
            sel_sort: (0, false),
            focus_comp_search: false,
            kij_a: String::new(),
            kij_b: String::new(),
            kij_val: "0.0".into(),
            assay: AssayDraft::default(),
            assays: Vec::new(),
        }
    }

    pub fn with_components(mut self, components: Vec<Component>) -> Self {
        self.components = components;
        self
    }

    /// The environment as typed, or what is wrong with it.
    pub fn parsed(&self) -> Result<Environment, String> {
        let mut e = self.env.clone();
        if e.property_package.trim().is_empty() {
            return Err("Choose or type a property package.".into());
        }
        e.property_package = e.property_package.trim().to_string();
        e.options.freeze_out_delta_k = self.freeze_delta.trim().parse().map_err(|_| "The freeze-out margin must be a number of kelvin.".to_string())?;
        e.options.phase_tolerance_pct = self.phase_tolerance.trim().parse().map_err(|_| "The phase tolerance must be a percentage.".to_string())?;
        if !(e.options.phase_tolerance_pct >= 0.0) {
            return Err("The phase tolerance must not be negative.".into());
        }
        Ok(e)
    }
}

/// Parameters whose values are text strings (reactions, component keys, modes) rather than numbers.
fn is_text_param(p: &flowdraft::process::UnitParam) -> bool {
    matches!(
        p.label.as_str(),
        "reaction_set" | "key_component" | "catalyst" | "mode" | "rate_basis" | "basis" | "acid_system" | "feed_basis"
    ) || (p.unit.is_empty() && p.number().is_none() && !p.value.trim().is_empty())
}

/// One editable reaction entry inside the structured Reaction Set Editor (`C4`).
#[derive(Clone, Debug)]
pub struct ReactionRow {
    pub equation: String,
    pub key_component: String,
    pub conversion: String,
    pub a_factor: String,
    pub ea_j_mol: String,
    pub reversible: bool,
    pub basis: String,
}

impl Default for ReactionRow {
    fn default() -> Self {
        Self {
            equation: "CO + H2O -> CO2 + H2".into(),
            key_component: String::new(),
            conversion: String::new(),
            a_factor: String::new(),
            ea_j_mol: String::new(),
            reversible: false,
            basis: "concentration".into(),
        }
    }
}

/// Modal state for editing a reactor block's `reaction_set` and managing document named sets (`C4` + `M5`).
pub struct ReactionEditorState {
    pub block_id: ItemId,
    pub rows: Vec<ReactionRow>,
    pub raw_mode: bool,
    pub raw_text: String,
    pub set_name_buf: String,
    pub pick_comp: String,
    pub error: Option<String>,
}

impl ReactionEditorState {
    pub fn open(block_id: ItemId, current_val: &str, named_sets: &std::collections::BTreeMap<String, String>) -> Self {
        let trimmed = current_val.trim();
        let resolved = named_sets.get(trimmed).map(String::as_str).unwrap_or(trimmed);
        let mut rows = Vec::new();
        if resolved.starts_with('[') || resolved.starts_with('{') {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(resolved) {
                let arr = val
                    .get("reactions")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .or_else(|| val.as_array().cloned())
                    .unwrap_or_else(|| vec![val]);
                for item in arr {
                    let eq = item
                        .get("equation")
                        .and_then(|v| v.as_str())
                        .map(str::to_string)
                        .unwrap_or_else(|| {
                            if let Some(st) = item.get("stoichiometry").and_then(|v| v.as_object()) {
                                let mut lhs = Vec::new();
                                let mut rhs = Vec::new();
                                for (k, v) in st {
                                    let nu = v.as_f64().unwrap_or(0.0);
                                    if nu < 0.0 {
                                        let c = nu.abs();
                                        lhs.push(if (c - 1.0).abs() < 1e-6 { k.clone() } else { format!("{c} {k}") });
                                    } else if nu > 0.0 {
                                        rhs.push(if (nu - 1.0).abs() < 1e-6 { k.clone() } else { format!("{nu} {k}") });
                                    }
                                }
                                format!("{} -> {}", lhs.join(" + "), rhs.join(" + "))
                            } else {
                                String::new()
                            }
                        });
                    rows.push(ReactionRow {
                        equation: eq,
                        key_component: item.get("key_component").and_then(|v| v.as_str()).unwrap_or("").into(),
                        conversion: item.get("conversion").and_then(|v| v.as_f64()).map(|x| x.to_string()).unwrap_or_default(),
                        a_factor: item.get("A").and_then(|v| v.as_f64()).map(|x| format!("{x:e}")).unwrap_or_default(),
                        ea_j_mol: item.get("Ea").and_then(|v| v.as_f64()).map(|x| x.to_string()).unwrap_or_default(),
                        reversible: item.get("reversible").and_then(|v| v.as_bool()).unwrap_or(false),
                        basis: item.get("basis").and_then(|v| v.as_str()).unwrap_or("concentration").into(),
                    });
                }
            }
        } else if !resolved.is_empty() {
            for part in resolved.split(|c| c == ';' || c == '\n') {
                let p = part.trim();
                if !p.is_empty() {
                    rows.push(ReactionRow {
                        equation: p.split('[').next().unwrap_or(p).trim().to_string(),
                        ..Default::default()
                    });
                }
            }
        }
        if rows.is_empty() {
            rows.push(ReactionRow::default());
        }
        Self {
            block_id,
            rows,
            raw_mode: false,
            raw_text: resolved.to_string(),
            set_name_buf: if named_sets.contains_key(trimmed) { trimmed.to_string() } else { String::new() },
            pick_comp: String::new(),
            error: None,
        }
    }

    /// Encode rows into JSON when kinetic/per-reaction metadata is present, or compact equation text.
    pub fn encoded(&self) -> Result<String, String> {
        if self.raw_mode {
            let t = self.raw_text.trim().to_string();
            if t.is_empty() {
                return Err("Reaction set cannot be empty.".into());
            }
            return Ok(t);
        }
        if self.rows.is_empty() {
            return Err("Add at least one reaction.".into());
        }
        let mut items = Vec::new();
        let mut simple_eqs = Vec::new();
        let mut needs_json = false;
        for (idx, r) in self.rows.iter().enumerate() {
            let eq = r.equation.trim();
            if eq.is_empty() {
                return Err(format!("Reaction {} has an empty equation.", idx + 1));
            }
            if !eq.contains("->") && !eq.contains('=') && !eq.contains("<->") {
                return Err(format!("Reaction {} must contain '->' or '='.", idx + 1));
            }
            let mut obj = serde_json::Map::new();
            obj.insert("equation".into(), serde_json::Value::String(eq.to_string()));
            if !r.key_component.trim().is_empty() {
                obj.insert("key_component".into(), serde_json::Value::String(r.key_component.trim().to_string()));
                needs_json = true;
            }
            if !r.conversion.trim().is_empty() {
                let v: f64 = r.conversion.trim().parse().map_err(|_| format!("Reaction {}: conversion must be a number in [0, 1].", idx + 1))?;
                if !(0.0..=1.0).contains(&v) {
                    return Err(format!("Reaction {}: conversion must be in [0, 1].", idx + 1));
                }
                obj.insert("conversion".into(), serde_json::json!(v));
                needs_json = true;
            }
            if !r.a_factor.trim().is_empty() {
                let v: f64 = r.a_factor.trim().parse().map_err(|_| format!("Reaction {}: A must be a number.", idx + 1))?;
                obj.insert("A".into(), serde_json::json!(v));
                needs_json = true;
            }
            if !r.ea_j_mol.trim().is_empty() {
                let v: f64 = r.ea_j_mol.trim().parse().map_err(|_| format!("Reaction {}: Ea must be a number (J/mol).", idx + 1))?;
                obj.insert("Ea".into(), serde_json::json!(v));
                needs_json = true;
            }
            if r.reversible {
                obj.insert("reversible".into(), serde_json::json!(true));
                needs_json = true;
            }
            if r.basis != "concentration" && !r.basis.trim().is_empty() {
                obj.insert("basis".into(), serde_json::Value::String(r.basis.clone()));
                needs_json = true;
            }
            simple_eqs.push(eq.to_string());
            items.push(serde_json::Value::Object(obj));
        }
        if needs_json {
            Ok(serde_json::to_string(&items).unwrap_or_else(|_| simple_eqs.join("; ")))
        } else {
            Ok(simple_eqs.join("; "))
        }
    }
}

fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).small().strong().color(Color32::from_gray(90)));
}

/// A number box that keeps what is being typed (so "1." and "" work) and
/// reports a change only when the text parses (or is emptied).
/// Returns `Some(None)` for an emptied box, `Some(Some(v))` for a new number.
fn number_box(ui: &mut Ui, key: Id, current: Option<f64>, width: f32) -> (Option<Option<f64>>, egui::Response) {
    number_box_unit(ui, key, current, width, None, None)
}

fn number_box_hint(ui: &mut Ui, key: Id, current: Option<f64>, width: f32, hint: Option<&str>) -> (Option<Option<f64>>, egui::Response) {
    number_box_unit(ui, key, current, width, hint, None)
}

/// Split `"20 bar(g)"` / `"100 F"` into `(number, unit_str)` when both are present and valid.
fn split_number_and_unit(raw: &str, target_unit: &str) -> Option<f64> {
    let target_dim = units::dimension_of(target_unit)?;
    let s = raw.trim();
    let mut split = 0;
    for (idx, ch) in s.char_indices() {
        if ch.is_ascii_digit() || matches!(ch, '.' | ',' | '+' | '-' | 'e' | 'E') {
            split = idx + ch.len_utf8();
        } else {
            break;
        }
    }
    if split == 0 || split >= s.len() {
        return None;
    }
    let num: f64 = s[..split].trim().replace(',', ".").parse().ok()?;
    if !num.is_finite() {
        return None;
    }
    let u = units::find(s[split..].trim())?;
    if u.dimension != target_dim {
        return None;
    }
    units::convert(num, u.name, target_unit).ok().map(|v| (v * 1e9).round() / 1e9)
}

/// R31: a calculated value shown in a narrow box: five significant figures, no trailing zeros ("216.87", "-128.36", "1").
fn sig5(v: f64) -> String {
    if v == 0.0 || !v.is_finite() {
        return format!("{v}");
    }
    let digits = (4 - v.abs().log10().floor() as i32).clamp(0, 8) as usize;
    let s = format!("{v:.digits$}");
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    if s == "-0" { "0".into() } else { s }
}

fn number_box_unit(ui: &mut Ui, key: Id, current: Option<f64>, width: f32, hint: Option<&str>, target_unit: Option<&str>) -> (Option<Option<f64>>, egui::Response) {
    number_box_styled(ui, key, current, width, hint, target_unit, None, None)
}

fn number_box_styled(
    ui: &mut Ui,
    key: Id,
    current: Option<f64>,
    width: f32,
    hint: Option<&str>,
    target_unit: Option<&str>,
    text_color: Option<Color32>,
    bg_color: Option<Color32>,
) -> (Option<Option<f64>>, egui::Response) {
    let shown = match current {
        Some(v) => {
            let s = format!("{v:.6}");
            let trimmed = s.trim_end_matches('0').trim_end_matches('.');
            if trimmed == "-0" { "0".to_string() } else { trimmed.to_string() }
        }
        None => String::new(),
    };
    let focused = ui.memory(|m| m.has_focus(key));
    let mut buf = ui
        .data(|d| d.get_temp::<(String, String)>(key))
        .filter(|(base, _)| focused || *base == shown)
        .map(|(_, b)| b)
        .unwrap_or_else(|| shown.clone());
    let mut te = egui::TextEdit::singleline(&mut buf).id(key).desired_width(width);
    if let Some(h) = hint {
        te = te.hint_text(h);
    }
    if let Some(tc) = text_color {
        te = te.text_color(tc);
    }
    if let Some(bg) = bg_color {
        te = te.background_color(bg);
    }
    let r = ui.add(te);
    let r = if let (Some(val), Some(tu)) = (current, target_unit) {
        if let Some(conv_tip) = unit_conversion_hover(val, tu) {
            r.on_hover_text(conv_tip)
        } else {
            r
        }
    } else {
        r
    };
    let mut out = None;
    if r.changed() {
        let t = buf.trim().replace(',', ".");
        if t.is_empty() {
            out = Some(None);
        } else if let Ok(v) = t.parse::<f64>() {
            if v.is_finite() {
                out = Some(Some(v));
            }
        }
    }
    if r.lost_focus() {
        if let Some(tu) = target_unit {
            if let Some(converted) = split_number_and_unit(&buf, tu) {
                out = Some(Some(converted));
                buf = format!("{}", converted);
            }
        }
    }
    // Keep the typed text while focused or while its base matches.
    ui.data_mut(|d| d.insert_temp(key, (shown, buf)));
    (out, r)
}

fn clean_zero(v: f64) -> f64 {
    if v.abs() < 1e-12 { 0.0 } else { v }
}

fn unit_conversion_hover(val: f64, unit: &str) -> Option<String> {
    let dim = units::dimension_of(unit)?;
    let mut parts = Vec::new();
    for cand in units::units_for(dim) {
        if cand == unit || cand.is_empty() {
            continue;
        }
        if let Ok(cv) = units::convert(val, unit, cand) {
            if cv.is_finite() {
                parts.push(format!("{:.4} {cand}", clean_zero(cv)));
                if parts.len() >= 4 {
                    break;
                }
            }
        }
    }
    (!parts.is_empty()).then(|| format!("{val} {unit}  =  {}", parts.join("  ·  ")))
}

fn field_help_info(key: &str) -> (&'static str, &'static str) {
    match key {
        "T" | "temperature" | "outlet_temperature" => (
            "Temperature",
            "Stream or outlet temperature. Intensive state variable (counts 1 toward the 2 thermodynamic state specs on a feed stream).",
        ),
        "P" | "pressure" | "outlet_pressure" => (
            "Pressure",
            "Absolute or gauge pressure. On a single-outlet Compressor, Pump, Valve, Expander, or Heater, setting P on the outlet stream syncs directly with Outlet Pressure.",
        ),
        "vf" | "vapour_fraction" | "outlet_vapour_fraction" => (
            "Vapour Fraction",
            "Molar fraction of vapour (0 = bubble-point liquid, 1 = dew-point vapour, between 0 and 1 = two-phase).",
        ),
        "molar" | "molar_flow" => ("Molar Flow", "Total molar flow rate (satisfies the 1 flow DOF on a feed stream)."),
        "mass" | "mass_flow" => ("Mass Flow", "Total mass flow rate (satisfies the 1 flow DOF on a feed stream)."),
        "vol" | "std_liquid_vol_flow" => (
            "Std Liquid Volumetric Flow",
            "Standard liquid volumetric flow at reference liquid conditions (60 °F / 15 °C). A value marked yellow is an estimate: see the note beside it.",
        ),
        "H" | "enthalpy_molar" | "duty" => ("Enthalpy / Heat Duty", "Molar enthalpy spec or block heat duty transferred (+ heating, - cooling)."),
        "S" | "entropy_molar" => ("Molar Entropy", "Stream molar entropy specification (useful with P for isentropic flash)."),
        "pressure_ratio" => ("Pressure Ratio", "Ratio P_outlet / P_inlet. Mutually exclusive with Outlet Pressure (exactly one required)."),
        "isentropic_efficiency" | "efficiency" | "adiabatic_efficiency" => (
            "Isentropic Efficiency",
            "Ratio of ideal isentropic work to actual shaft work (0..1 or 0..100%). Default 0.75 if omitted.",
        ),
        "polytropic_efficiency" => ("Polytropic Efficiency", "Small-step polytropic compression efficiency (0..1 or 0..100%)."),
        _ => ("Engineering Parameter", "Enter a numeric value with optional unit suffix (e.g. '30 C', '10 bar(a)', '75 %'). Press F1 for general help."),
    }
}

fn attach_field_help(resp: &egui::Response, key: &str, val: Option<f64>, unit: Option<&str>) {
    let (title, body) = field_help_info(key);
    let conv = val.zip(unit).and_then(|(v, u)| unit_conversion_hover(v, u));
    resp.context_menu(|ui| {
        ui.set_max_width(290.0);
        ui.label(RichText::new(title).strong());
        ui.label(RichText::new(body).small());
        if let Some(c) = &conv {
            ui.separator();
            ui.label(RichText::new(c).small().color(ACCENT));
        }
        ui.separator();
        ui.label(RichText::new("Press F1 anytime for context help.").small().color(CAPTION));
    });
}

fn plain_block_param_label(label: &str) -> String {
    match label {
        "outlet_pressure" => "Outlet Pressure".into(),
        "pressure_ratio" => "Pressure Ratio".into(),
        "pressure_drop" => "Pressure Drop".into(),
        "pressure_rise" | "delta_pressure" => "Pressure Rise".into(),
        "outlet_temperature" => "Outlet Temperature".into(),
        "isentropic_efficiency" | "efficiency" | "adiabatic_efficiency" => "Isentropic Efficiency".into(),
        "polytropic_efficiency" => "Polytropic Efficiency".into(),
        "power" => "Shaft Power".into(),
        "duty" => "Heat Duty".into(),
        "vapour_fraction" | "outlet_vapour_fraction" => "Vapour Fraction".into(),
        "split_fraction" => "Split Fraction".into(),
        "temperature" => "Temperature".into(),
        "pressure" => "Pressure".into(),
        "reaction_set" => "Reaction Set".into(),
        "conversion" => "Conversion".into(),
        "residence_time" => "Residence Time".into(),
        "volume" => "Reactor Volume".into(),
        "weight" => "Wegstein Weight".into(),
        _ => {
            let mut out = String::new();
            for (idx, word) in label.split('_').enumerate() {
                if idx > 0 {
                    out.push(' ');
                }
                let mut ch = word.chars();
                if let Some(first) = ch.next() {
                    out.extend(first.to_uppercase());
                    out.push_str(ch.as_str());
                }
            }
            out
        }
    }
}

/// A unit selector for a quantity of `dim`; returns the newly chosen unit.
fn unit_combo(ui: &mut Ui, key: impl std::hash::Hash, current: &str, dim: Dimension) -> Option<String> {
    let mut chosen = None;
    egui::ComboBox::from_id_salt(key).selected_text(current).width(78.0).show_ui(ui, |ui| {
        for u in units::units_for(dim) {
            if ui.selectable_label(u == current, u).clicked() {
                chosen = Some(u.to_string());
            }
        }
    });
    chosen
}

impl DiagramApp {
    // ------------------------------------------------------------------
    // Shape Data pane: PROCESS (blocks) and STREAM (connectors)
    // ------------------------------------------------------------------

    /// If a single connector is selected, show its stream section and say so.
    pub(super) fn stream_if_selected(&mut self, ui: &mut Ui) -> bool {
        let sel = match self.editor.selection() {
            [id] => *id,
            _ => return false,
        };
        if self.editor.page().connector(sel).is_some() {
            self.stream_section(ui, sel);
            return true;
        }
        false
    }

    pub(super) fn unit_op_section(&mut self, ui: &mut Ui, s: &Shape) {
        let id = s.id;
        heading(ui, "PROCESS");
        let current = s.unit_op.as_ref().map(|o| o.kind);
        let mut chosen: Option<Option<UnitOpKind>> = None;
        let r = egui::ComboBox::from_id_salt("unit-op-kind")
            .selected_text(current.map(|k| k.label()).unwrap_or("(not a process block)"))
            .width(190.0)
            .show_ui(ui, |ui| {
                if ui.selectable_label(current.is_none(), "(not a process block)").clicked() {
                    chosen = Some(None);
                }
                for k in UnitOpKind::ALL {
                    let r = ui.selectable_label(current == Some(k), k.label());
                    remember(ui.ctx(), &format!("unit-op-{}", k.as_str()), r.rect);
                    if r.clicked() {
                        chosen = Some(Some(k));
                    }
                }
            });
        remember(ui.ctx(), "unit-op-kind", r.response.rect);
        if let Some(c) = chosen {
            self.editor.edit_process_shape(id, "unit-op", move |sh| match (c, sh.unit_op.as_mut()) {
                (None, _) => sh.unit_op = None,
                (Some(k), Some(op)) => op.kind = k,
                (Some(k), None) => sh.unit_op = Some(UnitOp::with_suggested(k)),
            });
        }
        let Some(op) = s.unit_op.as_ref() else {
            ui.label(RichText::new("Pick a kind to make this shape a block of the flowsheet.").small().color(CAPTION));
            return;
        };

        if op.catalog.as_deref() == Some("sheet_connector") {
            if let Some((pi, target)) = self.sheet_pair_ui(ui, id) {
                self.select_item(pi, target);
            }
        }
        // Parameters.
        heading(ui, "PARAMETERS");
        let mut remove = None;
        let has_col_settings = op.column.is_some();
        egui::Grid::new(("unit-params", id.0)).num_columns(4).spacing(vec2(6.0, 4.0)).show(ui, |ui| {
            for (i, p) in op.params.iter().enumerate() {
                if has_col_settings
                    && p.value.trim().is_empty()
                    && matches!(p.label.as_str(), "stages" | "feed_stage" | "reflux_ratio" | "condenser_pressure" | "stage_drop" | "boilup_ratio" | "distillate_rate" | "Stages" | "Feed stage" | "Reflux ratio" | "Condenser pressure")
                {
                    continue;
                }
                // R24-A issue 12: plain engineering labels, never raw ids (`outlet_pressure`)
                ui.label(RichText::new(plain_block_param_label(&p.label)).size(11.5)).on_hover_text(&p.label);
                if is_text_param(p) {
                    let mut val = p.value.clone();
                    let r = ui.horizontal(|ui| {
                        let w = if p.label == "reaction_set" { 96.0 } else { 114.0 };
                        let te = ui.add(egui::TextEdit::singleline(&mut val).desired_width(w).hint_text(if p.label == "reaction_set" { "CO + H2O -> CO2 + H2" } else { "text" }));
                        if te.changed() {
                            let new_v = val.clone();
                            self.editor.edit_process_shape(id, &format!("param-{i}"), move |sh| {
                                if let Some(q) = sh.unit_op.as_mut().and_then(|o| o.params.get_mut(i)) {
                                    q.value = new_v;
                                }
                            });
                        }
                        if p.label == "reaction_set" {
                            if ui.small_button("Edit…").on_hover_text("Open structured Reaction Set Editor & Manager").clicked() {
                                self.reaction_editor_dialog = Some(ReactionEditorState::open(id, &p.value, &self.editor.doc.reaction_sets));
                            }
                        }
                        te
                    });
                    remember(ui.ctx(), &format!("param-{}", p.label), r.inner.rect);
                } else {
                    let key = Id::new(("param-value", id.0, i));
                    let target_u = units::dimension_of(&p.unit).map(|_| p.unit.as_str());
                    let (changed, r) = number_box_unit(ui, key, p.number().or(None), 64.0, None, target_u);
                    if p.number().is_none() && !p.value.trim().is_empty() {
                        r.clone().on_hover_text(format!("\"{}\" is not a number", p.value));
                    }
                    remember(ui.ctx(), &format!("param-{}", p.label), r.rect);
                    if let Some(v) = changed {
                        let text = v.map(|v| v.to_string()).unwrap_or_default();
                        self.editor.edit_process_shape(id, &format!("param-{i}"), move |sh| {
                            if let Some(op) = sh.unit_op.as_mut() {
                                if let Some(q) = op.params.get_mut(i) {
                                    q.value = text;
                                }
                                // R24-B: a typed spec replaces the competing one (same rule as the Project Viewer)
                                op.replace_competing_spec(i);
                            }
                        });
                    }
                }
                match units::dimension_of(&p.unit) {
                    Some(dim) => {
                        if let Some(new_unit) = unit_combo(ui, ("param-unit", id.0, i), &p.unit, dim) {
                            let old = p.unit.clone();
                            self.editor.edit_process_shape(id, &format!("param-unit-{i}"), move |sh| {
                                if let Some(q) = sh.unit_op.as_mut().and_then(|o| o.params.get_mut(i)) {
                                    if let Some(v) = q.number().and_then(|v| units::convert(v, &old, &new_unit).ok()) {
                                        q.value = format!("{}", (v * 1e9).round() / 1e9);
                                    }
                                    q.unit = new_unit;
                                }
                            });
                        }
                    }
                    None => {
                        let mut u = p.unit.clone();
                        if ui.add(egui::TextEdit::singleline(&mut u).desired_width(70.0).hint_text("unit")).changed() {
                            self.editor.edit_process_shape(id, &format!("param-unit-{i}"), move |sh| {
                                if let Some(q) = sh.unit_op.as_mut().and_then(|o| o.params.get_mut(i)) {
                                    q.unit = u;
                                }
                            });
                        }
                    }
                }
                ui.horizontal(|ui| {
                    let mut calc = p.calculated;
                    if ui.checkbox(&mut calc, "calc").on_hover_text("Tick when the solver calculates this value (an output) instead of you specifying it").changed() {
                        self.editor.edit_process_shape(id, &format!("param-calc-{i}"), move |sh| {
                            if let Some(q) = sh.unit_op.as_mut().and_then(|o| o.params.get_mut(i)) {
                                q.calculated = calc;
                            }
                        });
                    }
                    if ui.small_button("x").on_hover_text("Remove this parameter").clicked() {
                        remove = Some(i);
                    }
                });
                ui.end_row();
            }
        });
        if let Some(i) = remove {
            self.editor.edit_process_shape(id, "param-remove", move |sh| {
                if let Some(o) = sh.unit_op.as_mut() {
                    if i < o.params.len() {
                        o.params.remove(i);
                    }
                }
            });
        }
        // Add a parameter: pick a suggested one, or type a name.
        ui.horizontal(|ui| {
            let suggestions: Vec<(&str, &str)> = op.kind.suggested_params().iter().copied().filter(|(n, _)| op.param(n).is_none()).collect();
            if !suggestions.is_empty() {
                egui::ComboBox::from_id_salt("add-suggested-param").selected_text("Add suggested").width(120.0).show_ui(ui, |ui| {
                    for (n, u) in suggestions {
                        if ui.selectable_label(false, format!("{n} ({u})")).clicked() {
                            let (n, u) = (n.to_string(), u.to_string());
                            self.editor.edit_process_shape(id, "param-add", move |sh| {
                                if let Some(o) = sh.unit_op.as_mut() {
                                    o.set(&n, "", &u);
                                }
                            });
                        }
                    }
                });
            }
            ui.add(egui::TextEdit::singleline(&mut self.new_param).hint_text("New parameter").desired_width(100.0));
            if ui.button("Add").clicked() && !self.new_param.trim().is_empty() {
                let name = std::mem::take(&mut self.new_param).trim().to_string();
                self.editor.edit_process_shape(id, "param-add", move |sh| {
                    if let Some(o) = sh.unit_op.as_mut() {
                        if o.param(&name).is_none() {
                            o.set(&name, "", "");
                        }
                    }
                });
            }
        });

        if op.kind == UnitOpKind::Column {
            self.column_section(ui, id, op);
        }
        if op.kind == UnitOpKind::Reactor {
            if let Some(r) = self.editor.doc.block_result(id).cloned() {
                heading(ui, "REACTOR RESULTS");
                let uctx = flowdraft::unitset::UnitCtx::new(self.editor.doc.unit_set, &self.editor.doc.custom_units);
                let sf = self.editor.doc.sig_figs.unwrap_or(4);
                egui::Grid::new(("rx-res", id.0)).num_columns(2).spacing(vec2(10.0, 3.0)).show(ui, |ui| {
                    if let Some(t) = r.extra.get("outlet_temperature").or_else(|| r.extra.get("outlet_T")).and_then(|v| pv_extra_num(Some(v))) {
                        ui.label(RichText::new("Outlet T").small());
                        ui.label(RichText::new(format!("{} {}", pv_fmt_si(Some(t), Some(flowdraft::unitset::DisplayQuantity::Temperature), None, &uctx, sf), uctx.unit(flowdraft::unitset::DisplayQuantity::Temperature))).small().strong());
                        ui.end_row();
                    }
                    if let Some(dh) = r.extra.get("heat_of_reaction").and_then(|v| pv_extra_num(Some(v))) {
                        ui.label(RichText::new("Heat of Rxn").small());
                        ui.label(RichText::new(format!("{} {}", pv_fmt_si(Some(dh), Some(flowdraft::unitset::DisplayQuantity::Duty), None, &uctx, sf), uctx.unit(flowdraft::unitset::DisplayQuantity::Duty))).small());
                        ui.end_row();
                    }
                    if let Some(tau) = r.extra.get("residence_time").and_then(|v| pv_extra_num(Some(v))) {
                        ui.label(RichText::new("Res. Time").small());
                        ui.label(RichText::new(format!("{tau:.3} s")).small());
                        ui.end_row();
                    }
                    if let Some(xi) = r.extra.get("extent").and_then(|v| pv_extra_num(Some(v))) {
                        ui.label(RichText::new("Extent").small());
                        ui.label(RichText::new(format!("{} {}", pv_fmt_si(Some(xi), Some(flowdraft::unitset::DisplayQuantity::MolarFlow), None, &uctx, sf), uctx.unit(flowdraft::unitset::DisplayQuantity::MolarFlow))).small());
                        ui.end_row();
                    }
                    if let Some(cy) = r.extra.get("coke_yield").and_then(|v| pv_extra_num(Some(v))) {
                        ui.label(RichText::new("Coke Yield").small());
                        ui.label(RichText::new(format!("{:.2} wt%", cy * 100.0)).small());
                        ui.end_row();
                    }
                    if let Some(ron) = r.extra.get("ron").and_then(|v| pv_extra_num(Some(v))) {
                        ui.label(RichText::new("RON").small());
                        ui.label(RichText::new(format!("{ron:.2}")).small());
                        ui.end_row();
                    }
                });
                if r.extra.get("profile").and_then(|v| v.as_array()).is_some_and(|a| !a.is_empty()) {
                    if ui.button("Axial Profile Plot…").clicked() {
                        self.reactor_profile_dialog = Some((id, 0));
                    }
                }
            }
        }

        // Ports. In RiSol they fold away: the drawing sets them, and a beginner rarely needs to change them.
        if self.canvas.risol_mode {
            ui.add_space(4.0);
            egui::CollapsingHeader::new(RichText::new("Ports (advanced)").color(Color32::from_gray(90)))
                .id_salt(("ports-fold", id.0))
                .default_open(false)
                .show(ui, |ui| self.ports_grid(ui, s));
        } else {
            heading(ui, "PORTS");
            self.ports_grid(ui, s);
        }
    }

    /// The port editor: id, direction, kind and label of every port.
    fn ports_grid(&mut self, ui: &mut Ui, s: &Shape) {
        let id = s.id;
        egui::Grid::new(("ports", id.0)).num_columns(4).spacing(vec2(5.0, 4.0)).show(ui, |ui| {
            for (i, info) in s.port_infos().into_iter().enumerate() {
                let mut id_text = info.id.clone();
                if ui.add(egui::TextEdit::singleline(&mut id_text).desired_width(54.0)).on_hover_text("Port id").changed() {
                    self.edit_port(id, i, move |p| p.id = id_text.clone());
                }
                let mut dir = info.direction;
                egui::ComboBox::from_id_salt(("port-dir", id.0, i)).selected_text(dir.label()).width(88.0).show_ui(ui, |ui| {
                    for d in PortDirection::ALL {
                        ui.selectable_value(&mut dir, d, d.label());
                    }
                });
                if dir != info.direction {
                    self.edit_port(id, i, move |p| p.direction = dir);
                }
                let mut kind = info.kind;
                egui::ComboBox::from_id_salt(("port-kind", id.0, i)).selected_text(kind.label()).width(70.0).show_ui(ui, |ui| {
                    for k in PortKind::ALL {
                        ui.selectable_value(&mut kind, k, k.label());
                    }
                });
                if kind != info.kind {
                    self.edit_port(id, i, move |p| p.kind = kind);
                }
                let mut label = info.label.clone();
                if ui.add(egui::TextEdit::singleline(&mut label).desired_width(60.0).hint_text("label")).changed() {
                    self.edit_port(id, i, move |p| p.label = label.clone());
                }
                ui.end_row();
            }
        });
    }


    /// Shape Data > COLUMN SETTINGS: the `column` object RiSol reads (fields from SimData SD-18 `catalog/column_settings.csv`).
    fn column_section(&mut self, ui: &mut Ui, id: ItemId, op: &UnitOp) {
        heading(ui, "COLUMN SETTINGS");
        let Some(c) = op.column.as_ref() else {
            ui.label(RichText::new("No structured settings: RiSol reads the flat parameters above (stages, feed_stage, reflux_ratio, condenser_pressure ...). Add settings for a condenser type, a pressure drop and several specifications.").small().color(CAPTION));
            let r = ui.button("Add column settings");
            remember(ui.ctx(), "column-add-settings", r.rect);
            if r.clicked() {
                self.editor.edit_process_shape(id, "column-add", |sh| {
                    if let Some(o) = sh.unit_op.as_mut() {
                        o.column = Some(ColumnSettings::default());
                    }
                });
            }
            return;
        };
        let components: Vec<String> = self.editor.doc.components.iter().map(|k| k.id.clone()).collect();
        egui::Grid::new(("column-settings", id.0)).num_columns(2).spacing(vec2(6.0, 4.0)).show(ui, |ui| {
            ui.label("Column type");
            let cur_kind = c.column_kind();
            let mut next_kind = cur_kind.to_string();
            let kind_label = |k: &str| match k {
                "absorber" => "Absorber (Column only)",
                "stripper" => "Stripper (Reboiler only)",
                "rectifier" => "Rectifier (Condenser only)",
                _ => "Distillation (Condenser + Reboiler)",
            };
            egui::ComboBox::from_id_salt(("col-kind", id.0)).selected_text(kind_label(cur_kind)).width(180.0).show_ui(ui, |ui| {
                for k in ["distillation", "absorber", "stripper", "rectifier"] {
                    ui.selectable_value(&mut next_kind, k.to_string(), kind_label(k));
                }
            });
            if next_kind != cur_kind {
                self.editor.edit_process_shape(id, "col-kind", move |sh| set_column(sh, |c| c.apply_column_kind(&next_kind)));
            }
            ui.end_row();
            ui.label("Stages");
            let (changed, r) = number_box(ui, Id::new(("col-stages", id.0)), Some(c.stages as f64), 64.0);
            remember(ui.ctx(), "column-stages", r.rect);
            if let Some(Some(v)) = changed {
                let n = v.round().clamp(0.0, 500.0) as u32;
                self.editor.edit_process_shape(id, "col-stages", move |sh| set_column(sh, |c| c.stages = n));
            }
            ui.end_row();
            ui.label("Feed stage");
            let (changed, r) = number_box(ui, Id::new(("col-feed", id.0)), Some(c.feed_stage as f64), 64.0);
            remember(ui.ctx(), "column-feed-stage", r.rect);
            if let Some(Some(v)) = changed {
                let n = v.round().clamp(0.0, 500.0) as u32;
                self.editor.edit_process_shape(id, "col-feed", move |sh| set_column(sh, |c| c.feed_stage = n));
            }
            ui.end_row();
            ui.label("Condenser");
            let mut cond = c.condenser.clone();
            egui::ComboBox::from_id_salt(("col-condenser", id.0)).selected_text(cond.clone()).width(88.0).show_ui(ui, |ui| {
                for k in ["total", "partial", "none"] {
                    ui.selectable_value(&mut cond, k.to_string(), k);
                }
            });
            if cond != c.condenser {
                self.editor.edit_process_shape(id, "col-condenser", move |sh| set_column(sh, |c| c.condenser = cond));
            }
            ui.end_row();
            ui.label("Reboiler");
            let mut reb = c.reboiler;
            if ui.checkbox(&mut reb, "last stage is a reboiler").changed() {
                self.editor.edit_process_shape(id, "col-reboiler", move |sh| set_column(sh, |c| c.reboiler = reb));
            }
            ui.end_row();
            ui.label("Water draw");
            ui.horizontal(|ui| {
                let mut wd = c.water_draw;
                if ui.checkbox(&mut wd, if c.condenser != "none" { "condenser water boot" } else { "side water draw" }).changed() {
                    self.editor.edit_process_shape(id, "col-water-draw", move |sh| set_column(sh, |c| c.water_draw = wd));
                }
                if c.water_draw && c.condenser == "none" {
                    let st = c.water_draw_stage.unwrap_or(1);
                    ui.label("stage");
                    let (changed, _) = number_box(ui, Id::new(("col-wd-stage", id.0)), Some(st as f64), 44.0);
                    if let Some(Some(v)) = changed {
                        let s = v.round().clamp(1.0, c.stages.max(1) as f64) as u32;
                        self.editor.edit_process_shape(id, "col-wd-stage", move |sh| set_column(sh, |c| c.water_draw_stage = Some(s)));
                    }
                }
            });
            ui.end_row();
            for (label, key, q, dim) in [("Top pressure", "col-ptop", &c.condenser_pressure, Dimension::Pressure), ("Drop per tray", "col-pdrop", &c.stage_drop, Dimension::PressureDifference)] {
                ui.label(label);
                ui.horizontal(|ui| {
                    let (changed, r) = number_box(ui, Id::new((key, id.0)), Some(q.value), 64.0);
                    remember(ui.ctx(), &format!("column-{key}"), r.rect);
                    if let Some(Some(v)) = changed {
                        self.editor.edit_process_shape(id, key, move |sh| set_column(sh, |c| quantity_of(c, key).value = v));
                    }
                    if let Some(new_unit) = unit_combo(ui, (key, "unit", id.0), &q.unit, dim) {
                        let old = q.unit.clone();
                        self.editor.edit_process_shape(id, &format!("{key}-unit"), move |sh| {
                            set_column(sh, |c| {
                                let q = quantity_of(c, key);
                                if let Ok(v) = units::convert(q.value, &old, &new_unit) {
                                    q.value = (v * 1e9).round() / 1e9;
                                }
                                q.unit = new_unit;
                            })
                        });
                    }
                });
                ui.end_row();
            }
            ui.label("Stage model");
            let mut mtype = if c.model_type.is_empty() { "equilibrium".to_string() } else { c.model_type.clone() };
            egui::ComboBox::from_id_salt(("col-model-type", id.0)).selected_text(if mtype == "rate_based" { "Rate-based (M&HT)" } else { "Equilibrium (MESH)" }).width(145.0).show_ui(ui, |ui| {
                ui.selectable_value(&mut mtype, "equilibrium".to_string(), "Equilibrium (MESH)");
                ui.selectable_value(&mut mtype, "rate_based".to_string(), "Rate-based (M&HT)");
            });
            if mtype != c.model_type {
                self.editor.edit_process_shape(id, "col-model-type", move |sh| set_column(sh, |c| c.model_type = mtype));
            }
            ui.end_row();
        });
        ui.label(RichText::new("Specifications").strong());
        let mut remove = None;
        egui::Grid::new(("column-specs", id.0)).num_columns(4).spacing(vec2(5.0, 4.0)).show(ui, |ui| {
            for (i, s) in c.specs.iter().enumerate() {
                let label = COLUMN_SPEC_KINDS.iter().find(|k| k.0 == s.kind).map(|k| k.1).unwrap_or(s.kind.as_str());
                ui.label(RichText::new(label).size(11.5));
                if s.takes_component() {
                    let mut comp = s.component.clone();
                    egui::ComboBox::from_id_salt(("col-spec-comp", id.0, i)).selected_text(if comp.is_empty() { "component".to_string() } else { comp.clone() }).width(84.0).show_ui(ui, |ui| {
                        for k in &components {
                            ui.selectable_value(&mut comp, k.clone(), k);
                        }
                    });
                    if comp != s.component {
                        self.editor.edit_process_shape(id, &format!("col-spec-comp-{i}"), move |sh| set_column(sh, |c| c.specs[i].component = comp));
                    }
                } else {
                    ui.label("");
                }
                ui.horizontal(|ui| {
                    let (changed, r) = number_box(ui, Id::new(("col-spec-value", id.0, i)), Some(s.value), 60.0);
                    remember(ui.ctx(), &format!("column-spec-{i}"), r.rect);
                    if let Some(Some(v)) = changed {
                        self.editor.edit_process_shape(id, &format!("col-spec-value-{i}"), move |sh| set_column(sh, |c| c.specs[i].value = v));
                    }
                    match units::dimension_of(&s.unit) {
                        Some(dim) if s.unit != "-" => {
                            if let Some(new_unit) = unit_combo(ui, ("col-spec-unit", id.0, i), &s.unit, dim) {
                                let old = s.unit.clone();
                                self.editor.edit_process_shape(id, &format!("col-spec-unit-{i}"), move |sh| {
                                    set_column(sh, |c| {
                                        let q = &mut c.specs[i];
                                        if let Ok(v) = units::convert(q.value, &old, &new_unit) {
                                            q.value = (v * 1e9).round() / 1e9;
                                        }
                                        q.unit = new_unit;
                                    })
                                });
                            }
                        }
                        _ => {
                            ui.label(RichText::new(if s.unit == "-" { "(fraction or ratio)" } else { s.unit.as_str() }).small().color(CAPTION));
                        }
                    }
                });
                if ui.small_button("x").on_hover_text("Remove this specification").clicked() {
                    remove = Some(i);
                }
                ui.end_row();
            }
        });
        if let Some(i) = remove {
            self.editor.edit_process_shape(id, "col-spec-remove", move |sh| set_column(sh, |c| {
                c.specs.remove(i);
            }));
        }
        ui.horizontal(|ui| {
            let r = egui::ComboBox::from_id_salt(("col-add-spec", id.0)).selected_text("Add specification").width(150.0).show_ui(ui, |ui| {
                for (kind, label, _, _) in COLUMN_SPEC_KINDS {
                    let r = ui.selectable_label(false, *label);
                    remember(ui.ctx(), &format!("column-spec-kind-{kind}"), r.rect);
                    if r.clicked() {
                        let first = components.first().cloned().unwrap_or_default();
                        let kind = kind.to_string();
                        self.editor.edit_process_shape(id, "col-spec-add", move |sh| {
                            set_column(sh, |c| {
                                let mut s = ColumnSpec::new(&kind, "", 0.0);
                                if s.takes_component() {
                                    s.component = first;
                                }
                                c.specs.push(s);
                            })
                        });
                    }
                }
            });
            remember(ui.ctx(), "column-add-spec", r.response.rect);
            if ui.button("Remove settings").on_hover_text("Go back to the flat parameters").clicked() {
                self.editor.edit_process_shape(id, "column-remove", |sh| {
                    if let Some(o) = sh.unit_op.as_mut() {
                        o.column = None;
                    }
                });
            }
        });
        for p in c.problems() {
            ui.label(RichText::new(p).small().color(Color32::from_rgb(190, 40, 40)));
        }
        // R15: DOF counter + Specifications & Profiles/Plots dialog launchers
        let dof = c.remaining_dof();
        let dof_col = if dof == 0 {
            Color32::from_rgb(31, 111, 67)
        } else if dof > 0 {
            Color32::from_rgb(181, 71, 8)
        } else {
            Color32::from_rgb(180, 35, 24)
        };
        let has_stages = self.editor.doc.block_result(id).and_then(|r| r.extra.get("stages")).and_then(|v| v.as_array()).is_some_and(|a| !a.is_empty());
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("DOF: {dof}")).strong().color(dof_col));
            if ui.button("Specifications…").clicked() {
                self.column_specs_dialog = Some(id);
            }
            if ui.add_enabled(has_stages, egui::Button::new("Profiles & Plots…")).clicked() {
                self.column_plots_dialog = Some((id, 0));
            }
        });
        ui.label(RichText::new("One condenser spec (reflux ratio, reflux or distillate rate, condenser duty, a purity, a recovery or the top temperature) and one reboiler-side spec make a solvable column (SimData SD-18).").small().color(CAPTION));
    }

    /// Change port `i` of a shape (adding untyped entries as needed).
    fn edit_port(&mut self, shape: ItemId, i: usize, f: impl FnOnce(&mut PortInfo)) {
        self.editor.edit_process_shape(shape, &format!("port-{i}"), |sh| {
            let n = sh.connection_point_count();
            if sh.port_info.len() < n {
                let mut full = sh.port_infos();
                full.truncate(n);
                // Keep ids the person never set empty.
                for (k, p) in full.iter_mut().enumerate() {
                    if sh.port_info.get(k).is_none_or(|q| q.id.is_empty()) {
                        p.id = String::new();
                    }
                }
                sh.port_info = full;
            }
            if let Some(p) = sh.port_info.get_mut(i) {
                f(p);
            }
        });
    }

    fn stream_section(&mut self, ui: &mut Ui, cid: ItemId) {
        let Some(c) = self.editor.page().connector(cid).cloned() else { return };
        heading(ui, "STREAM");
        let role = c.stream_role();
        let mut new_role = None;
        let r = egui::ComboBox::from_id_salt("stream-role").selected_text(role.label()).width(150.0).show_ui(ui, |ui| {
            for r in [StreamRole::Line, StreamRole::Material, StreamRole::Energy, StreamRole::Signal] {
                let item = ui.selectable_label(role == r, r.label());
                remember(ui.ctx(), &format!("stream-role-{}", r.as_str()), item.rect);
                if item.clicked() {
                    new_role = Some(r);
                }
            }
        });
        remember(ui.ctx(), "stream-role", r.response.rect);
        if let Some(r) = new_role {
            if r != role {
                let stream = (r != StreamRole::Line).then(|| {
                    let mut st = c.stream.clone().unwrap_or_else(|| Stream::new(r, self.editor.doc.next_stream_name()));
                    st.role = r;
                    st
                });
                if let Err(m) = self.editor.set_stream(cid, stream) {
                    self.status = m;
                }
            }
        }
        let Some(st) = c.stream.as_ref().filter(|s| s.role != StreamRole::Line) else {
            ui.label(RichText::new("A plain line is only a drawing. Make it a stream to give it specs.").small().color(CAPTION));
            return;
        };

        // Name: committed when the box loses focus; uniqueness & illegal chars validated.
        let key = Id::new(("stream-name", cid.0));
        let mut name = ui.data(|d| d.get_temp::<String>(key)).unwrap_or_else(|| st.name.clone());
        let name_err = if name != st.name {
            self.editor.doc.validate_object_name(&name, Some(cid)).err()
        } else {
            None
        };
        ui.horizontal(|ui| {
            ui.label("Name");
            let r = ui.add(egui::TextEdit::singleline(&mut name).desired_width(110.0));
            remember(ui.ctx(), "stream-name", r.rect);
            if r.lost_focus() && name != st.name {
                match self.editor.rename_object(cid, &name) {
                    Ok(n) if n > 0 => self.status = format!("Renamed stream (updated {n} references)."),
                    Ok(_) => {}
                    Err(m) => self.status = m,
                }
                ui.data_mut(|d| d.remove::<String>(key));
            } else if r.has_focus() || name != st.name {
                ui.data_mut(|d| d.insert_temp(key, name.clone()));
            } else {
                ui.data_mut(|d| d.remove::<String>(key));
            }
        });
        if let Some(err) = name_err {
            ui.label(RichText::new(err).small().color(Color32::from_rgb(180, 35, 24)));
        }
        if st.role != StreamRole::Material {
            return;
        }
        if ui.button("Stream Analysis & Plots…").clicked() {
            let mut st_dlg = StreamAnalysisState::new(cid, st.name.clone());
            self.start_stream_analysis(&mut st_dlg);
            self.stream_analysis_dialog = Some(st_dlg);
        }

        // Specs (with live auto-fill hints from solved results or mixture MW).
        heading(ui, "SPECS");
        let sp = st.specs.clone();
        let sr = self.editor.doc.results.as_ref().and_then(|res| res.streams.get(&cid.0.to_string())).cloned();
        let mw_of = |comp_id: &str| flowdraft::data_prep::component_mw(comp_id).unwrap_or(0.0);
        let active_list = if !sp.component_flows.is_empty() { &sp.component_flows } else { &sp.composition };
        let mw_mix = {
            let mut num = 0.0;
            let mut den = 0.0;
            for e in active_list {
                let mw = mw_of(&e.component);
                if mw > 0.0 && e.fraction > 0.0 {
                    match sp.basis {
                        Basis::Mass => {
                            num += e.fraction;
                            den += e.fraction / mw;
                        }
                        _ => {
                            num += e.fraction * mw;
                            den += e.fraction;
                        }
                    }
                }
            }
            if den > 0.0 { Some(num / den) } else { None }
        };
        let molar_si_live = sp
            .molar_flow
            .as_ref()
            .and_then(|q| units::to_si(q.value, &q.unit).ok())
            .or_else(|| {
                sp.mass_flow
                    .as_ref()
                    .and_then(|q| units::to_si(q.value, &q.unit).ok())
                    .and_then(|m| mw_mix.map(|mw| m / (mw / 1000.0)))
            })
            .or_else(|| sr.as_ref().and_then(|r| r.flow_molar));
        let mass_si_live = sp
            .mass_flow
            .as_ref()
            .and_then(|q| units::to_si(q.value, &q.unit).ok())
            .or_else(|| {
                sp.molar_flow
                    .as_ref()
                    .and_then(|q| units::to_si(q.value, &q.unit).ok())
                    .and_then(|n| mw_mix.map(|mw| n * (mw / 1000.0)))
            })
            .or_else(|| sr.as_ref().and_then(|r| r.flow_mass));
        // R24-A: the side pane opens in the same units as the viewer (the document's unit set)
        let set_ctx = flowdraft::unitset::UnitCtx::new(self.editor.doc.unit_set, &self.editor.doc.custom_units);
        let (u_t, u_p, u_n, u_m, u_v) = {
            use flowdraft::unitset::DisplayQuantity as DQ;
            (set_ctx.unit(DQ::Temperature), set_ctx.unit(DQ::Pressure), set_ctx.unit(DQ::MolarFlow), set_ctx.unit(DQ::MassFlow), set_ctx.unit(DQ::StdLiquidVolFlow))
        };
        let set_name = self.editor.doc.unit_set.as_str();
        let rows: [(&str, &str, Dimension, &str, Option<Quantity>); 7] = [
            ("Temperature", "T", Dimension::Temperature, u_t.as_str(), sp.temperature.clone()),
            ("Pressure", "P", Dimension::Pressure, u_p.as_str(), sp.pressure.clone()),
            ("Molar flow", "molar", Dimension::MolarFlow, u_n.as_str(), sp.molar_flow.clone()),
            ("Mass flow", "mass", Dimension::MassFlow, u_m.as_str(), sp.mass_flow.clone()),
            ("Std liq vol", "vol", Dimension::VolumetricFlow, u_v.as_str(), sp.std_liquid_vol_flow.clone()),
            // R31: the same units as the Project Viewer (kJ/kmol outside the SI set)
            ("Enthalpy", "H", Dimension::MolarEnthalpy, if self.editor.doc.unit_set == UnitSetName::Si { "J/mol" } else { "kJ/kmol" }, sp.enthalpy.clone()),
            ("Entropy", "S", Dimension::MolarEntropy, if self.editor.doc.unit_set == UnitSetName::Si { "J/(mol*K)" } else { "kJ/(kmol*K)" }, sp.entropy.clone()),
        ];
        // R31: the number boxes take the width the pane has (label ~110, unit list ~100), so values are not cut off
        let num_w = (ui.available_width() - 214.0).clamp(70.0, 150.0);
        egui::Grid::new(("stream-specs", cid.0)).num_columns(3).min_col_width(num_w).spacing(vec2(6.0, 4.0)).show(ui, |ui| {
            for (label, tag, dim, default_unit, q) in rows {
                ui.label(label);
                let ukey = Id::new(("spec-unit-pref", cid.0, tag, set_name));
                let unit = q
                    .as_ref()
                    .map(|q| q.unit.clone())
                    .unwrap_or_else(|| ui.data(|d| d.get_temp::<String>(ukey)).unwrap_or_else(|| default_unit.to_string()));
                let auto_si = match tag {
                    "T" => sr.as_ref().and_then(|r| r.t),
                    "P" => sr.as_ref().and_then(|r| r.p),
                    "molar" => molar_si_live,
                    "mass" => mass_si_live,
                    "H" => sr.as_ref().and_then(|r| r.extra.get("enthalpy_molar")).and_then(|v| v.as_f64()),
                    "S" => sr.as_ref().and_then(|r| r.extra.get("entropy_molar")).and_then(|v| v.as_f64()),
                    _ => None,
                };
                let hint_str = if q.is_none() {
                    auto_si.and_then(|si| units::from_si(si, &unit).ok()).map(|v| sig5(v))
                } else {
                    None
                };
                let (changed, r) = number_box_unit(ui, Id::new(("spec", cid.0, tag)), q.as_ref().map(|q| q.value), num_w, hint_str.as_deref(), Some(&unit));
                remember(ui.ctx(), &format!("spec-{tag}"), r.rect);
                if let Some(v) = changed {
                    let u = unit.clone();
                    self.editor.edit_stream(cid, &format!("spec-{tag}"), move |st| set_quantity(st, tag, v.map(|v| Quantity { value: v, unit: u })));
                }
                if let Some(new_unit) = unit_combo(ui, ("spec-unit", cid.0, tag), &unit, dim) {
                    let old = unit.clone();
                    ui.data_mut(|d| d.insert_temp(ukey, new_unit.clone()));
                    self.editor.edit_stream(cid, &format!("spec-unit-{tag}"), move |st| {
                        let cur = get_quantity(st, tag);
                        let value = cur.as_ref().map(|q| units::convert(q.value, &old, &new_unit).map(|v| (v * 1e9).round() / 1e9).unwrap_or(q.value));
                        set_quantity(st, tag, value.map(|v| Quantity { value: v, unit: new_unit.clone() }));
                    });
                }
                ui.end_row();
            }
            ui.label("Vapour fraction");
            let vf_hint = if sp.vapour_fraction.is_none() {
                sr.as_ref().and_then(|r| r.vapour_fraction).map(|v| sig5(v))
            } else {
                None
            };
            let (changed, r) = number_box_hint(ui, Id::new(("spec", cid.0, "vf")), sp.vapour_fraction, num_w, vf_hint.as_deref());
            remember(ui.ctx(), "spec-vf", r.rect);
            if let Some(v) = changed {
                self.editor.edit_stream(cid, "spec-vf", move |st| st.specs.vapour_fraction = v);
            }
            ui.end_row();
        });

        // Composition, one row per component of the document.
        heading(ui, "COMPOSITION");
        let comps = self.editor.doc.components.clone();
        if comps.is_empty() {
            ui.label(RichText::new("No components yet: add them with Process > Components.").small().color(CAPTION));
        } else {
            let mode_key = Id::new(("comp-flows-mode", cid.0));
            let mut comp_flows_mode = if !sp.component_flows.is_empty() {
                true
            } else if !sp.composition.is_empty() {
                false
            } else {
                ui.data(|d| d.get_temp::<bool>(mode_key)).unwrap_or(false)
            };
            ui.horizontal(|ui| {
                let mut basis = sp.basis;
                let basis_label = match basis {
                    Basis::Mole => "Mole",
                    Basis::Mass => "Mass",
                    Basis::StdLiquidVolume => "Std liq vol",
                };
                egui::ComboBox::from_id_salt(("basis", cid.0)).selected_text(basis_label).width(92.0).show_ui(ui, |ui| {
                    ui.selectable_value(&mut basis, Basis::Mole, "Mole");
                    ui.selectable_value(&mut basis, Basis::Mass, "Mass");
                    ui.selectable_value(&mut basis, Basis::StdLiquidVolume, "Std liq vol");
                });
                if basis != sp.basis {
                    self.editor.edit_stream(cid, "basis", move |st| st.specs.basis = basis);
                }
                if ui.selectable_label(!comp_flows_mode, "Fractions").clicked() && comp_flows_mode {
                    comp_flows_mode = false;
                    ui.data_mut(|d| d.insert_temp(mode_key, false));
                    self.editor.edit_stream(cid, "comp-mode-frac", |st| {
                        let sum = st.specs.component_flows_sum();
                        if sum > 0.0 {
                            st.specs.composition = st.specs.component_flows.iter().map(|e| flowdraft::process::CompositionEntry { component: e.component.clone(), fraction: e.fraction / sum }).collect();
                        }
                        st.specs.component_flows.clear();
                    });
                }
                if ui.selectable_label(comp_flows_mode, "Flows").clicked() && !comp_flows_mode {
                    comp_flows_mode = true;
                    ui.data_mut(|d| d.insert_temp(mode_key, true));
                    self.editor.edit_stream(cid, "comp-mode-flow", |st| {
                        if !st.specs.composition.is_empty() {
                            st.specs.component_flows = st.specs.composition.clone();
                        }
                        st.specs.composition.clear();
                    });
                }
            });
            // a column of fractions / flows pasted from a spreadsheet fills down the component list from the focused box
            let cells: Vec<(Id, usize, usize)> = comps.iter().enumerate().map(|(k, comp)| (Id::new(("frac", cid.0, &comp.id, comp_flows_mode)), k, 0)).collect();
            if let Some((r0, _, block)) = take_block_paste(ui.ctx(), &cells) {
                let vals: Vec<(String, Option<f64>)> = block
                    .iter()
                    .zip(comps.iter().skip(r0))
                    .map(|(line, comp)| (comp.id.clone(), line.iter().rev().find(|c| !c.is_empty()).and_then(|c| c.parse::<f64>().ok())))
                    .collect();
                // drop the focused box's typing buffer so it shows the pasted value
                for comp in comps.iter().skip(r0).take(vals.len()) {
                    ui.data_mut(|d| d.remove::<(String, String)>(Id::new(("frac", cid.0, &comp.id, comp_flows_mode))));
                }
                self.editor.edit_stream(cid, "composition-paste", move |st| {
                    for (id, v) in &vals {
                        match (comp_flows_mode, v) {
                            (true, Some(v)) => st.specs.set_component_flow(id, *v),
                            (true, None) => st.specs.component_flows.retain(|e| &e.component != id),
                            (false, Some(v)) => st.specs.set_fraction(id, *v),
                            (false, None) => st.specs.composition.retain(|e| &e.component != id),
                        }
                    }
                });
            }
            egui::Grid::new(("composition", cid.0)).num_columns(2).spacing(vec2(6.0, 4.0)).show(ui, |ui| {
                for comp in &comps {
                    ui.label(&comp.name);
                    let list = if comp_flows_mode { &sp.component_flows } else { &sp.composition };
                    let cur = list.iter().find(|e| e.component == comp.id).map(|e| e.fraction);
                    let (changed, r) = number_box(ui, Id::new(("frac", cid.0, &comp.id, comp_flows_mode)), cur, 70.0);
                    remember(ui.ctx(), &format!("frac-{}", comp.id), r.rect);
                    if let Some(v) = changed {
                        let cid2 = comp.id.clone();
                        self.editor.edit_stream(cid, &format!("frac-{cid2}"), move |st| {
                            if comp_flows_mode {
                                match v {
                                    Some(v) => st.specs.set_component_flow(&cid2, v),
                                    None => st.specs.component_flows.retain(|e| e.component != cid2),
                                }
                            } else {
                                match v {
                                    Some(v) => st.specs.set_fraction(&cid2, v),
                                    None => st.specs.composition.retain(|e| e.component != cid2),
                                }
                            }
                        });
                    }
                    ui.end_row();
                }
            });
            if comp_flows_mode {
                ui.horizontal(|ui| {
                    if ui.small_button("Clear").clicked() {
                        self.editor.edit_stream(cid, "composition-clear", |st| st.specs.component_flows.clear());
                    }
                });
            } else {
                let sum = clean_zero(sp.composition_sum());
                ui.horizontal(|ui| {
                    let ok = sp.composition.is_empty() || (sum - 1.0).abs() < 1e-6;
                    ui.label(RichText::new(format!("Sum {sum:.4}")).color(if ok { CAPTION } else { Color32::from_rgb(190, 40, 40) }));
                    if ui.small_button("Normalise").on_hover_text("Scale the fractions so they add up to 1").clicked() && sum > 0.0 {
                        self.editor.edit_stream(cid, "normalise", |st| {
                            st.specs.normalize();
                        });
                    }
                    if ui.small_button("Clear").clicked() {
                        self.editor.edit_stream(cid, "composition-clear", |st| st.specs.composition.clear());
                    }
                });
            }
        }
    }

    // ------------------------------------------------------------------
    // Flowsheet Check pane
    // ------------------------------------------------------------------

    pub(super) fn flowsheet_pane(&mut self, ui: &mut Ui, cmds: &mut Vec<Command>) {
        heading(ui, "FLOWSHEET CHECK");
        if ui.button("Check again").clicked() {
            cmds.push(Command::CheckFlowsheet);
        }
        let mut select: Option<(usize, ItemId)> = None;
        if !self.checked {
            ui.label(RichText::new("Press Check Flowsheet to look for problems.").color(CAPTION));
        } else if self.issues.is_empty() {
            let r = ui.label(RichText::new("No problems found.").color(Color32::from_rgb(40, 130, 60)));
            remember(ui.ctx(), "check-clean", r.rect);
        } else {
            let errors = self.issues.iter().filter(|i| i.severity == Severity::Error).count();
            ui.label(format!("{errors} error(s), {} warning(s). Click one to select it.", self.issues.len() - errors));
            ui.separator();
            for (i, issue) in self.issues.iter().enumerate() {
                let (mark, col) = match issue.severity {
                    Severity::Error => ("●", Color32::from_rgb(200, 40, 40)),
                    Severity::Warning => ("▲", Color32::from_rgb(210, 140, 0)),
                };
                let r = ui
                    .horizontal_top(|ui| {
                        ui.label(RichText::new(mark).color(col));
                        ui.add(egui::Label::new(&issue.message).wrap().sense(egui::Sense::click()))
                    })
                    .inner;
                remember(ui.ctx(), &format!("issue-{i}"), r.rect);
                if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    select = Some((issue.page, issue.target));
                }
            }
        }
        // The simulator's own messages, if results are stored.
        if let Some(res) = self.editor.doc.results.clone() {
            ui.separator();
            heading(ui, "SIMULATOR RESULTS");
            let (txt, col) = match res.status {
                ResultStatus::Converged => ("Converged", Color32::from_rgb(40, 130, 60)),
                ResultStatus::Warning => ("Warning", Color32::from_rgb(210, 140, 0)),
                ResultStatus::Error => ("Error", Color32::from_rgb(200, 40, 40)),
            };
            let r = ui.label(RichText::new(format!("Status: {txt}")).color(col).strong());
            remember(ui.ctx(), "results-status", r.rect);
            // R25: messages that repeat for many streams are one line with the list
            let doc = &self.editor.doc;
            let name_of = |t: &str| -> Option<String> {
                let id = flowsheet::parse_id(t)?;
                doc.pages.iter().find_map(|p| {
                    p.shape(id).map(|s| s.tag().to_string()).filter(|s| !s.is_empty()).or_else(|| p.connector(id).and_then(|c| c.stream.as_ref()).map(|s| s.name.clone()))
                })
            };
            let groups = flowsheet::group_result_messages_named(&res.messages, &name_of);
            for (i, g) in groups.iter().enumerate() {
                let r = ui.add(egui::Label::new(format!("{:?}: {}", g.level, g.line())).wrap().sense(egui::Sense::click()));
                remember(ui.ctx(), &format!("result-msg-{i}"), r.rect);
                if let Some(t) = g.targets.first().and_then(|t| flowsheet::parse_id(t)) {
                    let tip = if g.subjects.len() > 1 { format!("Click to select the first; all: {}", g.subjects.join(", ")) } else { "Click to select".to_string() };
                    if r.on_hover_text(tip).clicked() {
                        if let Some(p) = self.page_of(t) {
                            select = Some((p, t));
                        }
                    }
                }
            }
        }
        if let Some((page, id)) = select {
            self.select_item(page, id);
        }
    }

    /// The page an item (shape or connector) is on.
    /// R25: pair an off-page connector with its partner on another page. Returns a partner to go to.
    fn sheet_pair_ui(&mut self, ui: &mut Ui, id: ItemId) -> Option<(usize, ItemId)> {
        let links = flowdraft::flowsheet::sheet_links(&self.editor.doc);
        let me = links.iter().find(|l| l.id == id)?.clone();
        let partners = flowdraft::flowsheet::sheet_partners(&links, id);
        let mut goto = None;
        heading(ui, "OFF-PAGE PAIR");
        let pair_now = self
            .editor
            .page()
            .shape(id)
            .and_then(|s| s.unit_op.as_ref())
            .and_then(|op| op.param("pair_id"))
            .map(|p| p.value.clone())
            .unwrap_or_default();
        ui.horizontal(|ui| {
            ui.label("Pair name:");
            let mut v = pair_now.clone();
            let te = ui.add(egui::TextEdit::singleline(&mut v).desired_width(120.0).hint_text(&me.name));
            remember(ui.ctx(), "sheet-pair-name", te.rect);
            if te.changed() {
                self.editor.edit_process_shape(id, "sheet-pair", move |sh| {
                    if let Some(op) = sh.unit_op.as_mut() {
                        op.set("pair_id", v.trim(), "");
                    }
                });
            }
        });
        let role = match (me.sender, me.receiver) {
            (true, false) => "Sends this page's stream to its partner.",
            (false, true) => "Receives the stream from its partner.",
            (true, true) => "Both sides connected: use the inlet on one page and the outlet on the other.",
            (false, false) => "Connect a stream to its inlet (send) or outlet (receive).",
        };
        ui.label(RichText::new(role).small().color(CAPTION));
        if partners.is_empty() {
            ui.label(RichText::new("No partner on another page yet.").small().color(Color32::from_rgb(181, 71, 8)));
            let free: Vec<_> = links.iter().filter(|l| l.id != id && l.page != me.page && flowdraft::flowsheet::sheet_partners(&links, l.id).is_empty()).cloned().collect();
            let mut chosen = None;
            let r = egui::ComboBox::from_id_salt(("sheet-pair-with", id.0)).selected_text("Pair with…").width(170.0).show_ui(ui, |ui| {
                if free.is_empty() {
                    ui.label(RichText::new("No unpaired connector on other pages").small());
                }
                for l in &free {
                    let page_name = self.editor.doc.pages.get(l.page).map(|p| p.name.clone()).unwrap_or_default();
                    if ui.selectable_label(false, format!("{} ({page_name})", l.name)).clicked() {
                        chosen = Some(l.clone());
                    }
                }
            });
            remember(ui.ctx(), "sheet-pair-with", r.response.rect);
            if let Some(other) = chosen {
                // Both get the same pair name: this connector's current key.
                let key = me.key.clone();
                self.editor.checkpoint();
                for (pi, sid) in [(me.page, me.id), (other.page, other.id)] {
                    if let Some(op) = self.editor.doc.pages.get_mut(pi).and_then(|p| p.shape_mut(sid)).and_then(|s| s.unit_op.as_mut()) {
                        op.set("pair_id", &key, "");
                    }
                }
            }
        } else {
            for p in &partners {
                let page_name = self.editor.doc.pages.get(p.page).map(|pg| pg.name.clone()).unwrap_or_default();
                ui.horizontal(|ui| {
                    let dir = if p.sender { "from" } else { "to" };
                    ui.label(RichText::new(format!("Paired {dir} {} on {page_name}", p.name)).small());
                    let b = ui.small_button("Go to");
                    remember(ui.ctx(), "sheet-pair-goto", b.rect);
                    if b.clicked() {
                        goto = Some((p.page, p.id));
                    }
                });
            }
            if partners.len() > 1 {
                ui.label(RichText::new("More than one partner uses this pair name: keep exactly one.").small().color(Color32::from_rgb(190, 40, 40)));
            }
        }
        goto
    }

    fn page_of(&self, id: ItemId) -> Option<usize> {
        self.editor.doc.pages.iter().position(|p| p.contains_item(id))
    }

    /// Go to the page and select the item, scrolling the view to it.
    pub(super) fn select_item(&mut self, page: usize, id: ItemId) {
        self.editor.set_page(page);
        self.editor.set_selection(vec![id]);
        let page = self.editor.page();
        let (at, bounds) = match page.item(id) {
            Some(flowdraft::model::ItemRef::Shape(s)) => (Some(s.center), Some(s.bounds())),
            Some(flowdraft::model::ItemRef::Connector(c)) => {
                let path = page.connector_path(c);
                (path.get(1).or(path.first()).copied(), flowdraft::geometry::Rect::from_points(path))
            }
            None => (None, None),
        };
        // R24-E: "Go to" pans and zooms - zoomed out views come in to a readable
        // size, and an item bigger than the view is fitted.
        if let Some(b) = bounds {
            let view = self.canvas.view.rect.size();
            let z = self.canvas.view.zoom;
            let fits = b.width() * z <= view.x * 0.8 && b.height() * z <= view.y * 0.8;
            if !fits {
                self.canvas.view.fit(b.expand(40.0));
            } else if z < 0.9 {
                let room = ((view.x * 0.8) / b.width().max(1.0)).min((view.y * 0.8) / b.height().max(1.0));
                self.canvas.view.zoom = room.min(1.0).max(z);
            }
        }
        if let Some(p) = at {
            self.canvas.center_on(p);
        }
    }

    // ------------------------------------------------------------------
    // Process commands
    // ------------------------------------------------------------------

    pub(super) fn check_flowsheet(&mut self) {
        self.issues = check_flowsheet(&self.editor.doc, None);
        self.checked = true;
        self.pane = Pane::Flowsheet;
        self.show_task_pane = true;
        self.pane_pinned = true;
        self.status = if self.issues.is_empty() { "Flowsheet check: no problems.".into() } else { format!("Flowsheet check: {} issue(s) found.", self.issues.len()) };
    }

    pub(super) fn export_model_dialog(&mut self) {
        let name = format!("{}.model.json", self.doc_title());
        let Some(path) = rfd::FileDialog::new().set_title("Export flowsheet model").add_filter("Flowsheet model (JSON)", &["json"]).set_file_name(name).save_file() else {
            return;
        };
        match flowsheet::export_model(&self.editor.doc, None).and_then(|m| m.to_json()).and_then(|j| std::fs::write(&path, j).map_err(|e| e.to_string())) {
            Ok(()) => self.status = format!("Model exported to {}", path.display()),
            Err(e) => self.error_message("Could not export the model", e),
        }
    }

    pub(super) fn import_results_dialog(&mut self) {
        let Some(path) = rfd::FileDialog::new().set_title("Import simulator results").add_filter("Results (JSON)", &["json"]).pick_file() else {
            return;
        };
        match std::fs::read_to_string(&path).map_err(|e| format!("Could not open {}: {e}", path.display())).and_then(|t| ResultsFile::from_json(&t)) {
            Ok(r) => self.take_results(&r),
            Err(e) => self.error_message("Could not import the results", e),
        }
    }

    /// Store results and tell the person how it went.
    pub(super) fn take_results(&mut self, r: &ResultsFile) {
        let report = self.editor.apply_results(r);
        self.status = format!("Results imported: {} stream(s), {} block(s), status {:?}.", report.streams, report.blocks, report.status);
        if !report.unknown.is_empty() {
            self.status.push_str(&format!(" {} id(s) in the results are not in this diagram.", report.unknown.len()));
        }
        self.pane = Pane::Flowsheet;
        self.show_task_pane = true;
        self.pane_pinned = true;
        if report.status == ResultStatus::Error {
            let text = report.messages.iter().map(|m| m.text.clone()).collect::<Vec<_>>().join("\n");
            self.error_message("RiSol reported an error", if text.is_empty() { "No details were given.".into() } else { text });
            // The object the first error is about is selected, so its Shape Data and badge are in view.
            let target = r.messages.iter().filter(|m| m.level == MessageLevel::Error).find_map(|m| m.target.as_deref().and_then(flowsheet::parse_id));
            if let Some(t) = target {
                if let Some(p) = self.page_of(t) {
                    self.select_item(p, t);
                }
            }
        }
    }

    /// Execute: export the model and start the engine (`<engine> solve <model> <results> --events ndjson`). The window
    /// stays live; events arrive in [`Self::poll_solver`] and fill the Message Log.
    pub(super) fn run_solver(&mut self) {
        self.run_solver_with_scope(Scope::default());
    }

    pub(super) fn run_solver_block(&mut self) {
        let block_id = self.editor.selection().iter().copied().find(|id| self.editor.page().shape(*id).is_some_and(|s| s.unit_op.is_some()));
        match block_id {
            Some(id) => self.run_solver_with_scope(Scope { kind: "block".into(), target: Some(flowdraft::flowsheet::id_text(id)) }),
            None => self.status = "Select a process block first to run only that block (Ctrl+F5).".into(),
        }
    }

    pub(super) fn run_solver_selection(&mut self) {
        let page = self.editor.page();
        let sel = self.editor.selection().first().copied();
        let Some(id) = sel else {
            self.status = "Select a block or stream first to run the selection.".into();
            return;
        };
        if page.shape(id).is_some_and(|s| s.unit_op.is_some()) {
            self.run_solver_with_scope(Scope { kind: "block".into(), target: Some(flowdraft::flowsheet::id_text(id)) });
        } else if let Some(conn) = page.connector(id) {
            if let Some(target_blk) = conn.end.attached_shape().or_else(|| conn.start.attached_shape()) {
                self.run_solver_with_scope(Scope { kind: "block".into(), target: Some(flowdraft::flowsheet::id_text(target_blk)) });
            } else {
                let pi = self.editor.page_index();
                self.run_solver_with_scope(Scope { kind: "flowsheet".into(), target: Some(pi.to_string()) });
            }
        } else {
            self.run_solver();
        }
    }

    pub(super) fn run_solver_with_scope(&mut self, scope: Scope) {
        if self.solver.run.is_running() {
            self.status = "A solver run is already in progress.".into();
            return;
        }
        if self.solver.command.trim().is_empty() {
            self.solver.command = solver_run::default_command();
        }
        let command = self.solver.command.clone();
        if let Some(problem) = launcher_problem(&command) {
            self.solver_dialog = Some(SolverDraft::new(command, self.editor.doc.solver_options.clone()));
            self.status = problem;
            return;
        }
        let options = self.editor.doc.solver_options.clone();
        let started = self.solver.run.start(&command, &self.editor.doc, &options, scope, &run_dir());
        if self.risol {
            self.show_message_log = true;
        } else {
            self.pane = Pane::MessageLog;
            self.show_task_pane = true;
            self.pane_pinned = true;
        }
        match started {
            Ok(()) => {
                if solver_run::engine_kind(&command) == EngineKind::Demo {
                    let msg = if self.risol {
                        "Demo engine: these results are canned placeholders (nothing was calculated). Choose RiSol in Solver Options to solve the flowsheet."
                    } else {
                        "Demo engine: these results are canned, made up by FlowDraft. Nothing was calculated. Choose RiSol in Solver Options to solve the flowsheet."
                    };
                    self.solver.run.state.push(0, MessageLevel::Warning, msg);
                    self.status = "Running the demo engine (canned results, not RiSol)…".into();
                } else {
                    self.status = "Running RiSol…".into();
                }
            }
            Err(e) => self.status = e,
        }
    }

    /// Abort: ask the engine to stop; the run ends with the engine's answer and no results are applied.
    pub(super) fn abort_solver(&mut self) {
        self.status = if self.solver.run.abort() { "Abort requested…".into() } else { "No solver run to abort.".into() };
    }

    /// Collect the engine's events (once per frame): the log grows, the running block is marked, and when the process
    /// ends its results are read and applied once (not after an abort).
    pub(super) fn poll_solver(&mut self, ctx: &egui::Context) {
        self.canvas.running_blocks = self.solver.run.state.running.iter().filter_map(|b| flowsheet::parse_id(b)).map(|i| i.0).collect();
        if !self.solver.run.is_running() {
            return;
        }
        self.solver.run.poll();
        self.canvas.running_blocks = self.solver.run.state.running.iter().filter_map(|b| flowsheet::parse_id(b)).map(|i| i.0).collect();
        if let Some(outcome) = self.solver.run.take_outcome() {
            let state = &self.solver.run.state;
            let mut summary = outcome.summary(state);
            let mut results = outcome.results;
            if let Some(r) = results.as_mut() {
                flowsheet::attach_targets(&self.editor.doc, r);
            }
            if let Some(r) = &results {
                summary["applied"] = serde_json::json!({ "status": format!("{:?}", r.status).to_lowercase(), "streams": r.streams.len(), "blocks": r.blocks.len() });
                self.take_results(r);
            } else {
                summary["applied"] = serde_json::Value::Null;
                let last = self.solver.run.state.log.iter().rev().find(|l| l.level != MessageLevel::Info).map(|l| l.text.clone());
                self.status = match (outcome.aborted, last) {
                    (true, _) => "The run was aborted; no results were applied.".to_string(),
                    (false, Some(t)) => t,
                    (false, None) => "The run ended without results.".to_string(),
                };
            }
            if let Some((reply, id)) = self.pending_run_reply.take() {
                let _ = reply.send(serde_json::json!({ "id": id, "ok": true, "result": summary }).to_string());
            }
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }

    /// The Message Log pane: time, level and text of every line of the last run, live.
    pub(super) fn message_log_pane(&mut self, ui: &mut Ui, cmds: &mut Vec<Command>, show_heading: bool) {
        if show_heading {
            heading(ui, "MESSAGE LOG");
        }
        let running = self.solver.run.is_running();
        let filter_id = Id::new("msg-log-filter");
        let search_id = Id::new("msg-log-search");
        let mut level_filter = ui.data(|d| d.get_temp::<u8>(filter_id)).unwrap_or(0);
        let mut search = ui.data(|d| d.get_temp::<String>(search_id)).unwrap_or_default();
        let single_layer = !show_heading || ui.available_width() >= 680.0;
        if single_layer {
            ui.horizontal(|ui| {
                self.message_log_actions_ui(ui, cmds, running);
                ui.separator();
                Self::message_log_filter_ui(ui, filter_id, search_id, &mut level_filter, &mut search);
                ui.separator();
                ui.label(self.message_log_status(running));
            });
        } else {
            ui.horizontal(|ui| self.message_log_actions_ui(ui, cmds, running));
            ui.horizontal(|ui| Self::message_log_filter_ui(ui, filter_id, search_id, &mut level_filter, &mut search));
            ui.label(self.message_log_status(running));
        }
        ui.separator();
        let q = search.trim().to_ascii_lowercase();
        let st = &self.solver.run.state;
        let lines: Vec<(u64, MessageLevel, String)> = st
            .log
            .iter()
            .filter(|l| match level_filter {
                1 => l.level == MessageLevel::Error,
                2 => l.level == MessageLevel::Warning,
                3 => l.level == MessageLevel::Info,
                _ => true,
            })
            .filter(|l| q.is_empty() || l.text.to_ascii_lowercase().contains(&q))
            .map(|l| (l.t_ms, l.level, l.text.clone()))
            .collect();
        let mut goto_target: Option<(usize, ItemId)> = None;
        let err_red = Color32::from_rgb(190, 40, 40);
        let warn_blue = Color32::from_rgb(20, 88, 200);
        egui::ScrollArea::vertical().id_salt("message-log-scroll").stick_to_bottom(true).auto_shrink([false, true]).show(ui, |ui| {
            for (i, (t, level, text)) in lines.iter().enumerate() {
                let (mark, col) = match level {
                    MessageLevel::Error => ("●", err_red),
                    MessageLevel::Warning => ("▲", warn_blue),
                    MessageLevel::Info => ("·", Color32::from_gray(95)),
                };
                // R24-C: run-level lines (Starting…, Run started, Run finished) belong to the run, never to an object
                let run_line = flowdraft::solver_run::is_run_level_line(text);
                let found_target = if run_line { None } else { find_object_path(&self.editor.doc, text) };
                let row_resp = ui
                    .horizontal_top(|ui| {
                        ui.label(RichText::new(format!("{:>4}.{:03}", t / 1000, t % 1000)).monospace().small().color(CAPTION));
                        ui.label(RichText::new(mark).color(col));
                        if run_line {
                            ui.label(RichText::new("Run").small().color(CAPTION));
                        }
                        if let Some((pi, id, ref path_lbl)) = found_target {
                            if ui
                                .small_button(RichText::new(path_lbl).color(col))
                                .on_hover_text("Select object on flowsheet")
                                .clicked()
                            {
                                goto_target = Some((pi, id));
                            }
                        }
                        let txt_col = if *level == MessageLevel::Info { Color32::from_gray(45) } else { col };
                        ui.add(egui::Label::new(RichText::new(text).color(txt_col)).wrap());
                        if let Some((pi, id, _)) = found_target {
                            if ui.small_button("Go to").clicked() {
                                goto_target = Some((pi, id));
                            }
                        }
                    })
                    .response;
                if row_resp.double_clicked() {
                    if let Some((pi, id, _)) = found_target {
                        goto_target = Some((pi, id));
                    }
                }
                if i < 2 || i + 1 == lines.len() {
                    remember(ui.ctx(), &format!("log-line-{i}"), row_resp.rect);
                }
            }
        });
        if let Some((pi, id)) = goto_target {
            self.select_item(pi, id);
            self.pv_tree_special = None;
            if self.project_viewer_modal.is_none() && !self.risol {
                self.pane = Pane::ShapeData;
            }
        }
        // Solver Summary footer (R13, R17 residual)
        if let Some(res) = &self.editor.doc.results {
            ui.separator();
            let iters = res.run.as_ref().map(|r| r.iterations.to_string()).unwrap_or_else(|| "—".into());
            let wall = res.run.as_ref().map(|r| format!("{} ms", r.wall_time_ms)).unwrap_or_else(|| "—".into());
            let resid = res.run.as_ref().map(|r| format!(" · res {:.2e}", r.residual)).unwrap_or_default();
            let stale = if self.editor.doc.results_stale { " · STALE" } else { "" };
            ui.label(
                RichText::new(format!(
                    "Summary: {:?} · {} blocks · {} streams · {} iter · {}{}{}",
                    res.status,
                    res.blocks.len(),
                    res.streams.len(),
                    iters,
                    wall,
                    resid,
                    stale
                ))
                .small()
                .color(if self.editor.doc.results_stale { Color32::from_rgb(180, 100, 0) } else { CAPTION }),
            );
        }
    }

    /// Project Viewer pane (R12): object tree, topology navigation, Property | Value | Unit grid,
    /// unit overrides, reference conditions, and significant figures.
    pub(super) fn project_viewer_pane(&mut self, ui: &mut Ui) {
        heading(ui, "PROJECT VIEWER");
        let sig_figs = self.editor.doc.sig_figs.unwrap_or(4);
        let liq_60f = (self.editor.doc.ref_conditions.std_liq_temp_k - 288.7056).abs() < 0.1;
        let uctx = flowdraft::unitset::UnitCtx::new(self.editor.doc.unit_set, &self.editor.doc.custom_units);

        // Quick unit / sig-fig / reference condition controls
        ui.horizontal(|ui| {
            ui.label(RichText::new("Sig figs:").small().color(CAPTION));
            let mut sf = sig_figs;
            egui::ComboBox::from_id_salt("pv-sig-figs").width(46.0).selected_text(sf.to_string()).show_ui(ui, |ui| {
                for n in 2u8..=6 {
                    ui.selectable_value(&mut sf, n, n.to_string());
                }
            });
            if sf != sig_figs {
                self.editor.doc.sig_figs = Some(sf);
            }
            // R31: the 60 °F standard keeps its name, with the value in the document's temperature unit beside it
            let ref_label = if liq_60f { "60 °F (15.6 °C)" } else { "15 °C" };
            ui.label(RichText::new("Ref:").small().color(CAPTION));
            let mut use_60f = liq_60f;
            egui::ComboBox::from_id_salt("pv-ref").width(112.0).selected_text(ref_label).show_ui(ui, |ui| {
                ui.selectable_value(&mut use_60f, true, "60 °F (15.6 °C)");
                ui.selectable_value(&mut use_60f, false, "15 °C");
            });
            if use_60f != liq_60f {
                self.editor.doc.ref_conditions.std_liq_temp_k = if use_60f { 288.7056 } else { 288.15 };
                self.editor.doc.ref_conditions.std_vap_temp_k = if use_60f { 288.7056 } else { 273.15 };
            }
            if ui.small_button("Expand…").on_hover_text("Open full Project Viewer window").clicked() {
                self.project_viewer_modal = Some(0);
                self.pv_tree_special = None;
                self.pv_just_opened = true;
            }
        });
        ui.separator();

        // Object tree
        let mut pick: Option<(usize, ItemId)> = None;
        let mut open_env = false;
        let mut open_check = false;
        let sel = self.editor.selection().first().copied();
        let cur_pi = self.editor.page_index();

        // R24-E: filter the tree by name (big flowsheets)
        let pv_filter = pv_tree_filter_box(ui, "pv-tree-filter");
        let pv_keep = |name: &str| pv_filter.is_empty() || name.to_lowercase().contains(&pv_filter);
        let pv_force = if pv_filter.is_empty() { None } else { Some(true) };
        egui::ScrollArea::vertical().id_salt("pv-tree").max_height(185.0).show(ui, |ui| {
            egui::CollapsingHeader::new("Flowsheets").default_open(true).open(pv_force).show(ui, |ui| {
                for (pi, page) in self.editor.doc.pages.iter().enumerate() {
                    egui::CollapsingHeader::new(&page.name).default_open(pi == cur_pi).open(pv_force).show(ui, |ui| {
                        egui::CollapsingHeader::new("Material Streams").default_open(true).open(pv_force).show(ui, |ui| {
                            for c in &page.connectors {
                                let Some(st) = c.stream.as_ref().filter(|s| s.role == StreamRole::Material) else { continue };
                                if !pv_keep(&st.name) { continue; }
                                let glyph = if self.editor.doc.stream_result(c.id).is_some() { "✔" } else if !st.specs.is_empty() { "◆" } else { "○" };
                                let selected = pi == cur_pi && sel == Some(c.id);
                                if ui.selectable_label(selected, format!("{glyph} {}", st.name)).clicked() {
                                    pick = Some((pi, c.id));
                                }
                            }
                        });
                        egui::CollapsingHeader::new("Energy Streams").default_open(false).open(pv_force).show(ui, |ui| {
                            for c in &page.connectors {
                                let Some(st) = c.stream.as_ref().filter(|s| s.role == StreamRole::Energy) else { continue };
                                if !pv_keep(&st.name) { continue; }
                                let selected = pi == cur_pi && sel == Some(c.id);
                                if ui.selectable_label(selected, format!("Q {}", st.name)).clicked() {
                                    pick = Some((pi, c.id));
                                }
                            }
                        });
                        egui::CollapsingHeader::new("Blocks").default_open(false).open(pv_force).show(ui, |ui| {
                            for s in &page.shapes {
                                let Some(op) = s.unit_op.as_ref() else { continue };
                                if !pv_keep(&format!("{} {}", s.tag(), op.kind.label())) { continue; }
                                let glyph = if self.editor.doc.block_result(s.id).is_some() { "✔" } else if !op.params.is_empty() { "◆" } else { "○" };
                                let selected = pi == cur_pi && sel == Some(s.id);
                                if ui.selectable_label(selected, format!("{glyph} {} ({})", s.tag(), op.kind.label())).clicked() {
                                    pick = Some((pi, s.id));
                                }
                            }
                        });
                    });
                }
            });
        });
        if ui.selectable_label(false, format!("Environment: {}", self.editor.doc.environment.property_package)).clicked() {
            open_env = true;
        }
        if ui.selectable_label(false, format!("Warnings ({})", self.issues.len())).clicked() {
            open_check = true;
        }

        // Up/down topology navigation + Property | Value | Unit grid for selected item
        if let Some(id) = sel {
            ui.separator();
            let page = self.editor.page();
            if let Some(s) = page.shape(id).filter(|s| s.unit_op.is_some()) {
                heading(ui, &format!("TOPOLOGY: {}", s.tag()));
                let mut upstream: Vec<(ItemId, String)> = Vec::new();
                let mut downstream: Vec<(ItemId, String)> = Vec::new();
                for c in &page.connectors {
                    let sname = c.stream.as_ref().map(|st| st.name.clone()).unwrap_or_else(|| c.id.0.to_string());
                    if c.end.attached_shape() == Some(id) {
                        upstream.push((c.id, format!("← {sname}")));
                    }
                    if c.start.attached_shape() == Some(id) {
                        downstream.push((c.id, format!("→ {sname}")));
                    }
                }
                ui.horizontal_wrapped(|ui| {
                    for (cid, lbl) in upstream {
                        if ui.small_button(lbl).clicked() {
                            pick = Some((cur_pi, cid));
                        }
                    }
                    for (cid, lbl) in downstream {
                        if ui.small_button(lbl).clicked() {
                            pick = Some((cur_pi, cid));
                        }
                    }
                });
                heading(ui, "PROPERTY | VALUE | UNIT");
                let mut override_change: Option<(flowdraft::unitset::DisplayQuantity, String)> = None;
                egui::Grid::new(("pv-block-grid", id.0)).num_columns(3).spacing(vec2(6.0, 4.0)).show(ui, |ui| {
                    ui.label(RichText::new("Property").strong());
                    ui.label(RichText::new("Value").strong());
                    ui.label(RichText::new("Unit").strong());
                    ui.end_row();
                    if let Some(op) = s.unit_op.as_ref() {
                        for p in &op.params {
                            ui.label(&p.label);
                            let val_txt = if p.value.is_empty() { "—".into() } else if !p.calculated { format!("{}*", p.value) } else { p.value.clone() };
                            let col = if p.value.is_empty() { CAPTION } else if !p.calculated { ACCENT } else { Color32::from_gray(30) };
                            ui.label(RichText::new(val_txt).color(col));
                            ui.label(&p.unit);
                            ui.end_row();
                        }
                    }
                    if let Some(r) = self.editor.doc.block_result(id) {
                        if let Some(d) = r.duty {
                            let q = flowdraft::unitset::DisplayQuantity::Duty;
                            ui.label("Duty");
                            ui.label(uctx.format_with_sig_figs(d, q, sig_figs));
                            let cur_u = uctx.unit(q);
                            let mut sel_u = cur_u.clone();
                            egui::ComboBox::from_id_salt(("pv-u-duty", id.0)).width(64.0).selected_text(&sel_u).show_ui(ui, |ui| {
                                for u in flowdraft::units::UNITS.iter().filter(|u| u.dimension == q.dimension()) {
                                    ui.selectable_value(&mut sel_u, u.name.to_string(), u.name);
                                }
                            });
                            if sel_u != cur_u {
                                override_change = Some((q, sel_u));
                            }
                            ui.end_row();
                        }
                    }
                });
                if let Some((q, u)) = override_change {
                    self.editor.doc.unit_set = UnitSetName::Custom;
                    self.editor.doc.custom_units.insert(q.id().into(), u);
                }
            } else if let Some(c) = page.connector(id) {
                let sname = c.stream.as_ref().map(|s| s.name.as_str()).unwrap_or("Stream");
                heading(ui, &format!("TOPOLOGY: {sname}"));
                ui.horizontal_wrapped(|ui| {
                    if let Some(fid) = c.start.attached_shape() {
                        if let Some(fs) = page.shape(fid) {
                            if ui.small_button(format!("From: {}", fs.tag())).clicked() {
                                pick = Some((cur_pi, fid));
                            }
                        }
                    }
                    if let Some(tid) = c.end.attached_shape() {
                        if let Some(ts) = page.shape(tid) {
                            if ui.small_button(format!("To: {}", ts.tag())).clicked() {
                                pick = Some((cur_pi, tid));
                            }
                        }
                    }
                });
                heading(ui, "PROPERTY | VALUE | UNIT");
                let mut override_change: Option<(flowdraft::unitset::DisplayQuantity, String)> = None;
                let res = self.editor.doc.stream_result(id);
                let sp = c.stream.as_ref().map(|s| &s.specs);
                egui::Grid::new(("pv-stream-grid", id.0)).num_columns(3).spacing(vec2(6.0, 4.0)).show(ui, |ui| {
                    ui.label(RichText::new("Property").strong());
                    ui.label(RichText::new("Value").strong());
                    ui.label(RichText::new("Unit").strong());
                    ui.end_row();
                    let rows: [(&str, flowdraft::unitset::DisplayQuantity, Option<f64>, bool); 4] = [
                        ("Temperature", flowdraft::unitset::DisplayQuantity::Temperature, res.and_then(|r| r.t), sp.is_some_and(|s| s.temperature.is_some())),
                        ("Pressure", flowdraft::unitset::DisplayQuantity::Pressure, res.and_then(|r| r.p), sp.is_some_and(|s| s.pressure.is_some())),
                        ("Molar flow", flowdraft::unitset::DisplayQuantity::MolarFlow, res.and_then(|r| r.flow_molar), sp.is_some_and(|s| s.molar_flow.is_some())),
                        ("Mass flow", flowdraft::unitset::DisplayQuantity::MassFlow, res.and_then(|r| r.flow_mass), sp.is_some_and(|s| s.mass_flow.is_some())),
                    ];
                    for (lbl, q, si_opt, is_spec) in rows {
                        ui.label(lbl);
                        let val_txt = match si_opt {
                            Some(si) => {
                                let formatted = uctx.format_with_sig_figs(si, q, sig_figs);
                                let num = formatted.split_whitespace().next().unwrap_or("—");
                                if is_spec { format!("{num}*") } else { num.to_string() }
                            }
                            None => "—".into(),
                        };
                        let col = if si_opt.is_none() { CAPTION } else if is_spec { ACCENT } else { Color32::from_gray(30) };
                        ui.label(RichText::new(val_txt).color(col));
                        let cur_u = uctx.unit(q);
                        let mut sel_u = cur_u.clone();
                        egui::ComboBox::from_id_salt(("pv-u", id.0, q.id())).width(64.0).selected_text(&sel_u).show_ui(ui, |ui| {
                            for u in flowdraft::units::UNITS.iter().filter(|u| u.dimension == q.dimension()) {
                                ui.selectable_value(&mut sel_u, u.name.to_string(), u.name);
                            }
                        });
                        if sel_u != cur_u {
                            override_change = Some((q, sel_u));
                        }
                        ui.end_row();
                    }
                });
                if let Some((q, u)) = override_change {
                    self.editor.doc.unit_set = UnitSetName::Custom;
                    self.editor.doc.custom_units.insert(q.id().into(), u);
                }
                let uctx2 = flowdraft::unitset::UnitCtx::new(self.editor.doc.unit_set, &self.editor.doc.custom_units);
                if let Some(res) = self.editor.doc.stream_result(id) {
                    render_stream_phase_breakdown(ui, id.0, res, &uctx2, sig_figs);
                }
            }
        }

        // Footer: Solved X of Y
        let total_blocks = self.editor.doc.pages.iter().flat_map(|p| p.shapes.iter()).filter(|s| s.unit_op.is_some()).count();
        let solved_blocks = self.editor.doc.results.as_ref().map(|r| r.blocks.len()).unwrap_or(0);
        ui.separator();
        ui.label(RichText::new(format!("Solved: {solved_blocks} of {total_blocks} blocks")).small().color(CAPTION));

        if let Some((pi, id)) = pick {
            self.select_item(pi, id);
        }
        if open_env {
            self.environment_dialog = Some(EnvironmentDraft::new(self.editor.doc.environment.clone(), self.editor.doc.unit_set).with_components(self.editor.doc.components.clone()));
        }
        if open_check {
            self.check_flowsheet();
        }
    }

    fn message_log_actions_ui(&mut self, ui: &mut Ui, cmds: &mut Vec<Command>, running: bool) {
        let r = ui.add_enabled(!running, egui::Button::new("Run All"));
        remember(ui.ctx(), "log-execute", r.rect);
        if r.clicked() {
            cmds.push(Command::RunSolver);
        }
        let r = ui.add_enabled(running, egui::Button::new("Abort"));
        remember(ui.ctx(), "log-abort", r.rect);
        if r.clicked() {
            cmds.push(Command::AbortSolver);
        }
        if ui.add_enabled(!running && !self.solver.run.state.log.is_empty(), egui::Button::new("Clear")).clicked() {
            self.solver.run.state.log.clear();
            self.solver.run.state.warnings = 0;
            self.solver.run.state.errors = 0;
        }
        if ui.add_enabled(!self.solver.run.state.log.is_empty(), egui::Button::new("Copy")).clicked() {
            let txt: String = self.solver.run.state.log.iter().map(|l| format!("[{:?}] {}", l.level, l.text)).collect::<Vec<_>>().join("\n");
            ui.ctx().copy_text(txt);
            self.status = "Message log copied.".into();
        }
        if ui.add_enabled(!self.solver.run.state.log.is_empty(), egui::Button::new("Export…")).clicked() {
            if let Some(path) = rfd::FileDialog::new()
                .set_title("Export message log")
                .add_filter("Text", &["txt"])
                .add_filter("CSV", &["csv"])
                .add_filter("JSON", &["json"])
                .set_file_name("risol-log.txt")
                .save_file()
            {
                let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("txt").to_ascii_lowercase();
                let body = match ext.as_str() {
                    "csv" => {
                        let mut s = String::from("time_ms,level,text\n");
                        for l in &self.solver.run.state.log {
                            s.push_str(&format!("{},{:?},\"{}\"\n", l.t_ms, l.level, l.text.replace('"', "\"\"")));
                        }
                        s
                    }
                    "json" => serde_json::to_string_pretty(
                        &self.solver.run.state.log.iter().map(|l| serde_json::json!({"t_ms": l.t_ms, "level": format!("{:?}", l.level), "text": l.text})).collect::<Vec<_>>(),
                    )
                    .unwrap_or_default(),
                    _ => self.solver.run.state.log.iter().map(|l| format!("{:>6} ms [{:?}] {}", l.t_ms, l.level, l.text)).collect::<Vec<_>>().join("\n"),
                };
                match std::fs::write(&path, body) {
                    Ok(()) => self.status = format!("Log exported to {}", path.display()),
                    Err(e) => self.status = format!("Could not export log: {e}"),
                }
            }
        }
    }

    fn message_log_filter_ui(ui: &mut Ui, filter_id: Id, search_id: Id, level_filter: &mut u8, search: &mut String) {
        for (code, label) in [(0u8, "All"), (1, "Errors"), (2, "Warnings only"), (3, "Info")] {
            if ui.selectable_label(*level_filter == code, label).clicked() {
                *level_filter = code;
                ui.data_mut(|d| d.insert_temp(filter_id, *level_filter));
            }
        }
        ui.add(egui::TextEdit::singleline(search).hint_text("Filter…").desired_width(90.0));
        ui.data_mut(|d| d.insert_temp(search_id, search.clone()));
    }

    fn message_log_status(&self, running: bool) -> RichText {
        let st = &self.solver.run.state;
        if running {
            RichText::new(st.progress_text()).color(ACCENT)
        } else if st.log.is_empty() {
            RichText::new("No run yet. Run All (RiSol tab) solves this flowsheet.").color(CAPTION)
        } else {
            // R24-C: counted from the log itself ([W-…] = warning, [E-…] = error), so the header matches the lines
            let (w, e) = flowdraft::solver_run::count_log_lines(&st.log);
            RichText::new(format!("{w} warning(s), {e} error(s)")).color(if e > 0 { Color32::from_rgb(190, 40, 40) } else { CAPTION })
        }
    }

    /// Non-modal resizable Project Viewer window: follows selection, remembers size/position,
    /// and hosts Stream / Block properties, composition, speciation, analyses, and notes (`D4`–`D9`).
    fn project_viewer_modal_ui(&mut self, ctx: &egui::Context) {
        let Some(mut tab) = self.project_viewer_modal else { return };
        let mut win_open = true;
        let mut pick: Option<(usize, ItemId)> = None;
        let mut nav_delta: isize = 0;
        let mut open_env_tab: Option<EnvTab> = None;

        let sig_figs = self.editor.doc.sig_figs.unwrap_or(4);
        let cur_pi = self.editor.page_index();
        let mut ordered_items: Vec<(ItemId, String, bool)> = Vec::new();
        {
            let page = self.editor.page();
            for c in &page.connectors {
                if let Some(st) = c.stream.as_ref().filter(|s| s.role != StreamRole::Line) {
                    let prefix = if st.role == StreamRole::Energy { "Energy" } else { "Stream" };
                    ordered_items.push((c.id, format!("{prefix} {}", st.name), false));
                }
            }
            for s in &page.shapes {
                if let Some(op) = s.unit_op.as_ref() {
                    ordered_items.push((s.id, format!("{} ({})", s.tag(), op.kind.label()), true));
                }
            }
        }
        // R30: the viewer follows the canvas selection; with nothing (or a plain shape) selected it keeps showing its
        // last stream or block - it must not select one on the canvas, or a click on blank canvas brings stream 1 back.
        let listed = |id: ItemId| ordered_items.iter().any(|(i, _, _)| *i == id);
        let mut sel = self.editor.selection().first().copied().filter(|id| listed(*id));
        if sel.is_some() {
            self.pv_item = sel;
        } else {
            sel = self.pv_item.filter(|id| listed(*id)).or_else(|| ordered_items.first().map(|(id, _, _)| *id));
        }
        // Clear tree special view (Environment / Components) whenever a canvas item becomes newly selected.
        if let Some(special) = self.pv_tree_special {
            let canvas_sel = self.editor.selection().first().copied();
            if self.pv_just_opened && canvas_sel.is_some() {
                self.pv_tree_special = None;
            } else {
                let _ = special;
            }
        }
        let active_title = match self.pv_tree_special {
            Some(0) => format!("Environment ({})", self.editor.doc.environment.property_package),
            Some(1) => format!("Components ({})", self.editor.doc.components.len()),
            _ => sel
                .and_then(|sid| ordered_items.iter().find(|(id, _, _)| *id == sid).map(|(_, t, _)| t.clone()))
                .unwrap_or_else(|| "Flowsheet Overview".into()),
        };

        // R24-F request 9: the work area of the main window - below the ribbon, so Run stays reachable.
        let full = ctx.screen_rect();
        let ribbon_bottom: f32 = ctx.data(|d| d.get_temp(Id::new("ribbon-bottom"))).unwrap_or(full.min.y);
        let scr = egui::Rect::from_min_max(egui::pos2(full.min.x, ribbon_bottom.clamp(full.min.y, full.max.y - PV_MIN_H)), full.max);
        let max_w = (scr.width() - 40.0).max(480.0);
        // R24-F request 9: tall as the main window at most; at least the tab bar plus six rows.
        // R31: the window's max size is its content; leave room for the title bar and frame so the status bar stays on screen
        let max_h = (scr.height() - 52.0).max(PV_MIN_H);
        let target_w = self.pv_rect.map(|r| r[2].clamp(480.0, max_w)).unwrap_or_else(|| 900.0_f32.min(max_w));
        let target_h = self.pv_rect.map(|r| r[3].clamp(PV_MIN_H, max_h)).unwrap_or_else(|| 560.0_f32.min(max_h));
        let def_size = vec2(target_w, target_h);
        // R25: the viewer is its own OS window (move it anywhere, also to a second screen) unless docked;
        // the self-test keeps it inside the main window because it clicks there.
        let separate = !self.pv_docked && !super::selftest::enabled();
        let mut pv_dock_toggle = false;
        // decided before the body closure borrows self
        let just_opened = self.pv_just_opened;
        let mut vp_builder = egui::ViewportBuilder::default()
            .with_title(format!("Project Viewer — {active_title}"))
            .with_min_inner_size([480.0, PV_MIN_H]);
        if separate && just_opened {
            let [x, y, w, h] = self.pv_window.unwrap_or_else(|| {
                let outer = ctx.input(|i| i.viewport().outer_rect).unwrap_or(full);
                [outer.min.x + 220.0, outer.min.y + 150.0, 900.0, 600.0]
            });
            vp_builder = vp_builder.with_position([x, y]).with_inner_size([w, h]);
            self.pv_just_opened = false;
        }
        let mut vp_closed = false;
        let mut vp_rect: Option<egui::Rect> = None;
        let docked_win = if separate {
            None
        } else {
    let mut win = egui::Window::new(format!("Project Viewer — {active_title}"))
            .id(Id::new("risol-project-viewer-window"))
            .open(&mut win_open)
            .resizable([true, true])
            .min_size([480.0, PV_MIN_H])
            .max_size([max_w, max_h])
            .collapsible(false)
            .constrain_to(scr)
            .default_size(def_size);
        if self.pv_just_opened {
            let (dx, dy, dw, dh) = self
                .pv_rect
                .map(|r| (r[0], r[1], r[2], r[3]))
                .unwrap_or((220.0, 155.0, target_w, target_h));
            let x = dx.clamp(scr.min.x + 8.0, (scr.max.x - 480.0).max(scr.min.x + 8.0));
            let y = dy.clamp(scr.min.y + 8.0, (scr.max.y - PV_MIN_H).max(scr.min.y + 8.0));
            win = win.current_pos([x, y]).default_size([dw.clamp(480.0, max_w), dh.clamp(PV_MIN_H, max_h)]);
            self.pv_just_opened = false;
        } else if let Some([x, y, _, _]) = self.pv_rect {
            let x = x.clamp(scr.min.x + 8.0, (scr.max.x - 480.0).max(scr.min.x + 8.0));
            let y = y.clamp(scr.min.y + 8.0, (scr.max.y - PV_MIN_H).max(scr.min.y + 8.0));
            win = win.default_pos([x, y]);
        }
            Some(win)
        };
        let mut body = |ui: &mut Ui| {
            // R24-C/F: the window keeps the size the person gave it (both edges and the corner grip resize it); the body
            // fills that height instead of the window shrinking to its content, so a combo popup can't change the height.
            let full_h = ui.available_height();
            ui.set_min_height(full_h);
            let content_top = ui.cursor().min.y;
            ui.horizontal(|ui| {
                if ui.small_button("↑ Prev").on_hover_text("Previous stream / block").clicked() {
                    nav_delta = -1;
                }
                if ui.small_button("↓ Next").on_hover_text("Next stream / block").clicked() {
                    nav_delta = 1;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let close_btn = ui.button("Close");
                    remember(ui.ctx(), "project-viewer-close", close_btn.rect);
                    let dock_label = if separate { "Dock" } else { "Pop out" };
                    let dock_tip = if separate { "Put the viewer back inside the main window" } else { "Open the viewer in its own window (move it anywhere)" };
                    if ui.button(dock_label).on_hover_text(dock_tip).clicked() {
                        pv_dock_toggle = true;
                    }
                    if close_btn.clicked() {
                        self.project_viewer_modal = None;
                    }
                    let mut sf = sig_figs;
                    egui::ComboBox::from_id_salt("pvm-sf").width(44.0).selected_text(sf.to_string()).show_ui(ui, |ui| {
                        for n in 2u8..=6 {
                            ui.selectable_value(&mut sf, n, n.to_string());
                        }
                    });
                    if sf != sig_figs {
                        self.editor.doc.sig_figs = Some(sf);
                    }
                    ui.label(RichText::new("Sig figs:").small().color(CAPTION));
                    let mut us = self.editor.doc.unit_set;
                    egui::ComboBox::from_id_salt("pvm-unitset").width(96.0).selected_text(us.as_str()).show_ui(ui, |ui| {
                        for cand in UnitSetName::ALL {
                            ui.selectable_value(&mut us, cand, cand.as_str());
                        }
                    });
                    if us != self.editor.doc.unit_set {
                        self.editor.set_unit_set(us);
                    }
                    ui.label(RichText::new("Unit Set:").small().color(CAPTION));
                });
            });
            ui.separator();

            let used = ui.cursor().min.y - content_top;
            let _ = target_h;
            // R31: leave room for the status bar (From / To / Status) below the body, so the last rows are not cut off
            let body_h = (full_h - used - 8.0 - 34.0).max(6.0 * 20.0 + 20.0);
            ui.horizontal_top(|ui| {
                // Left Object Tree
                ui.vertical(|ui| {
                    ui.set_width(190.0);
                    let pv_filter = pv_tree_filter_box(ui, "pvm-tree-filter");
                    let pv_keep = |name: &str| pv_filter.is_empty() || name.to_lowercase().contains(&pv_filter);
                    let pv_force = if pv_filter.is_empty() { None } else { Some(true) };
                    egui::ScrollArea::vertical().id_salt("pvm-tree").max_height(body_h).auto_shrink([false, false]).show(ui, |ui| {
                        let page = self.editor.page();
                        egui::CollapsingHeader::new(format!("Flowsheet: {}", page.name)).default_open(true).open(pv_force).show(ui, |ui| {
                            egui::CollapsingHeader::new("Material Streams").default_open(true).open(pv_force).show(ui, |ui| {
                                for c in &page.connectors {
                                    let Some(st) = c.stream.as_ref().filter(|s| s.role == StreamRole::Material) else { continue };
                                if !pv_keep(&st.name) { continue; }
                                    let glyph = if self.editor.doc.stream_result(c.id).is_some() { "✔" } else if !st.specs.is_empty() { "◆" } else { "○" };
                                    if ui.selectable_label(self.pv_tree_special.is_none() && sel == Some(c.id), format!("{glyph} {}", st.name)).clicked() {
                                        self.pv_tree_special = None;
                                        pick = Some((cur_pi, c.id));
                                    }
                                }
                            });
                            egui::CollapsingHeader::new("Energy Streams").default_open(true).open(pv_force).show(ui, |ui| {
                                for c in &page.connectors {
                                    let Some(st) = c.stream.as_ref().filter(|s| s.role == StreamRole::Energy) else { continue };
                                if !pv_keep(&st.name) { continue; }
                                    if ui.selectable_label(self.pv_tree_special.is_none() && sel == Some(c.id), format!("Q {}", st.name)).clicked() {
                                        self.pv_tree_special = None;
                                        pick = Some((cur_pi, c.id));
                                    }
                                }
                            });
                            egui::CollapsingHeader::new("Blocks").default_open(true).open(pv_force).show(ui, |ui| {
                                for s in &page.shapes {
                                    let Some(op) = s.unit_op.as_ref() else { continue };
                                if !pv_keep(&format!("{} {}", s.tag(), op.kind.label())) { continue; }
                                    let glyph = if self.editor.doc.block_result(s.id).is_some() { "✔" } else if !op.params.is_empty() { "◆" } else { "○" };
                                    if ui.selectable_label(self.pv_tree_special.is_none() && sel == Some(s.id), format!("{glyph} {} ({})", s.tag(), op.kind.label())).clicked() {
                                        self.pv_tree_special = None;
                                        pick = Some((cur_pi, s.id));
                                    }
                                }
                            });
                        });
                        ui.separator();
                        if ui.selectable_label(self.pv_tree_special == Some(0), format!("Environment: {}", self.editor.doc.environment.property_package)).clicked() {
                            self.pv_tree_special = Some(0);
                        }
                        if ui.selectable_label(self.pv_tree_special == Some(1), format!("Components ({})", self.editor.doc.components.len())).clicked() {
                            self.pv_tree_special = Some(1);
                        }
                    });
                });
                let (sep_r, _) = ui.allocate_exact_size(vec2(6.0, body_h), egui::Sense::hover());
                ui.painter().line_segment([sep_r.center_top(), sep_r.center_bottom()], egui::Stroke::new(1.0_f32, HAIRLINE));

                // Right Workspace Tabs
                ui.vertical(|ui| {
                    let rem_w = ui.available_width().max(420.0);
                    ui.set_min_width(rem_w);
                    if let Some(special) = self.pv_tree_special {
                        egui::ScrollArea::vertical().id_salt(("pvm-special", special)).max_height(body_h).auto_shrink([false, true]).show(ui, |ui| {
                            if special == 0 {
                                ui.heading("Environment");
                                ui.label(format!("Property Package: {}", self.editor.doc.environment.property_package));
                                ui.label(format!("Unit Set: {}", self.editor.doc.unit_set.as_str()));
                                ui.label(format!("Components: {}", self.editor.doc.components.len()));
                                ui.add_space(6.0);
                                if ui.button("Edit Fluid Package & Options…").clicked() {
                                    open_env_tab = Some(EnvTab::Package);
                                }
                            } else {
                                ui.heading(format!("Components ({})", self.editor.doc.components.len()));
                                egui::Grid::new("pvm-comp-summary").num_columns(3).spacing(vec2(14.0, 4.0)).striped(true).show(ui, |ui| {
                                    ui.label(RichText::new("Name").strong());
                                    ui.label(RichText::new("Id").strong());
                                    ui.label(RichText::new("CAS").strong());
                                    ui.end_row();
                                    for c in &self.editor.doc.components {
                                        ui.label(&c.name);
                                        ui.label(&c.id);
                                        ui.label(c.cas.as_deref().unwrap_or("—"));
                                        ui.end_row();
                                    }
                                });
                                ui.add_space(6.0);
                                if ui.button("Edit Component List…").clicked() {
                                    open_env_tab = Some(EnvTab::Components);
                                }
                            }
                        });
                    } else {
                        let page_ref = self.editor.page();
                        let tabs: &'static [(u8, &'static str)] = match sel {
                            Some(id) if page_ref.shape(id).is_some_and(|s| s.unit_op.is_some()) => {
                                let kind = page_ref.shape(id).and_then(|s| s.unit_op.as_ref()).map(|o| o.kind);
                                match kind {
                                    Some(UnitOpKind::Column | UnitOpKind::Reactor) => &[(0, "Process Data"), (5, "Streams"), (3, "Profiles"), (6, "Messages"), (4, "Notes")],
                                    _ => &[(0, "Process Data"), (5, "Streams"), (6, "Messages"), (4, "Notes")],
                                }
                            }
                            Some(id) if page_ref.connector(id).and_then(|c| c.stream.as_ref()).is_some_and(|st| st.role == StreamRole::Energy) => {
                                &[(0, "Properties"), (4, "Notes")]
                            }
                            _ => &[(0, "Properties"), (1, "Composition"), (2, "Speciation"), (3, "Analyses"), (4, "Notes")],
                        };
                        if !tabs.iter().any(|(i, _)| *i == tab) {
                            tab = tabs[0].0;
                        }
                        for stale in ["Properties", "Composition", "Speciation", "Analyses", "Notes", "Process Data", "Streams", "Profiles", "Messages"] {
                            ui.ctx().data_mut(|d| d.remove::<egui::Rect>(Id::new(format!("ui:pvm-tab-{stale}"))));
                        }
                        ui.horizontal(|ui| {
                            for &(i, lbl) in tabs {
                                let r = ui.selectable_label(tab == i, lbl);
                                remember(ui.ctx(), &format!("pvm-tab-{lbl}"), r.rect);
                                if r.clicked() {
                                    tab = i;
                                }
                            }
                        });
                        ui.separator();
                        let unit_set = self.editor.doc.unit_set;
                        let custom_units = self.editor.doc.custom_units.clone();
                        let tab_body_h = (body_h - 36.0).max(180.0);
                        egui::ScrollArea::vertical().id_salt(("pvm-body", sel.map(|x| x.0).unwrap_or(0), tab)).max_height(tab_body_h).auto_shrink([false, false]).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded).show(ui, |ui| {
                            let uctx = flowdraft::unitset::UnitCtx::new(unit_set, &custom_units);
                            if let Some(id) = sel {
                                let is_shape = self.editor.page().shape(id).is_some_and(|s| s.unit_op.is_some());
                                if is_shape {
                                    let mut close_win = false;
                                    self.pv_modal_block_ui(ui, id, tab, &uctx, sig_figs, &mut close_win, &mut pick, cur_pi);
                                    if close_win {
                                        self.project_viewer_modal = None;
                                    }
                                } else {
                                    let mut close_win = false;
                                    self.pv_modal_stream_ui(ui, id, tab, &uctx, sig_figs, &mut close_win);
                                    if close_win {
                                        self.project_viewer_modal = None;
                                    }
                                }
                            } else {
                                ui.label(RichText::new("No streams or blocks in this flowsheet yet.").color(CAPTION));
                            }
                        });
                    }
                });
            });

            // Bottom status bar (From / To / Solved / Modified)
            ui.separator();
            ui.horizontal(|ui| {
                if let Some(id) = sel {
                    let page = self.editor.page();
                    if let Some(conn) = page.connector(id) {
                        let from_blk = conn.start.attached_shape().and_then(|sid| page.shape(sid));
                        let to_blk = conn.end.attached_shape().and_then(|sid| page.shape(sid));
                        ui.label(RichText::new("From:").small().color(CAPTION));
                        if let Some(b) = from_blk {
                            if ui.small_button(b.tag()).clicked() {
                                self.pv_tree_special = None;
                                pick = Some((cur_pi, b.id));
                            }
                        } else {
                            ui.label(RichText::new("Free (Feed)").small());
                        }
                        ui.label(RichText::new("To:").small().color(CAPTION));
                        if let Some(b) = to_blk {
                            if ui.small_button(b.tag()).clicked() {
                                self.pv_tree_special = None;
                                pick = Some((cur_pi, b.id));
                            }
                        } else {
                            ui.label(RichText::new("Free (Product)").small());
                        }
                        let solved = self.editor.doc.stream_result(id).is_some();
                        let stale = self.editor.doc.results_stale;
                        let status_lbl = if solved && stale {
                            RichText::new("Status: Modified (re-run needed)").small().color(Color32::from_rgb(181, 71, 8))
                        } else if solved {
                            RichText::new("Status: Solved").small().color(Color32::from_rgb(24, 128, 56))
                        } else {
                            RichText::new("Status: Unsolved").small().color(CAPTION)
                        };
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(status_lbl);
                        });
                    } else if let Some(_s) = page.shape(id) {
                        // R31: a block with no result of its own counts as solved when every stream at its ports has one
                        let ports: Vec<ItemId> = page.connectors.iter().filter(|c| c.stream.is_some() && (c.start.attached_shape() == Some(id) || c.end.attached_shape() == Some(id))).map(|c| c.id).collect();
                        let solved = self.editor.doc.block_result(id).is_some()
                            || (!ports.is_empty() && ports.iter().all(|c| self.editor.doc.stream_result(*c).is_some()));
                        let stale = self.editor.doc.results_stale;
                        let status_lbl = if solved && stale {
                            RichText::new("Status: Modified (re-run needed)").small().color(Color32::from_rgb(181, 71, 8))
                        } else if solved {
                            RichText::new("Status: Solved").small().color(Color32::from_rgb(24, 128, 56))
                        } else {
                            RichText::new("Status: Unsolved").small().color(CAPTION)
                        };
                        ui.label(status_lbl);
                    }
                }
            });
        };
        let win_resp = match docked_win {
            None => {
                ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("risol-project-viewer"), vp_builder, |vctx, _class| {
                    egui::CentralPanel::default().show(vctx, |ui| body(ui));
                    if vctx.input(|i| i.viewport().close_requested()) {
                        vp_closed = true;
                    }
                    let (outer, inner) = vctx.input(|i| (i.viewport().outer_rect, i.viewport().inner_rect));
                    if let (Some(o), Some(inn)) = (outer, inner) {
                        vp_rect = Some(egui::Rect::from_min_size(o.min, inn.size()));
                    }
                });
                None
            }
            Some(win) => win.show(ctx, |ui| body(ui)),
        };
        if vp_closed {
            win_open = false;
        }
        if let Some(r) = vp_rect {
            let new = [r.min.x, r.min.y, r.width(), r.height()];
            if self.pv_window.is_none_or(|o| o.iter().zip(new.iter()).any(|(a, b)| (a - b).abs() > 0.5)) {
                self.pv_window = Some(new);
                ctx.data_mut(|d| d.insert_temp(Id::new("pv-window-dirty"), true));
            }
        }
        if ctx.data(|d| d.get_temp::<bool>(Id::new("pv-window-dirty"))).unwrap_or(false) && !ctx.input(|i| i.pointer.any_down()) {
            self.save_settings();
            ctx.data_mut(|d| d.insert_temp(Id::new("pv-window-dirty"), false));
        }
        if pv_dock_toggle {
            self.pv_docked = !self.pv_docked;
            self.pv_just_opened = true;
            self.save_settings();
        }

        if let Some(wr) = win_resp {
            let r = wr.response.rect;
            remember(ctx, "project-viewer-win", r);
            if r.width() >= 300.0 && r.height() >= 200.0 {
                let new = [r.min.x, r.min.y, r.width(), r.height()];
                let moved = self.pv_rect.is_none_or(|o| o.iter().zip(new.iter()).any(|(a, b)| (a - b).abs() > 0.5));
                self.pv_rect = Some(new);
                // D4: remember the size and place once the drag ends (not every frame of it)
                let dirty_id = Id::new("pv-rect-dirty");
                let dirty = moved || ctx.data(|d| d.get_temp::<bool>(dirty_id)).unwrap_or(false);
                if dirty && !ctx.input(|i| i.pointer.any_down()) {
                    self.save_settings();
                    ctx.data_mut(|d| d.insert_temp(dirty_id, false));
                } else {
                    ctx.data_mut(|d| d.insert_temp(dirty_id, dirty));
                }
            }
        }
        if let Some(t) = open_env_tab {
            let mut draft = EnvironmentDraft::new(self.editor.doc.environment.clone(), self.editor.doc.unit_set)
                .with_components(self.editor.doc.components.clone());
            draft.tab = t;
            draft.focus_comp_search = t == EnvTab::Components;
            self.environment_dialog = Some(draft);
        }

        if nav_delta != 0 && !ordered_items.is_empty() {
            let cur_idx = sel.and_then(|sid| ordered_items.iter().position(|(id, _, _)| *id == sid)).unwrap_or(0) as isize;
            let len = ordered_items.len() as isize;
            let next_idx = ((cur_idx + nav_delta).rem_euclid(len)) as usize;
            self.pv_tree_special = None;
            pick = Some((cur_pi, ordered_items[next_idx].0));
        }
        if let Some((pi, id)) = pick {
            self.select_item(pi, id);
        }
        if !win_open || self.project_viewer_modal.is_none() {
            self.project_viewer_modal = None;
            self.save_settings();
        } else {
            self.project_viewer_modal = Some(tab);
        }
    }

    fn pv_modal_stream_ui(&mut self, ui: &mut Ui, cid: ItemId, tab: u8, uctx: &flowdraft::unitset::UnitCtx<'_>, sig_figs: u8, close_modal: &mut bool) {
        let Some(conn) = self.editor.page().connector(cid).cloned() else { return };
        let Some(st) = conn.stream.clone() else {
            ui.label("Selected line is not configured as a stream.");
            return;
        };
        let upstream_kind = conn.start.attached_shape().and_then(|sid| self.editor.page().shape(sid)).and_then(|s| s.unit_op.as_ref()).map(|o| o.kind);
        let is_calc_stream = upstream_kind.is_some();
        let allow_outlet_p = matches!(
            upstream_kind,
            Some(UnitOpKind::Compressor | UnitOpKind::Pump | UnitOpKind::Expander | UnitOpKind::Valve | UnitOpKind::Heater | UnitOpKind::Cooler | UnitOpKind::HeatExchanger)
        );
        let allow_outlet_t = matches!(upstream_kind, Some(UnitOpKind::Heater | UnitOpKind::Cooler));
        let res = self.editor.doc.stream_result(cid).cloned();
        let spec_blue = Color32::from_rgb(20, 88, 200);
        let spec_fill = Color32::from_rgb(236, 244, 255);
        let calc_black = Color32::from_gray(20);
        let lock_grey = Color32::from_gray(145);
        let warn_bg = Color32::from_rgb(255, 246, 205);
        let warn_fg = Color32::from_rgb(160, 90, 0);

        match tab {
            0 => {
                if st.role == StreamRole::Energy {
                    let duty = res.as_ref().and_then(|r| {
                        r.extra
                            .get("duty")
                            .and_then(|v| pv_extra_num(Some(v)))
                            .or_else(|| r.extra.get("enthalpy_flow").and_then(|v| pv_extra_num(Some(v))))
                    });
                    ui.label(RichText::new(format!("Energy Stream: {}   Duty: {} {}", st.name, pv_fmt_si(duty, Some(flowdraft::unitset::DisplayQuantity::Duty), None, uctx, sig_figs), uctx.unit(flowdraft::unitset::DisplayQuantity::Duty))).strong());
                    return;
                }
                let sp = &st.specs;
                let state_count = sp.intensive_spec_count();
                let flow_has = sp.has_flow_spec();

                let comp_keys: Vec<String> = if !sp.composition.is_empty() {
                    sp.composition.iter().filter(|e| e.fraction > 0.0).map(|e| e.component.clone()).collect()
                } else {
                    self.editor.doc.components.iter().map(|c| c.id.clone()).collect()
                };
                let comp_refs: Vec<&str> = comp_keys.iter().map(String::as_str).collect();
                // one plain note per affected component, instead of the data library's own issue text
                let ki_msgs: Vec<String> = comp_refs
                    .iter()
                    .filter(|k| !flowdraft::data_prep::costald_known_issues(&[**k]).is_empty())
                    .map(|k| {
                        let name = self.editor.doc.components.iter().find(|c| c.id == *k).map(|c| c.name.clone()).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| k.to_string());
                        format!(
                            "{name}: its standard liquid density (as a liquid at 15 °C and 1 atm) is only a rough estimate,                              so Std Liquid Vol Flow, Specific Gravity and API Gravity are approximate.                              Temperature, pressure, flows, enthalpy and the actual density come from the equation of state and are not affected."
                        )
                    })
                    .collect();

                ui.horizontal(|ui| {
                    let mut show_all = self.pv_show_all_phases;
                    let cb = ui.checkbox(&mut show_all, "Show all phases");
                    remember(ui.ctx(), "pvm-show-all-phases", cb.rect);
                    if cb.changed() {
                        self.pv_show_all_phases = show_all;
                        self.save_settings();
                    }
                    ui.label(RichText::new("|").small().color(HAIRLINE));
                    ui.label(RichText::new("Blue = input").small().color(spec_blue));
                    ui.label(RichText::new("Black = calculated").small().color(calc_black));
                    ui.label(RichText::new("Grey = locked").small().color(lock_grey));
                    if !ki_msgs.is_empty() {
                        ui.label(RichText::new("⚠ Data note").small().color(warn_fg))
                            .on_hover_text(ki_msgs.join("\n"));
                    }
                });
                ui.add_space(4.0);

                let pt = res.as_ref().and_then(|r| r.extra.get("phase_table")).and_then(|v| v.as_object());
                let tot = pt.and_then(|o| o.get("total")).and_then(|v| v.as_object());
                let phase_cols: Vec<(&str, &str, Option<&serde_json::Map<String, serde_json::Value>>)> = [
                    ("vapor", "Vapor"),
                    ("liquid", "Light Liquid"),
                    ("heavy_liquid", "Heavy Liquid"),
                    ("mixed_liquid", "Mixed Liquid"),
                ]
                .into_iter()
                .map(|(k, lbl)| (k, lbl, pt.and_then(|o| o.get(k)).and_then(|v| v.as_object())))
                .filter(|(_, _, m)| self.pv_show_all_phases || m.is_some())
                .collect();

                let mut rows = pv_phase_rows(uctx);
                // Insert Molar Enthalpy and Molar Entropy & Vapour Fraction cleanly in spec section.
                rows.insert(2, ("Vapour Fraction", "vapour_fraction", "-".into(), None));
                use flowdraft::unitset::DisplayQuantity as DQ;
                let si_set = matches!(uctx.set, UnitSetName::Si) || (uctx.set == UnitSetName::Custom && uctx.unit(DQ::Temperature) == "K");
                rows.insert(6, ("Molar Enthalpy", "enthalpy_molar", if si_set { "J/mol" } else { "kJ/kmol" }.into(), None));
                rows.insert(7, ("Molar Entropy", "entropy_molar", if si_set { "J/(mol*K)" } else { "kJ/(kmol*K)" }.into(), None));
                let _ = DQ::Temperature;

                egui::ScrollArea::horizontal().id_salt(("pvm-prop-h", cid.0)).show(ui, |ui| {
                    let ncols = 3 + phase_cols.len();
                    egui::Grid::new(("pvm-prop-grid", cid.0)).num_columns(ncols).spacing(vec2(10.0, 4.0)).striped(true).show(ui, |ui| {
                        ui.label(RichText::new("Property").strong());
                        ui.label(RichText::new("Unit").strong());
                        ui.label(RichText::new("Total").strong());
                        for (_, lbl, _) in &phase_cols {
                            ui.label(RichText::new(*lbl).strong());
                        }
                        ui.end_row();

                        for (lbl, key, default_unit, dq) in rows {
                            let spec_meta: Option<(&str, Option<Dimension>, Option<Quantity>, bool)> = match key {
                                "temperature" => Some((
                                    "T",
                                    Some(Dimension::Temperature),
                                    sp.temperature.clone(),
                                    if is_calc_stream { allow_outlet_t || sp.temperature.is_some() } else { sp.temperature.is_some() || state_count < 2 },
                                )),
                                "pressure" => Some((
                                    "P",
                                    Some(Dimension::Pressure),
                                    sp.pressure.clone(),
                                    if is_calc_stream { allow_outlet_p || sp.pressure.is_some() } else { sp.pressure.is_some() || state_count < 2 },
                                )),
                                "vapour_fraction" => Some((
                                    "vf",
                                    None,
                                    sp.vapour_fraction.map(|v| Quantity { value: v, unit: "-".into() }),
                                    !is_calc_stream && (sp.vapour_fraction.is_some() || state_count < 2),
                                )),
                                "molar_flow" => Some((
                                    "molar",
                                    Some(Dimension::MolarFlow),
                                    sp.molar_flow.clone(),
                                    !is_calc_stream && (sp.molar_flow.is_some() || !flow_has),
                                )),
                                "mass_flow" => Some((
                                    "mass",
                                    Some(Dimension::MassFlow),
                                    sp.mass_flow.clone(),
                                    !is_calc_stream && (sp.mass_flow.is_some() || !flow_has),
                                )),
                                "std_liquid_vol_flow" => Some((
                                    "vol",
                                    Some(Dimension::VolumetricFlow),
                                    sp.std_liquid_vol_flow.clone(),
                                    !is_calc_stream && (sp.std_liquid_vol_flow.is_some() || !flow_has),
                                )),
                                "enthalpy_molar" => Some((
                                    "H",
                                    Some(Dimension::MolarEnthalpy),
                                    sp.enthalpy.clone(),
                                    !is_calc_stream && (sp.enthalpy.is_some() || state_count < 2),
                                )),
                                "entropy_molar" => Some((
                                    "S",
                                    Some(Dimension::MolarEntropy),
                                    sp.entropy.clone(),
                                    !is_calc_stream && (sp.entropy.is_some() || state_count < 2),
                                )),
                                _ => None,
                            };

                            let is_ki_row = !ki_msgs.is_empty() && matches!(key, "std_liquid_vol_flow" | "specific_gravity" | "api_gravity");
                            if is_ki_row {
                                ui.horizontal(|ui| {
                                    ui.label(lbl);
                                    ui.label(RichText::new("⚠").color(warn_fg))
                                        .on_hover_text(ki_msgs.join("\n"));
                                });
                            } else {
                                ui.label(lbl);
                            }

                            let mut row_unit = default_unit.clone();
                            if let Some((tag, maybe_dim, q, _)) = &spec_meta {
                                let ukey = Id::new(("pvm-unit-pref", cid.0, *tag, uctx.set.as_str()));
                                if let Some(q_val) = q {
                                    row_unit = q_val.unit.clone();
                                } else if let Some(pref) = ui.data(|d| d.get_temp::<String>(ukey)) {
                                    row_unit = pref;
                                }
                                if let Some(dim) = maybe_dim {
                                    let old_u = row_unit.clone();
                                    if let Some(new_u) = unit_combo(ui, ("pvm-unit", cid.0, *tag), &row_unit, *dim) {
                                        ui.data_mut(|d| d.insert_temp(ukey, new_u.clone()));
                                        row_unit = new_u.clone();
                                        let tname = (*tag).to_string();
                                        self.editor.edit_stream(cid, &format!("pvm-unit-{tag}"), move |s| {
                                            if let Some(cur_q) = get_quantity(s, &tname) {
                                                let conv = units::convert(cur_q.value, &old_u, &new_u).map(|v| (v * 1e9).round() / 1e9).unwrap_or(cur_q.value);
                                                set_quantity(s, &tname, Some(Quantity { value: conv, unit: new_u.clone() }));
                                            }
                                        });
                                    }
                                } else {
                                    ui.label(RichText::new(&row_unit).color(CAPTION));
                                }
                            } else {
                                ui.label(RichText::new(&row_unit).color(CAPTION));
                            }

                            let vt_si = pv_phase_val(tot, key).or_else(|| match key {
                                "temperature" => res.as_ref().and_then(|r| r.t),
                                "pressure" => res.as_ref().and_then(|r| r.p),
                                "vapour_fraction" => res.as_ref().and_then(|r| r.vapour_fraction),
                                "molar_flow" => res.as_ref().and_then(|r| r.flow_molar),
                                "mass_flow" => res.as_ref().and_then(|r| r.flow_mass),
                                "enthalpy_molar" => res.as_ref().and_then(|r| r.extra.get("enthalpy_molar").and_then(|v| pv_extra_num(Some(v)))),
                                "entropy_molar" => res.as_ref().and_then(|r| r.extra.get("entropy_molar").and_then(|v| pv_extra_num(Some(v)))),
                                _ => None,
                            });

                            if let Some((tag, _, q, can_edit)) = spec_meta {
                                let is_input = q.is_some();
                                if is_input || can_edit {
                                    let shown_val = q.as_ref().map(|x| x.value);
                                    let hint_txt = if q.is_none() {
                                        vt_si.and_then(|si| units::from_si(si, &row_unit).ok().or(Some(si))).map(|v| format!("{v:.4}"))
                                    } else {
                                        None
                                    };
                                    let tc = if is_input { Some(spec_blue) } else { Some(calc_black) };
                                    let bg = if is_ki_row { Some(warn_bg) } else if is_input { Some(spec_fill) } else { None };
                                    let (changed, resp) = number_box_styled(
                                        ui,
                                        Id::new(("pvm-spec", cid.0, tag)),
                                        shown_val,
                                        84.0,
                                        hint_txt.as_deref(),
                                        if row_unit != "-" { Some(row_unit.as_str()) } else { None },
                                        tc,
                                        bg,
                                    );
                                    attach_field_help(&resp, tag, shown_val, if row_unit != "-" { Some(row_unit.as_str()) } else { None });
                                    remember(ui.ctx(), &format!("pvm-spec-{tag}"), resp.rect);
                                    if let Some(v) = changed {
                                        if tag == "vf" {
                                            self.editor.edit_stream(cid, "pvm-spec-vf", move |s| s.specs.vapour_fraction = v);
                                        } else {
                                            let u_set = row_unit.clone();
                                            self.editor.edit_stream(cid, &format!("pvm-spec-{tag}"), move |s| set_quantity(s, tag, v.map(|val| Quantity { value: val, unit: u_set })));
                                        }
                                    }
                                } else {
                                    ui.ctx().data_mut(|d| d.remove::<egui::Rect>(Id::new(format!("ui:pvm-spec-{tag}"))));
                                    let txt = if let Some(si) = vt_si {
                                        if row_unit != "-" {
                                            units::from_si(si, &row_unit).ok().map(|v| pv_fmt_num(v, sig_figs)).unwrap_or_else(|| pv_fmt_si(Some(si), dq, Some(&row_unit), uctx, sig_figs))
                                        } else {
                                            pv_fmt_num(si, sig_figs)
                                        }
                                    } else {
                                        "—".into()
                                    };
                                    let col = if vt_si.is_some() { calc_black } else { lock_grey };
                                    let frame_fill = if is_ki_row { warn_bg } else { Color32::from_rgb(241, 243, 246) };
                                    let lock_resp = egui::Frame::new()
                                        .fill(frame_fill)
                                        .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(218, 222, 228)))
                                        .inner_margin(egui::Margin::symmetric(6, 3))
                                        .show(ui, |ui| {
                                            ui.set_min_width(72.0);
                                            ui.label(RichText::new(txt).color(col));
                                        })
                                        .response
                                        .on_hover_text(if is_calc_stream {
                                            "Calculated from upstream block"
                                        } else {
                                            "Locked: DOF already satisfied (clear an existing spec to edit)"
                                        });
                                    remember(ui.ctx(), &format!("pvm-spec-locked-{tag}"), lock_resp.rect);
                                }
                            } else {
                                let txt = pv_fmt_si(vt_si, dq, Some(&row_unit), uctx, sig_figs);
                                let rt = RichText::new(txt).color(if vt_si.is_some() { calc_black } else { lock_grey });
                                if is_ki_row {
                                    egui::Frame::new().fill(warn_bg).inner_margin(egui::Margin::symmetric(4, 2)).show(ui, |ui| {
                                        ui.label(rt);
                                    });
                                } else {
                                    ui.label(rt);
                                }
                            }

                            for (pk, _, pmap) in &phase_cols {
                                let pv = pv_phase_val(*pmap, key).or_else(|| match (key, *pk) {
                                    ("vapour_fraction", "vapor") if vt_si.is_some() => Some(1.0),
                                    ("vapour_fraction", _) if vt_si.is_some() => Some(0.0),
                                    _ => None,
                                });
                                ui.label(RichText::new(pv_fmt_si(pv, dq, Some(&row_unit), uctx, sig_figs)).color(calc_black));
                            }
                            ui.end_row();
                        }
                    });
                });
                ui.add_space(6.0);
                self.pv_stream_messages_box(ui, cid, &st.name, &ki_msgs);
            }
            1 => {
                let comps = self.editor.doc.components.clone();
                if comps.is_empty() {
                    ui.label(RichText::new("No components configured yet. Use Ribbon > Components to add components.").color(CAPTION));
                    return;
                }
                let lcomp = res.as_ref().and_then(|r| r.extra.get("liquid_composition")).and_then(|v| v.as_object());
                let hlcomp = res.as_ref().and_then(|r| r.extra.get("heavy_liquid_composition")).and_then(|v| v.as_object());
                let mlcomp = res.as_ref().and_then(|r| r.extra.get("mixed_liquid_composition")).and_then(|v| v.as_object());
                let vcomp = res.as_ref().and_then(|r| r.extra.get("vapour_composition")).and_then(|v| v.as_object());
                let res_comp = res.as_ref().map(|r| &r.composition);

                let phase_comp_cols: Vec<(&str, Option<&serde_json::Map<String, serde_json::Value>>)> = [
                    ("Vapor (y)", vcomp),
                    ("Light Liquid (x)", lcomp),
                    ("Heavy Liquid (x2)", hlcomp),
                    ("Mixed Liquid", mlcomp),
                ]
                .into_iter()
                .filter(|(_, m)| self.pv_show_all_phases || m.is_some())
                .collect();

                if is_calc_stream {
                    ui.label(RichText::new("Calculated downstream stream — composition is read-only.").small().color(CAPTION));
                    ui.add_space(4.0);
                    let ncols = 2 + phase_comp_cols.len();
                    egui::Grid::new(("pvm-comp-ro-grid", cid.0)).num_columns(ncols).spacing(vec2(12.0, 4.0)).striped(true).show(ui, |ui| {
                        ui.label(RichText::new("Component").strong());
                        ui.label(RichText::new("Total (z)").strong());
                        for (lbl, _) in &phase_comp_cols {
                            ui.label(RichText::new(*lbl).strong());
                        }
                        ui.end_row();
                        for comp in &comps {
                            let cid_str = &comp.id;
                            ui.label(&comp.name).on_hover_text(format!("id: {cid_str}"));
                            let ztot = res_comp.and_then(|m| m.get(cid_str).copied());
                            ui.label(RichText::new(ztot.map(|v| format!("{v:.5}")).unwrap_or_else(|| "—".into())).color(calc_black));
                            for (_, m) in &phase_comp_cols {
                                let pv = m.and_then(|o| pv_extra_num(o.get(cid_str)));
                                ui.label(RichText::new(pv.map(|v| format!("{v:.5}")).unwrap_or_else(|| "—".into())).color(calc_black));
                            }
                            ui.end_row();
                        }
                    });
                    return;
                }

                let sp = &st.specs;
                let mode_key = Id::new(("pvm-comp-flows-mode", cid.0));
                let mut comp_flows_mode = if !sp.component_flows.is_empty() {
                    true
                } else if !sp.composition.is_empty() {
                    false
                } else {
                    ui.data(|d| d.get_temp::<bool>(mode_key)).unwrap_or(false)
                };
                let (flow_dim, default_flow_u) = match sp.basis {
                    Basis::Mole => (Dimension::MolarFlow, uctx.unit(flowdraft::unitset::DisplayQuantity::MolarFlow)),
                    Basis::Mass => (Dimension::MassFlow, uctx.unit(flowdraft::unitset::DisplayQuantity::MassFlow)),
                    Basis::StdLiquidVolume => (Dimension::VolumetricFlow, uctx.unit(flowdraft::unitset::DisplayQuantity::StdLiquidVolFlow)),
                };
                let fukey = Id::new(("pvm-comp-flow-u", cid.0, sp.basis as u8));
                let flow_u = ui.data(|d| d.get_temp::<String>(fukey)).unwrap_or_else(|| default_flow_u.to_string());

                ui.horizontal(|ui| {
                    let mut basis = sp.basis;
                    let basis_label = match basis {
                        Basis::Mole => "Mole",
                        Basis::Mass => "Mass",
                        Basis::StdLiquidVolume => "Std liq vol",
                    };
                    ui.label("Basis:");
                    egui::ComboBox::from_id_salt(("pvm-basis", cid.0)).selected_text(basis_label).width(100.0).show_ui(ui, |ui| {
                        ui.selectable_value(&mut basis, Basis::Mole, "Mole");
                        ui.selectable_value(&mut basis, Basis::Mass, "Mass");
                        ui.selectable_value(&mut basis, Basis::StdLiquidVolume, "Std liq vol");
                    });
                    if basis != sp.basis {
                        self.editor.edit_stream(cid, "pvm-basis", move |s| s.specs.basis = basis);
                    }
                    if ui.selectable_label(!comp_flows_mode, "Fractions").clicked() && comp_flows_mode {
                        comp_flows_mode = false;
                        ui.data_mut(|d| d.insert_temp(mode_key, false));
                        self.editor.edit_stream(cid, "pvm-mode-frac", |s| {
                            let sum = s.specs.component_flows_sum();
                            if sum > 0.0 {
                                s.specs.composition = s.specs.component_flows.iter().map(|e| flowdraft::process::CompositionEntry { component: e.component.clone(), fraction: e.fraction / sum }).collect();
                            }
                            s.specs.component_flows.clear();
                        });
                    }
                    if ui.selectable_label(comp_flows_mode, "Flows").clicked() && !comp_flows_mode {
                        comp_flows_mode = true;
                        ui.data_mut(|d| d.insert_temp(mode_key, true));
                        self.editor.edit_stream(cid, "pvm-mode-flow", |s| {
                            if !s.specs.composition.is_empty() {
                                s.specs.component_flows = s.specs.composition.clone();
                            }
                            s.specs.composition.clear();
                        });
                    }
                    if comp_flows_mode {
                        if let Some(nu) = unit_combo(ui, ("pvm-cflow-u", cid.0), &flow_u, flow_dim) {
                            ui.data_mut(|d| d.insert_temp(fukey, nu));
                        }
                    }
                });

                let sum_disp = if comp_flows_mode {
                    let sum_si = clean_zero(sp.component_flows_sum());
                    let sum_u = units::from_si(sum_si, &flow_u).unwrap_or(sum_si);
                    format!("Total: {:.4} {flow_u}", clean_zero(sum_u))
                } else {
                    let sum = clean_zero(sp.composition_sum());
                    format!("Sum: {sum:.4}")
                };
                ui.horizontal(|ui| {
                    let sum = clean_zero(sp.composition_sum());
                    let off = !comp_flows_mode && !sp.composition.is_empty() && (sum - 1.0).abs() > 1e-6;
                    ui.label(RichText::new(sum_disp).strong().color(if off { Color32::from_rgb(190, 40, 40) } else { calc_black }));
                    if !comp_flows_mode && sum > 0.0 {
                        let nb = ui.small_button(if off { "Normalise to 1.0" } else { "Normalise" });
                        remember(ui.ctx(), "pvm-comp-normalise", nb.rect);
                        if nb.clicked() {
                            self.editor.edit_stream(cid, "pvm-norm", |s| {
                                s.specs.normalize();
                            });
                        }
                    }
                    if ui.small_button("Clear").clicked() {
                        self.editor.edit_stream(cid, "pvm-comp-clear", |s| {
                            s.specs.composition.clear();
                            s.specs.component_flows.clear();
                        });
                    }
                });
                ui.add_space(4.0);

                let show_calc = res_comp.is_some();
                let ncols = 2 + if show_calc { 1 + phase_comp_cols.len() } else { 0 };
                let input_col_title = if comp_flows_mode {
                    format!("Flow ({flow_u})")
                } else {
                    match sp.basis {
                        Basis::Mole => "Mole Frac".into(),
                        Basis::Mass => "Mass Frac".into(),
                        Basis::StdLiquidVolume => "Std Liq Vol Frac".into(),
                    }
                };
                egui::Grid::new(("pvm-comp-grid", cid.0)).num_columns(ncols).spacing(vec2(12.0, 4.0)).striped(true).show(ui, |ui| {
                    ui.label(RichText::new("Component").strong());
                    ui.label(RichText::new(input_col_title).strong().color(spec_blue));
                    if show_calc {
                        ui.label(RichText::new("Total (z)").strong());
                        for (lbl, _) in &phase_comp_cols {
                            ui.label(RichText::new(*lbl).strong());
                        }
                    }
                    ui.end_row();
                    for comp in &comps {
                        let cid_str = comp.id.clone();
                        ui.label(&comp.name).on_hover_text(format!("id: {cid_str}"));
                        let spec_val = if comp_flows_mode {
                            sp.component_flows
                                .iter()
                                .find(|e| e.component == cid_str)
                                .map(|e| units::from_si(e.fraction, &flow_u).unwrap_or(e.fraction))
                        } else {
                            sp.composition.iter().find(|e| e.component == cid_str).map(|e| e.fraction)
                        };
                        let has_val = spec_val.is_some();
                        let (changed, r) = number_box_styled(
                            ui,
                            Id::new(("pvm-comp", cid.0, &cid_str, comp_flows_mode)),
                            spec_val,
                            84.0,
                            None,
                            None,
                            if has_val { Some(spec_blue) } else { Some(calc_black) },
                            if has_val { Some(spec_fill) } else { None },
                        );
                        remember(ui.ctx(), &format!("pvm-comp-{cid_str}"), r.rect);
                        if let Some(v) = changed {
                            let cname = cid_str.clone();
                            let fu = flow_u.clone();
                            self.editor.edit_stream(cid, &format!("pvm-comp-{cname}"), move |s| {
                                if comp_flows_mode {
                                    match v {
                                        Some(val) => {
                                            let si = units::to_si(val, &fu).unwrap_or(val);
                                            s.specs.set_component_flow(&cname, si);
                                        }
                                        None => s.specs.component_flows.retain(|e| e.component != cname),
                                    }
                                } else {
                                    match v {
                                        Some(val) => s.specs.set_fraction(&cname, val),
                                        None => s.specs.composition.retain(|e| e.component != cname),
                                    }
                                }
                            });
                        }
                        if show_calc {
                            let ztot = res_comp.and_then(|m| m.get(&cid_str).copied());
                            ui.label(RichText::new(ztot.map(|v| format!("{v:.5}")).unwrap_or_else(|| "—".into())).color(calc_black));
                            for (_, m) in &phase_comp_cols {
                                let pv = m.and_then(|o| pv_extra_num(o.get(&cid_str)));
                                ui.label(RichText::new(pv.map(|v| format!("{v:.5}")).unwrap_or_else(|| "—".into())).color(calc_black));
                            }
                        }
                        ui.end_row();
                    }
                });
            }
            2 => {
                if let Some(sp) = res.as_ref().and_then(|r| r.extra.get("speciation")).and_then(|v| v.as_object()) {
                    if let (Some(ph), Some(is)) = (pv_extra_num(sp.get("pH")), pv_extra_num(sp.get("ionic_strength"))) {
                        ui.label(RichText::new(format!("pH: {ph:.3}     Ionic Strength: {is:.4} mol/kg")).strong());
                    }
                    ui.add_space(4.0);
                    if let Some(species) = sp.get("species_molality").and_then(|v| v.as_object()) {
                        egui::Grid::new(("pvm-spec-grid", cid.0)).num_columns(2).spacing(vec2(16.0, 4.0)).striped(true).show(ui, |ui| {
                            ui.label(RichText::new("Ion / Species").strong());
                            ui.label(RichText::new("Molality (mol/kg)").strong());
                            ui.end_row();
                            for (ion, val) in species {
                                if let Some(mv) = pv_extra_num(Some(val)) {
                                    ui.label(ion);
                                    ui.label(format!("{mv:.5e}"));
                                    ui.end_row();
                                }
                            }
                        });
                    }
                } else {
                    ui.label(RichText::new("No aqueous ionic speciation available for this stream. Solve with an Electrolyte / Amine package to inspect pH, ionic strength, and species molalities.").color(CAPTION));
                }
            }
            3 => {
                if st.role == StreamRole::Material {
                    if ui.button("Open Stream Analysis & Phase Envelope Plots…").clicked() {
                        let mut st_dlg = StreamAnalysisState::new(cid, st.name.clone());
                        self.start_stream_analysis(&mut st_dlg);
                        self.stream_analysis_dialog = Some(st_dlg);
                        *close_modal = true;
                    }
                    ui.add_space(6.0);
                }
                if let Some(res) = &res {
                    render_stream_phase_breakdown(ui, cid.0 + 100_000, res, uctx, sig_figs);
                } else {
                    ui.label(RichText::new("Run the flowsheet (Run All) to see stream analysis and transport properties.").color(CAPTION));
                }
            }
            _ => {
                let mut txt = st.notes.clone();
                ui.label(RichText::new("Stream Engineering Notes:").strong());
                if ui.add(egui::TextEdit::multiline(&mut txt).desired_rows(12).desired_width(610.0)).changed() {
                    self.editor.edit_stream(cid, "stream-notes", move |s| s.notes = txt);
                }
            }
        }
    }

    fn pv_modal_block_ui(
        &mut self,
        ui: &mut Ui,
        id: ItemId,
        tab: u8,
        uctx: &flowdraft::unitset::UnitCtx<'_>,
        sig_figs: u8,
        close_modal: &mut bool,
        pick: &mut Option<(usize, ItemId)>,
        cur_pi: usize,
    ) {
        let Some(shape) = self.editor.page().shape(id).cloned() else { return };
        let Some(op) = shape.unit_op.as_ref() else { return };
        let res = self.editor.doc.block_result(id).cloned();
        let spec_blue = Color32::from_rgb(20, 88, 200);
        let spec_fill = Color32::from_rgb(236, 244, 255);
        let calc_black = Color32::from_gray(20);
        let lock_grey = Color32::from_gray(145);

        // Compute DOF summary across required_specs (counting D9 outlet stream specs ONCE).
        let (dof_rem, dof_text, dof_color, synced_sources) = {
            let page = self.editor.page();
            let mut rem: isize = 0;
            let mut missing_desc: Vec<String> = Vec::new();
            let mut over_desc: Vec<String> = Vec::new();
            let mut synced: Vec<(String, String, flowdraft::process::Quantity)> = Vec::new();
            for p in &op.params {
                if !p.calculated && p.number().is_none() {
                    if let Some((sname, q)) = flowdraft::check::outlet_stream_spec_for_param(page, id, &p.label) {
                        synced.push((p.label.clone(), sname, q));
                    }
                }
            }
            if op.kind == UnitOpKind::Column {
                if let Some(col) = &op.column {
                    rem = col.remaining_dof() as isize;
                    if rem > 0 {
                        missing_desc.push(format!("{rem} column spec(s)"));
                    } else if rem < 0 {
                        over_desc.push("over-specified".into());
                    }
                }
            } else {
                for alts in op.kind.required_specs() {
                    let given: Vec<&str> = alts
                        .iter()
                        .copied()
                        .filter(|a| op.is_specified(a) || flowdraft::check::outlet_stream_spec_for_param(page, id, a).is_some())
                        .collect();
                    if given.is_empty() {
                        rem += 1;
                        missing_desc.push(alts.iter().map(|s| plain_block_param_label(s)).collect::<Vec<_>>().join(" or "));
                    } else if alts.len() > 1 && given.len() > 1 {
                        rem -= (given.len() as isize) - 1;
                        over_desc.push(given.iter().map(|s| plain_block_param_label(s)).collect::<Vec<_>>().join(" + "));
                    }
                }
            }
            if !over_desc.is_empty() || rem < 0 {
                (rem, format!("Over-specified ({rem} DOF): {}", over_desc.join("; ")), Color32::from_rgb(190, 40, 40), synced)
            } else if rem > 0 {
                (rem, format!("DOF: {rem} remaining — {}", missing_desc.join("; ")), Color32::from_rgb(181, 71, 8), synced)
            } else {
                (0, "DOF: 0 (fully specified)".into(), Color32::from_rgb(24, 128, 56), synced)
            }
        };

        if op.catalog.as_deref() == Some("sheet_connector") {
            if let Some(goto) = self.sheet_pair_ui(ui, id) {
                *pick = Some(goto);
            }
            ui.separator();
        }
        // Block header strip: DOF counter + Execute this block button + Column Specs button.
        let running = self.solver.run.is_running();
        ui.horizontal(|ui| {
            let ex = ui.add_enabled(!running, egui::Button::new("Execute this block"));
            remember(ui.ctx(), "pvm-execute-block", ex.rect);
            if ex.clicked() {
                self.run_solver_with_scope(flowdraft::solver_run::Scope {
                    kind: "block".into(),
                    target: Some(flowdraft::flowsheet::id_text(id)),
                });
            }
            if op.kind == UnitOpKind::Column {
                if ui.button("Column Specs…").clicked() {
                    self.column_specs_dialog = Some(id);
                }
            }
            ui.label(RichText::new("|").small().color(HAIRLINE));
            ui.label(RichText::new(dof_text).small().strong().color(dof_color));
        });
        if let Some(note) = ui.ctx().data(|d| d.get_temp::<String>(Id::new(("pvm-replaced", id.0)))) {
            ui.label(RichText::new(format!("ℹ {note}")).small().color(Color32::from_rgb(20, 88, 200)));
        }
        let _ = dof_rem;

        // D9 hint: Compressor/Expander with BOTH outlet stream T and efficiency set.
        if matches!(op.kind, UnitOpKind::Compressor | UnitOpKind::Expander) {
            let page = self.editor.page();
            let out_t = flowdraft::check::outlet_stream_spec_for_param(page, id, "outlet_temperature");
            let has_eff = op.is_specified("isentropic_efficiency") || op.is_specified("efficiency") || op.is_specified("polytropic_efficiency");
            if let (Some((sname, _)), true) = (out_t, has_eff) {
                ui.label(
                    RichText::new(format!(
                        "Hint: outlet temperature is set on stream {sname} AND efficiency is set on {}; solver determines outlet T from pressure and efficiency.",
                        shape.tag()
                    ))
                    .small()
                    .color(Color32::from_rgb(160, 90, 0)),
                );
            }
        }
        ui.add_space(4.0);

        match tab {
            0 => {
                use flowdraft::unitset::DisplayQuantity as DQ;
                let mut shown_calc_keys: std::collections::HashSet<&'static str> = std::collections::HashSet::new();
                let out_conn = self.editor.page().connectors.iter().find(|c| {
                    c.stream.as_ref().is_some_and(|st| st.role == StreamRole::Material)
                        && matches!(c.start, flowdraft::model::Endpoint::Attached { shape: sid, .. } | flowdraft::model::Endpoint::Dynamic { shape: sid } if sid == id)
                }).cloned();
                let out_sr = out_conn.as_ref().and_then(|c| self.editor.doc.stream_result(c.id)).cloned();

                // Map parameter labels to calculated result SI values (if available) for greyed calculated rows.
                let calc_value_for_label = |label: &str| -> Option<(f64, Option<DQ>, Option<&'static str>)> {
                    let r = res.as_ref()?;
                    match label {
                        "power" => r.power.map(|w| (w, Some(DQ::Power), None)),
                        "duty" => r.duty.map(|w| (w, Some(DQ::Duty), None)),
                        "outlet_pressure" => r
                            .extra
                            .get("outlet_P")
                            .and_then(|v| pv_extra_num(Some(v)))
                            .or_else(|| out_sr.as_ref().and_then(|sr| sr.p))
                            .map(|p| (p, Some(DQ::Pressure), None)),
                        "pressure_ratio" => r.extra.get("pressure_ratio").and_then(|v| pv_extra_num(Some(v))).map(|v| (v, None, Some("-"))),
                        "outlet_temperature" => r
                            .extra
                            .get("outlet_temperature")
                            .or_else(|| r.extra.get("outlet_T"))
                            .and_then(|v| pv_extra_num(Some(v)))
                            .or_else(|| out_sr.as_ref().and_then(|sr| sr.t))
                            .map(|t| (t, Some(DQ::Temperature), None)),
                        _ => None,
                    }
                };

                egui::Grid::new(("pvm-blk-grid", id.0)).num_columns(4).spacing(vec2(12.0, 4.0)).striped(true).show(ui, |ui| {
                    ui.label(RichText::new("Parameter / Result").strong());
                    ui.label(RichText::new("Value").strong());
                    ui.label(RichText::new("Unit").strong());
                    ui.label(RichText::new("Source").strong());
                    ui.end_row();

                    for (i, p) in op.params.iter().enumerate() {
                        let human = plain_block_param_label(&p.label);
                        ui.label(&human);

                        // A "calc" tick never locks a spec cell (R24-B): a parameter that can answer one of the block's
                        // requirements stays an editable cell here; typing a number makes it an input again.
                        let spec_capable = op.kind.required_specs().iter().any(|alts| alts.contains(&p.label.as_str()));
                        if p.calculated && !spec_capable {
                            match p.label.as_str() {
                                "power" => { shown_calc_keys.insert("power"); }
                                "duty" => { shown_calc_keys.insert("duty"); }
                                "outlet_pressure" => { shown_calc_keys.insert("outlet_pressure"); }
                                "outlet_temperature" => { shown_calc_keys.insert("outlet_temperature"); }
                                _ => {}
                            }
                            let (si_opt, dq, unit_ovr) = calc_value_for_label(&p.label)
                                .map(|(v, d, u)| (Some(v), d, u))
                                .unwrap_or((None, None, None));
                            let u_disp = if !p.unit.is_empty() {
                                block_param_unit(p, uctx)
                            } else if let Some(d) = dq {
                                uctx.unit(d).to_string()
                            } else {
                                unit_ovr.unwrap_or("-").to_string()
                            };
                            let val_str = if let Some(si) = si_opt {
                                units::from_si(si, &u_disp)
                                    .ok()
                                    .map(|v| pv_fmt_num(v, sig_figs))
                                    .unwrap_or_else(|| pv_fmt_si(Some(si), dq, Some(&u_disp), uctx, sig_figs))
                            } else {
                                "—".into()
                            };
                            let calc_fr = egui::Frame::new()
                                .fill(Color32::from_rgb(241, 243, 246))
                                .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(218, 222, 228)))
                                .inner_margin(egui::Margin::symmetric(6, 3))
                                .show(ui, |ui| {
                                    ui.set_min_width(84.0);
                                    ui.label(RichText::new(val_str).color(if si_opt.is_some() { calc_black } else { lock_grey }));
                                });
                            remember(ui.ctx(), &format!("pvm-blk-calc-{}", p.label), calc_fr.response.rect);
                            ui.label(RichText::new(u_disp).color(CAPTION));
                            ui.label(RichText::new("Calculated").small().color(CAPTION));
                            ui.end_row();
                            continue;
                        }

                        if is_text_param(p) {
                            ui.horizontal(|ui| {
                                let mut txt = p.value.clone();
                                if ui.add(egui::TextEdit::singleline(&mut txt).desired_width(140.0)).changed() {
                                    self.editor.edit_process_shape(id, &format!("pvm-param-{i}"), move |sh| {
                                        if let Some(q) = sh.unit_op.as_mut().and_then(|o| o.params.get_mut(i)) {
                                            q.value = txt;
                                        }
                                    });
                                }
                                if p.label == "reaction_set" && ui.small_button("Edit…").clicked() {
                                    self.reaction_editor_dialog = Some(ReactionEditorState::open(id, &p.value, &self.editor.doc.reaction_sets));
                                }
                            });
                            ui.label(RichText::new(&p.unit).color(CAPTION));
                            ui.label(RichText::new(if p.value.trim().is_empty() { "" } else { "User input" }).small().color(spec_blue));
                            ui.end_row();
                            continue;
                        }

                        // Numeric parameter (with optional D9 outlet-stream sync).
                        let synced = synced_sources.iter().find(|(lbl, _, _)| *lbl == p.label).map(|(_, sname, q)| (sname.clone(), q.clone()));
                        let disp_unit = if !p.unit.is_empty() {
                            block_param_unit(p, uctx)
                        } else if p.label.contains("efficiency") || p.label.contains("fraction") || p.label == "conversion" || p.label == "pressure_ratio" {
                            "-".into()
                        } else {
                            String::new()
                        };
                        let shown_num = if let Some(n) = p.number().filter(|_| !p.calculated) {
                            Some(n)
                        } else if let Some((_, ref sq)) = synced {
                            if !disp_unit.is_empty() && !sq.unit.is_empty() {
                                units::convert(sq.value, &sq.unit, &disp_unit).ok().or(Some(sq.value))
                            } else {
                                Some(sq.value)
                            }
                        } else {
                            None
                        };
                        let is_input = shown_num.is_some();
                        let calc_hint = if !is_input {
                            calc_value_for_label(&p.label)
                                .and_then(|(si, _, _)| {
                                    if !disp_unit.is_empty() && disp_unit != "-" {
                                        units::from_si(si, &disp_unit).ok()
                                    } else {
                                        Some(si)
                                    }
                                })
                                .map(|v| pv_fmt_num(v, sig_figs))
                        } else {
                            None
                        };
                        if !is_input && calc_hint.is_some() {
                            match p.label.as_str() {
                                "pressure_ratio" => { shown_calc_keys.insert("pressure_ratio"); }
                                "outlet_pressure" => { shown_calc_keys.insert("outlet_pressure"); }
                                "outlet_temperature" => { shown_calc_keys.insert("outlet_temperature"); }
                                _ => {}
                            }
                        }
                        let target_u = if !disp_unit.is_empty() { Some(disp_unit.as_str()) } else { None };
                        let (changed, r) = number_box_styled(
                            ui,
                            Id::new(("pvm-param", id.0, i)),
                            shown_num,
                            88.0,
                            calc_hint.as_deref(),
                            target_u,
                            if is_input { Some(spec_blue) } else { Some(calc_black) },
                            if is_input { Some(spec_fill) } else { None },
                        );
                        attach_field_help(&r, &p.label, shown_num, target_u);
                        remember(ui.ctx(), &format!("pvm-param-{}", p.label), r.rect);
                        if !is_input && calc_hint.is_some() {
                            remember(ui.ctx(), &format!("pvm-blk-calc-{}", p.label), r.rect);
                        }
                        if let Some(v) = changed {
                            let label_clone = p.label.clone();
                            let u_clone = disp_unit.clone();
                            if synced.is_some() {
                                if let Some(oc) = &out_conn {
                                    let oc_id = oc.id;
                                    self.editor.edit_stream(oc_id, &format!("pvm-sync-{}", label_clone), move |st| {
                                        let q = v.map(|val| Quantity::new(val, if u_clone.is_empty() { "bar(a)" } else { u_clone.as_str() }));
                                        match label_clone.as_str() {
                                            "outlet_pressure" => st.specs.pressure = q,
                                            "outlet_temperature" => st.specs.temperature = q,
                                            "vapour_fraction" => st.specs.vapour_fraction = v,
                                            _ => {}
                                        }
                                    });
                                }
                            } else {
                                let text = v.map(|val| val.to_string()).unwrap_or_default();
                                let typed_unit = disp_unit.clone();
                                if v.is_some() {
                                    let replaced = op.competing_specs(i);
                                    if !replaced.is_empty() {
                                        let msg = format!(
                                            "{} replaced {} as the spec (DOF stays 0).",
                                            plain_block_param_label(&p.label),
                                            replaced.iter().map(|l| plain_block_param_label(l)).collect::<Vec<_>>().join(", ")
                                        );
                                        ui.ctx().data_mut(|d| d.insert_temp(Id::new(("pvm-replaced", id.0)), msg.clone()));
                                        self.status = msg;
                                    }
                                }
                                self.editor.edit_process_shape(id, &format!("pvm-param-{i}"), move |sh| {
                                    if let Some(op) = sh.unit_op.as_mut() {
                                        if let Some(q) = op.params.get_mut(i) {
                                            q.value = text;
                                            // the number is in the unit the cell showed (the unit set's for an empty cell)
                                            if !typed_unit.is_empty() && !q.value.is_empty() {
                                                q.unit = typed_unit;
                                            }
                                        }
                                        // R24-B: a T or VF typed on a flash replaces its duty spec (DOF stays 0)
                                        op.replace_competing_spec(i);
                                    }
                                });
                            }
                        }

                        // Unit cell: combo if unit has a dimension (including efficiency `-`/`%`).
                        let dim_opt = units::dimension_of(&disp_unit).filter(|d| *d != Dimension::Fraction || p.label.contains("efficiency") || p.label.contains("fraction") || p.label == "conversion");
                        if let Some(dim) = dim_opt {
                            if let Some(new_u) = unit_combo(ui, ("pvm-punit", id.0, i), &disp_unit, dim) {
                                let old_u = disp_unit.clone();
                                if synced.is_some() {
                                    if let Some(oc) = &out_conn {
                                        let oc_id = oc.id;
                                        let lbl = p.label.clone();
                                        self.editor.edit_stream(oc_id, &format!("pvm-sync-u-{lbl}"), move |st| {
                                            if let Some(cur) = shown_num {
                                                let nv = units::convert(cur, &old_u, &new_u).map(|v| (v * 1e9).round() / 1e9).unwrap_or(cur);
                                                let q = Some(Quantity::new(nv, &new_u));
                                                if lbl == "outlet_pressure" { st.specs.pressure = q; }
                                                else if lbl == "outlet_temperature" { st.specs.temperature = q; }
                                            }
                                        });
                                    }
                                } else {
                                    self.editor.edit_process_shape(id, &format!("pvm-punit-{i}"), move |sh| {
                                        if let Some(q) = sh.unit_op.as_mut().and_then(|o| o.params.get_mut(i)) {
                                            if let Some(cur) = q.number() {
                                                let nv = units::convert(cur, &old_u, &new_u).map(|v| (v * 1e9).round() / 1e9).unwrap_or(cur);
                                                q.value = nv.to_string();
                                            }
                                            q.unit = new_u.clone();
                                        }
                                    });
                                }
                            }
                        } else {
                            ui.label(RichText::new(&p.unit).color(CAPTION));
                        }

                        if let Some((sname, _)) = synced {
                            ui.label(RichText::new(format!("From stream {sname}")).small().color(spec_blue));
                        } else if p.number().is_some() {
                            ui.label(RichText::new("User input").small().color(spec_blue));
                        } else if calc_hint.is_some() {
                            ui.label(RichText::new("Calculated").small().color(CAPTION));
                        } else {
                            ui.label("");
                        }
                        ui.end_row();
                    }

                    // One row per quantity (R24-B): a quantity that is a parameter of the block already has its row above
                    // (blue when it is an input, grey with the result when it is not), so it gets no second "calculated" row.
                    for p in &op.params {
                        for key in ["power", "duty", "outlet_pressure", "outlet_temperature", "pressure_ratio", "isentropic_power", "polytropic_efficiency", "isentropic_head", "polytropic_head"] {
                            if p.label == key {
                                shown_calc_keys.insert(key);
                            }
                        }
                        // a flash / separator's "pressure" is its outlet pressure, its "temperature" its outlet temperature
                        if p.label == "pressure" {
                            shown_calc_keys.insert("outlet_pressure");
                        }
                        if p.label == "temperature" {
                            shown_calc_keys.insert("outlet_temperature");
                        }
                    }
                    // Greyed calculated result rows (D8: Power, PR, outlet T, head, efficiency, duty...)
                    if let Some(r) = &res {
                        let out_t = pv_extra_num(r.extra.get("outlet_temperature").or_else(|| r.extra.get("outlet_T"))).or_else(|| out_sr.as_ref().and_then(|sr| sr.t));
                        let out_p = pv_extra_num(r.extra.get("outlet_P")).or_else(|| out_sr.as_ref().and_then(|sr| sr.p));
                        let calc_rows: Vec<(&'static str, &str, Option<String>, String)> = vec![
                            ("power", "Power", r.power.map(|w| pv_fmt_si(Some(w), Some(DQ::Power), None, uctx, sig_figs)), uctx.unit(DQ::Power)),
                            ("isentropic_power", "Isentropic Power", pv_extra_num(r.extra.get("isentropic_power")).map(|w| pv_fmt_si(Some(w), Some(DQ::Power), None, uctx, sig_figs)), uctx.unit(DQ::Power)),
                            ("pressure_ratio", "Pressure Ratio (PR)", pv_extra_num(r.extra.get("pressure_ratio")).map(|v| pv_fmt_num(v, sig_figs)), "-".into()),
                            ("outlet_temperature", "Outlet Temperature", out_t.map(|t| pv_fmt_si(Some(t), Some(DQ::Temperature), None, uctx, sig_figs)), uctx.unit(DQ::Temperature)),
                            ("outlet_pressure", "Outlet Pressure", out_p.map(|p| pv_fmt_si(Some(p), Some(DQ::Pressure), None, uctx, sig_figs)), uctx.unit(DQ::Pressure)),
                            ("isentropic_head", "Isentropic Head", pv_extra_num(r.extra.get("isentropic_head")).map(|j| pv_fmt_num(j / 1000.0, sig_figs)), "kJ/kg".into()),
                            ("polytropic_efficiency", "Polytropic Efficiency", pv_extra_num(r.extra.get("polytropic_efficiency")).map(|v| pv_fmt_num(v, sig_figs)), "-".into()),
                            ("polytropic_head", "Polytropic Head", pv_extra_num(r.extra.get("polytropic_head")).map(|j| pv_fmt_num(j / 1000.0, sig_figs)), "kJ/kg".into()),
                            ("duty", "Heat Duty", r.duty.map(|d| pv_fmt_si(Some(d), Some(DQ::Duty), None, uctx, sig_figs)), uctx.unit(DQ::Duty)),
                            ("heat_of_reaction", "Heat of Reaction", pv_extra_num(r.extra.get("heat_of_reaction")).map(|dh| pv_fmt_si(Some(dh), Some(DQ::Duty), None, uctx, sig_figs)), uctx.unit(DQ::Duty)),
                            ("extent", "Molar Extent", pv_extra_num(r.extra.get("extent")).map(|x| pv_fmt_si(Some(x), Some(DQ::MolarFlow), None, uctx, sig_figs)), uctx.unit(DQ::MolarFlow)),
                            ("residence_time", "Residence Time", pv_extra_num(r.extra.get("residence_time")).map(|tau| format!("{tau:.3}")), "s".into()),
                            ("lhsv", "LHSV", pv_extra_num(r.extra.get("lhsv")).map(|v| format!("{:.3}", v * 3600.0)), "h^-1".into()),
                            ("coke_yield", "Coke Yield", pv_extra_num(r.extra.get("coke_yield")).map(|v| format!("{:.2}", v * 100.0)), "wt%".into()),
                            ("ron", "Alkylate RON", pv_extra_num(r.extra.get("ron")).map(|v| format!("{v:.2}")), "RON".into()),
                        ];
                        for (key, lbl, val_opt, unit) in calc_rows {
                            if shown_calc_keys.contains(key) {
                                continue;
                            }
                            if let Some(txt) = val_opt {
                                shown_calc_keys.insert(key);
                                ui.label(lbl);
                                let calc_fr = egui::Frame::new()
                                    .fill(Color32::from_rgb(241, 243, 246))
                                    .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(218, 222, 228)))
                                    .inner_margin(egui::Margin::symmetric(6, 3))
                                    .show(ui, |ui| {
                                        ui.set_min_width(84.0);
                                        ui.label(RichText::new(txt).color(calc_black));
                                    });
                                remember(ui.ctx(), &format!("pvm-blk-calc-{key}"), calc_fr.response.rect);
                                ui.label(RichText::new(unit).color(CAPTION));
                                ui.label(RichText::new("Calculated").small().color(CAPTION));
                                ui.end_row();
                            }
                        }
                        if let Some(convs) = r.extra.get("conversion_by_component").and_then(|v| v.as_object()) {
                            for (cid_c, val) in convs {
                                if let Some(cv) = pv_extra_num(Some(val)) {
                                    ui.label(format!("Conversion ({cid_c})"));
                                    egui::Frame::new()
                                        .fill(Color32::from_rgb(241, 243, 246))
                                        .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(218, 222, 228)))
                                        .inner_margin(egui::Margin::symmetric(6, 3))
                                        .show(ui, |ui| {
                                            ui.set_min_width(84.0);
                                            ui.label(RichText::new(format!("{:.2}", cv * 100.0)).color(calc_black));
                                        });
                                    ui.label(RichText::new("%").color(CAPTION));
                                    ui.label(RichText::new("Calculated").small().color(CAPTION));
                                    ui.end_row();
                                }
                            }
                        }
                    }
                });

                ui.add_space(8.0);
                self.pv_block_streams_table(ui, &shape, uctx, sig_figs, pick, cur_pi);
                ui.add_space(8.0);
                self.pv_object_messages_box(ui, id, &shape.tag(), &res);
            }
            5 => {
                self.pv_block_streams_table(ui, &shape, uctx, sig_figs, pick, cur_pi);
            }
            6 => {
                self.pv_object_messages_box(ui, id, &shape.tag(), &res);
            }
            3 => {
                if op.kind == UnitOpKind::Column && res.as_ref().is_some_and(|r| r.extra.get("stages").is_some()) {
                    if ui.button("Open Column Profiles & Stage Table…").clicked() {
                        self.column_plots_dialog = Some((id, 6));
                        *close_modal = true;
                    }
                } else if op.kind == UnitOpKind::Reactor && res.as_ref().is_some_and(|r| r.extra.get("profile").and_then(|v| v.as_array()).is_some_and(|a| !a.is_empty())) {
                    if ui.button("Open PFR Axial Profiles & Table…").clicked() {
                        self.reactor_profile_dialog = Some((id, 0));
                        *close_modal = true;
                    }
                } else {
                    ui.label(RichText::new("Run the flowsheet (Run All) to see column or reactor profiles.").color(CAPTION));
                }
            }
            4 => {
                let mut txt = shape.data_value("Notes").unwrap_or("").to_string();
                ui.label(RichText::new("Block Engineering Notes:").strong());
                if ui.add(egui::TextEdit::multiline(&mut txt).desired_rows(12).desired_width(610.0)).changed() {
                    self.editor.set_shape_data(id, "Notes", &txt);
                }
            }
            _ => {}
        }
    }

    fn pv_block_streams_table(
        &self,
        ui: &mut Ui,
        shape: &flowdraft::model::Shape,
        uctx: &flowdraft::unitset::UnitCtx<'_>,
        sig_figs: u8,
        pick: &mut Option<(usize, ItemId)>,
        cur_pi: usize,
    ) {
        use flowdraft::model::Endpoint;
        use flowdraft::unitset::DisplayQuantity as DQ;
        ui.label(RichText::new("Connected Streams").strong().size(15.0));
        let page = self.editor.page();
        let infos = shape.port_infos();
        let mut conns: Vec<(&'static str, &flowdraft::model::Connector, String)> = Vec::new();
        for c in &page.connectors {
            if c.stream.is_none() {
                continue;
            }
            match c.end {
                Endpoint::Attached { shape: sid, point } if sid == shape.id => {
                    let pl = infos.get(point).map(|p| if p.label.is_empty() { p.id.clone() } else { p.label.clone() }).unwrap_or_else(|| "inlet".into());
                    conns.push(("In ←", c, pl));
                }
                Endpoint::Dynamic { shape: sid } if sid == shape.id => conns.push(("In ←", c, "inlet".into())),
                _ => {}
            }
            match c.start {
                Endpoint::Attached { shape: sid, point } if sid == shape.id => {
                    let pl = infos.get(point).map(|p| if p.label.is_empty() { p.id.clone() } else { p.label.clone() }).unwrap_or_else(|| "outlet".into());
                    conns.push(("Out →", c, pl));
                }
                Endpoint::Dynamic { shape: sid } if sid == shape.id => conns.push(("Out →", c, "outlet".into())),
                _ => {}
            }
        }
        if conns.is_empty() {
            ui.label(RichText::new("No streams connected to this block yet.").small().color(CAPTION));
            return;
        }
        // Streams across, properties down (like a stream table): the person picks which properties and whether the
        // composition shows, and the choice holds for every block.
        let props_key = Id::new("pv-blk-stream-props");
        let comp_key = Id::new("pv-blk-stream-comp");
        let default_props: Vec<String> = ["temperature", "pressure", "vapour_fraction", "molar_flow", "mass_flow"].iter().map(|k| k.to_string()).collect();
        let mut shown: Vec<String> = ui.data(|d| d.get_temp::<Vec<String>>(props_key)).unwrap_or(default_props.clone());
        let mut comp_mode: u8 = ui.data(|d| d.get_temp::<u8>(comp_key)).unwrap_or(1);
        let si_set = matches!(uctx.set, UnitSetName::Si) || (uctx.set == UnitSetName::Custom && uctx.unit(DQ::Temperature) == "K");
        let mut all_rows = pv_phase_rows(uctx);
        all_rows.insert(2, ("Vapour Fraction", "vapour_fraction", "-".into(), None));
        all_rows.insert(6, ("Molar Enthalpy", "enthalpy_molar", if si_set { "J/mol" } else { "kJ/kmol" }.into(), None));
        all_rows.insert(7, ("Molar Entropy", "entropy_molar", if si_set { "J/(mol*K)" } else { "kJ/(kmol*K)" }.into(), None));
        all_rows.retain(|r| r.1 != "fraction"); // a phase's share of its stream, meaningless for the total

        ui.horizontal(|ui| {
            ui.menu_button("Properties…", |ui| {
                for (lbl, key, _, _) in &all_rows {
                    let mut on = shown.iter().any(|k| k == key);
                    if ui.checkbox(&mut on, *lbl).changed() {
                        if on {
                            shown.push(key.to_string());
                        } else {
                            shown.retain(|k| k != key);
                        }
                    }
                }
                ui.separator();
                if ui.button("All").clicked() {
                    shown = all_rows.iter().map(|r| r.1.to_string()).collect();
                }
                if ui.button("Default").clicked() {
                    shown = default_props.clone();
                }
            });
            ui.label("Composition:");
            egui::ComboBox::from_id_salt("pv-blk-comp-mode")
                .selected_text(["Hide", "Mole fractions", "Molar flows"][comp_mode.min(2) as usize])
                .width(120.0)
                .show_ui(ui, |ui| {
                    for (i, t) in ["Hide", "Mole fractions", "Molar flows"].iter().enumerate() {
                        ui.selectable_value(&mut comp_mode, i as u8, *t);
                    }
                });
        });
        ui.data_mut(|d| {
            d.insert_temp(props_key, shown.clone());
            d.insert_temp(comp_key, comp_mode);
        });
        ui.add_space(4.0);

        let size = 13.5;
        let txt = |t: String| RichText::new(t).size(size);
        let results: Vec<Option<&flowdraft::flowsheet::StreamResult>> = conns.iter().map(|(_, c, _)| self.editor.doc.stream_result(c.id)).collect();
        let specs: Vec<Option<&flowdraft::process::StreamSpecs>> = conns.iter().map(|(_, c, _)| c.stream.as_ref().map(|s| &s.specs)).collect();
        let value = |i: usize, key: &str| -> Option<f64> {
            let r = results[i];
            let tot = r.and_then(|r| r.extra.get("phase_table")).and_then(|v| v.as_object()).and_then(|o| o.get("total")).and_then(|v| v.as_object());
            let sp = specs[i];
            let spec_si = |q: Option<&Quantity>| q.and_then(|q| units::to_si(q.value, &q.unit).ok());
            pv_phase_val(tot, key).or_else(|| match key {
                "temperature" => r.and_then(|r| r.t).or_else(|| spec_si(sp.and_then(|x| x.temperature.as_ref()))),
                "pressure" => r.and_then(|r| r.p).or_else(|| spec_si(sp.and_then(|x| x.pressure.as_ref()))),
                "vapour_fraction" => r.and_then(|r| r.vapour_fraction),
                "molar_flow" => r.and_then(|r| r.flow_molar).or_else(|| spec_si(sp.and_then(|x| x.molar_flow.as_ref()))),
                "mass_flow" => r.and_then(|r| r.flow_mass).or_else(|| spec_si(sp.and_then(|x| x.mass_flow.as_ref()))),
                "enthalpy_molar" | "entropy_molar" => r.and_then(|r| r.extra.get(key)).and_then(|v| pv_extra_num(Some(v))),
                _ => None,
            })
        };
        let comps: Vec<(String, String)> = self
            .editor
            .doc
            .components
            .iter()
            .map(|c| (c.id.clone(), if c.name.trim().is_empty() { c.id.clone() } else { c.name.clone() }))
            .collect();

        egui::ScrollArea::horizontal().id_salt(("pvm-blk-streams-h", shape.id.0)).show(ui, |ui| {
            egui::Grid::new(("pvm-blk-streams", shape.id.0)).num_columns(2 + conns.len()).spacing(vec2(16.0, 6.0)).striped(true).min_col_width(70.0).show(ui, |ui| {
                ui.label(txt("Stream".into()).strong());
                ui.label("");
                for (i, (_, c, _)) in conns.iter().enumerate() {
                    let sname = c.stream.as_ref().map(|s| s.name.as_str()).unwrap_or("?");
                    let b = ui.add(egui::Button::new(txt(sname.to_string()).strong()).min_size(vec2(44.0, 24.0)));
                    remember(ui.ctx(), &format!("pvm-blk-stream-{i}"), b.rect);
                    if b.on_hover_text("Open this stream").clicked() {
                        *pick = Some((cur_pi, c.id));
                    }
                }
                ui.end_row();
                ui.label(txt("From / to".into()).color(CAPTION));
                ui.label("");
                for (dir, _, port) in &conns {
                    ui.label(txt(format!("{dir} {port}")).color(CAPTION));
                }
                ui.end_row();
                for (lbl, key, unit, dq) in all_rows.iter().filter(|r| shown.iter().any(|k| k == r.1)) {
                    ui.label(txt(lbl.to_string()));
                    ui.label(txt(unit.clone()).color(CAPTION));
                    for i in 0..conns.len() {
                        ui.label(txt(pv_fmt_si(value(i, key), *dq, None, uctx, sig_figs)));
                    }
                    ui.end_row();
                }
                if comp_mode > 0 && !comps.is_empty() {
                    let unit = if comp_mode == 1 { "-".to_string() } else { uctx.unit(DQ::MolarFlow) };
                    ui.label(txt(if comp_mode == 1 { "Mole fractions" } else { "Component molar flows" }.into()).strong());
                    ui.label(txt(unit).color(CAPTION));
                    for _ in 0..conns.len() {
                        ui.label("");
                    }
                    ui.end_row();
                    for (cid, cname) in &comps {
                        ui.label(txt(format!("  {cname}")));
                        ui.label("");
                        for i in 0..conns.len() {
                            let x = results[i].and_then(|r| r.composition.get(cid).copied()).or_else(|| {
                                specs[i].and_then(|sp| {
                                    let tot: f64 = sp.composition.iter().map(|e| e.fraction).sum();
                                    sp.composition.iter().find(|e| &e.component == cid).map(|e| if tot > 0.0 { e.fraction / tot } else { e.fraction })
                                })
                            });
                            let v = if comp_mode == 1 { x } else { x.zip(value(i, "molar_flow")).map(|(x, n)| x * n) };
                            let shown_txt = if comp_mode == 1 { pv_fmt_si(v, None, None, uctx, sig_figs) } else { pv_fmt_si(v, Some(DQ::MolarFlow), None, uctx, sig_figs) };
                            ui.label(txt(shown_txt));
                        }
                        ui.end_row();
                    }
                }
            });
        });
    }

    fn pv_stream_messages_box(&self, ui: &mut Ui, cid: ItemId, name: &str, ki_msgs: &[String]) {
        let id_str = flowdraft::flowsheet::id_text(cid);
        let mut lines: Vec<(Color32, String)> = Vec::new();
        for iss in &self.issues {
            if iss.target == cid {
                let col = match iss.severity {
                    flowdraft::check::Severity::Error => Color32::from_rgb(190, 40, 40),
                    flowdraft::check::Severity::Warning => Color32::from_rgb(20, 88, 200),
                };
                lines.push((col, format!("[Check] {}", iss.message)));
            }
        }
        for msg in ki_msgs {
            lines.push((Color32::from_rgb(160, 90, 0), format!("Note: {msg}")));
        }
        if let Some(rf) = &self.editor.doc.results {
            for m in &rf.messages {
                if m.target.as_deref() == Some(id_str.as_str()) {
                    let col = match m.level {
                        MessageLevel::Error => Color32::from_rgb(190, 40, 40),
                        MessageLevel::Warning => Color32::from_rgb(20, 88, 200),
                        MessageLevel::Info => Color32::from_gray(70),
                    };
                    lines.push((col, m.text.clone()));
                }
            }
        }
        for l in &self.solver.run.state.log {
            if l.text.contains(&id_str) || (!name.is_empty() && l.text.contains(&format!("Stream {name}"))) {
                let col = match l.level {
                    MessageLevel::Error => Color32::from_rgb(190, 40, 40),
                    MessageLevel::Warning => Color32::from_rgb(20, 88, 200),
                    MessageLevel::Info => Color32::from_gray(70),
                };
                lines.push((col, l.text.clone()));
            }
        }
        if !lines.is_empty() {
            ui.label(RichText::new("Stream Messages & Notes").strong());
            for (col, txt) in lines {
                ui.label(RichText::new(txt).small().color(col));
            }
        }
    }

    fn pv_object_messages_box(&self, ui: &mut Ui, id: ItemId, tag: &str, res: &Option<flowdraft::flowsheet::BlockResult>) {
        ui.label(RichText::new("Block Messages").strong());
        let id_str = flowdraft::flowsheet::id_text(id);
        let mut any = false;
        for iss in &self.issues {
            if iss.target == id {
                any = true;
                let col = match iss.severity {
                    flowdraft::check::Severity::Error => Color32::from_rgb(190, 40, 40),
                    flowdraft::check::Severity::Warning => Color32::from_rgb(18, 92, 180),
                };
                ui.label(RichText::new(format!("[Check] {}", iss.message)).small().color(col));
            }
        }
        if let Some(r) = res {
            if let Some(arr) = r.extra.get("messages").and_then(|v| v.as_array()) {
                for m in arr.iter().filter_map(|v| v.as_str()) {
                    any = true;
                    ui.label(RichText::new(m).small());
                }
            }
        }
        if let Some(rf) = &self.editor.doc.results {
            for m in &rf.messages {
                if m.target.as_deref() == Some(id_str.as_str()) || (!tag.is_empty() && m.text.contains(tag)) {
                    any = true;
                    let col = match m.level {
                        MessageLevel::Error => Color32::from_rgb(190, 40, 40),
                        MessageLevel::Warning => Color32::from_rgb(18, 92, 180),
                        MessageLevel::Info => Color32::from_gray(70),
                    };
                    ui.label(RichText::new(&m.text).small().color(col));
                }
            }
        }
        for line in &self.solver.run.state.log {
            if line.text.contains(&id_str) || (!tag.is_empty() && line.text.contains(tag)) {
                any = true;
                let col = match line.level {
                    MessageLevel::Error => Color32::from_rgb(190, 40, 40),
                    MessageLevel::Warning => Color32::from_rgb(18, 92, 180),
                    MessageLevel::Info => Color32::from_gray(70),
                };
                ui.label(RichText::new(&line.text).small().color(col));
            }
        }
        if !any {
            ui.label(RichText::new("No messages for this block.").small().color(CAPTION));
        }
    }

    fn error_message(&mut self, title: &str, body: String) {
        self.status = body.clone();
        self.message = Some((title.to_string(), body));
    }

    // ------------------------------------------------------------------
    // Dialogs
    // ------------------------------------------------------------------

    pub(super) fn process_dialogs(&mut self, ctx: &egui::Context) {
        self.environment_dialog_ui(ctx);
        self.solver_dialog_ui(ctx);
        self.column_specs_dialog_ui(ctx);
        self.column_plots_dialog_ui(ctx);
        self.reaction_editor_dialog_ui(ctx);
        self.reactor_profile_dialog_ui(ctx);
        self.stream_analysis_dialog_ui(ctx);
        self.scenario_dialog_ui(ctx);
        self.optimiser_dialog_ui(ctx);
        self.report_dialog_ui(ctx);
        self.project_options_dialog_ui(ctx);
        self.project_viewer_modal_ui(ctx);
        self.help_dialog_ui(ctx);
    }

    pub(super) fn open_context_help(&mut self) {
        let (title, body) = if self.environment_dialog.is_some() {
            (
                "Environment & Components Help (F1)",
                "Choose a Thermodynamic Property Package on Package (e.g. Peng-Robinson, SRK, NRTL, Amine - MDEA), then switch to Components.\n\n• Type a name, formula (CH4, CO2, H2O), alias (MEG), or CAS and press Enter to add the top SimData match.\n• Double-click any row or click Add → to add it; use ↑/↓ to reorder.\n• Press OK to apply to your blank flowsheet.",
            )
        } else if let Some(id) = self.editor.selection().first().copied() {
            let page = self.editor.page();
            if let Some(s) = page.shape(id).filter(|s| s.unit_op.is_some()) {
                match s.unit_op.as_ref().map(|o| o.kind) {
                    Some(UnitOpKind::Compressor | UnitOpKind::Expander) => (
                        "Compressor / Expander Help (F1)",
                        "Requires 1 inlet and 1 outlet material stream plus 1 pressure specification:\n• Set Outlet Pressure on the block OR directly on the connected outlet stream P cell (counts once).\n• Or set Pressure Ratio on the block.\n• Isentropic/Polytropic efficiency defaults to 0.75 (75%) if left blank.\n• Power and PR populate in the Project Viewer after solving.",
                    ),
                    _ => (
                        "Unit Operation Block Help (F1)",
                        "Double-click any block to open its Project Viewer page.\n• Blue cells = user inputs; Grey cells = calculated results after solve.\n• Green outline pre-solve = fully specified; Red = missing specification.\n• Click Execute this block or F5 to solve.",
                    ),
                }
            } else {
                (
                    "Stream Specifications Help (F1)",
                    "Double-click any stream to open Project Viewer.\n• A feed stream requires 2 intensive state specs (e.g. Temperature + Pressure, or P + Vapour Fraction), 1 flow spec (Mass, Molar, or Std Liq Vol flow), and composition summing to 1.0 (or component flows).\n• Hover any number to see converted units; right-click for field definitions.",
                )
            }
        } else {
            (
                "RiSol Flowsheet Help (F1)",
                "Quick workflow:\n1. Start > New Simulation -> select Fluid Package & Components.\n2. Drag Process Blocks or click Material Stream (hold Shift to keep stream tool active; release Shift returns to Select).\n3. Double-click any stream or block to enter inputs in the Project Viewer.\n4. Press F5 or Run All to solve.",
            )
        };
        self.help_dialog = Some((title.into(), body.into()));
    }

    fn help_dialog_ui(&mut self, ctx: &egui::Context) {
        let Some((title, body)) = self.help_dialog.clone() else { return };
        let mut open = true;
        egui::Window::new(title).id(Id::new("risol-help-window")).open(&mut open).resizable(false).collapsible(false).default_width(430.0).show(ctx, |ui| {
            ui.label(body);
            ui.add_space(8.0);
            if ui.button("Close").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.help_dialog = None;
            }
        });
        if !open {
            self.help_dialog = None;
        }
    }

    /// Column Specifications dialog with live DOF counter (R15).
    fn column_specs_dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(id) = self.column_specs_dialog else { return };
        let Some(c) = self.editor.page().shape(id).and_then(|s| s.unit_op.as_ref()).and_then(|o| o.column.clone()) else {
            self.column_specs_dialog = None;
            return;
        };
        let components: Vec<String> = self.editor.doc.components.iter().map(|comp| comp.id.clone()).collect();
        let mut close = false;
        let allow_over_id = Id::new(("col-allow-over", id.0));
        let mut allow_over = ctx.data(|d| d.get_temp::<bool>(allow_over_id)).unwrap_or(false);
        egui::Modal::new(Id::new(("column-specs-dialog", id.0))).show(ctx, |ui| {
            ui.set_width(680.0);
            let dof = c.remaining_dof();
            let dof_col = if dof == 0 {
                Color32::from_rgb(31, 111, 67)
            } else if dof > 0 {
                Color32::from_rgb(181, 71, 8)
            } else {
                Color32::from_rgb(180, 35, 24)
            };
            ui.horizontal(|ui| {
                ui.heading("Column Specifications, Draws & Internals");
                ui.add_space(12.0);
                ui.label(RichText::new(format!("Active DOF: {dof}")).strong().color(dof_col));
            });
            ui.horizontal(|ui| {
                if ui.checkbox(&mut allow_over, "Allow Overspecification").changed() {
                    ctx.data_mut(|d| d.insert_temp(allow_over_id, allow_over));
                }
                let mut mtype = if c.model_type.is_empty() { "equilibrium".to_string() } else { c.model_type.clone() };
                ui.label("Model:");
                egui::ComboBox::from_id_salt(("col-dlg-model", id.0)).selected_text(if mtype == "rate_based" { "Rate-based (M&HT)" } else { "Equilibrium (MESH)" }).width(140.0).show_ui(ui, |ui| {
                    ui.selectable_value(&mut mtype, "equilibrium".to_string(), "Equilibrium (MESH)");
                    ui.selectable_value(&mut mtype, "rate_based".to_string(), "Rate-based (M&HT)");
                });
                if mtype != c.model_type {
                    self.editor.edit_process_shape(id, "col-dlg-model", move |sh| set_column(sh, |col| col.model_type = mtype));
                }
            });
            ui.separator();
            egui::ScrollArea::vertical().id_salt(("col-dlg-scroll", id.0)).max_height(460.0).show(ui, |ui| {
                let mut rem = None;
                ui.label(RichText::new("Specifications (Active & Passive Monitor)").strong());
                egui::Grid::new(("col-dlg-specs", id.0)).num_columns(7).spacing(vec2(6.0, 5.0)).show(ui, |ui| {
                    ui.label(RichText::new("Specification").strong());
                    ui.label(RichText::new("Target").strong());
                    ui.label(RichText::new("Basis").strong());
                    ui.label(RichText::new("Rule").strong());
                    ui.label(RichText::new("Value").strong());
                    ui.label(RichText::new("Unit").strong());
                    ui.label("");
                    ui.end_row();
                    for (i, sp) in c.specs.iter().enumerate() {
                        ui.label(sp.kind.as_str());
                        if sp.takes_component() {
                            let mut comp = sp.component.clone();
                            egui::ComboBox::from_id_salt(("col-dlg-comp", id.0, i)).width(84.0).selected_text(&comp).show_ui(ui, |ui| {
                                for cid in &components {
                                    ui.selectable_value(&mut comp, cid.clone(), cid);
                                }
                            });
                            if comp != sp.component {
                                self.editor.edit_process_shape(id, "col-dlg-comp", move |sh| set_column(sh, |col| col.specs[i].component = comp));
                            }
                            let mut basis = if sp.basis == "mass" { "mass" } else { "mole" }.to_string();
                            egui::ComboBox::from_id_salt(("col-dlg-basis", id.0, i)).width(58.0).selected_text(if basis == "mass" { "wt" } else { "mol" }).show_ui(ui, |ui| {
                                ui.selectable_value(&mut basis, "mole".to_string(), "mol");
                                ui.selectable_value(&mut basis, "mass".to_string(), "wt");
                            });
                            if basis != sp.basis {
                                self.editor.edit_process_shape(id, "col-dlg-basis", move |sh| set_column(sh, |col| col.specs[i].basis = basis));
                            }
                        } else {
                            ui.label("—");
                            ui.label("—");
                        }
                        ui.horizontal(|ui| {
                            let mut mon = sp.monitor_only;
                            if ui.checkbox(&mut mon, "Mon").on_hover_text("Passive check-only monitor spec (does not consume solver DOF)").changed() {
                                self.editor.edit_process_shape(id, "col-dlg-mon", move |sh| set_column(sh, |col| col.specs[i].monitor_only = mon));
                            }
                            if sp.monitor_only {
                                let mut op = if sp.op.is_empty() { "==".to_string() } else { sp.op.clone() };
                                egui::ComboBox::from_id_salt(("col-dlg-op", id.0, i)).width(36.0).selected_text(&op).show_ui(ui, |ui| {
                                    for cand in ["==", ">", "<"] {
                                        ui.selectable_value(&mut op, cand.to_string(), cand);
                                    }
                                });
                                if op != sp.op {
                                    self.editor.edit_process_shape(id, "col-dlg-op", move |sh| set_column(sh, |col| col.specs[i].op = op));
                                }
                            }
                        });
                        let mut val = sp.value;
                        if ui.add(egui::DragValue::new(&mut val).speed(0.05)).changed() {
                            self.editor.edit_process_shape(id, "col-dlg-val", move |sh| set_column(sh, |col| col.specs[i].value = val));
                        }
                        ui.label(&sp.unit);
                        if ui.small_button("x").clicked() {
                            rem = Some(i);
                        }
                        ui.end_row();
                    }
                });
                if let Some(i) = rem {
                    self.editor.edit_process_shape(id, "col-dlg-rem", move |sh| set_column(sh, |col| { col.specs.remove(i); }));
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if allow_over || dof > 0 {
                        egui::ComboBox::from_id_salt(("col-dlg-add", id.0)).selected_text("Add active spec…").width(150.0).show_ui(ui, |ui| {
                            for (kind, label, _, _) in COLUMN_SPEC_KINDS {
                                if ui.selectable_label(false, *label).clicked() {
                                    let first = components.first().cloned().unwrap_or_default();
                                    let kind_s = kind.to_string();
                                    self.editor.edit_process_shape(id, "col-dlg-add", move |sh| {
                                        set_column(sh, |col| {
                                            let mut s = ColumnSpec::new(&kind_s, "", 0.0);
                                            if s.takes_component() {
                                                s.component = first;
                                            }
                                            col.specs.push(s);
                                        });
                                    });
                                }
                            }
                        });
                    }
                    egui::ComboBox::from_id_salt(("col-dlg-add-mon", id.0)).selected_text("Add monitor spec…").width(150.0).show_ui(ui, |ui| {
                        for (kind, label, _, _) in COLUMN_SPEC_KINDS {
                            if ui.selectable_label(false, *label).clicked() {
                                let first = components.first().cloned().unwrap_or_default();
                                let kind_s = kind.to_string();
                                self.editor.edit_process_shape(id, "col-dlg-add-mon", move |sh| {
                                    set_column(sh, |col| {
                                        let mut s = ColumnSpec::new(&kind_s, "", 0.0);
                                        s.monitor_only = true;
                                        if s.takes_component() {
                                            s.component = first;
                                        }
                                        col.specs.push(s);
                                    });
                                });
                            }
                        }
                    });
                });

                ui.separator();
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Side Draws").strong());
                    if ui.small_button("+ Add side draw").clicked() {
                        self.editor.edit_process_shape(id, "col-sd-add", |sh| set_column(sh, |col| {
                            col.side_draws.push(flowdraft::process::ColumnSideDraw {
                                stage: (col.stages / 2).clamp(2, col.stages.saturating_sub(1).max(2)),
                                phase: "liquid".into(),
                                rate: Quantity::new(1.0, "mol/s"),
                            });
                        }));
                    }
                });
                let mut sd_rem = None;
                for (i, d) in c.side_draws.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let mut stg = d.stage as i32;
                        ui.label("Stage");
                        if ui.add(egui::DragValue::new(&mut stg).range(1..=c.stages.max(2) as i32)).changed() {
                            let s_u = stg.max(1) as u32;
                            self.editor.edit_process_shape(id, "col-sd-stg", move |sh| set_column(sh, |col| col.side_draws[i].stage = s_u));
                        }
                        let mut ph = d.phase.clone();
                        egui::ComboBox::from_id_salt(("col-sd-ph", id.0, i)).width(74.0).selected_text(&ph).show_ui(ui, |ui| {
                            ui.selectable_value(&mut ph, "liquid".to_string(), "liquid");
                            ui.selectable_value(&mut ph, "vapour".to_string(), "vapour");
                        });
                        if ph != d.phase {
                            self.editor.edit_process_shape(id, "col-sd-ph", move |sh| set_column(sh, |col| col.side_draws[i].phase = ph));
                        }
                        let mut rate = d.rate.value;
                        ui.label("Rate (mol/s)");
                        if ui.add(egui::DragValue::new(&mut rate).speed(0.1).range(0.0..=1e6)).changed() {
                            self.editor.edit_process_shape(id, "col-sd-rate", move |sh| set_column(sh, |col| col.side_draws[i].rate = Quantity::new(rate, "mol/s")));
                        }
                        if ui.small_button("x").clicked() {
                            sd_rem = Some(i);
                        }
                    });
                }
                if let Some(i) = sd_rem {
                    self.editor.edit_process_shape(id, "col-sd-rem", move |sh| set_column(sh, |col| { col.side_draws.remove(i); }));
                }

                ui.separator();
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Pumparounds").strong());
                    if ui.small_button("+ Add pumparound").clicked() {
                        self.editor.edit_process_shape(id, "col-pa-add", |sh| set_column(sh, |col| {
                            let draw = (col.stages / 2).clamp(3, col.stages.saturating_sub(1).max(3));
                            col.pumparounds.push(flowdraft::process::ColumnPumparound {
                                draw_stage: draw,
                                return_stage: draw.saturating_sub(2).max(1),
                                rate: Quantity::new(5.0, "mol/s"),
                                temperature: Some(Quantity::new(310.0, "K")),
                            });
                        }));
                    }
                });
                let mut pa_rem = None;
                for (i, p) in c.pumparounds.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let mut from = p.draw_stage as i32;
                        let mut to = p.return_stage as i32;
                        ui.label("From");
                        if ui.add(egui::DragValue::new(&mut from).range(2..=c.stages.max(2) as i32)).changed() {
                            let v = from.max(2) as u32;
                            self.editor.edit_process_shape(id, "col-pa-from", move |sh| set_column(sh, |col| col.pumparounds[i].draw_stage = v));
                        }
                        ui.label("To");
                        if ui.add(egui::DragValue::new(&mut to).range(1..=c.stages.max(2) as i32)).changed() {
                            let v = to.max(1) as u32;
                            self.editor.edit_process_shape(id, "col-pa-to", move |sh| set_column(sh, |col| col.pumparounds[i].return_stage = v));
                        }
                        let mut rate = p.rate.value;
                        ui.label("Rate");
                        if ui.add(egui::DragValue::new(&mut rate).speed(0.1).range(0.0..=1e6)).changed() {
                            self.editor.edit_process_shape(id, "col-pa-rate", move |sh| set_column(sh, |col| col.pumparounds[i].rate = Quantity::new(rate, "mol/s")));
                        }
                        let mut ret_t = p.temperature.as_ref().map(|q| q.value).unwrap_or(310.0);
                        ui.label("Return T (K)");
                        if ui.add(egui::DragValue::new(&mut ret_t).speed(0.5).range(100.0..=1000.0)).changed() {
                            self.editor.edit_process_shape(id, "col-pa-t", move |sh| set_column(sh, |col| col.pumparounds[i].temperature = Some(Quantity::new(ret_t, "K"))));
                        }
                        if ui.small_button("x").clicked() {
                            pa_rem = Some(i);
                        }
                    });
                }
                if let Some(i) = pa_rem {
                    self.editor.edit_process_shape(id, "col-pa-rem", move |sh| set_column(sh, |col| { col.pumparounds.remove(i); }));
                }

                ui.separator();
                let mut has_intl = c.internals.is_some();
                if ui.checkbox(&mut has_intl, "Tray / Packing Internals & % Flooding Hydraulics").changed() {
                    self.editor.edit_process_shape(id, "col-intl-tog", move |sh| {
                        set_column(sh, |col| {
                            col.internals = if has_intl { Some(flowdraft::process::ColumnInternals::default()) } else { None };
                        });
                    });
                }
                if let Some(intl) = c.internals.clone() {
                    ui.horizontal(|ui| {
                        let mut typ = intl.internals_type.clone();
                        ui.label("Type");
                        egui::ComboBox::from_id_salt(("col-intl-type", id.0)).width(130.0).selected_text(&typ).show_ui(ui, |ui| {
                            for cand in ["sieve_tray", "valve_tray", "structured_packing", "random_packing"] {
                                ui.selectable_value(&mut typ, cand.to_string(), cand);
                            }
                        });
                        if typ != intl.internals_type {
                            self.editor.edit_process_shape(id, "col-intl-type", move |sh| set_column(sh, |col| {
                                if let Some(it) = col.internals.as_mut() { it.internals_type = typ; }
                            }));
                        }
                        let mut d = intl.diameter.value;
                        ui.label("Diam (m)");
                        if ui.add(egui::DragValue::new(&mut d).speed(0.05).range(0.1..=20.0)).changed() {
                            self.editor.edit_process_shape(id, "col-intl-d", move |sh| set_column(sh, |col| {
                                if let Some(it) = col.internals.as_mut() { it.diameter = Quantity::new(d, "m"); }
                            }));
                        }
                        let mut ts = intl.tray_spacing.value;
                        ui.label("Spacing (m)");
                        if ui.add(egui::DragValue::new(&mut ts).speed(0.02).range(0.15..=2.0)).changed() {
                            self.editor.edit_process_shape(id, "col-intl-ts", move |sh| set_column(sh, |col| {
                                if let Some(it) = col.internals.as_mut() { it.tray_spacing = Quantity::new(ts, "m"); }
                            }));
                        }
                        let mut sf = intl.system_factor;
                        ui.label("Sys factor");
                        if ui.add(egui::DragValue::new(&mut sf).speed(0.02).range(0.4..=1.1)).changed() {
                            self.editor.edit_process_shape(id, "col-intl-sf", move |sh| set_column(sh, |col| {
                                if let Some(it) = col.internals.as_mut() { it.system_factor = sf; }
                            }));
                        }
                    });
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("Reset specs").clicked() {
                    self.editor.edit_process_shape(id, "col-dlg-reset", |sh| set_column(sh, |col| col.specs.clear()));
                }
                if ui.button("Close").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    close = true;
                }
            });
        });
        if close {
            self.column_specs_dialog = None;
        }
    }

    /// Column profile plots modal (T, P, L/V, composition, K-values, R15).
    fn column_plots_dialog_ui(&mut self, ctx: &egui::Context) {
        use flowdraft::unitset::{DisplayQuantity as DQ, UnitCtx};
        let Some((id, mut tab)) = self.column_plots_dialog else { return };
        let Some(stages_val) = self.editor.doc.block_result(id).and_then(|r| r.extra.get("stages")).and_then(|v| v.as_array()).cloned() else {
            self.column_plots_dialog = None;
            return;
        };
        if stages_val.is_empty() {
            self.column_plots_dialog = None;
            return;
        }
        let uctx = UnitCtx::new(self.editor.doc.unit_set, &self.editor.doc.custom_units);
        let sig_figs = self.editor.doc.sig_figs.unwrap_or(4);
        let u_t = uctx.unit(DQ::Temperature);
        let u_p = uctx.unit(DQ::Pressure);
        let u_f = uctx.unit(DQ::MolarFlow);
        let mut close = false;
        egui::Modal::new(Id::new(("column-plots-dialog", id.0))).show(ctx, |ui| {
            ui.set_width(660.0);
            ui.heading("Column Profiles & Stage Table");
            ui.horizontal_wrapped(|ui| {
                let tabs = [
                    (0u8, format!("Temperature ({u_t})")),
                    (1, format!("Pressure ({u_p})")),
                    (2, format!("L / V ({u_f})")),
                    (3, "Composition (x)".into()),
                    (4, "Composition (y)".into()),
                    (5, "K-values".into()),
                    (6, "Stage Table".into()),
                    (7, "Hydraulics (% Flood)".into()),
                ];
                for (i, lbl) in tabs {
                    if ui.selectable_label(tab == i, lbl).clicked() {
                        tab = i;
                    }
                }
            });
            ui.separator();
            let fval = |v: &serde_json::Value| v.as_f64().or_else(|| v.get("siValue").and_then(|x| x.as_f64()));
            if tab == 6 {
                let comps: Vec<String> = stages_val
                    .first()
                    .and_then(|r| r.get("x"))
                    .and_then(|v| v.as_object())
                    .map(|o| o.keys().cloned().collect())
                    .unwrap_or_default();
                egui::ScrollArea::both().id_salt(("col-stage-table", id.0)).max_height(320.0).show(ui, |ui| {
                    egui::Grid::new(("col-stage-grid", id.0)).num_columns(8 + comps.len() * 2).spacing(vec2(10.0, 3.0)).striped(true).show(ui, |ui| {
                        ui.label(RichText::new("Stage").strong());
                        ui.label(RichText::new(format!("T ({u_t})")).strong());
                        ui.label(RichText::new(format!("P ({u_p})")).strong());
                        ui.label(RichText::new(format!("L ({u_f})")).strong());
                        ui.label(RichText::new(format!("V ({u_f})")).strong());
                        ui.label(RichText::new(format!("Duty ({})", uctx.unit(DQ::Duty))).strong());
                        ui.label(RichText::new("Eff").strong());
                        ui.label(RichText::new("% Flood").strong());
                        for c in &comps {
                            ui.label(RichText::new(format!("x:{c}")).strong());
                        }
                        for c in &comps {
                            ui.label(RichText::new(format!("y:{c}")).strong());
                        }
                        ui.end_row();
                        for (idx, row) in stages_val.iter().enumerate() {
                            let stg = row.get("stage").and_then(|v| v.as_u64()).unwrap_or((idx + 1) as u64);
                            ui.label(stg.to_string());
                            ui.label(pv_fmt_si(row.get("T").and_then(fval), Some(DQ::Temperature), None, &uctx, sig_figs));
                            ui.label(pv_fmt_si(row.get("P").and_then(fval), Some(DQ::Pressure), None, &uctx, sig_figs));
                            ui.label(pv_fmt_si(row.get("L").and_then(fval), Some(DQ::MolarFlow), None, &uctx, sig_figs));
                            ui.label(pv_fmt_si(row.get("V").and_then(fval), Some(DQ::MolarFlow), None, &uctx, sig_figs));
                            ui.label(pv_fmt_si(row.get("duty").and_then(fval).or_else(|| row.get("Q").and_then(fval)), Some(DQ::Duty), None, &uctx, sig_figs));
                            let eff_s = row.get("efficiency").and_then(fval).map(|v| format!("{v:.3}")).unwrap_or_else(|| "—".into());
                            let fl_s = row.get("flooding_pct").and_then(fval).map(|v| format!("{v:.1}%")).unwrap_or_else(|| "—".into());
                            ui.label(eff_s);
                            ui.label(fl_s);
                            for c in &comps {
                                let xv = row.get("x").and_then(|v| v.get(c)).and_then(fval);
                                ui.label(xv.map(|v| format!("{v:.4}")).unwrap_or_else(|| "—".into()));
                            }
                            for c in &comps {
                                let yv = row.get("y").and_then(|v| v.get(c)).and_then(fval);
                                ui.label(yv.map(|v| format!("{v:.4}")).unwrap_or_else(|| "—".into()));
                            }
                            ui.end_row();
                        }
                    });
                });
            } else if tab == 7 && !stages_val.iter().any(|r| r.get("flooding_pct").and_then(fval).is_some()) {
                ui.label(RichText::new("No stage hydraulics computed. Enable Tray/Packing Internals or Rate-based (M&HT) in Column Specifications and re-run RiSol.").color(CAPTION));
            } else {
                let plot_size = vec2(620.0, 260.0);
                let (rect, _) = ui.allocate_exact_size(plot_size, egui::Sense::hover());
                let painter = ui.painter_at(rect);
                painter.rect_filled(rect, 2.0, Color32::WHITE);
                painter.rect_stroke(rect, 2.0, egui::Stroke::new(1.0, Color32::from_gray(180)), egui::StrokeKind::Inside);

                let inner = rect.shrink2(vec2(52.0, 24.0));
                let n = stages_val.len();
                let mut series: Vec<(String, Color32, Vec<f64>)> = Vec::new();
                let conv = |si: f64, dq: DQ| flowdraft::units::from_si(si, &uctx.unit(dq)).unwrap_or(si);
                match tab {
                    0 => series.push((format!("T ({u_t})"), Color32::from_rgb(180, 35, 24), stages_val.iter().filter_map(|r| r.get("T").and_then(fval).map(|v| conv(v, DQ::Temperature))).collect())),
                    1 => series.push((format!("P ({u_p})"), Color32::from_rgb(29, 79, 145), stages_val.iter().filter_map(|r| r.get("P").and_then(fval).map(|v| conv(v, DQ::Pressure))).collect())),
                    2 => {
                        series.push((format!("L ({u_f})"), Color32::from_rgb(29, 79, 145), stages_val.iter().filter_map(|r| r.get("L").and_then(fval).map(|v| conv(v, DQ::MolarFlow))).collect()));
                        series.push((format!("V ({u_f})"), Color32::from_rgb(31, 111, 67), stages_val.iter().filter_map(|r| r.get("V").and_then(fval).map(|v| conv(v, DQ::MolarFlow))).collect()));
                    }
                    3 | 4 | 5 => {
                        let key = match tab {
                            3 => "x",
                            4 => "y",
                            _ => "K",
                        };
                        let palette = [
                            Color32::from_rgb(29, 79, 145),
                            Color32::from_rgb(31, 111, 67),
                            Color32::from_rgb(181, 71, 8),
                            Color32::from_rgb(122, 46, 142),
                            Color32::from_rgb(180, 35, 24),
                            Color32::from_rgb(14, 116, 144),
                            Color32::from_rgb(133, 77, 14),
                            Color32::from_rgb(71, 85, 105),
                        ];
                        if let Some(obj) = stages_val.first().and_then(|r| r.get(key)).and_then(|v| v.as_object()) {
                            for (ci, comp) in obj.keys().enumerate() {
                                let vals: Vec<f64> = stages_val.iter().filter_map(|r| r.get(key).and_then(|v| v.get(comp)).and_then(fval)).collect();
                                series.push((comp.clone(), palette[ci % palette.len()], vals));
                            }
                        }
                    }
                    7 => {
                        series.push(("% Flooding".into(), Color32::from_rgb(29, 79, 145), stages_val.iter().filter_map(|r| r.get("flooding_pct").and_then(fval)).collect()));
                        series.push(("Downcomer Backup (%)".into(), Color32::from_rgb(181, 71, 8), stages_val.iter().filter_map(|r| r.get("downcomer_backup_pct").and_then(fval)).collect()));
                    }
                    _ => {}
                }
                let mut ymin = f64::INFINITY;
                let mut ymax = f64::NEG_INFINITY;
                for (_, _, vals) in &series {
                    for &v in vals {
                        if v.is_finite() {
                            ymin = ymin.min(v);
                            ymax = ymax.max(v);
                        }
                    }
                }
                if !ymin.is_finite() || !ymax.is_finite() {
                    ymin = 0.0;
                    ymax = 1.0;
                }
                if (ymax - ymin).abs() < 1e-9 {
                    ymin -= 0.5;
                    ymax += 0.5;
                }
                painter.line_segment([inner.left_top(), inner.left_bottom()], egui::Stroke::new(1.0, Color32::from_gray(120)));
                painter.line_segment([inner.left_bottom(), inner.right_bottom()], egui::Stroke::new(1.0, Color32::from_gray(120)));
                painter.text(egui::Pos2::new(inner.left() - 4.0, inner.top()), egui::Align2::RIGHT_CENTER, format!("{ymax:.3}"), egui::FontId::proportional(9.5), CAPTION);
                painter.text(egui::Pos2::new(inner.left() - 4.0, inner.bottom()), egui::Align2::RIGHT_CENTER, format!("{ymin:.3}"), egui::FontId::proportional(9.5), CAPTION);
                painter.text(egui::Pos2::new(inner.left(), inner.bottom() + 10.0), egui::Align2::CENTER_CENTER, "Stage 1", egui::FontId::proportional(9.5), CAPTION);
                painter.text(egui::Pos2::new(inner.right(), inner.bottom() + 10.0), egui::Align2::CENTER_CENTER, format!("Stage {n}"), egui::FontId::proportional(9.5), CAPTION);

                for (_, col, vals) in &series {
                    if vals.len() >= 2 && n >= 2 {
                        let pts: Vec<egui::Pos2> = vals
                            .iter()
                            .enumerate()
                            .map(|(i, &v)| {
                                let fx = i as f32 / (n - 1) as f32;
                                let fy = ((v - ymin) / (ymax - ymin)) as f32;
                                egui::Pos2::new(inner.left() + fx * inner.width(), inner.bottom() - fy * inner.height())
                            })
                            .collect();
                        painter.add(egui::Shape::line(pts, egui::Stroke::new(1.8, *col)));
                    }
                }
                ui.horizontal_wrapped(|ui| {
                    for (name, col, _) in &series {
                        ui.label(RichText::new(format!("■ {name}")).small().color(*col));
                    }
                });
            }
            ui.add_space(6.0);
            if ui.button("Close").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                close = true;
            }
        });
        if close {
            self.column_plots_dialog = None;
        } else {
            self.column_plots_dialog = Some((id, tab));
        }
    }

    /// Structured Reaction Set Editor & Document Named Set Manager (`C4` + `M5`).
    fn reaction_editor_dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(mut dlg) = self.reaction_editor_dialog.take() else { return };
        let mut close = false;
        let mut apply = false;
        let mut save_named = false;

        let comp_choices: Vec<(String, String)> = self
            .editor
            .doc
            .components
            .iter()
            .map(|c| {
                let formula = flowdraft::data_prep::find_catalog_component(&c.id)
                    .map(|cat| cat.formula.clone())
                    .filter(|f| !f.is_empty())
                    .unwrap_or_else(|| c.id.clone());
                (c.id.clone(), formula)
            })
            .collect();
        let existing_sets: Vec<(String, String)> = self.editor.doc.reaction_sets.iter().map(|(k, v)| (k.clone(), v.clone())).collect();

        egui::Modal::new(Id::new(("reaction-editor-modal", dlg.block_id.0))).show(ctx, |ui| {
            ui.set_width(720.0);
            ui.heading("Reaction Set Editor & Manager");
            ui.label(RichText::new("Write equations using component IDs or formulas (e.g. CO + H2O -> CO2 + H2).").small().color(CAPTION));
            ui.separator();

            // Named reaction sets bar (M5)
            ui.horizontal(|ui| {
                ui.label(RichText::new("Named Sets:").strong());
                egui::ComboBox::from_id_salt("rx-named-load")
                    .selected_text(if dlg.set_name_buf.is_empty() { "(select or save new)" } else { &dlg.set_name_buf })
                    .width(150.0)
                    .show_ui(ui, |ui| {
                        for (name, def) in &existing_sets {
                            if ui.selectable_label(dlg.set_name_buf == *name, name).clicked() {
                                let bid = dlg.block_id;
                                dlg = ReactionEditorState::open(bid, def, &self.editor.doc.reaction_sets);
                                dlg.set_name_buf = name.clone();
                            }
                        }
                    });
                ui.add(egui::TextEdit::singleline(&mut dlg.set_name_buf).hint_text("Set name (e.g. WGS-1)").desired_width(130.0));
                if ui.button("Save to Model").clicked() {
                    save_named = true;
                }
                if !dlg.set_name_buf.trim().is_empty() && existing_sets.iter().any(|(n, _)| n == dlg.set_name_buf.trim()) {
                    if ui.button("Assign Set Name").on_hover_text("Reference this named set from the reactor block").clicked() {
                        let name = dlg.set_name_buf.trim().to_string();
                        self.editor.edit_process_shape(dlg.block_id, "rxn-set-name", move |sh| {
                            if let Some(op) = sh.unit_op.as_mut() {
                                op.set("reaction_set", &name, "");
                            }
                        });
                        close = true;
                    }
                }
            });

            // Quick formula/component inserter + raw JSON toggle
            ui.horizontal(|ui| {
                if !comp_choices.is_empty() {
                    if dlg.pick_comp.is_empty() {
                        dlg.pick_comp = comp_choices[0].1.clone();
                    }
                    ui.label(RichText::new("Formula/ID helper:").small());
                    egui::ComboBox::from_id_salt("rx-comp-pick").selected_text(&dlg.pick_comp).width(140.0).show_ui(ui, |ui| {
                        for (cid, form) in &comp_choices {
                            ui.selectable_value(&mut dlg.pick_comp, form.clone(), format!("{form} ({cid})"));
                        }
                    });
                    if ui.small_button("Append to R1").clicked() && !dlg.rows.is_empty() {
                        let eq = &mut dlg.rows[0].equation;
                        if !eq.trim().is_empty() && !eq.trim_end().ends_with("->") && !eq.trim_end().ends_with('+') {
                            eq.push_str(" + ");
                        } else if !eq.is_empty() && !eq.ends_with(' ') {
                            eq.push(' ');
                        }
                        eq.push_str(&dlg.pick_comp);
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let prev_raw = dlg.raw_mode;
                    ui.checkbox(&mut dlg.raw_mode, "Raw JSON / text");
                    if dlg.raw_mode && !prev_raw {
                        if let Ok(s) = dlg.encoded() {
                            dlg.raw_text = s;
                        }
                    } else if !dlg.raw_mode && prev_raw {
                        let bid = dlg.block_id;
                        dlg = ReactionEditorState::open(bid, &dlg.raw_text, &self.editor.doc.reaction_sets);
                    }
                });
            });
            ui.add_space(4.0);

            if dlg.raw_mode {
                ui.add(egui::TextEdit::multiline(&mut dlg.raw_text).desired_rows(10).desired_width(695.0).font(egui::TextStyle::Monospace));
            } else {
                egui::ScrollArea::vertical().id_salt("rx-rows").max_height(260.0).show(ui, |ui| {
                    let n_rows = dlg.rows.len();
                    let mut remove_idx = None;
                    egui::Grid::new("rx-grid").num_columns(7).spacing(vec2(6.0, 4.0)).striped(true).show(ui, |ui| {
                        ui.label(RichText::new("Equation").strong());
                        ui.label(RichText::new("Key comp").strong());
                        ui.label(RichText::new("Conv (0-1)").strong());
                        ui.label(RichText::new("A (Arrh.)").strong());
                        ui.label(RichText::new("Ea (J/mol)").strong());
                        ui.label(RichText::new("Rev").strong());
                        ui.label("");
                        ui.end_row();
                        for (i, row) in dlg.rows.iter_mut().enumerate() {
                            ui.add(egui::TextEdit::singleline(&mut row.equation).desired_width(220.0));
                            ui.add(egui::TextEdit::singleline(&mut row.key_component).hint_text("auto").desired_width(82.0));
                            ui.add(egui::TextEdit::singleline(&mut row.conversion).hint_text("opt").desired_width(58.0));
                            ui.add(egui::TextEdit::singleline(&mut row.a_factor).hint_text("opt").desired_width(72.0));
                            ui.add(egui::TextEdit::singleline(&mut row.ea_j_mol).hint_text("0").desired_width(72.0));
                            ui.checkbox(&mut row.reversible, "");
                            if ui.small_button("x").clicked() && n_rows > 1 {
                                remove_idx = Some(i);
                            }
                            ui.end_row();
                        }
                    });
                    if let Some(rm) = remove_idx {
                        dlg.rows.remove(rm);
                    }
                });
                if ui.button("+ Add Reaction").clicked() {
                    dlg.rows.push(ReactionRow::default());
                }
            }

            if let Some(err) = &dlg.error {
                ui.colored_label(Color32::from_rgb(190, 40, 40), err);
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Apply to Reactor").clicked() {
                    apply = true;
                }
                if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    close = true;
                }
            });
        });

        if save_named {
            match dlg.encoded() {
                Ok(enc) => {
                    let sname = dlg.set_name_buf.trim().to_string();
                    if sname.is_empty() {
                        dlg.error = Some("Enter a set name before saving to the model.".into());
                    } else {
                        self.editor.doc.reaction_sets.insert(sname, enc);
                        self.editor.dirty = true;
                        dlg.error = None;
                    }
                }
                Err(e) => dlg.error = Some(e),
            }
        }
        if apply {
            match dlg.encoded() {
                Ok(enc) => {
                    self.editor.edit_process_shape(dlg.block_id, "rxn-set-edit", move |sh| {
                        if let Some(op) = sh.unit_op.as_mut() {
                            op.set("reaction_set", &enc, "");
                        }
                    });
                    close = true;
                }
                Err(e) => dlg.error = Some(e),
            }
        }
        if !close {
            self.reaction_editor_dialog = Some(dlg);
        }
    }

    /// Axial Profiles (T, P, composition vs V) and Step Table for solved PFR reactors (`M7`).
    fn reactor_profile_dialog_ui(&mut self, ctx: &egui::Context) {
        use flowdraft::unitset::{DisplayQuantity as DQ, UnitCtx};
        let Some((id, mut tab)) = self.reactor_profile_dialog else { return };
        let Some(prof) = self.editor.doc.block_result(id).and_then(|r| r.extra.get("profile")).and_then(|v| v.as_array()).cloned() else {
            self.reactor_profile_dialog = None;
            return;
        };
        if prof.is_empty() {
            self.reactor_profile_dialog = None;
            return;
        }
        let uctx = UnitCtx::new(self.editor.doc.unit_set, &self.editor.doc.custom_units);
        let sf = self.editor.doc.sig_figs.unwrap_or(4);
        let u_t = uctx.unit(DQ::Temperature);
        let u_p = uctx.unit(DQ::Pressure);
        let mut close = false;
        let fval = |v: &serde_json::Value| v.as_f64().or_else(|| v.get("siValue").and_then(|x| x.as_f64()));

        egui::Modal::new(Id::new(("pfr-profile-modal", id.0))).show(ctx, |ui| {
            ui.set_width(660.0);
            ui.heading("PFR Axial Profiles");
            ui.horizontal(|ui| {
                for (i, lbl) in [
                    (0u8, format!("Temperature ({u_t})")),
                    (1, format!("Pressure ({u_p})")),
                    (2, "Composition (x)".into()),
                    (3, "Axial Table".into()),
                ] {
                    if ui.selectable_label(tab == i, lbl).clicked() {
                        tab = i;
                    }
                }
            });
            ui.separator();

            if tab == 3 {
                let comps: Vec<String> = prof.first().and_then(|r| r.get("x")).and_then(|v| v.as_object()).map(|o| o.keys().cloned().collect()).unwrap_or_default();
                egui::ScrollArea::both().id_salt(("pfr-tbl", id.0)).max_height(300.0).show(ui, |ui| {
                    egui::Grid::new(("pfr-grid", id.0)).num_columns(3 + comps.len()).spacing(vec2(10.0, 3.0)).striped(true).show(ui, |ui| {
                        ui.label(RichText::new("Volume (m³)").strong());
                        ui.label(RichText::new(format!("T ({u_t})")).strong());
                        ui.label(RichText::new(format!("P ({u_p})")).strong());
                        for c in &comps {
                            ui.label(RichText::new(format!("x:{c}")).strong());
                        }
                        ui.end_row();
                        for row in &prof {
                            ui.label(row.get("V").and_then(fval).map(|v| format!("{v:.4}")).unwrap_or_else(|| "—".into()));
                            ui.label(pv_fmt_si(row.get("T").and_then(fval), Some(DQ::Temperature), None, &uctx, sf));
                            ui.label(pv_fmt_si(row.get("P").and_then(fval), Some(DQ::Pressure), None, &uctx, sf));
                            for c in &comps {
                                let xv = row.get("x").and_then(|v| v.get(c)).and_then(fval);
                                ui.label(xv.map(|v| format!("{v:.4}")).unwrap_or_else(|| "—".into()));
                            }
                            ui.end_row();
                        }
                    });
                });
            } else {
                let (plot_rect, _) = ui.allocate_exact_size(vec2(620.0, 220.0), egui::Sense::hover());
                let painter = ui.painter_at(plot_rect);
                painter.rect_filled(plot_rect, 4.0, Color32::WHITE);
                painter.rect_stroke(plot_rect, 4.0, egui::Stroke::new(1.0, HAIRLINE), egui::StrokeKind::Inside);
                let inner = plot_rect.shrink2(vec2(58.0, 24.0));
                let mut series: Vec<(String, Color32, Vec<f64>)> = Vec::new();
                match tab {
                    0 => series.push((format!("T ({u_t})"), Color32::from_rgb(181, 71, 8), prof.iter().filter_map(|r| r.get("T").and_then(fval).and_then(|v| uctx.show(v, DQ::Temperature))).collect())),
                    1 => series.push((format!("P ({u_p})"), Color32::from_rgb(29, 79, 145), prof.iter().filter_map(|r| r.get("P").and_then(fval).and_then(|v| uctx.show(v, DQ::Pressure))).collect())),
                    2 => {
                        let palette = [Color32::from_rgb(29, 79, 145), Color32::from_rgb(181, 71, 8), Color32::from_rgb(19, 122, 68), Color32::from_rgb(140, 45, 160), Color32::from_rgb(200, 120, 0), Color32::from_rgb(60, 60, 60)];
                        if let Some(obj) = prof.first().and_then(|r| r.get("x")).and_then(|v| v.as_object()) {
                            for (ci, comp) in obj.keys().enumerate() {
                                let vals: Vec<f64> = prof.iter().filter_map(|r| r.get("x").and_then(|v| v.get(comp)).and_then(fval)).collect();
                                series.push((comp.clone(), palette[ci % palette.len()], vals));
                            }
                        }
                    }
                    _ => {}
                }
                let mut ymin = f64::INFINITY;
                let mut ymax = f64::NEG_INFINITY;
                for (_, _, vals) in &series {
                    for &v in vals {
                        if v.is_finite() {
                            ymin = ymin.min(v);
                            ymax = ymax.max(v);
                        }
                    }
                }
                if !ymin.is_finite() || !ymax.is_finite() {
                    ymin = 0.0;
                    ymax = 1.0;
                }
                if (ymax - ymin).abs() < 1e-9 {
                    ymin -= 0.5;
                    ymax += 0.5;
                }
                let v_max = prof.last().and_then(|r| r.get("V")).and_then(fval).unwrap_or(1.0);
                painter.line_segment([inner.left_top(), inner.left_bottom()], egui::Stroke::new(1.0, Color32::from_gray(120)));
                painter.line_segment([inner.left_bottom(), inner.right_bottom()], egui::Stroke::new(1.0, Color32::from_gray(120)));
                painter.text(egui::Pos2::new(inner.left() - 4.0, inner.top()), egui::Align2::RIGHT_CENTER, format!("{ymax:.3}"), egui::FontId::proportional(9.5), CAPTION);
                painter.text(egui::Pos2::new(inner.left() - 4.0, inner.bottom()), egui::Align2::RIGHT_CENTER, format!("{ymin:.3}"), egui::FontId::proportional(9.5), CAPTION);
                painter.text(egui::Pos2::new(inner.left(), inner.bottom() + 10.0), egui::Align2::CENTER_CENTER, "V = 0", egui::FontId::proportional(9.5), CAPTION);
                painter.text(egui::Pos2::new(inner.right(), inner.bottom() + 10.0), egui::Align2::CENTER_CENTER, format!("V = {v_max:.3} m³"), egui::FontId::proportional(9.5), CAPTION);
                let n = prof.len();
                for (_, col, vals) in &series {
                    if vals.len() >= 2 && n >= 2 {
                        let pts: Vec<egui::Pos2> = vals
                            .iter()
                            .enumerate()
                            .map(|(i, &v)| {
                                let fx = i as f32 / (n - 1) as f32;
                                let fy = ((v - ymin) / (ymax - ymin)) as f32;
                                egui::Pos2::new(inner.left() + fx * inner.width(), inner.bottom() - fy * inner.height())
                            })
                            .collect();
                        painter.add(egui::Shape::line(pts, egui::Stroke::new(1.8, *col)));
                    }
                }
                ui.horizontal_wrapped(|ui| {
                    for (name, col, _) in &series {
                        ui.label(RichText::new(format!("■ {name}")).small().color(*col));
                    }
                });
            }
            ui.add_space(6.0);
            if ui.button("Close").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                close = true;
            }
        });
        if close {
            self.reactor_profile_dialog = None;
        } else {
            self.reactor_profile_dialog = Some((id, tab));
        }
    }

    pub(super) fn start_stream_analysis(&self, dlg: &mut StreamAnalysisState) {
        let Some(launcher) = flowdraft::solver_run::find_launcher() else {
            dlg.error = Some("RiSol launcher not found. Configure Solver Options first.".into());
            return;
        };
        let model = match flowdraft::flowsheet::export_model(&self.editor.doc, None) {
            Ok(m) => m,
            Err(e) => {
                dlg.error = Some(e);
                return;
            }
        };
        let model_val = flowdraft::contract::model_to_value(&model);
        let tmp = std::env::temp_dir().join(format!("flowdraft-analyze-{}-{}.json", std::process::id(), dlg.stream_id.0));
        if let Err(e) = std::fs::write(&tmp, serde_json::to_string_pretty(&model_val).unwrap_or_default()) {
            dlg.error = Some(format!("Could not write temporary model: {e}"));
            return;
        }
        let stream_name = dlg.stream_name.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        dlg.running = true;
        dlg.error = None;
        dlg.rx = Some(rx);
        std::thread::spawn(move || {
            let out = std::process::Command::new(&launcher)
                .args(["analyze", &tmp.to_string_lossy(), "--stream", &stream_name, "--kind", "all", "--points", "20"])
                .output();
            let _ = std::fs::remove_file(&tmp);
            let res = match out {
                Ok(o) if o.status.success() => serde_json::from_slice::<serde_json::Value>(&o.stdout)
                    .map_err(|e| format!("Invalid analysis JSON: {e}")),
                Ok(o) => Err(format!("Analysis failed ({}): {}", o.status, String::from_utf8_lossy(&o.stderr))),
                Err(e) => Err(format!("Could not run RiSol analyze: {e}")),
            };
            let _ = tx.send(res);
        });
    }

    fn stream_analysis_dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(mut dlg) = self.stream_analysis_dialog.take() else { return };
        if let Some(rx) = &dlg.rx {
            if let Ok(res) = rx.try_recv() {
                dlg.running = false;
                dlg.rx = None;
                match res {
                    Ok(v) => dlg.data = Some(v),
                    Err(e) => dlg.error = Some(e),
                }
            }
        }
        if dlg.running {
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }
        let mut close = false;
        let mut rerun = false;
        egui::Modal::new(Id::new(("stream-analysis-dialog", dlg.stream_id.0))).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.horizontal(|ui| {
                ui.heading(format!("Stream Analysis — {}", dlg.stream_name));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add_enabled(!dlg.running, egui::Button::new("Re-run")).clicked() {
                        rerun = true;
                    }
                });
            });
            ui.separator();
            ui.horizontal(|ui| {
                for (idx, lbl) in [
                    (0u8, "Properties & Comp"),
                    (1, "Phase Envelope (P-T)"),
                    (2, "Flash Curve (VF-T)"),
                    (3, "Viscosity & Density vs T"),
                    (4, "Hydrate & Flow Assurance"),
                ] {
                    ui.selectable_value(&mut dlg.tab, idx, lbl);
                }
            });
            ui.add_space(6.0);
            if dlg.running {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Computing stream analysis with RiSol…");
                });
            } else if let Some(err) = &dlg.error {
                ui.label(RichText::new(err).color(Color32::from_rgb(180, 35, 24)));
            } else if let Some(data) = &dlg.data {
                match dlg.tab {
                    0 => {
                        use flowdraft::unitset::{DisplayQuantity as DQ, UnitCtx};
                        let uctx = UnitCtx::new(self.editor.doc.unit_set, &self.editor.doc.custom_units);
                        let sig_figs = self.editor.doc.sig_figs.unwrap_or(4);
                        if let Some(prop) = data.get("property") {
                            egui::Grid::new("sa-prop-grid").num_columns(2).spacing(vec2(16.0, 4.0)).show(ui, |ui| {
                                let rows: [(&str, &str, &str, Option<DQ>); 15] = [
                                    ("temperature_K", "Temperature", "K", Some(DQ::Temperature)),
                                    ("pressure_Pa", "Pressure", "Pa", Some(DQ::Pressure)),
                                    ("vapour_fraction", "Vapour fraction", "-", None),
                                    ("molecular_weight_kg_kmol", "Molecular weight", "kg/kmol", None),
                                    ("enthalpy_J_mol", "Molar enthalpy", "J/mol", None),
                                    ("entropy_J_mol_K", "Molar entropy", "J/(mol·K)", None),
                                    ("cp_J_mol_K", "Molar Cp", "J/(mol·K)", None),
                                    ("density_liquid_kg_m3", "Liquid density", "kg/m3", Some(DQ::Density)),
                                    ("density_vapour_kg_m3", "Vapour density", "kg/m3", Some(DQ::Density)),
                                    ("viscosity_liquid_Pa_s", "Liquid dyn viscosity", "Pa·s", Some(DQ::DynamicViscosity)),
                                    ("viscosity_vapour_Pa_s", "Vapour dyn viscosity", "Pa·s", Some(DQ::DynamicViscosity)),
                                    ("kinematic_viscosity_liquid_m2_s", "Liquid kin viscosity", "m2/s", Some(DQ::KinematicViscosity)),
                                    ("kinematic_viscosity_vapour_m2_s", "Vapour kin viscosity", "m2/s", Some(DQ::KinematicViscosity)),
                                    ("thermal_conductivity_liquid_W_m_K", "Liquid therm cond", "W/(m·K)", Some(DQ::ThermalConductivity)),
                                    ("surface_tension_N_m", "Surface tension", "N/m", Some(DQ::SurfaceTension)),
                                ];
                                for (k, label, raw_unit, dq) in rows {
                                    if let Some(v) = prop.get(k).and_then(|x| x.as_f64()) {
                                        ui.label(label);
                                        if let Some(q) = dq {
                                            ui.label(uctx.format_with_sig_figs(v, q, sig_figs));
                                        } else {
                                            ui.label(format!("{v:.4} {raw_unit}"));
                                        }
                                        ui.end_row();
                                    }
                                }
                            });
                            if let Some(sp) = prop.get("speciation").and_then(|x| x.as_object()) {
                                ui.add_space(4.0);
                                if let (Some(ph), Some(is)) = (pv_extra_num(sp.get("pH")), pv_extra_num(sp.get("ionic_strength"))) {
                                    ui.label(RichText::new(format!("Aqueous Speciation — pH: {ph:.3}  ·  Ionic strength: {is:.4} mol/kg")).strong());
                                }
                            }
                            if let Some(comps) = prop.get("components").and_then(|x| x.as_array()) {
                                ui.add_space(6.0);
                                ui.label(RichText::new("Composition & K-values").strong());
                                egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                                    egui::Grid::new("sa-comp-grid").num_columns(6).spacing(vec2(10.0, 3.0)).show(ui, |ui| {
                                        ui.label(RichText::new("Component").strong());
                                        ui.label(RichText::new("Total").strong());
                                        ui.label(RichText::new("Liquid (x)").strong());
                                        ui.label(RichText::new("Vapor (y)").strong());
                                        ui.label(RichText::new("Mass frac").strong());
                                        ui.label(RichText::new("K-value").strong());
                                        ui.end_row();
                                        for c in comps {
                                            ui.label(c.get("id").and_then(|x| x.as_str()).unwrap_or(""));
                                            ui.label(format!("{:.5}", c.get("mole_fraction").and_then(|x| x.as_f64()).unwrap_or(0.0)));
                                            let xv = c.get("liquid_mole_fraction").and_then(|x| x.as_f64()).map(|v| format!("{v:.5}")).unwrap_or_else(|| "—".into());
                                            let yv = c.get("vapour_mole_fraction").and_then(|x| x.as_f64()).map(|v| format!("{v:.5}")).unwrap_or_else(|| "—".into());
                                            ui.label(xv);
                                            ui.label(yv);
                                            ui.label(format!("{:.5}", c.get("mass_fraction").and_then(|x| x.as_f64()).unwrap_or(0.0)));
                                            let kv = c.get("k_value").and_then(|x| x.as_f64()).map(|v| format!("{v:.4}")).unwrap_or_else(|| "—".into());
                                            ui.label(kv);
                                            ui.end_row();
                                        }
                                    });
                                });
                            }
                        }
                    }
                    1 | 2 | 3 => {
                        let series = build_analysis_plot_series(data, dlg.tab);
                        let (x_label, y_label) = match dlg.tab {
                            1 => ("T (K)", "P (bar)"),
                            2 => ("T (K)", "Vapour fraction"),
                            _ => ("T (K)", "Density (kg/m3) / Visc (mPa·s)"),
                        };
                        paint_xy_plot(ui, &series, x_label, y_label);
                        ui.horizontal_wrapped(|ui| {
                            for (name, col, _) in &series {
                                ui.label(RichText::new(format!("■ {name}")).small().color(*col));
                            }
                        });
                        if dlg.tab == 1 {
                            if let Some(mk) = data.pointer("/phase_envelope/markers").and_then(|v| v.as_object()) {
                                let fmt_pt = |key: &str, lbl: &str| {
                                    mk.get(key).and_then(|o| Some(format!("{lbl}: T = {:.1} K, P = {:.2} bar", o.get("T")?.as_f64()?, o.get("P")?.as_f64()? / 1e5)))
                                };
                                let parts: Vec<String> = [
                                    fmt_pt("cricondenbar", "Cricondenbar"),
                                    fmt_pt("cricondentherm", "Cricondentherm"),
                                    fmt_pt("critical_estimate", "Est. Critical"),
                                ]
                                .into_iter()
                                .flatten()
                                .collect();
                                if !parts.is_empty() {
                                    ui.label(RichText::new(parts.join("  ·  ")).small().color(CAPTION));
                                }
                            }
                        }
                        ui.horizontal(|ui| {
                            if ui.button("Export CSV…").clicked() {
                                if let Some(path) = rfd::FileDialog::new().set_file_name(&format!("{}-analysis.csv", dlg.stream_name)).add_filter("CSV", &["csv"]).save_file() {
                                    let csv = analysis_series_to_csv(&series, x_label);
                                    if let Err(e) = std::fs::write(&path, csv) {
                                        dlg.error = Some(format!("CSV write failed: {e}"));
                                    }
                                }
                            }
                            if ui.button("Export PNG…").clicked() {
                                if let Some(path) = rfd::FileDialog::new().set_file_name(&format!("{}-plot.png", dlg.stream_name)).add_filter("PNG", &["png"]).save_file() {
                                    if let Err(e) = export_xy_plot_png(&path, &series, x_label, y_label) {
                                        dlg.error = Some(e);
                                    }
                                }
                            }
                        });
                    }
                    _ => {
                        use flowdraft::unitset::{DisplayQuantity as DQ, UnitCtx};
                        let uctx = UnitCtx::new(self.editor.doc.unit_set, &self.editor.doc.custom_units);
                        let sig_figs = self.editor.doc.sig_figs.unwrap_or(4);
                        if let Some(hyd) = data.pointer("/phase_envelope/hydrate_curve") {
                            let status = hyd.get("status").and_then(|x| x.as_str()).unwrap_or("unavailable");
                            if status == "computed" {
                                let pts: Vec<(f64, f64)> = hyd
                                    .get("points")
                                    .and_then(|x| x.as_array())
                                    .map(|arr| arr.iter().filter_map(|p| Some((p.get("T")?.as_f64()?, p.get("P")?.as_f64()? / 1e5))).collect())
                                    .unwrap_or_default();
                                let series = vec![("Hydrate Dissociation (P-T)", Color32::from_rgb(13, 148, 136), pts)];
                                paint_xy_plot(ui, &series, "T (K)", "P (bar)");
                            } else {
                                let reason = hyd.get("reason").and_then(|x| x.as_str()).unwrap_or("Hydrate curve unavailable for this stream.");
                                ui.label(RichText::new(format!("Hydrate Curve ({status}): {reason}")).color(CAPTION));
                            }
                        }
                        if let Some(fa) = data.get("flow_assurance") {
                            ui.add_space(6.0);
                            egui::Grid::new("sa-fa-grid").num_columns(2).spacing(vec2(14.0, 4.0)).show(ui, |ui| {
                                if let Some(tvp) = fa.get("tvp_Pa").and_then(|v| v.as_f64()) {
                                    ui.label("True Vapor Pressure (TVP)");
                                    ui.label(uctx.format_with_sig_figs(tvp, DQ::Pressure, sig_figs));
                                    ui.end_row();
                                }
                                if let Some(rvp) = fa.get("rvp_Pa").and_then(|v| v.as_f64()) {
                                    ui.label("Reid Vapor Pressure (RVP @ 37.8 °C)");
                                    ui.label(uctx.format_with_sig_figs(rvp, DQ::Pressure, sig_figs));
                                    ui.end_row();
                                }
                                if let Some(co2) = fa.get("co2_freeze_out").and_then(|v| v.as_object()) {
                                    if co2.get("present").and_then(|v| v.as_bool()).unwrap_or(false) {
                                        if let Some(tf) = co2.get("freeze_out_T_K").and_then(|v| v.as_f64()) {
                                            let margin = co2.get("margin_K").and_then(|v| v.as_f64()).unwrap_or(0.0);
                                            let risk = co2.get("risk").and_then(|v| v.as_bool()).unwrap_or(false);
                                            ui.label("CO₂ Freeze-Out");
                                            ui.label(format!("{}  (margin {margin:+.1} K, {})", uctx.format_with_sig_figs(tf, DQ::Temperature, sig_figs), if risk { "RISK" } else { "OK" }));
                                            ui.end_row();
                                        }
                                    }
                                }
                            });
                            if let Some(bc) = fa.get("boiling_curve_1atm").and_then(|x| x.as_array()).filter(|a| !a.is_empty()) {
                                ui.add_space(4.0);
                                let line: Vec<String> = bc
                                    .iter()
                                    .filter_map(|p| Some(format!("{:.0}%: {:.1} K", p.get("vf")?.as_f64()? * 100.0, p.get("T_K")?.as_f64()?)))
                                    .collect();
                                ui.label(RichText::new(format!("D86 / TBP (1 atm): {}", line.join("  ·  "))).small());
                            }
                        }
                    }
                }
            }
            ui.add_space(6.0);
            if ui.button("Close").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                close = true;
            }
        });
        if rerun {
            self.start_stream_analysis(&mut dlg);
        }
        if !close {
            self.stream_analysis_dialog = Some(dlg);
        }
    }

    fn solver_dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.solver_dialog.take() else { return };
        let mut apply = false;
        let mut cancel = false;
        let mut execute = false;
        let mut abort = false;
        let running = self.solver.run.is_running();
        let parsed = draft.parsed();
        let mut test = false;
        if let Some(rx) = &self.connection_rx {
            match rx.try_recv() {
                Ok(info) => {
                    self.connection = Some(info);
                    self.connection_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
                Err(_) => self.connection_rx = None,
            }
        }
        let testing = self.connection_rx.is_some();
        let connection = self.connection.clone();
        let launcher = launcher_problem(&draft.command);
        egui::Modal::new(Id::new("solver-dialog")).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.heading("Solver options (RiSol)");
            let desc = if self.risol {
                "RiSol is the steady-state thermodynamic engine that solves the flowsheet. The interface writes the model file, starts RiSol, shows its progress in the Message Log and reads its results."
            } else {
                "RiSol is the separate program that solves the flowsheet. FlowDraft writes the model file, starts RiSol, shows its progress in the Message Log and reads its results file."
            };
            ui.label(RichText::new(desc).small().color(CAPTION));
            ui.add_space(6.0);
            let kind = solver_run::engine_kind(&draft.command);
            ui.horizontal(|ui| {
                ui.label("Engine");
                let r = egui::ComboBox::from_id_salt("solver-engine").width(330.0).selected_text(kind.label()).show_ui(ui, |ui| {
                    for (k, key) in [(EngineKind::RiSol, "solver-engine-risol"), (EngineKind::Demo, "solver-engine-demo"), (EngineKind::Custom, "solver-engine-custom")] {
                        let item = ui.selectable_label(kind == k, k.label());
                        remember(ui.ctx(), key, item.rect);
                        if item.clicked() && kind != k {
                            draft.command = match k {
                                EngineKind::RiSol => solver_run::default_command(),
                                EngineKind::Demo => solver_run::demo_command(),
                                EngineKind::Custom => String::new(),
                            };
                        }
                    }
                });
                remember(ui.ctx(), "solver-engine", r.response.rect);
            });
            ui.add_space(4.0);
            // the command line is for engine developers: folded away unless a custom engine is chosen
            egui::CollapsingHeader::new("Advanced: engine command line")
                .id_salt("solver-advanced")
                .default_open(kind == EngineKind::Custom)
                .show(ui, |ui| {
                    let r = ui.add(egui::TextEdit::singleline(&mut draft.command).desired_width(f32::INFINITY).hint_text("python solve.py {model} {results}"));
                    remember(ui.ctx(), "solver-command", r.rect);
                    ui.label(RichText::new("{model} and {results} stand for the two file paths (without them, both are added at the end). The default runs RiSol's launcher: engine\\bin\\risol.cmd run {model} --out {results}.").small().color(CAPTION));
                });
            match (kind, &launcher) {
                (EngineKind::Demo, _) => {
                    let demo_msg = if self.risol {
                        "Demo engine: returns canned placeholders (calculates nothing). For previewing the interface only."
                    } else {
                        "Demo engine: returns canned results that FlowDraft made up. It calculates nothing. For trying the window only."
                    };
                    ui.label(RichText::new(demo_msg).color(Color32::from_rgb(190, 110, 0)));
                }
                (EngineKind::RiSol, Some(problem)) => {
                    ui.label(RichText::new(problem).color(Color32::from_rgb(190, 40, 40)));
                }
                (EngineKind::RiSol, None) => {
                    ui.label(RichText::new("RiSol's launcher was found.").color(Color32::from_rgb(40, 130, 60)));
                }
                _ => {}
            }
            ui.horizontal(|ui| {
                let t = ui.add_enabled(!testing && kind != EngineKind::Demo && !draft.command.trim().is_empty(), egui::Button::new("Test connection"));
                remember(ui.ctx(), "solver-test", t.rect);
                if t.clicked() {
                    test = true;
                }
                if testing {
                    ui.spinner();
                    ui.label(RichText::new("Asking RiSol for its version…").color(CAPTION));
                }
            });
            if let Some(info) = &connection {
                let (mark, col) = if info.ok { ("✔", Color32::from_rgb(40, 130, 60)) } else { ("✖", Color32::from_rgb(190, 40, 40)) };
                let r = ui.label(RichText::new(format!("{mark} {}", info.title)).color(col).strong());
                remember(ui.ctx(), "solver-test-result", r.rect);
                if !info.details.is_empty() {
                    egui::ScrollArea::vertical().id_salt("solver-test-details").max_height(120.0).show(ui, |ui| {
                        for l in &info.details {
                            ui.label(RichText::new(l).monospace().small().color(CAPTION));
                        }
                    });
                }
            }
            ui.add_space(8.0);
            ui.label(RichText::new("Engine options (written to the model file)").strong());
            egui::Grid::new("solver-options-grid").num_columns(2).spacing(vec2(8.0, 5.0)).show(ui, |ui| {
                ui.label("Maximum iterations");
                let r = ui.add(egui::TextEdit::singleline(&mut draft.max_iterations).desired_width(80.0));
                remember(ui.ctx(), "solver-max-iterations", r.rect);
                ui.end_row();
                ui.label("Tolerance");
                let r = ui.add(egui::TextEdit::singleline(&mut draft.tolerance).desired_width(80.0));
                remember(ui.ctx(), "solver-tolerance", r.rect);
                ui.end_row();
                ui.label("Recycle acceleration");
                egui::ComboBox::from_id_salt("solver-acceleration").selected_text(draft.options.recycle_acceleration.as_str()).show_ui(ui, |ui| {
                    for a in Acceleration::ALL {
                        ui.selectable_value(&mut draft.options.recycle_acceleration, a, a.as_str());
                    }
                });
                ui.end_row();
                ui.label("Timeout (seconds)");
                let r = ui.add(egui::TextEdit::singleline(&mut draft.timeout).desired_width(80.0));
                remember(ui.ctx(), "solver-timeout", r.rect);
                ui.end_row();
            });
            if let Err(e) = &parsed {
                ui.label(RichText::new(e).color(Color32::from_rgb(190, 40, 40)));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let ok = ui.add_enabled(parsed.is_ok(), egui::Button::new("OK"));
                remember(ui.ctx(), "solver-ok", ok.rect);
                if ok.clicked() {
                    apply = true;
                }
                let ex = ui.add_enabled(parsed.is_ok() && !draft.command.trim().is_empty() && !running, egui::Button::new("Run All"));
                remember(ui.ctx(), "solver-execute", ex.rect);
                if ex.clicked() {
                    execute = true;
                }
                let ab = ui.add_enabled(running, egui::Button::new("Abort"));
                remember(ui.ctx(), "solver-abort", ab.rect);
                if ab.clicked() {
                    abort = true;
                }
                if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    cancel = true;
                }
            });
        });
        if abort {
            self.abort_solver();
        }
        if test {
            let (tx, rx) = std::sync::mpsc::channel();
            let command = draft.command.clone();
            std::thread::spawn(move || {
                let _ = tx.send(solver_run::test_connection(&command, std::time::Duration::from_secs(60)));
            });
            self.connection_rx = Some(rx);
            self.connection = None;
        }
        if apply || execute {
            if let Ok(o) = draft.parsed() {
                self.editor.set_solver_options(o);
            }
            self.solver.command = draft.command.trim().to_string();
            self.save_settings();
            if execute {
                self.run_solver();
            }
        } else if !cancel {
            self.solver_dialog = Some(draft);
        }
    }

    fn environment_dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.environment_dialog.take() else { return };
        let mut apply = false;
        let mut cancel = false;
        let parsed = d.parsed();
        // R24-D: the Modal centres on its content, so a taller tab used to move it. Every tab gets the same box: fixed width
        // and a fixed minimum height (the tallest tab fits; long lists scroll inside), so switching tabs never moves it.
        let env_h = (ctx.screen_rect().height() - 90.0).clamp(420.0, 640.0);
        // R26: feed streams (start not on a block) the assay can fill
        let feed_streams: Vec<(usize, ItemId, String)> = self
            .editor
            .doc
            .pages
            .iter()
            .enumerate()
            .flat_map(|(pi, p)| {
                p.connectors.iter().filter(|c| c.stream.as_ref().is_some_and(|s| s.role == flowdraft::process::StreamRole::Material) && matches!(c.start, flowdraft::model::Endpoint::Free { .. })).map(move |c| (pi, c.id, format!("{} ({})", c.stream.as_ref().unwrap().name, p.name)))
            })
            .collect();
        egui::Modal::new(Id::new("environment-dialog")).show(ctx, |ui| {
            ui.set_width(640.0);
            ui.set_min_height(env_h);
            ui.heading("Environment");
            ui.label(RichText::new("The property package, components, binary interactions, options, and notes for this flowsheet.").small().color(CAPTION));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                for (tab, label) in [
                    (EnvTab::Package, "Package"),
                    (EnvTab::Components, "Components"),
                    (EnvTab::BinaryInteractions, "Binary Interactions"),
                    (EnvTab::Options, "Options"),
                    (EnvTab::Notes, "Notes"),
                    (EnvTab::Assay, "Oil Assay"),
                ] {
                    let r = ui.selectable_label(d.tab == tab, label);
                    remember(ui.ctx(), &format!("env-tab-{label}"), r.rect);
                    if r.clicked() {
                        d.tab = tab;
                        if tab == EnvTab::Components {
                            d.focus_comp_search = true;
                        }
                    }
                }
            });
            ui.separator();
            match d.tab {
                EnvTab::Package => {
                    ui.horizontal(|ui| {
                        ui.label("Filter:");
                        for f in ["All", "EOS", "Activity", "Reactive"] {
                            if ui.selectable_label(d.pkg_filter == f, f).clicked() {
                                d.pkg_filter = f;
                            }
                        }
                    });
                    egui::Grid::new("environment-grid").num_columns(2).spacing(vec2(8.0, 6.0)).show(ui, |ui| {
                        ui.label("Property package");
                        ui.vertical(|ui| {
                            let custom = d.env.package_mode == PackageMode::Custom;
                            if custom {
                                let r = ui.add(egui::TextEdit::singleline(&mut d.env.property_package).desired_width(280.0));
                                remember(ui.ctx(), "environment-package-text", r.rect);
                            } else {
                                let shown = d.env.property_package.clone();
                                let r = egui::ComboBox::from_id_salt("environment-package").width(280.0).selected_text(shown).show_ui(ui, |ui| {
                                    for (id, ready) in contract::PACKAGES {
                                        let kind_ok = match d.pkg_filter {
                                            "EOS" => matches!(id, "Peng-Robinson" | "SRK" | "Peng-Robinson Polar" | "GERG-2008"),
                                            "Activity" => id.contains("NRTL"),
                                            "Reactive" => id.contains("Amine") || id.contains("Sour Water"),
                                            _ => true,
                                        };
                                        if !kind_ok {
                                            continue;
                                        }
                                        let label = if ready {
                                            id.to_string()
                                        } else if id == "Electrolyte NRTL" {
                                            format!("{id} (declared — not runnable)")
                                        } else {
                                            format!("{id} (declared — runs Peng-Robinson fallback)")
                                        };
                                        ui.selectable_value(&mut d.env.property_package, id.to_string(), label);
                                    }
                                });
                                remember(ui.ctx(), "environment-package", r.response.rect);
                            }
                            let mut c = custom;
                            if ui.checkbox(&mut c, "Other package (type its name)").changed() {
                                d.env.package_mode = if c { PackageMode::Custom } else { PackageMode::Predefined };
                                if !c && !contract::PACKAGES.iter().any(|(id, _)| *id == d.env.property_package) {
                                    d.env.property_package = contract::DEFAULT_PACKAGE.to_string();
                                }
                            }
                        });
                        ui.end_row();
                        ui.label("Unit set");
                        egui::ComboBox::from_id_salt("environment-unit-set").selected_text(d.unit_set.as_str()).show_ui(ui, |ui| {
                            for u in UnitSetName::ALL {
                                ui.selectable_value(&mut d.unit_set, u, u.as_str());
                            }
                        });
                        ui.end_row();
                    });
                    let desc = match d.env.property_package.as_str() {
                        "Peng-Robinson" => "Peng-Robinson cubic EOS with Peneloux volume translation; general hydrocarbon & gas processing.",
                        "SRK" => "Soave-Redlich-Kwong cubic EOS; light hydrocarbons and gas-plant separations.",
                        "NRTL" => "Non-Random Two-Liquid activity model for polar / aqueous non-electrolyte mixtures.",
                        "Amine - MDEA (equilibrium)" => "Extended Kent-Eisenberg (Patil Set B) MDEA equilibrium package (approximate enthalpy).",
                        "Sour Water (NH3-H2S-H2O)" => "Kawazuishi & Prausnitz (1986) + NIST sour-water speciation package.",
                        _ => "Declared or custom thermodynamic package.",
                    };
                    ui.label(RichText::new(desc).small().color(CAPTION));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let next_r = ui.button("Next: Components →");
                        remember(ui.ctx(), "env-next-components", next_r.rect);
                        if next_r.clicked() {
                            d.tab = EnvTab::Components;
                            d.focus_comp_search = true;
                        }
                    });
                }
                EnvTab::Components => {
                    ui.horizontal(|ui| {
                        ui.label("Search:");
                        let sr = ui.add(egui::TextEdit::singleline(&mut d.comp_search).hint_text("Name, alias, CH4/CO2/H2S/H2O, CAS (Enter adds top match)").desired_width(210.0));
                        remember(ui.ctx(), "env-comp-search", sr.rect);
                        if d.focus_comp_search {
                            sr.request_focus();
                            d.focus_comp_search = false;
                        }
                        if !d.comp_search.is_empty() && ui.small_button("Clear").clicked() {
                            d.comp_search.clear();
                            d.selected_avail_id = None;
                        }
                        for f in ["All", "Hydrocarbons", "Acid gases", "Amines", "Water / Polar"] {
                            if ui.selectable_label(d.comp_family == f, f).clicked() {
                                d.comp_family = f;
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Presets:").small().color(CAPTION));
                        for (preset_name, ids) in flowdraft::data_prep::COMPONENT_PRESETS {
                            if ui.small_button(preset_name).clicked() {
                                for id in ids {
                                    push_catalog_component(&mut d.components, id);
                                }
                            }
                        }
                    });
                    let filtered_matches: Vec<_> = flowdraft::data_prep::search_components(&d.comp_search, usize::MAX)
                        .into_iter()
                        .filter(|c| {
                            let fam = c.family.as_str();
                            match d.comp_family {
                                "Hydrocarbons" => matches!(fam, "n-paraffin" | "iso-paraffin" | "naphthene" | "aromatic" | "olefin" | "alkyne" | "hydrocarbon"),
                                "Acid gases" => matches!(c.id.as_str(), "carbon_dioxide" | "hydrogen_sulfide" | "sulfur_dioxide" | "ammonia" | "hydrogen_chloride") || fam == "inert" || fam == "acid" || fam == "base",
                                "Amines" => fam == "amine",
                                "Water / Polar" => matches!(c.id.as_str(), "water") || matches!(fam, "alcohol" | "glycol" | "ketone" | "ether" | "ester" | "aldehyde"),
                                _ => true,
                            }
                        })
                        // every SimData component is listed (the count is the real one); the table scrolls
                        .collect();
                    let enter_in_search = ui.ctx().input(|i| i.key_pressed(egui::Key::Enter))
                        && (!d.comp_search.trim().is_empty() || d.selected_avail_id.is_some());
                    let top_unadded = filtered_matches
                        .iter()
                        .find(|c| !d.components.iter().any(|x| x.id == c.id))
                        .copied();
                    let picked_unadded = d
                        .selected_avail_id
                        .as_deref()
                        .and_then(|sid| filtered_matches.iter().find(|c| c.id == sid).copied())
                        .filter(|c| !d.components.iter().any(|x| x.id == c.id))
                        .or(top_unadded);
                    if enter_in_search {
                        if let Some(c) = picked_unadded {
                            d.components.push(catalog_component(c));
                            d.comp_search.clear();
                            d.selected_avail_id = None;
                            d.focus_comp_search = true;
                        }
                    }
                    ui.add_space(4.0);
                    // R24-D request 2: the library and the Selected list are tables with a header row (Name · Formula · CAS ·
                    // MW · Tb · Tc · Pc · ω, all from SimData; "—" where SimData has none). Click a header to sort; the
                    // columns keep their width. Temperatures follow the unit set, Pc is absolute (kg/cm²(a) under the default).
                    let custom = self.editor.doc.custom_units.clone();
                    let uctx = flowdraft::unitset::UnitCtx::new(d.unit_set, &custom);
                    let t_unit = uctx.unit(flowdraft::unitset::DisplayQuantity::Temperature);
                    let p_unit = uctx.unit(flowdraft::unitset::DisplayQuantity::Pressure).replace("(g)", "(a)");
                    let p_unit = if units::dimension_of(&p_unit).is_some() { p_unit } else { "Pa".to_string() };
                    let mut sorted: Vec<&flowdraft::data_prep::CatalogComponent> = filtered_matches.iter().copied().collect();
                    sort_catalog(&mut sorted, d.comp_sort);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("SimData Library ({})", sorted.len())).strong());
                        ui.ctx().data_mut(|dm| dm.insert_temp(Id::new("env-lib-count"), (sorted.len(), flowdraft::data_prep::load_component_catalog().len(), d.comp_family, d.comp_search.clone())));
                        let add_r = ui.add_enabled(picked_unadded.is_some(), egui::Button::new("Add ↓").small());
                        remember(ui.ctx(), "env-comp-add", add_r.rect);
                        if add_r.clicked() {
                            if let Some(c) = picked_unadded {
                                d.components.push(catalog_component(c));
                                d.selected_avail_id = None;
                            }
                        }
                        ui.label(RichText::new("click a row to pick, double-click or Add to add").small().color(CAPTION));
                    });
                    let mut sort = d.comp_sort;
                    comp_table_header(ui, "env-comp-hdr-lib", &mut sort, &t_unit, &p_unit, false);
                    egui::ScrollArea::vertical()
                        .id_salt("env-comp-avail")
                        .min_scrolled_height(150.0)
                        .max_height(150.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            egui::Grid::new("env-comp-lib-grid").num_columns(COMP_COL_W.len()).spacing(vec2(COMP_GAP, 2.0)).striped(true).show(ui, |ui| {
                                for c in &sorted {
                                    let already = d.components.iter().any(|x| x.id == c.id);
                                    let selected = d.selected_avail_id.as_deref() == Some(c.id.as_str());
                                    let name = if already { format!("{} ✓", c.name) } else { c.name.clone() };
                                    let resp = ui.add_enabled(!already, egui::SelectableLabel::new(selected, RichText::new(name).small()))
                                        .on_hover_text(comp_name_hover(c));
                                    if resp.clicked() {
                                        d.selected_avail_id = Some(c.id.clone());
                                    }
                                    if resp.double_clicked() && !already {
                                        d.components.push(catalog_component(c));
                                        d.selected_avail_id = None;
                                    }
                                    comp_table_cells(ui, Some(c), &uctx, &p_unit);
                                    ui.end_row();
                                }
                            });
                        });
                    ui.add_space(6.0);
                    ui.label(RichText::new(format!("Selected ({})", d.components.len())).strong());
                    d.comp_sort = sort;
                    // the Selected header sorts the selected list itself (that is the component order of the model)
                    let mut sel_sort = d.sel_sort;
                    if comp_table_header(ui, "env-comp-hdr-sel", &mut sel_sort, &t_unit, &p_unit, true) {
                        d.sel_sort = sel_sort;
                        let mut metas: Vec<(Component, Option<&flowdraft::data_prep::CatalogComponent>)> =
                            d.components.drain(..).map(|c| { let m = flowdraft::data_prep::find_catalog_component(&c.id); (c, m) }).collect();
                        let fallback = flowdraft::data_prep::CatalogComponent::default();
                        metas.sort_by(|a, b| cmp_catalog(a.1.unwrap_or(&fallback), b.1.unwrap_or(&fallback), sel_sort));
                        d.components = metas.into_iter().map(|(c, _)| c).collect();
                    }
                    let mut rem = None;
                    let mut move_dir: Option<(usize, isize)> = None;
                    let len = d.components.len();
                    egui::ScrollArea::vertical()
                        .id_salt("env-comp-sel")
                        .min_scrolled_height(130.0)
                        .max_height(130.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            egui::Grid::new("env-comp-sel-grid").num_columns(COMP_COL_W.len() + 1).spacing(vec2(COMP_GAP, 2.0)).striped(true).show(ui, |ui| {
                                for (i, c) in d.components.iter().enumerate() {
                                    let meta = flowdraft::data_prep::find_catalog_component(&c.id);
                                    let name = meta.map(|m| m.name.clone()).unwrap_or_else(|| c.name.clone());
                                    // R25: names left-aligned like the library list
                                    ui.allocate_ui_with_layout(vec2(COMP_COL_W[0], 16.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                        ui.set_width(COMP_COL_W[0]);
                                        let lbl = ui.add(egui::Label::new(RichText::new(name).small()).truncate());
                                        if let Some(m) = meta {
                                            lbl.on_hover_text(comp_name_hover(m));
                                        }
                                    });
                                    comp_table_cells(ui, meta, &uctx, &p_unit);
                                    ui.horizontal(|ui| {
                                        if ui.add_enabled(i > 0, egui::Button::new("↑").small()).on_hover_text("Move up").clicked() {
                                            move_dir = Some((i, -1));
                                        }
                                        if ui.add_enabled(i + 1 < len, egui::Button::new("↓").small()).on_hover_text("Move down").clicked() {
                                            move_dir = Some((i, 1));
                                        }
                                        if ui.small_button("×").on_hover_text("Remove component").clicked() {
                                            rem = Some(i);
                                        }
                                    });
                                    ui.end_row();
                                }
                            });
                        });
                    if let Some(i) = rem {
                        d.components.remove(i);
                    } else if let Some((i, dir)) = move_dir {
                        let j = (i as isize + dir) as usize;
                        d.components.swap(i, j);
                    }
                }
                EnvTab::BinaryInteractions => {
                    ui.horizontal(|ui| {
                        ui.label("A:");
                        ui.add(egui::TextEdit::singleline(&mut d.kij_a).desired_width(80.0));
                        ui.label("B:");
                        ui.add(egui::TextEdit::singleline(&mut d.kij_b).desired_width(80.0));
                        ui.label("kij:");
                        ui.add(egui::TextEdit::singleline(&mut d.kij_val).desired_width(60.0));
                        if ui.button("Add").clicked() {
                            if let Ok(v) = d.kij_val.trim().parse::<f64>() {
                                if !d.kij_a.trim().is_empty() && !d.kij_b.trim().is_empty() {
                                    d.env.binary_interactions.push(contract::BinaryInteraction {
                                        a: d.kij_a.trim().to_string(),
                                        b: d.kij_b.trim().to_string(),
                                        kij: v,
                                        source: "user".into(),
                                    });
                                }
                            }
                        }
                        if ui.button("Reset").clicked() {
                            d.env.binary_interactions.clear();
                        }
                        if ui.button("Import CSV…").clicked() {
                            if let Some(path) = rfd::FileDialog::new().add_filter("CSV", &["csv"]).pick_file() {
                                if let Ok(txt) = std::fs::read_to_string(&path) {
                                    for line in txt.lines().skip(1) {
                                        let cols: Vec<&str> = line.split(',').map(str::trim).collect();
                                        if cols.len() >= 3 {
                                            if let Ok(v) = cols[2].parse::<f64>() {
                                                d.env.binary_interactions.push(contract::BinaryInteraction {
                                                    a: cols[0].into(),
                                                    b: cols[1].into(),
                                                    kij: v,
                                                    source: cols.get(3).copied().unwrap_or("csv").into(),
                                                });
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    });
                    let mut rem = None;
                    egui::ScrollArea::vertical().id_salt("env-kij-scroll").max_height(130.0).show(ui, |ui| {
                        egui::Grid::new("env-kij-grid").num_columns(5).spacing(vec2(8.0, 4.0)).show(ui, |ui| {
                            ui.label(RichText::new("Comp A").strong());
                            ui.label(RichText::new("Comp B").strong());
                            ui.label(RichText::new("kij").strong());
                            ui.label(RichText::new("Source").strong());
                            ui.label("");
                            ui.end_row();
                            for (i, row) in d.env.binary_interactions.iter_mut().enumerate() {
                                ui.label(&row.a);
                                ui.label(&row.b);
                                ui.add(egui::DragValue::new(&mut row.kij).speed(0.001));
                                ui.label(&row.source);
                                if ui.small_button("x").clicked() {
                                    rem = Some(i);
                                }
                                ui.end_row();
                            }
                        });
                    });
                    if let Some(i) = rem {
                        d.env.binary_interactions.remove(i);
                    }
                }
                EnvTab::Options => {
                    egui::Grid::new("environment-opt-grid").num_columns(2).spacing(vec2(8.0, 6.0)).show(ui, |ui| {
                        ui.label("Phase tolerance (%)");
                        ui.add(egui::TextEdit::singleline(&mut d.phase_tolerance).desired_width(80.0));
                        ui.end_row();
                        ui.label("Freeze-out");
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut d.env.options.check_freeze_out, "Check, margin (K)");
                            ui.add_enabled(d.env.options.check_freeze_out, egui::TextEdit::singleline(&mut d.freeze_delta).desired_width(60.0));
                        });
                        ui.end_row();
                        ui.label("Emulsions");
                        ui.checkbox(&mut d.env.options.emulsion_enabled, "Allow a second liquid phase to be treated as an emulsion");
                        ui.end_row();
                    });
                }
                EnvTab::Notes => {
                    ui.add(egui::TextEdit::multiline(&mut d.env.notes).desired_rows(6).desired_width(540.0));
                }
                EnvTab::Assay => assay_tab_ui(ui, &mut d, &feed_streams),
            }
            for cw in flowdraft::check::check_package_compatibility(&d.env.property_package, &d.components) {
                let col = match cw.severity {
                    flowdraft::check::Severity::Error => Color32::from_rgb(190, 40, 40),
                    flowdraft::check::Severity::Warning => Color32::from_rgb(181, 71, 8),
                };
                ui.label(RichText::new(format!("! {}", cw.message)).small().color(col));
            }
            if let Err(e) = &parsed {
                ui.label(RichText::new(e).color(Color32::from_rgb(190, 40, 40)));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                // the primary action: filled in the accent colour, wider than Cancel
                let ok = ui.add_enabled(parsed.is_ok(), egui::Button::new(RichText::new("OK").color(Color32::WHITE).strong()).fill(ACCENT).min_size(vec2(72.0, 24.0)));
                remember(ui.ctx(), "environment-ok", ok.rect);
                if ok.clicked() {
                    apply = true;
                }
                if ui.add(egui::Button::new("Cancel").min_size(vec2(72.0, 24.0))).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    cancel = true;
                }
            });
        });
        if apply {
            if let Ok(e) = d.parsed() {
                if e != self.editor.doc.environment || d.unit_set != self.editor.doc.unit_set {
                    self.editor.set_environment(e, d.unit_set);
                }
                if d.components != self.editor.doc.components {
                    self.editor.set_components(d.components.clone());
                }
                // R26: keep the assays, and fill the chosen feed with the cuts' mole fractions
                if !d.assays.is_empty() {
                    self.editor.checkpoint();
                    for a in &d.assays {
                        self.editor.doc.assays.retain(|x| x.name != a.name);
                        self.editor.doc.assays.push(a.clone());
                    }
                }
                if let (Some((pi, sid)), Some(Ok(cuts))) = (d.assay.feed, d.assay.preview.as_ref()) {
                    if cuts.iter().all(|c| d.components.iter().any(|k| k.id == c.id)) {
                        let back = self.editor.page_index();
                        self.editor.set_page(pi);
                        let fr: Vec<(String, f64)> = cuts.iter().map(|c| (c.id.clone(), c.mole_fraction)).collect();
                        self.editor.edit_stream(sid, "assay-feed", move |st| {
                            st.specs.composition.clear();
                            st.specs.component_flows.clear();
                            st.specs.basis = flowdraft::process::Basis::Mole;
                            for (id, x) in &fr {
                                st.specs.set_fraction(id, *x);
                            }
                        });
                        self.editor.set_page(back);
                    }
                }
                self.status = format!("Environment: {} ({} units).", self.editor.doc.environment.property_package, self.editor.doc.unit_set.as_str());
            }
        } else if !cancel {
            self.environment_dialog = Some(d);
        }
    }
}

/// R26: the Oil Assay tab - TBP curve and SG in, pseudo-components out (SimData method, see `flowdraft::assay`).
fn assay_tab_ui(ui: &mut Ui, d: &mut EnvironmentDraft, feeds: &[(usize, ItemId, String)]) {
    ui.horizontal(|ui| {
        let r1 = ui.selectable_label(!d.assay.by_props, "From distillation curve");
        let r2 = ui.selectable_label(d.assay.by_props, "By properties");
        remember(ui.ctx(), "pseudo-mode-curve", r1.rect);
        remember(ui.ctx(), "pseudo-mode-props", r2.rect);
        if r1.clicked() {
            d.assay.by_props = false;
        }
        if r2.clicked() {
            d.assay.by_props = true;
        }
        ui.add_space(16.0);
        ui.label("Tc / Pc");
        let r = egui::ComboBox::from_id_salt("pseudo-method").selected_text(d.assay.method.label()).width(110.0).show_ui(ui, |ui| {
            for m in flowdraft::assay::CritMethod::ALL {
                if ui.selectable_label(d.assay.method == m, m.label()).clicked() && d.assay.method != m {
                    d.assay.method = m;
                    d.assay.preview = None;
                }
            }
        });
        remember(ui.ctx(), "pseudo-method", r.response.rect);
    });
    ui.separator();
    if d.assay.by_props {
        pseudo_by_props_ui(ui, d);
        return;
    }
    let a = &mut d.assay;
    ui.label(RichText::new("Type the oil's TBP curve and specific gravity, cut it, and add the cuts as components. Each cut's NBP comes from the curve; MW (Riazi-Daubert), Tc and Pc (the method above), \u{3c9} (Kesler-Lee), Rackett Z and ideal-gas Cp (Kesler-Lee) come from the SimData correlations. A D86 curve is converted to TBP point by point first.").small().color(CAPTION));
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label("Name");
        let r = ui.add(egui::TextEdit::singleline(&mut a.name).desired_width(110.0));
        remember(ui.ctx(), "assay-name", r.rect);
        ui.label("SG (60/60 \u{b0}F)");
        let r = ui.add(egui::TextEdit::singleline(&mut a.sg).desired_width(60.0).hint_text("0.85"));
        remember(ui.ctx(), "assay-sg", r.rect);
        ui.label("Cuts");
        let r = ui.add(egui::TextEdit::singleline(&mut a.cuts).desired_width(40.0));
        remember(ui.ctx(), "assay-cuts", r.rect);
        ui.label("Curve");
        let r = egui::ComboBox::from_id_salt("assay-curve-type").selected_text(if a.d86 { "ASTM D86" } else { "TBP" }).width(90.0).show_ui(ui, |ui| {
            for (on, label) in [(false, "TBP"), (true, "ASTM D86")] {
                if ui.selectable_label(a.d86 == on, label).clicked() && a.d86 != on {
                    a.d86 = on;
                    a.preview = None;
                    if on {
                        // the volume points the D86 conversion has, plus the TBP end point
                        let mut rows: Vec<(String, String)> = flowdraft::assay::d86_points().map(|p| p.iter().map(|q| (format!("{}", q.vol_percent), String::new())).collect()).unwrap_or_default();
                        rows.push(("100".into(), String::new()));
                        a.rows = rows;
                    } else {
                        *a = AssayDraft { name: a.name.clone(), sg: a.sg.clone(), cuts: a.cuts.clone(), feed: a.feed, method: a.method, ..AssayDraft::default() };
                    }
                }
            }
        });
        remember(ui.ctx(), "assay-curve-type", r.response.rect);
    });
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(190.0);
            egui::Grid::new("assay-curve").num_columns(2).spacing(vec2(6.0, 3.0)).show(ui, |ui| {
                ui.label(RichText::new("Vol % distilled").small().strong());
                ui.label(RichText::new(if a.d86 { "D86 \u{b0}C" } else { "TBP \u{b0}C" }).small().strong());
                if a.d86 {
                    ui.label(RichText::new("TBP \u{b0}C").small().strong());
                }
                ui.end_row();
                let d86 = a.d86;
                // a column (or two) pasted from a spreadsheet fills down from the focused cell
                let cells: Vec<(Id, usize, usize)> = (0..a.rows.len()).flat_map(|i| [(Id::new(("assay-v", i)), i, 0), (Id::new(("assay-t", i)), i, 1)]).collect();
                if let Some((r0, c0, block)) = take_block_paste(ui.ctx(), &cells) {
                    for (k, line) in block.iter().enumerate() {
                        let ri = r0 + k;
                        if ri >= a.rows.len() {
                            if d86 {
                                break; // the D86 points are fixed
                            }
                            a.rows.push((String::new(), String::new()));
                        }
                        for (j, val) in line.iter().enumerate() {
                            match c0 + j {
                                0 if !d86 => a.rows[ri].0 = val.clone(),
                                1 => a.rows[ri].1 = val.clone(),
                                _ => {}
                            }
                        }
                    }
                    a.preview = None;
                }
                for (i, (v, t)) in a.rows.iter_mut().enumerate() {
                    if d86 {
                        // fixed points of the conversion
                        ui.label(v.as_str());
                    } else {
                        ui.add(egui::TextEdit::singleline(v).id(Id::new(("assay-v", i))).desired_width(70.0));
                    }
                    let r = ui.add(egui::TextEdit::singleline(t).id(Id::new(("assay-t", i))).desired_width(70.0).hint_text(if d86 && v.trim() == "100" { "end pt" } else { "" }));
                    remember(ui.ctx(), &format!("assay-t-{i}"), r.rect);
                    if d86 {
                        // the converted TBP, or why it cannot be converted
                        let shown = match (v.trim().parse::<f64>(), t.trim().parse::<f64>()) {
                            (Ok(vol), Ok(tc)) if vol < 100.0 => match flowdraft::units::convert(tc, "\u{b0}C", "K").and_then(|tk| flowdraft::assay::d86_to_tbp_k(vol, tk)).and_then(|k| flowdraft::units::convert(k, "K", "\u{b0}C")) {
                                Ok(x) => RichText::new(format!("{x:.1}")).small(),
                                Err(_) => RichText::new("out of range").small().color(Color32::from_rgb(190, 40, 40)),
                            },
                            (Ok(_), Ok(tc)) => RichText::new(format!("{tc:.1}")).small().color(CAPTION),
                            _ => RichText::new("").small(),
                        };
                        let r = ui.label(shown);
                        remember(ui.ctx(), &format!("assay-tbp-{i}"), r.rect);
                    }
                    ui.end_row();
                }
            });
            ui.add_visible_ui(!a.d86, |ui| ui.horizontal(|ui| {
                if ui.small_button("+ row").clicked() {
                    a.rows.push((String::new(), String::new()));
                }
                if a.rows.len() > 2 && ui.small_button("\u{2212} row").clicked() {
                    a.rows.pop();
                }
            }));
        });
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                let b = ui.button("Cut into pseudo-components");
                remember(ui.ctx(), "assay-cut", b.rect);
                if b.clicked() {
                    a.preview = Some(a.assay().and_then(|asy| flowdraft::assay::cut(&asy, flowdraft::data_prep::load_component_catalog())));
                }
            });
            match &a.preview {
                None => {
                    ui.label(RichText::new("No cuts yet.").small().color(CAPTION));
                }
                Some(Err(e)) => {
                    ui.label(RichText::new(e).color(Color32::from_rgb(190, 40, 40)));
                }
                Some(Ok(cuts)) => {
                    egui::ScrollArea::vertical().id_salt("assay-cuts-scroll").max_height(230.0).show(ui, |ui| {
                        egui::Grid::new("assay-cuts").num_columns(8).striped(true).spacing(vec2(8.0, 2.0)).show(ui, |ui| {
                            for h in ["Cut", "Vol %", "NBP \u{b0}C", "MW", "Tc K", "\u{3c9}", "Mole frac.", "Proxy"] {
                                ui.label(RichText::new(h).small().strong());
                            }
                            ui.end_row();
                            for c in cuts {
                                let nbp = flowdraft::units::convert(c.tb, "K", "\u{b0}C").unwrap_or(f64::NAN);
                                ui.label(RichText::new(&c.id).small());
                                ui.label(RichText::new(format!("{:.0}-{:.0}", c.vol_from, c.vol_to)).small());
                                ui.label(RichText::new(format!("{nbp:.1}")).small());
                                ui.label(RichText::new(format!("{:.1}", c.mw)).small());
                                ui.label(RichText::new(format!("{:.1}", c.tc)).small());
                                ui.label(RichText::new(format!("{:.3}", c.omega)).small());
                                ui.label(RichText::new(format!("{:.4}", c.mole_fraction)).small());
                                ui.label(RichText::new(&c.proxy).small().color(CAPTION));
                                ui.end_row();
                            }
                        });
                    });
                }
            }
        });
    });
    if let Some(Ok(cuts)) = d.assay.preview.clone() {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let b = ui.button("Add cuts to components");
            remember(ui.ctx(), "assay-add", b.rect);
            if b.clicked() {
                if let Ok(asy) = d.assay.assay() {
                    let name = asy.name.clone();
                    d.components.retain(|c| c.pseudo.as_ref().is_none_or(|p| p.assay != name));
                    d.components.extend(cuts.iter().map(|c| c.component(&name)));
                    d.assays.retain(|x| x.name != name);
                    d.assays.push(asy);
                }
            }
            let added = cuts.iter().all(|c| d.components.iter().any(|k| k.id == c.id));
            if added {
                ui.label(RichText::new(format!("{} cuts in the component list", cuts.len())).small().color(Color32::from_rgb(24, 128, 56)));
            }
        });
        ui.horizontal(|ui| {
            ui.label("Fill feed composition on OK:");
            let shown = d.assay.feed.and_then(|(_, id)| feeds.iter().find(|f| f.1 == id)).map(|f| f.2.clone()).unwrap_or_else(|| "(none)".into());
            let r = egui::ComboBox::from_id_salt("assay-feed").selected_text(shown).width(200.0).show_ui(ui, |ui| {
                if ui.selectable_label(d.assay.feed.is_none(), "(none)").clicked() {
                    d.assay.feed = None;
                }
                for (pi, id, name) in feeds {
                    if ui.selectable_label(d.assay.feed.is_some_and(|f| f.1 == *id), name).clicked() {
                        d.assay.feed = Some((*pi, *id));
                    }
                }
            });
            remember(ui.ctx(), "assay-feed", r.response.rect);
        });
    }
}

/// R26: pseudo-components typed by their properties; any two of NBP, SG, MW are enough.
fn pseudo_by_props_ui(ui: &mut Ui, d: &mut EnvironmentDraft) {
    let a = &mut d.assay;
    ui.label(RichText::new("Give each pseudo-component at least two of NBP, SG and MW; type more (Tc, Pc, \u{3c9}) if you know them. Estimate others fills the blanks from the SimData correlations (Riazi-Daubert MW, Tc and Pc by the method above, Kesler-Lee \u{3c9}; Rackett Z and ideal-gas Cp are added on Add); estimated values are shown in grey and are replaced on the next estimate.").small().color(CAPTION));
    ui.horizontal(|ui| {
        ui.label("How many pseudo-components");
        let r = ui.add(egui::TextEdit::singleline(&mut a.manual_count).desired_width(40.0));
        remember(ui.ctx(), "pseudo-count", r.rect);
        if let Ok(n) = a.manual_count.trim().parse::<usize>() {
            let n = n.clamp(1, 50);
            a.manual.resize(n, ManualPseudo::default());
        }
    });
    egui::ScrollArea::vertical().id_salt("pseudo-props-scroll").max_height(300.0).show(ui, |ui| {
        egui::Grid::new("pseudo-props").num_columns(7).spacing(vec2(6.0, 3.0)).show(ui, |ui| {
            ui.label(RichText::new("Name").small().strong());
            for (n, u) in MANUAL_FIELDS {
                ui.label(RichText::new(if u.is_empty() { n.to_string() } else { format!("{n} {u}") }).small().strong());
            }
            ui.end_row();
            // a block pasted from a spreadsheet (one column or several) fills down / right; more rows add pseudo-components
            let cells: Vec<(Id, usize, usize)> = (0..a.manual.len()).flat_map(|ri| (0..7).map(move |c| (Id::new(("pseudo-cell", ri, c)), ri, c))).collect();
            if let Some((r0, c0, block)) = take_block_paste(ui.ctx(), &cells) {
                let need = (r0 + block.len()).min(50);
                if need > a.manual.len() {
                    a.manual.resize(need, ManualPseudo::default());
                    a.manual_count = need.to_string();
                }
                for (k, line) in block.iter().enumerate().take(need - r0) {
                    let m = &mut a.manual[r0 + k];
                    for (j, val) in line.iter().enumerate() {
                        match c0 + j {
                            0 => m.name = val.clone(),
                            c @ 1..=6 => {
                                m.f[c - 1] = val.clone();
                                m.est[c - 1] = false;
                            }
                            _ => {}
                        }
                    }
                }
            }
            for (ri, m) in a.manual.iter_mut().enumerate() {
                let r = ui.add_sized([96.0, 20.0], egui::TextEdit::singleline(&mut m.name).id(Id::new(("pseudo-cell", ri, 0))).hint_text(format!("NBP{}", ri + 1)));
                remember(ui.ctx(), &format!("pseudo-{ri}-name"), r.rect);
                for i in 0..6 {
                    let mut te = egui::TextEdit::singleline(&mut m.f[i]).id(Id::new(("pseudo-cell", ri, i + 1))).desired_width(74.0);
                    if m.est[i] {
                        te = te.text_color(Color32::from_gray(140));
                    }
                    let r = ui.add_sized([74.0, 20.0], te);
                    remember(ui.ctx(), &format!("pseudo-{ri}-f{i}"), r.rect);
                    if r.changed() {
                        m.est[i] = false;
                    }
                }
                ui.end_row();
            }
        });
    });
    ui.horizontal(|ui| {
        let b = ui.button("Estimate others");
        remember(ui.ctx(), "pseudo-estimate", b.rect);
        if b.clicked() {
            let mut errs = Vec::new();
            for (i, m) in a.manual.iter_mut().enumerate() {
                if let Err(e) = m.estimate_blanks(a.method) {
                    errs.push(format!("{}: {e}", m.label(i)));
                }
            }
            a.manual_msg = Some(if errs.is_empty() { Ok(format!("{} pseudo-components complete", a.manual.len())) } else { Err(errs.join("; ")) });
        }
        let b = ui.button("Add to components");
        remember(ui.ctx(), "pseudo-add", b.rect);
        if b.clicked() {
            let built: Result<Vec<_>, String> = a.manual.iter().enumerate().map(|(i, m)| m.component(i, a.method)).collect();
            match built {
                Ok(comps) => {
                    let n = comps.len();
                    for c in comps {
                        d.components.retain(|k| k.id != c.id);
                        d.components.push(c);
                    }
                    a.manual_msg = Some(Ok(format!("{n} pseudo-components in the component list")));
                }
                Err(e) => a.manual_msg = Some(Err(e)),
            }
        }
    });
    match &a.manual_msg {
        Some(Ok(t)) => {
            ui.label(RichText::new(t).small().color(Color32::from_rgb(24, 128, 56)));
        }
        Some(Err(e)) => {
            ui.label(RichText::new(e).small().color(Color32::from_rgb(190, 40, 40)));
        }
        None => {}
    }
}

/// Smallest Project Viewer window height: title, navigation row, tab bar, a table header and six rows (R24-F).
const PV_MIN_H: f32 = 28.0 + 26.0 + 28.0 + 20.0 + 6.0 * 20.0 + 16.0;

/// R24-E: a filter box above a Project Viewer tree; returns the lower-case filter text.
fn pv_tree_filter_box(ui: &mut Ui, key: &str) -> String {
    let id = Id::new(key);
    let mut text: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut text).hint_text("Filter streams and blocks").desired_width(ui.available_width() - 24.0));
        remember(ui.ctx(), key, r.rect);
        if !text.is_empty() && ui.small_button("✕").on_hover_text("Clear the filter").clicked() {
            text.clear();
        }
    });
    ui.data_mut(|d| d.insert_temp(id, text.clone()));
    text.trim().to_lowercase()
}

/// Find a block tag or stream name mentioned in a solver message and build its object path (`Page-1 › K-101`).
fn find_object_path(doc: &flowdraft::model::Document, text: &str) -> Option<(usize, ItemId, String)> {
    for (pi, page) in doc.pages.iter().enumerate() {
        for s in &page.shapes {
            if s.unit_op.is_some() {
                let tag = s.tag();
                if !tag.is_empty() && text.contains(&tag) {
                    return Some((pi, s.id, format!("{} › {tag}", page.name)));
                }
            }
        }
        for c in &page.connectors {
            if let Some(st) = &c.stream {
                if !st.name.is_empty()
                    && (text.contains(&format!("Stream {}", st.name))
                        || text.contains(&format!("stream {}", st.name))
                        || text.contains(&st.name))
                {
                    return Some((pi, c.id, format!("{} › Stream {}", page.name, st.name)));
                }
            }
        }
    }
    None
}

/// Find a block tag or stream name mentioned in a solver message so "Go to" can select it.
#[allow(dead_code)]
fn find_object_in_text(doc: &flowdraft::model::Document, text: &str) -> Option<(usize, ItemId)> {
    find_object_path(doc, text).map(|(pi, id, _)| (pi, id))
}

/// What is wrong with a RiSol command's launcher, when it cannot be found (None = fine, or not a RiSol command).
fn launcher_problem(command: &str) -> Option<String> {
    if solver_run::engine_kind(command) != EngineKind::RiSol {
        return None;
    }
    let mut args = solver_run::split_command(command);
    solver_run::resolve_launcher(&mut args);
    let program = args.first()?.clone();
    if std::path::Path::new(&program).is_file() {
        None
    } else {
        Some(format!("RiSol's launcher was not found: {program}. It is engine\\bin\\risol.cmd next to the app folder; set the full path in the command, or the RISOL_LAUNCHER environment variable."))
    }
}

/// Change the column settings of a shape (nothing happens for a shape without them).
fn set_column(sh: &mut Shape, f: impl FnOnce(&mut ColumnSettings)) {
    if let Some(c) = sh.unit_op.as_mut().and_then(|o| o.column.as_mut()) {
        f(c);
    }
}

fn quantity_of<'a>(c: &'a mut ColumnSettings, key: &str) -> &'a mut Quantity {
    if key == "col-ptop" {
        &mut c.condenser_pressure
    } else {
        &mut c.stage_drop
    }
}

fn get_quantity(st: &Stream, tag: &str) -> Option<Quantity> {
    match tag {
        "T" => st.specs.temperature.clone(),
        "P" => st.specs.pressure.clone(),
        "molar" => st.specs.molar_flow.clone(),
        "mass" => st.specs.mass_flow.clone(),
        "vol" => st.specs.std_liquid_vol_flow.clone(),
        "H" => st.specs.enthalpy.clone(),
        _ => st.specs.entropy.clone(),
    }
}

fn set_quantity(st: &mut Stream, tag: &str, q: Option<Quantity>) {
    match tag {
        "T" => st.specs.temperature = q,
        "P" => st.specs.pressure = q,
        "molar" => st.specs.molar_flow = q,
        "mass" => st.specs.mass_flow = q,
        "vol" => st.specs.std_liquid_vol_flow = q,
        "H" => st.specs.enthalpy = q,
        _ => st.specs.entropy = q,
    }
}

#[allow(dead_code)]
fn _unused() -> (Color32, f32) {
    (ACCENT, HAIRLINE.r() as f32)
}

pub(super) struct StreamAnalysisState {
    pub stream_id: ItemId,
    pub stream_name: String,
    pub tab: u8,
    pub running: bool,
    pub data: Option<serde_json::Value>,
    pub error: Option<String>,
    pub rx: Option<std::sync::mpsc::Receiver<Result<serde_json::Value, String>>>,
}

impl StreamAnalysisState {
    pub fn new(stream_id: ItemId, stream_name: String) -> Self {
        Self { stream_id, stream_name, tab: 0, running: false, data: None, error: None, rx: None }
    }
}

fn build_analysis_plot_series(data: &serde_json::Value, tab: u8) -> Vec<(&'static str, Color32, Vec<(f64, f64)>)> {
    let mut out = Vec::new();
    match tab {
        1 => {
            if let Some(arr) = data.pointer("/phase_envelope/bubble").and_then(|x| x.as_array()) {
                let pts: Vec<(f64, f64)> = arr.iter().filter_map(|p| Some((p.get("T")?.as_f64()?, p.get("P")?.as_f64()? / 1e5))).collect();
                out.push(("Bubble curve", Color32::from_rgb(29, 79, 145), pts));
            }
            if let Some(arr) = data.pointer("/phase_envelope/dew").and_then(|x| x.as_array()) {
                let pts: Vec<(f64, f64)> = arr.iter().filter_map(|p| Some((p.get("T")?.as_f64()?, p.get("P")?.as_f64()? / 1e5))).collect();
                out.push(("Dew curve", Color32::from_rgb(180, 35, 24), pts));
            }
            if data.pointer("/phase_envelope/hydrate_curve/status").and_then(|x| x.as_str()) == Some("computed") {
                if let Some(arr) = data.pointer("/phase_envelope/hydrate_curve/points").and_then(|x| x.as_array()) {
                    let pts: Vec<(f64, f64)> = arr.iter().filter_map(|p| Some((p.get("T")?.as_f64()?, p.get("P")?.as_f64()? / 1e5))).collect();
                    if !pts.is_empty() {
                        out.push(("Hydrate curve", Color32::from_rgb(13, 148, 136), pts));
                    }
                }
            }
        }
        2 => {
            if let Some(arr) = data.pointer("/flash_curve/points").and_then(|x| x.as_array()) {
                let pts: Vec<(f64, f64)> = arr.iter().filter_map(|p| Some((p.get("T")?.as_f64()?, p.get("VF")?.as_f64()?))).collect();
                out.push(("Vapour fraction", Color32::from_rgb(29, 79, 145), pts));
            }
        }
        _ => {
            if let Some(arr) = data.pointer("/transport_vs_t/points").and_then(|x| x.as_array()) {
                let rho_l: Vec<(f64, f64)> = arr.iter().filter_map(|p| Some((p.get("T")?.as_f64()?, p.get("density_liquid")?.as_f64()?))).collect();
                let rho_v: Vec<(f64, f64)> = arr.iter().filter_map(|p| Some((p.get("T")?.as_f64()?, p.get("density_vapour")?.as_f64()?))).collect();
                let mu_l: Vec<(f64, f64)> = arr.iter().filter_map(|p| Some((p.get("T")?.as_f64()?, p.get("viscosity_liquid")?.as_f64()? * 1e3))).collect();
                if !rho_l.is_empty() {
                    out.push(("Liquid density (kg/m3)", Color32::from_rgb(29, 79, 145), rho_l));
                }
                if !rho_v.is_empty() {
                    out.push(("Vapour density (kg/m3)", Color32::from_rgb(27, 138, 90), rho_v));
                }
                if !mu_l.is_empty() {
                    out.push(("Liquid viscosity (mPa·s)", Color32::from_rgb(180, 35, 24), mu_l));
                }
            }
        }
    }
    out
}

fn paint_xy_plot(ui: &mut Ui, series: &[(&'static str, Color32, Vec<(f64, f64)>)], x_label: &str, y_label: &str) {
    let (resp, painter) = ui.allocate_painter(vec2(520.0, 230.0), egui::Sense::hover());
    let rect = resp.rect;
    painter.rect_filled(rect, 3.0, Color32::WHITE);
    painter.rect_stroke(rect, 3.0, egui::Stroke::new(1.0, HAIRLINE), egui::StrokeKind::Inside);
    let plot = rect.shrink2(vec2(48.0, 24.0));
    let mut all_x = Vec::new();
    let mut all_y = Vec::new();
    for (_, _, pts) in series {
        for &(x, y) in pts {
            if x.is_finite() && y.is_finite() {
                all_x.push(x);
                all_y.push(y);
            }
        }
    }
    if all_x.is_empty() {
        painter.text(plot.center(), egui::Align2::CENTER_CENTER, "No points in range", egui::FontId::proportional(12.0), CAPTION);
        return;
    }
    let xmin = all_x.iter().copied().fold(f64::INFINITY, f64::min);
    let xmax = all_x.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let ymin = all_y.iter().copied().fold(f64::INFINITY, f64::min);
    let ymax = all_y.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let dx = (xmax - xmin).max(1e-6);
    let dy = (ymax - ymin).max(1e-6);

    for k in 0..=4 {
        let f = k as f32 / 4.0;
        let y = plot.bottom() - f * plot.height();
        painter.line_segment([egui::pos2(plot.left(), y), egui::pos2(plot.right(), y)], egui::Stroke::new(0.6, Color32::from_gray(230)));
        let v = ymin + f as f64 * dy;
        painter.text(egui::pos2(plot.left() - 4.0, y), egui::Align2::RIGHT_CENTER, format!("{v:.3}"), egui::FontId::proportional(10.0), CAPTION);
        let x = plot.left() + f * plot.width();
        painter.line_segment([egui::pos2(x, plot.top()), egui::pos2(x, plot.bottom())], egui::Stroke::new(0.6, Color32::from_gray(230)));
        let xv = xmin + f as f64 * dx;
        painter.text(egui::pos2(x, plot.bottom() + 4.0), egui::Align2::CENTER_TOP, format!("{xv:.4}"), egui::FontId::proportional(10.0), CAPTION);
    }
    painter.text(egui::pos2(plot.center().x, rect.bottom() - 4.0), egui::Align2::CENTER_BOTTOM, x_label, egui::FontId::proportional(10.5), CAPTION);
    painter.text(egui::pos2(rect.left() + 6.0, plot.top() - 8.0), egui::Align2::LEFT_BOTTOM, y_label, egui::FontId::proportional(10.5), CAPTION);

    for (_, col, pts) in series {
        let mapped: Vec<egui::Pos2> = pts
            .iter()
            .map(|&(x, y)| egui::pos2(plot.left() + ((x - xmin) / dx) as f32 * plot.width(), plot.bottom() - ((y - ymin) / dy) as f32 * plot.height()))
            .collect();
        if mapped.len() >= 2 {
            painter.add(egui::Shape::line(mapped.clone(), egui::Stroke::new(1.8, *col)));
        }
        for p in mapped {
            painter.circle_filled(p, 2.5, *col);
        }
    }
}

fn analysis_series_to_csv(series: &[(&'static str, Color32, Vec<(f64, f64)>)], x_label: &str) -> String {
    let mut out = format!("series,{x_label},value\n");
    for (name, _, pts) in series {
        for &(x, y) in pts {
            out.push_str(&format!("\"{name}\",{x},{y}\n"));
        }
    }
    out
}

fn export_xy_plot_png(path: &std::path::Path, series: &[(&'static str, Color32, Vec<(f64, f64)>)], x_label: &str, y_label: &str) -> Result<(), String> {
    use resvg::{tiny_skia, usvg};
    let (w, h, pad_l, pad_r, pad_t, pad_b) = (640.0_f64, 360.0_f64, 65.0_f64, 25.0_f64, 30.0_f64, 45.0_f64);
    let pw = w - pad_l - pad_r;
    let ph = h - pad_t - pad_b;
    let mut all_x = Vec::new();
    let mut all_y = Vec::new();
    for (_, _, pts) in series {
        for &(x, y) in pts {
            if x.is_finite() && y.is_finite() {
                all_x.push(x);
                all_y.push(y);
            }
        }
    }
    let xmin = all_x.iter().copied().fold(0.0_f64, f64::min);
    let xmax = all_x.iter().copied().fold(1.0_f64, f64::max);
    let ymin = all_y.iter().copied().fold(0.0_f64, f64::min);
    let ymax = all_y.iter().copied().fold(1.0_f64, f64::max);
    let dx = (xmax - xmin).max(1e-6);
    let dy = (ymax - ymin).max(1e-6);
    let mut svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">"#);
    svg.push_str(&format!(r#"<rect width="{w}" height="{h}" fill="white"/>"#));
    svg.push_str(&format!(r##"<rect x="{pad_l}" y="{pad_t}" width="{pw}" height="{ph}" fill="none" stroke="#CCCCCC"/>"##));
    for (name, col, pts) in series {
        if pts.len() < 2 {
            continue;
        }
        let hex = format!("#{:02X}{:02X}{:02X}", col.r(), col.g(), col.b());
        let coords: String = pts
            .iter()
            .map(|&(x, y)| format!("{:.2},{:.2}", pad_l + ((x - xmin) / dx) * pw, pad_t + ph - ((y - ymin) / dy) * ph))
            .collect::<Vec<_>>()
            .join(" ");
        svg.push_str(&format!(r#"<polyline fill="none" stroke="{hex}" stroke-width="2" points="{coords}"/>"#));
        let _ = name;
    }
    svg.push_str(&format!(r##"<text x="{tx}" y="{ty}" font-size="12" text-anchor="middle" fill="#333">{x_label}</text>"##, tx = pad_l + pw * 0.5, ty = h - 10.0));
    svg.push_str(&format!(r##"<text x="{pad_l}" y="18" font-size="12" fill="#333">{y_label}</text>"##));
    svg.push_str("</svg>");
    let mut opt = usvg::Options::default();
    opt.fontdb_mut().load_system_fonts();
    let tree = usvg::Tree::from_str(&svg, &opt).map_err(|e| format!("Plot SVG error: {e}"))?;
    let mut pixmap = tiny_skia::Pixmap::new(w as u32, h as u32).ok_or("Pixmap alloc failed")?;
    pixmap.fill(tiny_skia::Color::WHITE);
    resvg::render(&tree, tiny_skia::Transform::default(), &mut pixmap.as_mut());
    pixmap.save_png(path).map_err(|e| format!("Could not write {}: {e}", path.display()))
}

// ----------------------------------------------------------------------
// R20 Scenario Batch Runner & Constrained SLSQP Optimiser
// ----------------------------------------------------------------------

pub(super) struct ScenarioState {
    pub mode: u8, // 0 = 2D Grid / Sweeps, 1 = Row Table
    pub sweep_a_path: String,
    pub sweep_a_vals: String,
    pub sweep_b_path: String,
    pub sweep_b_vals: String,
    pub row_table_text: String,
    pub outputs: String,
    pub warm_start: bool,
    pub running: bool,
    pub result: Option<serde_json::Value>,
    pub error: Option<String>,
    pub rx: Option<std::sync::mpsc::Receiver<Result<serde_json::Value, String>>>,
}

impl Default for ScenarioState {
    fn default() -> Self {
        Self {
            mode: 0,
            sweep_a_path: "".into(),
            sweep_a_vals: "".into(),
            sweep_b_path: "".into(),
            sweep_b_vals: "".into(),
            row_table_text: "stream:1.T,block:E-101.outlet_temperature\n300,350\n320,360".into(),
            outputs: "".into(),
            warm_start: true,
            running: false,
            result: None,
            error: None,
            rx: None,
        }
    }
}

pub(super) struct OptimiserVar {
    pub path: String,
    pub lower: String,
    pub upper: String,
    pub initial: String,
    pub hold: bool,
}

pub(super) struct OptimiserConstraint {
    pub path: String,
    pub kind: String, // "ineq_min" | "ineq_max" | "eq"
    pub target: String,
}

pub(super) struct OptimiserState {
    pub obj_path: String,
    pub sense: String, // "minimize" | "maximize"
    pub vars: Vec<OptimiserVar>,
    pub constraints: Vec<OptimiserConstraint>,
    pub max_iterations: String,
    pub tolerance: String,
    pub running: bool,
    pub result: Option<serde_json::Value>,
    pub error: Option<String>,
    pub rx: Option<std::sync::mpsc::Receiver<Result<serde_json::Value, String>>>,
}

impl Default for OptimiserState {
    fn default() -> Self {
        Self {
            obj_path: "".into(),
            sense: "minimize".into(),
            vars: Vec::new(),
            constraints: Vec::new(),
            max_iterations: "25".into(),
            tolerance: "1e-4".into(),
            running: false,
            result: None,
            error: None,
            rx: None,
        }
    }
}

impl ScenarioState {
    /// A first sweep on the temperature of the first stream the person can set, values left for them to type.
    pub(super) fn from_catalog(cat: &[PathEntry]) -> Self {
        let mut st = Self::default();
        if let Some(e) = cat.iter().find(|e| e.is_stream && e.settable && e.path.ends_with(".T")) {
            st.sweep_a_path = e.path.clone();
        }
        st
    }
}

impl OptimiserState {
    /// Objective: the duty of the first block; one variable: the first block setting with a unit.
    pub(super) fn from_catalog(cat: &[PathEntry]) -> Self {
        let mut st = Self::default();
        if let Some(e) = cat.iter().find(|e| !e.is_stream && e.path.ends_with(".duty")) {
            st.obj_path = e.path.clone();
        }
        if let Some(e) = cat.iter().find(|e| !e.is_stream && e.settable && !e.unit.is_empty()) {
            st.vars.push(OptimiserVar { path: e.path.clone(), lower: "".into(), upper: "".into(), initial: "".into(), hold: false });
        }
        st
    }
}

/// One quantity the Scenarios and Optimiser dialogs can set or read: the path the engine takes, the stream or block it
/// belongs to, plain words for the Pick menu, and the unit values are typed in (the document's unit set).
#[derive(Clone, Debug)]
pub(super) struct PathEntry {
    pub path: String,
    pub group: String,
    pub label: String,
    pub unit: String,
    pub settable: bool,
    pub is_stream: bool,
}

/// The entry for `path`, if the document has one.
fn path_entry<'a>(cat: &'a [PathEntry], path: &str) -> Option<&'a PathEntry> {
    cat.iter().find(|e| e.path == path.trim())
}

/// "Stream 1 · Temperature (°C)", or the path itself when it is not one the document knows.
fn path_words(cat: &[PathEntry], path: &str) -> String {
    match path_entry(cat, path) {
        Some(e) if e.unit.is_empty() => format!("{} · {}", e.group, e.label),
        Some(e) => format!("{} · {} ({})", e.group, e.label, e.unit),
        None => path.trim().to_string(),
    }
}

fn path_unit(cat: &[PathEntry], path: &str) -> String {
    path_entry(cat, path).map(|e| e.unit.clone()).unwrap_or_default()
}

/// A typed number in `unit` as SI (what the engine takes); text that is not a plain number is returned unchanged.
fn typed_to_si(text: &str, unit: &str) -> Result<f64, String> {
    let t = text.trim();
    let v: f64 = t.parse().map_err(|_| format!("\"{t}\" is not a number"))?;
    if unit.is_empty() || unit == "-" {
        return Ok(v);
    }
    Ok(units::to_si(v, unit).unwrap_or(v))
}

/// An SI result in `unit` for display.
fn si_to_shown(si: f64, unit: &str) -> f64 {
    if unit.is_empty() || unit == "-" {
        si
    } else {
        units::from_si(si, unit).unwrap_or(si)
    }
}

/// The Pick menu: Streams or Blocks, then the stream or block, then the quantity. `settable_only` hides results.
fn path_pick_menu(ui: &mut Ui, cat: &[PathEntry], settable_only: bool, mut on_pick: impl FnMut(&str)) {
    ui.menu_button("Pick…", |ui| {
        let mut any = false;
        for (title, streams) in [("Streams", true), ("Blocks", false)] {
            let items: Vec<&PathEntry> = cat.iter().filter(|e| e.is_stream == streams && (!settable_only || e.settable)).collect();
            if items.is_empty() {
                continue;
            }
            any = true;
            ui.menu_button(title, |ui| {
                let mut groups: Vec<&str> = Vec::new();
                for e in &items {
                    if !groups.contains(&e.group.as_str()) {
                        groups.push(e.group.as_str());
                    }
                }
                for g in groups {
                    ui.menu_button(g, |ui| {
                        for e in items.iter().filter(|e| e.group == g) {
                            let txt = if e.unit.is_empty() { e.label.clone() } else { format!("{} ({})", e.label, e.unit) };
                            if ui.button(txt).clicked() {
                                on_pick(&e.path);
                                ui.close_menu();
                            }
                        }
                    });
                }
            });
        }
        if !any {
            ui.label("Name the streams and tag the blocks first.");
        }
    });
}

/// Words for an optimiser constraint kind.
fn constraint_words(kind: &str) -> &'static str {
    match kind {
        "ineq_min" => "≥ at least",
        "ineq_max" => "≤ at most",
        _ => "= equal to",
    }
}

// ----------------------------------------------------------------------
// R21 Reports & Project Options
// ----------------------------------------------------------------------

pub(super) struct ReportState {
    pub kind: flowdraft::reports::ReportKind,
}

impl Default for ReportState {
    fn default() -> Self {
        Self { kind: flowdraft::reports::ReportKind::Stream }
    }
}

pub(super) struct ProjectOptionsDraft {
    pub ref_t_k: String,
    pub ref_p_pa: String,
    pub sig_figs: String,
    pub phase_tolerance_pct: String,
    pub check_freeze_out: bool,
    pub header: flowdraft::reports::ReportHeader,
}

impl DiagramApp {
    /// Every stream and block quantity the Scenarios and Optimiser dialogs offer, in the document's units.
    pub(super) fn path_catalog(&self) -> Vec<PathEntry> {
        use flowdraft::unitset::{DisplayQuantity as DQ, UnitCtx};
        let doc = &self.editor.doc;
        let ctx = UnitCtx::new(doc.unit_set, &doc.custom_units);
        let mut out = Vec::new();
        let mut names: Vec<String> = doc
            .pages
            .iter()
            .flat_map(|p| p.connectors.iter())
            .filter_map(|c| c.stream.as_ref())
            .filter(|s| s.role == StreamRole::Material && !s.name.trim().is_empty())
            .map(|s| s.name.clone())
            .collect();
        names.sort_by_key(|n| (n.parse::<u64>().unwrap_or(u64::MAX), n.clone()));
        names.dedup();
        let props = [
            ("T", "Temperature", Some(DQ::Temperature)),
            ("P", "Pressure", Some(DQ::Pressure)),
            ("flow_molar", "Molar flow", Some(DQ::MolarFlow)),
            ("flow_mass", "Mass flow", Some(DQ::MassFlow)),
            ("vapour_fraction", "Vapour fraction", None),
        ];
        for n in &names {
            for (key, label, q) in props {
                out.push(PathEntry {
                    path: format!("stream:{n}.{key}"),
                    group: format!("Stream {n}"),
                    label: label.into(),
                    unit: q.map(|q| ctx.unit(q)).unwrap_or_default(),
                    settable: true,
                    is_stream: true,
                });
            }
            for c in &doc.components {
                let shown = if c.name.trim().is_empty() { c.id.clone() } else { c.name.clone() };
                out.push(PathEntry {
                    path: format!("stream:{n}.composition.{}", c.id),
                    group: format!("Stream {n}"),
                    label: format!("Mole fraction of {shown}"),
                    unit: String::new(),
                    settable: true,
                    is_stream: true,
                });
            }
        }
        let mut blocks: Vec<&Shape> = doc.pages.iter().flat_map(|p| p.shapes.iter()).filter(|s| s.unit_op.is_some() && !s.tag().trim().is_empty()).collect();
        blocks.sort_by_key(|s| s.tag().to_string());
        for b in blocks {
            let op = b.unit_op.as_ref().unwrap();
            let group = format!("{} ({})", b.tag(), op.kind.label());
            let mut has = |name: &str| op.params.iter().any(|p| p.label == name);
            for p in &op.params {
                if !p.value.trim().is_empty() && p.number().is_none() {
                    continue; // text settings (a reaction set name) are not swept
                }
                let unit = if p.unit == "-" { String::new() } else { p.unit.clone() };
                out.push(PathEntry {
                    path: format!("block:{}.{}", b.tag(), p.label),
                    group: group.clone(),
                    label: {
                        let w = flowdraft::check::spec_words(&p.label);
                        let mut c = w.chars();
                        c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or(w)
                    },
                    unit,
                    settable: !p.calculated,
                    is_stream: false,
                });
            }
            let kind_text = format!("{:?}", op.kind).to_lowercase();
            let shaft = ["pump", "compress", "expand", "turbine"].iter().any(|k| kind_text.contains(k));
            for (name, label, q, want) in [("duty", "Heat duty (result)", DQ::Duty, true), ("power", "Shaft power (result)", DQ::Power, shaft)] {
                if want && !has(name) {
                    out.push(PathEntry {
                        path: format!("block:{}.{name}", b.tag()),
                        group: group.clone(),
                        label: label.into(),
                        unit: ctx.unit(q),
                        settable: false,
                        is_stream: false,
                    });
                }
            }
        }
        out
    }

    /// "30, 40, 50" typed in the path's unit, as SI numbers for the engine ("303.15,313.15,323.15"). A value the person
    /// gave with its own unit ("5 bar(g)") goes as typed: the engine converts it.
    fn sweep_values_si(cat: &[PathEntry], path: &str, values: &str) -> String {
        let unit = path_unit(cat, path);
        values
            .split([',', ';'])
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(|v| typed_to_si(v, &unit).map(|x| format!("{x}")).unwrap_or_else(|_| v.to_string()))
            .collect::<Vec<_>>()
            .join(",")
    }

    pub(super) fn start_scenarios(&self, st: &mut ScenarioState) {
        let Some(launcher) = flowdraft::solver_run::find_launcher() else {
            st.error = Some("RiSol launcher not found.".into());
            return;
        };
        let model = match flowdraft::flowsheet::export_model(&self.editor.doc, None) {
            Ok(m) => m,
            Err(e) => {
                st.error = Some(e);
                return;
            }
        };
        let model_val = flowdraft::contract::model_to_value(&model);
        let pid = std::process::id();
        let tmp_m = std::env::temp_dir().join(format!("flowdraft-scen-m-{pid}.json"));
        let tmp_o = std::env::temp_dir().join(format!("flowdraft-scen-o-{pid}.json"));
        let tmp_c = std::env::temp_dir().join(format!("flowdraft-scen-c-{pid}.csv"));
        if let Err(e) = std::fs::write(&tmp_m, serde_json::to_string_pretty(&model_val).unwrap_or_default()) {
            st.error = Some(format!("Could not write temporary model: {e}"));
            return;
        }
        let cat = self.path_catalog();
        let mut args: Vec<String> = vec!["scenario".into(), tmp_m.to_string_lossy().into()];
        if st.mode == 0 {
            if !st.sweep_a_path.trim().is_empty() && !st.sweep_a_vals.trim().is_empty() {
                args.push("--sweep".into());
                args.push(format!("{}={}", st.sweep_a_path.trim(), Self::sweep_values_si(&cat, &st.sweep_a_path, &st.sweep_a_vals)));
            }
            if !st.sweep_b_path.trim().is_empty() && !st.sweep_b_vals.trim().is_empty() {
                args.push("--sweep".into());
                args.push(format!("{}={}", st.sweep_b_path.trim(), Self::sweep_values_si(&cat, &st.sweep_b_path, &st.sweep_b_vals)));
            }
            if st.sweep_a_vals.trim().is_empty() && st.sweep_b_vals.trim().is_empty() {
                st.error = Some("Type the values to try for Sweep 1 (for example 30, 40, 50).".into());
                let _ = std::fs::remove_file(&tmp_m);
                return;
            }
        } else {
            let _ = std::fs::write(&tmp_c, &st.row_table_text);
            args.push("--cases".into());
            args.push(tmp_c.to_string_lossy().into());
        }
        let mut outs: Vec<String> = st.outputs.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect();
        if outs.is_empty() {
            // the engine's own default names streams by internal id; name them as the drawing does
            outs = cat
                .iter()
                .filter(|e| if e.is_stream { [".T", ".P", ".flow_molar"].iter().any(|k| e.path.ends_with(k)) } else { e.path.ends_with(".duty") || e.path.ends_with(".power") })
                .map(|e| e.path.clone())
                .collect();
        }
        for out_p in outs {
            args.push("--output".into());
            args.push(out_p);
        }
        args.push("--json".into());
        args.push(tmp_o.to_string_lossy().into());

        let (tx, rx) = std::sync::mpsc::channel();
        st.running = true;
        st.error = None;
        st.rx = Some(rx);
        std::thread::spawn(move || {
            let out = std::process::Command::new(&launcher).args(&args).output();
            let res = match out {
                Ok(o) if o.status.success() => std::fs::read_to_string(&tmp_o)
                    .map_err(|e| format!("Could not read scenario output: {e}"))
                    .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).map_err(|e| format!("Invalid scenario JSON: {e}"))),
                Ok(o) => Err(format!("Scenario run failed ({}): {}", o.status, String::from_utf8_lossy(&o.stderr))),
                Err(e) => Err(format!("Could not launch RiSol: {e}")),
            };
            let _ = std::fs::remove_file(&tmp_m);
            let _ = std::fs::remove_file(&tmp_o);
            let _ = std::fs::remove_file(&tmp_c);
            let _ = tx.send(res);
        });
    }

    fn scenario_dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(mut st) = self.scenario_dialog.take() else { return };
        if let Some(rx) = &st.rx {
            if let Ok(res) = rx.try_recv() {
                st.running = false;
                st.rx = None;
                match res {
                    Ok(v) => st.result = Some(v),
                    Err(e) => st.error = Some(e),
                }
            }
        }
        if st.running {
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }
        let mut close = false;
        let mut run_now = false;
        let cat = self.path_catalog();
        egui::Modal::new(Id::new("scenario-dialog")).show(ctx, |ui| {
            ui.set_width(640.0);
            ui.heading("Scenarios: try several values");
            ui.label(RichText::new("Pick a stream or block setting, type the values to try, and RiSol solves the flowsheet once per case.").color(CAPTION));
            ui.separator();
            ui.horizontal(|ui| {
                ui.selectable_value(&mut st.mode, 0, "Sweeps (every combination)");
                ui.selectable_value(&mut st.mode, 1, "Case table");
                ui.checkbox(&mut st.warm_start, "Start each case from the last answer");
            });
            ui.add_space(4.0);
            if st.mode == 0 {
                egui::Grid::new("scen-grid-inputs").num_columns(2).spacing(vec2(8.0, 6.0)).show(ui, |ui| {
                    for (n, (path, vals)) in [(&mut st.sweep_a_path, &mut st.sweep_a_vals), (&mut st.sweep_b_path, &mut st.sweep_b_vals)].into_iter().enumerate() {
                        ui.label(if n == 0 { "Sweep 1:" } else { "Sweep 2 (optional):" });
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                path_pick_menu(ui, &cat, true, |p| *path = p.to_string());
                                ui.label(RichText::new(if path.trim().is_empty() { "nothing picked".to_string() } else { path_words(&cat, path) }).strong());
                                if !path.trim().is_empty() && ui.small_button("Clear").clicked() {
                                    path.clear();
                                    vals.clear();
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.label("Values:");
                                ui.add(egui::TextEdit::singleline(vals).desired_width(260.0).hint_text("e.g. 30, 40, 50"));
                                let u = path_unit(&cat, path);
                                if !u.is_empty() {
                                    ui.label(u);
                                }
                            });
                        });
                        ui.end_row();
                    }
                });
            } else {
                ui.label("Case table: the first line names the settings (paths), then one case per line. A bare number is in SI units (K, Pa, mol/s); add a unit to type it otherwise, e.g. 5 bar(g).");
                ui.horizontal(|ui| {
                    path_pick_menu(ui, &cat, true, |p| {
                        let mut lines: Vec<String> = st.row_table_text.lines().map(str::to_string).collect();
                        if lines.is_empty() {
                            lines.push(String::new());
                        }
                        if !lines[0].trim().is_empty() {
                            lines[0].push(',');
                        }
                        lines[0].push_str(p);
                        st.row_table_text = lines.join("\n");
                    });
                    ui.label(RichText::new("adds a column to the first line").color(CAPTION));
                });
                ui.add(egui::TextEdit::multiline(&mut st.row_table_text).desired_rows(4).desired_width(610.0).hint_text("stream:1.T,stream:1.P\n303.15,500000\n313.15,500000"));
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("Results to show:");
                path_pick_menu(ui, &cat, false, |p| {
                    if !st.outputs.trim().is_empty() {
                        st.outputs.push_str(", ");
                    }
                    st.outputs.push_str(p);
                });
                if !st.outputs.trim().is_empty() && ui.small_button("Clear").clicked() {
                    st.outputs.clear();
                }
            });
            if st.outputs.trim().is_empty() {
                ui.label(RichText::new("None picked: every stream's T, P and flow and every block's duty and power.").color(CAPTION));
            } else {
                let words: Vec<String> = st.outputs.split(',').map(str::trim).filter(|o| !o.is_empty()).map(|o| path_words(&cat, o)).collect();
                ui.label(RichText::new(words.join("; ")).color(CAPTION));
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(!st.running, egui::Button::new("Run cases")).clicked() {
                    run_now = true;
                }
                if st.running {
                    ui.spinner();
                    ui.label("Running the cases (a case that fails does not stop the others)…");
                }
            });
            if let Some(err) = &st.error {
                ui.label(RichText::new(err).color(Color32::from_rgb(180, 35, 24)));
            }
            if let Some(res) = &st.result {
                let cols: Vec<String> = res.get("columns").and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
                let rows = res.get("rows").and_then(|x| x.as_array()).cloned().unwrap_or_default();
                egui::ScrollArea::both().max_height(210.0).show(ui, |ui| {
                    egui::Grid::new("scen-results-tbl").striped(true).spacing(vec2(10.0, 3.0)).show(ui, |ui| {
                        for c in &cols {
                            let head = match c.as_str() {
                                "case" => "Case".to_string(),
                                "status" => "Status".to_string(),
                                "converged" => "Converged".to_string(),
                                "iterations" => "Iterations".to_string(),
                                "wall_ms" => "Time (ms)".to_string(),
                                "message" => "Message".to_string(),
                                other => path_words(&cat, other),
                            };
                            ui.label(RichText::new(head).strong());
                        }
                        ui.end_row();
                        for r in &rows {
                            for c in &cols {
                                let unit = path_unit(&cat, c);
                                let txt = match r.get(c) {
                                    Some(serde_json::Value::Number(n)) => n.as_f64().map(|f| sig5(si_to_shown(f, &unit))).unwrap_or_else(|| n.to_string()),
                                    Some(serde_json::Value::String(s)) => match s.trim().parse::<f64>() {
                                        Ok(f) if !unit.is_empty() => sig5(si_to_shown(f, &unit)),
                                        _ => s.clone(),
                                    },
                                    Some(serde_json::Value::Bool(b)) => (if *b { "yes" } else { "no" }).to_string(),
                                    _ => "—".into(),
                                };
                                ui.label(txt);
                            }
                            ui.end_row();
                        }
                    });
                });
                ui.horizontal(|ui| {
                    if ui.button("Export CSV…").clicked() {
                        if let Some(path) = rfd::FileDialog::new().set_file_name("scenarios.csv").add_filter("CSV", &["csv"]).save_file() {
                            let str_rows: Vec<Vec<String>> = rows
                                .iter()
                                .map(|r| cols.iter().map(|c| r.get(c).map(|v| v.to_string().trim_matches('"').to_string()).unwrap_or_default()).collect())
                                .collect();
                            let tbl = flowdraft::reports::ReportTable { title: "Scenarios".into(), headers: cols.clone(), rows: str_rows };
                            let _ = std::fs::write(&path, flowdraft::reports::to_csv(&tbl, &self.report_header));
                        }
                    }
                    if ui.button("Export XLSX…").clicked() {
                        if let Some(path) = rfd::FileDialog::new().set_file_name("scenarios.xlsx").add_filter("Excel", &["xlsx"]).save_file() {
                            let str_rows: Vec<Vec<String>> = rows
                                .iter()
                                .map(|r| cols.iter().map(|c| r.get(c).map(|v| v.to_string().trim_matches('"').to_string()).unwrap_or_default()).collect())
                                .collect();
                            let tbl = flowdraft::reports::ReportTable { title: "Scenarios".into(), headers: cols.clone(), rows: str_rows };
                            let _ = std::fs::write(&path, flowdraft::reports::to_xlsx(&tbl, &self.report_header));
                        }
                    }
                });
            }
            ui.add_space(6.0);
            if ui.button("Close").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                close = true;
            }
        });
        if run_now {
            self.start_scenarios(&mut st);
        }
        if !close {
            self.scenario_dialog = Some(st);
        }
    }

    fn start_optimiser(&self, st: &mut OptimiserState) {
        let Some(launcher) = flowdraft::solver_run::find_launcher() else {
            st.error = Some("RiSol launcher not found.".into());
            return;
        };
        let model = match flowdraft::flowsheet::export_model(&self.editor.doc, None) {
            Ok(m) => m,
            Err(e) => {
                st.error = Some(e);
                return;
            }
        };
        let model_val = flowdraft::contract::model_to_value(&model);
        let pid = std::process::id();
        let tmp_m = std::env::temp_dir().join(format!("flowdraft-opt-m-{pid}.json"));
        let tmp_c = std::env::temp_dir().join(format!("flowdraft-opt-c-{pid}.json"));
        let tmp_o = std::env::temp_dir().join(format!("flowdraft-opt-o-{pid}.json"));
        let cat = self.path_catalog();
        let mut problems: Vec<String> = Vec::new();
        let mut vars_json: Vec<serde_json::Value> = Vec::new();
        for v in st.vars.iter().filter(|v| !v.path.trim().is_empty()) {
            let unit = path_unit(&cat, &v.path);
            let what = path_words(&cat, &v.path);
            let mut num = |text: &str, field: &str| match typed_to_si(text, &unit) {
                Ok(x) => Some(x),
                Err(_) => {
                    problems.push(format!("{what}: type a number for {field}."));
                    None
                }
            };
            let (lo, hi, init) = (num(&v.lower, "From"), num(&v.upper, "To"), num(&v.initial, "Start at"));
            if let (Some(lo), Some(hi), Some(init)) = (lo, hi, init) {
                vars_json.push(serde_json::json!({ "path": v.path.trim(), "lower": lo, "upper": hi, "initial": init, "hold": v.hold }));
            }
        }
        let mut cons_json: Vec<serde_json::Value> = Vec::new();
        for c in st.constraints.iter().filter(|c| !c.path.trim().is_empty()) {
            match typed_to_si(&c.target, &path_unit(&cat, &c.path)) {
                Ok(t) => cons_json.push(serde_json::json!({ "path": c.path.trim(), "kind": c.kind, "target": t })),
                Err(_) => problems.push(format!("{}: type a number for the limit.", path_words(&cat, &c.path))),
            }
        }
        if st.obj_path.trim().is_empty() {
            problems.push("Pick what to minimise or maximise.".into());
        }
        if vars_json.is_empty() && problems.is_empty() {
            problems.push("Add at least one setting the optimiser may change.".into());
        }
        if !problems.is_empty() {
            st.error = Some(problems.join("\n"));
            return;
        }
        let cfg = serde_json::json!({
            "objective": { "path": st.obj_path.trim(), "sense": st.sense },
            "variables": vars_json,
            "constraints": cons_json,
            "max_iterations": st.max_iterations.trim().parse::<u32>().unwrap_or(25),
            "tolerance": st.tolerance.trim().parse::<f64>().unwrap_or(1e-4),
        });
        let _ = std::fs::write(&tmp_m, serde_json::to_string_pretty(&model_val).unwrap_or_default());
        let _ = std::fs::write(&tmp_c, serde_json::to_string_pretty(&cfg).unwrap_or_default());

        let (tx, rx) = std::sync::mpsc::channel();
        st.running = true;
        st.error = None;
        st.rx = Some(rx);
        std::thread::spawn(move || {
            let out = std::process::Command::new(&launcher)
                .args(["optimise", &tmp_m.to_string_lossy(), "--config", &tmp_c.to_string_lossy(), "--out", &tmp_o.to_string_lossy()])
                .output();
            let res = match out {
                Ok(o) if o.status.success() => std::fs::read_to_string(&tmp_o)
                    .map_err(|e| format!("Could not read optimiser output: {e}"))
                    .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).map_err(|e| format!("Invalid optimiser JSON: {e}"))),
                Ok(o) => Err(format!("Optimiser failed ({}): {}", o.status, String::from_utf8_lossy(&o.stderr))),
                Err(e) => Err(format!("Could not launch RiSol: {e}")),
            };
            let _ = std::fs::remove_file(&tmp_m);
            let _ = std::fs::remove_file(&tmp_c);
            let _ = std::fs::remove_file(&tmp_o);
            let _ = tx.send(res);
        });
    }

    fn optimiser_dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(mut st) = self.optimiser_dialog.take() else { return };
        if let Some(rx) = &st.rx {
            if let Ok(res) = rx.try_recv() {
                st.running = false;
                st.rx = None;
                match res {
                    Ok(v) => st.result = Some(v),
                    Err(e) => st.error = Some(e),
                }
            }
        }
        if st.running {
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }
        let mut close = false;
        let mut run_now = false;
        let cat = self.path_catalog();
        egui::Modal::new(Id::new("optimiser-dialog")).show(ctx, |ui| {
            ui.set_width(640.0);
            ui.heading("Optimiser");
            ui.label(RichText::new("RiSol changes the settings you list, inside their ranges, to make the goal as small or as large as it can while keeping every limit.").color(CAPTION));
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(RichText::new("Goal:").strong());
                let sense_words = if st.sense == "maximize" { "Maximise" } else { "Minimise" };
                egui::ComboBox::from_id_salt("opt-sense").selected_text(sense_words).width(95.0).show_ui(ui, |ui| {
                    ui.selectable_value(&mut st.sense, "minimize".into(), "Minimise");
                    ui.selectable_value(&mut st.sense, "maximize".into(), "Maximise");
                });
                path_pick_menu(ui, &cat, false, |p| st.obj_path = p.to_string());
                ui.label(if st.obj_path.trim().is_empty() { "nothing picked".to_string() } else { path_words(&cat, &st.obj_path) });
            });
            ui.add_space(4.0);
            ui.label(RichText::new("Settings it may change").strong());
            let mut drop_var = None;
            egui::Grid::new("opt-vars").num_columns(7).spacing(vec2(6.0, 4.0)).show(ui, |ui| {
                ui.label("");
                ui.label(RichText::new("From").color(CAPTION));
                ui.label(RichText::new("To").color(CAPTION));
                ui.label(RichText::new("Start at").color(CAPTION));
                ui.label("");
                ui.label("");
                ui.label("");
                ui.end_row();
                for (i, v) in st.vars.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        path_pick_menu(ui, &cat, true, |p| v.path = p.to_string());
                        ui.label(if v.path.trim().is_empty() { "nothing picked".to_string() } else { path_words(&cat, &v.path) });
                    });
                    ui.add(egui::TextEdit::singleline(&mut v.lower).desired_width(60.0));
                    ui.add(egui::TextEdit::singleline(&mut v.upper).desired_width(60.0));
                    ui.add(egui::TextEdit::singleline(&mut v.initial).desired_width(60.0));
                    ui.label(path_unit(&cat, &v.path));
                    ui.checkbox(&mut v.hold, "Hold").on_hover_text("Keep this setting at its start value for this run.");
                    if ui.small_button("Remove").clicked() {
                        drop_var = Some(i);
                    }
                    ui.end_row();
                }
            });
            if let Some(i) = drop_var {
                st.vars.remove(i);
            }
            if ui.small_button("+ Setting").clicked() {
                st.vars.push(OptimiserVar { path: "".into(), lower: "".into(), upper: "".into(), initial: "".into(), hold: false });
            }
            ui.add_space(4.0);
            ui.label(RichText::new("Limits to keep").strong());
            let mut drop_con = None;
            for (i, c) in st.constraints.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    path_pick_menu(ui, &cat, false, |p| c.path = p.to_string());
                    ui.label(if c.path.trim().is_empty() { "nothing picked".to_string() } else { path_words(&cat, &c.path) });
                    egui::ComboBox::from_id_salt(("opt-ckind", i)).selected_text(constraint_words(&c.kind)).width(95.0).show_ui(ui, |ui| {
                        for k in ["ineq_min", "ineq_max", "eq"] {
                            ui.selectable_value(&mut c.kind, k.into(), constraint_words(k));
                        }
                    });
                    ui.add(egui::TextEdit::singleline(&mut c.target).desired_width(70.0));
                    ui.label(path_unit(&cat, &c.path));
                    if ui.small_button("Remove").clicked() {
                        drop_con = Some(i);
                    }
                });
            }
            if let Some(i) = drop_con {
                st.constraints.remove(i);
            }
            if ui.small_button("+ Limit").clicked() {
                st.constraints.push(OptimiserConstraint { path: "".into(), kind: "ineq_min".into(), target: "".into() });
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(!st.running, egui::Button::new("Run optimiser")).clicked() {
                    run_now = true;
                }
                if st.running {
                    ui.spinner();
                    ui.label("Optimising…");
                }
            });
            if let Some(err) = &st.error {
                ui.label(RichText::new(err).color(Color32::from_rgb(180, 35, 24)));
            }
            if let Some(res) = &st.result {
                let obj = res.get("objective").and_then(|x| x.as_f64()).unwrap_or(0.0);
                let ok = res.get("success").and_then(|x| x.as_bool()).unwrap_or(false);
                let obj_unit = path_unit(&cat, &st.obj_path);
                let found = if ok { "Best point found" } else { "Stopped before a best point was found" };
                ui.label(RichText::new(format!("{found}. {}: {} {obj_unit}", path_words(&cat, &st.obj_path), sig5(si_to_shown(obj, &obj_unit)))).strong());
                if let Some(vars) = res.get("variables").and_then(|x| x.as_object()) {
                    for (path, v) in vars {
                        if let Some(x) = v.as_f64() {
                            let u = path_unit(&cat, path);
                            ui.label(format!("{} = {} {u}", path_words(&cat, path), sig5(si_to_shown(x, &u))));
                        }
                    }
                }
                if let Some(hist) = res.get("history").and_then(|x| x.as_array()) {
                    let pts: Vec<(f64, f64)> = hist
                        .iter()
                        .filter_map(|h| Some((h.get("iteration")?.as_f64()?, si_to_shown(h.get("objective")?.as_f64()?, &obj_unit))))
                        .collect();
                    let y_label = if obj_unit.is_empty() { "Goal".to_string() } else { format!("Goal ({obj_unit})") };
                    paint_xy_plot(ui, &[("Goal", Color32::from_rgb(29, 79, 145), pts)], "Iteration", &y_label);
                }
            }
            ui.add_space(6.0);
            if ui.button("Close").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                close = true;
            }
        });
        if run_now {
            self.start_optimiser(&mut st);
        }
        if !close {
            self.optimiser_dialog = Some(st);
        }
    }

    fn report_dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(mut st) = self.report_dialog.take() else { return };
        let mut close = false;
        egui::Modal::new(Id::new("report-dialog")).show(ctx, |ui| {
            ui.set_width(640.0);
            ui.heading("Engineering Reports");
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                for k in flowdraft::reports::ReportKind::ALL {
                    ui.selectable_value(&mut st.kind, k, k.label());
                }
            });
            ui.add_space(4.0);
            egui::Grid::new("rep-hdr-grid").num_columns(4).spacing(vec2(6.0, 4.0)).show(ui, |ui| {
                ui.label("Project:");
                ui.add(egui::TextEdit::singleline(&mut self.report_header.project).desired_width(180.0));
                ui.label("Case:");
                ui.add(egui::TextEdit::singleline(&mut self.report_header.case_name).desired_width(140.0));
                ui.end_row();
                ui.label("Author:");
                ui.add(egui::TextEdit::singleline(&mut self.report_header.author).desired_width(180.0));
                ui.label("Rev:");
                ui.add(egui::TextEdit::singleline(&mut self.report_header.revision).desired_width(140.0));
                ui.end_row();
            });
            let tbl = flowdraft::reports::build_report(&self.editor.doc, 0, st.kind);
            ui.separator();
            egui::ScrollArea::both().max_height(220.0).show(ui, |ui| {
                egui::Grid::new("rep-preview-grid").striped(true).spacing(vec2(10.0, 3.0)).show(ui, |ui| {
                    for h in &tbl.headers {
                        ui.label(RichText::new(h).strong());
                    }
                    ui.end_row();
                    for r in tbl.rows.iter().take(30) {
                        for cell in r {
                            ui.label(cell);
                        }
                        ui.end_row();
                    }
                });
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let stem = format!("risol-{}", st.kind.key());
                if ui.button("Export HTML…").clicked() {
                    if let Some(p) = rfd::FileDialog::new().set_file_name(&format!("{stem}.html")).add_filter("HTML", &["html"]).save_file() {
                        let _ = std::fs::write(&p, flowdraft::reports::to_html(&tbl, &self.report_header));
                    }
                }
                if ui.button("Export CSV…").clicked() {
                    if let Some(p) = rfd::FileDialog::new().set_file_name(&format!("{stem}.csv")).add_filter("CSV", &["csv"]).save_file() {
                        let _ = std::fs::write(&p, flowdraft::reports::to_csv(&tbl, &self.report_header));
                    }
                }
                if ui.button("Export XLSX…").clicked() {
                    if let Some(p) = rfd::FileDialog::new().set_file_name(&format!("{stem}.xlsx")).add_filter("Excel", &["xlsx"]).save_file() {
                        let _ = std::fs::write(&p, flowdraft::reports::to_xlsx(&tbl, &self.report_header));
                    }
                }
                if ui.button("Export PDF…").clicked() {
                    if let Some(p) = rfd::FileDialog::new().set_file_name(&format!("{stem}.pdf")).add_filter("PDF", &["pdf"]).save_file() {
                        let _ = std::fs::write(&p, flowdraft::reports::to_pdf(&tbl, &self.report_header));
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Close").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        close = true;
                    }
                });
            });
        });
        if !close {
            self.report_dialog = Some(st);
        }
    }

    fn project_options_dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.project_options_dialog.take() else { return };
        let mut save = false;
        let mut cancel = false;
        egui::Modal::new(Id::new("project-options-dialog")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.heading("Project Options");
            ui.separator();
            egui::Grid::new("proj-opt-grid").num_columns(2).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
                ui.label("Reference T (K):");
                ui.add(egui::TextEdit::singleline(&mut d.ref_t_k).desired_width(140.0));
                ui.end_row();
                ui.label("Reference P (Pa):");
                ui.add(egui::TextEdit::singleline(&mut d.ref_p_pa).desired_width(140.0));
                ui.end_row();
                ui.label("Significant figures:");
                ui.add(egui::TextEdit::singleline(&mut d.sig_figs).desired_width(80.0));
                ui.end_row();
                ui.label("Phase tolerance (%):");
                ui.add(egui::TextEdit::singleline(&mut d.phase_tolerance_pct).desired_width(80.0));
                ui.end_row();
                ui.label("Check freeze-out:");
                ui.checkbox(&mut d.check_freeze_out, "Enabled");
                ui.end_row();
                ui.label("Report Project:");
                ui.add(egui::TextEdit::singleline(&mut d.header.project).desired_width(200.0));
                ui.end_row();
                ui.label("Report Author:");
                ui.add(egui::TextEdit::singleline(&mut d.header.author).desired_width(200.0));
                ui.end_row();
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Apply").clicked() {
                    save = true;
                }
                if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    cancel = true;
                }
            });
        });
        if save {
            let mut env = self.editor.doc.environment.clone();
            if let Ok(tol) = d.phase_tolerance_pct.trim().parse::<f64>() {
                env.options.phase_tolerance_pct = tol;
            }
            env.options.check_freeze_out = d.check_freeze_out;
            let unit_set = self.editor.doc.unit_set;
            self.editor.set_environment(env, unit_set);
            if let Ok(t) = d.ref_t_k.trim().parse::<f64>() {
                self.editor.doc.ref_conditions.std_vap_temp_k = t;
            }
            if let Ok(p) = d.ref_p_pa.trim().parse::<f64>() {
                self.editor.doc.ref_conditions.std_vap_pressure_pa = p;
            }
            if let Ok(sf) = d.sig_figs.trim().parse::<u8>() {
                self.editor.doc.sig_figs = Some(sf.clamp(2, 12));
            }
            self.editor.dirty = true;
            self.report_header = d.header;
        } else if !cancel {
            self.project_options_dialog = Some(d);
        }
    }
}

// ----------------------------------------------------------------------
// New Simulation Setup Wizard (Fluid Package + Composition / Assay)
/// Widths of the component table columns: Name, Formula, CAS, MW, Tb, Tc, Pc, ω (fixed, so they keep their width).
const COMP_COL_W: [f32; 8] = [128.0, 60.0, 74.0, 50.0, 54.0, 54.0, 62.0, 44.0];
const COMP_GAP: f32 = 6.0;

/// The header row of a component table; a click on a column sorts the library by it (again: reverse).
fn comp_table_header(ui: &mut Ui, id: &str, sort: &mut (u8, bool), t_unit: &str, p_unit: &str, with_actions: bool) -> bool {
    let mut clicked = false;
    let names = ["Name".to_string(), "Formula".into(), "CAS".into(), "MW".into(), format!("Tb {t_unit}"), format!("Tc {t_unit}"), format!("Pc {p_unit}"), "ω".into()];
    egui::Grid::new(id).num_columns(COMP_COL_W.len() + usize::from(with_actions)).spacing(vec2(COMP_GAP, 2.0)).show(ui, |ui| {
        for (i, n) in names.iter().enumerate() {
            let arrow = if sort.0 as usize == i { if sort.1 { " ▲" } else { " ▼" } } else { "" };
            let r = ui.add_sized([COMP_COL_W[i], 16.0], egui::Button::new(RichText::new(format!("{n}{arrow}")).small().strong()).frame(false));
            remember(ui.ctx(), &format!("{id}-{i}"), r.rect);
            if r.clicked() {
                *sort = if sort.0 as usize == i { (i as u8, !sort.1) } else { (i as u8, true) };
                clicked = true;
            }
        }
        if with_actions {
            ui.label(RichText::new("Order / remove").small().color(CAPTION));
        }
        ui.end_row();
    });
    clicked
}

/// Formula · CAS · MW · Tb · Tc · Pc · ω of one component, from SimData ("—" where it has none).
/// Hover text of a component name: the SimData (systematic) name when the shown name is a common name, and the CAS number (R29).
fn comp_name_hover(c: &flowdraft::data_prep::CatalogComponent) -> String {
    let mut t = c.name.clone();
    if !c.systematic_name.is_empty() && !c.systematic_name.eq_ignore_ascii_case(&c.name) {
        t.push_str(&format!("
also: {}", c.systematic_name));
    }
    if !c.cas.is_empty() {
        t.push_str(&format!("
CAS {}", c.cas));
    }
    t
}

fn comp_table_cells(ui: &mut Ui, m: Option<&flowdraft::data_prep::CatalogComponent>, uctx: &flowdraft::unitset::UnitCtx<'_>, p_unit: &str) {
    use flowdraft::unitset::DisplayQuantity as DQ;
    let dash = || "—".to_string();
    let t = |k: Option<f64>| k.and_then(|v| uctx.show(v, DQ::Temperature)).map(|v| format!("{v:.1}")).unwrap_or_else(dash);
    let cells = [
        m.map(|m| m.formula.clone()).filter(|s| !s.is_empty()).unwrap_or_else(dash),
        m.map(|m| m.cas.clone()).filter(|s| !s.is_empty()).unwrap_or_else(dash),
        m.map(|m| m.mw).filter(|v| *v > 0.0).map(|v| format!("{v:.2}")).unwrap_or_else(dash),
        t(m.and_then(|m| m.tb)),
        t(m.and_then(|m| m.tc)),
        m.and_then(|m| m.pc).and_then(|v| units::from_si(v, p_unit).ok()).map(|v| format!("{v:.2}")).unwrap_or_else(dash),
        m.and_then(|m| m.omega).map(|v| format!("{v:.4}")).unwrap_or_else(dash),
    ];
    for (i, c) in cells.into_iter().enumerate() {
        ui.add_sized([COMP_COL_W[i + 1], 16.0], egui::Label::new(RichText::new(c).small()).truncate());
    }
}

/// Sort library rows by a header column.
fn sort_catalog(rows: &mut [&flowdraft::data_prep::CatalogComponent], sort: (u8, bool)) {
    rows.sort_by(|a, b| cmp_catalog(a, b, sort));
}

/// Order of two components by a header column (a total order: missing values sort last, ties by name).
fn cmp_catalog(a: &flowdraft::data_prep::CatalogComponent, b: &flowdraft::data_prep::CatalogComponent, (col, asc): (u8, bool)) -> std::cmp::Ordering {
    let key = |c: &flowdraft::data_prep::CatalogComponent| -> Option<f64> {
        match col {
            3 => Some(c.mw),
            4 => c.tb,
            5 => c.tc,
            6 => c.pc,
            7 => c.omega,
            _ => None,
        }
    };
    let o = match col {
        0 => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        1 => a.formula.cmp(&b.formula),
        2 => a.cas.cmp(&b.cas),
        _ => match (key(a), key(b)) {
            (Some(x), Some(y)) => x.total_cmp(&y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        },
    };
    let o = if asc { o } else { o.reverse() };
    o.then_with(|| a.id.cmp(&b.id))
}

fn catalog_component(c: &flowdraft::data_prep::CatalogComponent) -> Component {
    Component::new(&c.id, &c.name, (!c.cas.is_empty()).then_some(c.cas.as_str()))
}

fn push_catalog_component(list: &mut Vec<Component>, id: &str) {
    if list.iter().any(|x| x.id == id) {
        return;
    }
    if let Some(c) = flowdraft::data_prep::find_catalog_component(id) {
        list.push(catalog_component(c));
    } else {
        list.push(Component::new(id, id, None));
    }
}

/// The unit a block parameter is shown in: the unit it was typed in when it holds a number (a per-cell choice), otherwise
/// the unit set's unit of the same quantity (an empty or calculated cell follows the set: kW, not W; kg/cm²(g), not bar(g)).
fn block_param_unit(p: &flowdraft::process::UnitParam, uctx: &flowdraft::unitset::UnitCtx<'_>) -> String {
    if p.number().is_some() && !p.calculated {
        p.unit.clone()
    } else {
        uctx.unit_for(&p.unit).unwrap_or_else(|| p.unit.clone())
    }
}

fn pv_extra_num(v: Option<&serde_json::Value>) -> Option<f64> {
    let v = v?;
    v.as_f64().or_else(|| v.get("siValue").and_then(|x| x.as_f64()))
}

fn pv_phase_val(map: Option<&serde_json::Map<String, serde_json::Value>>, key: &str) -> Option<f64> {
    let v = map?.get(key)?;
    if let Some(raw) = v.as_f64() {
        return Some(raw);
    }
    let si = v.get("siValue").and_then(|x| x.as_f64())?;
    Some(if key == "molecular_weight" { si * 1000.0 } else { si })
}

fn pv_fmt_num(val: f64, sig_figs: u8) -> String {
    if !val.is_finite() {
        return "—".into();
    }
    let val = clean_zero(val);
    let abs = val.abs();
    if abs > 0.0 && (abs < 1e-3 || abs >= 1e5) {
        format!("{val:.3e}")
    } else {
        let dp = (sig_figs as usize).min(5);
        let mut s = format!("{val:.dp$}");
        if s.contains('.') {
            while s.ends_with('0') {
                s.pop();
            }
            if s.ends_with('.') {
                s.pop();
            }
        }
        if s == "-0" { "0".into() } else { s }
    }
}

fn pv_fmt_si(v: Option<f64>, dq: Option<flowdraft::unitset::DisplayQuantity>, unit_override: Option<&str>, uctx: &flowdraft::unitset::UnitCtx<'_>, sig_figs: u8) -> String {
    let Some(val) = v else { return "—".into() };
    if !val.is_finite() {
        return "—".into();
    }
    if let Some(q) = dq {
        // A cell whose unit was changed by hand shows that unit; every other cell the unit set's.
        if let Some(u) = unit_override.filter(|u| *u != uctx.unit(q) && units::dimension_of(u) == Some(q.dimension())) {
            return units::from_si(val, u).ok().map(|x| pv_fmt_num(x, sig_figs)).unwrap_or_else(|| "—".into());
        }
        return uctx.format_with_sig_figs(val, q, sig_figs).split_whitespace().next().unwrap_or("—").to_string();
    }
    let abs = val.abs();
    if abs > 0.0 && (abs < 1e-3 || abs >= 1e5) {
        format!("{val:.3e}")
    } else {
        let dp = (sig_figs as usize).min(5);
        let mut s = format!("{val:.dp$}");
        if s.contains('.') {
            while s.ends_with('0') {
                s.pop();
            }
            if s.ends_with('.') {
                s.pop();
            }
        }
        s
    }
}

fn pv_phase_rows(uctx: &flowdraft::unitset::UnitCtx<'_>) -> Vec<(&'static str, &'static str, String, Option<flowdraft::unitset::DisplayQuantity>)> {
    use flowdraft::unitset::DisplayQuantity as DQ;
    vec![
        ("Temperature", "temperature", uctx.unit(DQ::Temperature), Some(DQ::Temperature)),
        ("Pressure", "pressure", uctx.unit(DQ::Pressure), Some(DQ::Pressure)),
        ("Molar Flow", "molar_flow", uctx.unit(DQ::MolarFlow), Some(DQ::MolarFlow)),
        ("Mass Flow", "mass_flow", uctx.unit(DQ::MassFlow), Some(DQ::MassFlow)),
        ("Std Liquid Vol Flow", "std_liquid_vol_flow", uctx.unit(DQ::StdLiquidVolFlow), Some(DQ::StdLiquidVolFlow)),
        ("Phase Mole Frac", "fraction", "-".into(), None),
        ("Molecular Weight", "molecular_weight", "g/mol".into(), None),
        ("Mass Density", "mass_density", uctx.unit(DQ::Density), Some(DQ::Density)),
        ("Actual Vol Flow", "actual_volume_flow", uctx.unit(DQ::VolumetricFlow), Some(DQ::VolumetricFlow)),
        ("Std Vapor Vol Flow", "std_vapour_vol_flow", uctx.unit(DQ::StdVapourVolFlow), Some(DQ::StdVapourVolFlow)),
        ("Compressibility", "compressibility", "-".into(), None),
        ("Specific Gravity", "specific_gravity", "-".into(), None),
        ("API Gravity", "api_gravity", "deg".into(), None),
        ("Enthalpy Flow", "enthalpy_flow", uctx.unit(DQ::Duty), Some(DQ::Duty)),
        ("Mass Enthalpy", "mass_enthalpy", uctx.unit(DQ::MassEnthalpy), Some(DQ::MassEnthalpy)),
        ("Mass Cp", "mass_cp", uctx.unit(DQ::MassHeatCapacity), Some(DQ::MassHeatCapacity)),
        ("Ideal Gas Cp/Cv", "ideal_gas_cp_cv_ratio", "-".into(), None),
        ("Dynamic Viscosity", "dynamic_viscosity", uctx.unit(DQ::DynamicViscosity), Some(DQ::DynamicViscosity)),
        ("Kinematic Viscosity", "kinematic_viscosity", uctx.unit(DQ::KinematicViscosity), Some(DQ::KinematicViscosity)),
        ("Thermal Conductivity", "thermal_conductivity", uctx.unit(DQ::ThermalConductivity), Some(DQ::ThermalConductivity)),
        ("Surface Tension", "surface_tension", uctx.unit(DQ::SurfaceTension), Some(DQ::SurfaceTension)),
        ("Net Heating Value", "net_ideal_gas_heating_value_vol", uctx.unit(DQ::HeatingValueVol), Some(DQ::HeatingValueVol)),
    ]
}

fn render_stream_phase_breakdown(
    ui: &mut Ui,
    id: u64,
    res: &flowdraft::flowsheet::StreamResult,
    uctx: &flowdraft::unitset::UnitCtx<'_>,
    sig_figs: u8,
) {
    if let Some(pt) = res.extra.get("phase_table").and_then(|v| v.as_object()) {
        let tot = pt.get("total").and_then(|v| v.as_object());
        let vap = pt.get("vapor").and_then(|v| v.as_object());
        let liq = pt.get("liquid").and_then(|v| v.as_object());
        let hl = pt.get("heavy_liquid").and_then(|v| v.as_object());
        let ml = pt.get("mixed_liquid").and_then(|v| v.as_object());
        let has_3ph = hl.is_some() || ml.is_some();
        heading(ui, if has_3ph { "PHASE PROPERTIES (TOTAL | VAPOR | L-LIQ | H-LIQ | MIXED)" } else { "PHASE PROPERTIES (TOTAL | VAPOR | LIQUID)" });
        let rows = pv_phase_rows(uctx);
        egui::ScrollArea::horizontal().id_salt(("pv-phase-h", id)).show(ui, |ui| {
            egui::Grid::new(("pv-phase-tbl", id)).num_columns(if has_3ph { 7 } else { 5 }).spacing(vec2(6.0, 3.0)).striped(true).show(ui, |ui| {
                ui.label(RichText::new("Prop").small().strong());
                ui.label(RichText::new("Unit").small().strong());
                ui.label(RichText::new("Total").small().strong());
                ui.label(RichText::new("Vapor").small().strong());
                ui.label(RichText::new(if has_3ph { "L-Liq" } else { "Liquid" }).small().strong());
                if has_3ph {
                    ui.label(RichText::new("H-Liq").small().strong());
                    ui.label(RichText::new("Mixed").small().strong());
                }
                ui.end_row();
                for (lbl, key, unit, dq) in rows {
                    let vt = pv_phase_val(tot, key);
                    let vv = pv_phase_val(vap, key);
                    let vl = pv_phase_val(liq, key);
                    let vhl = pv_phase_val(hl, key);
                    let vml = pv_phase_val(ml, key);
                    if vt.is_none() && vv.is_none() && vl.is_none() && vhl.is_none() {
                        continue;
                    }
                    ui.label(RichText::new(lbl).small());
                    ui.label(RichText::new(&unit).small().color(CAPTION));
                    ui.label(RichText::new(pv_fmt_si(vt, dq, Some(&unit), uctx, sig_figs)).small());
                    ui.label(RichText::new(pv_fmt_si(vv, dq, Some(&unit), uctx, sig_figs)).small());
                    ui.label(RichText::new(pv_fmt_si(vl, dq, Some(&unit), uctx, sig_figs)).small());
                    if has_3ph {
                        ui.label(RichText::new(pv_fmt_si(vhl, dq, Some(&unit), uctx, sig_figs)).small());
                        ui.label(RichText::new(pv_fmt_si(vml, dq, Some(&unit), uctx, sig_figs)).small());
                    }
                    ui.end_row();
                }
            });
        });
    }

    let lcomp = res.extra.get("liquid_composition").and_then(|v| v.as_object());
    let vcomp = res.extra.get("vapour_composition").and_then(|v| v.as_object());
    if !res.composition.is_empty() && (lcomp.is_some() || vcomp.is_some()) {
        heading(ui, "PHASE COMPOSITION (MOLE FRAC)");
        egui::Grid::new(("pv-phase-comp", id)).num_columns(4).spacing(vec2(6.0, 2.0)).striped(true).show(ui, |ui| {
            ui.label(RichText::new("Comp").small().strong());
            ui.label(RichText::new("Total").small().strong());
            ui.label(RichText::new("Vapor").small().strong());
            ui.label(RichText::new("Liquid").small().strong());
            ui.end_row();
            for (cid, z) in &res.composition {
                let yv = vcomp.and_then(|o| pv_extra_num(o.get(cid)));
                let xl = lcomp.and_then(|o| pv_extra_num(o.get(cid)));
                ui.label(RichText::new(cid).small());
                ui.label(RichText::new(format!("{z:.4}")).small());
                ui.label(RichText::new(yv.map(|v| format!("{v:.4}")).unwrap_or_else(|| "—".into())).small());
                ui.label(RichText::new(xl.map(|v| format!("{v:.4}")).unwrap_or_else(|| "—".into())).small());
                ui.end_row();
            }
        });
    }

    if let Some(sp) = res.extra.get("speciation").and_then(|v| v.as_object()) {
        heading(ui, "AQUEOUS SPECIATION");
        if let (Some(ph), Some(is)) = (pv_extra_num(sp.get("pH")), pv_extra_num(sp.get("ionic_strength"))) {
            ui.label(RichText::new(format!("pH: {ph:.3}   Ionic strength: {is:.4} mol/kg")).small());
        }
        if let Some(species) = sp.get("species_molality").and_then(|v| v.as_object()) {
            egui::Grid::new(("pv-speciation", id)).num_columns(2).spacing(vec2(8.0, 2.0)).show(ui, |ui| {
                for (ion, m) in species {
                    if let Some(mv) = pv_extra_num(Some(m)) {
                        ui.label(RichText::new(ion).small());
                        ui.label(RichText::new(format!("{mv:.4e} m")).small());
                        ui.end_row();
                    }
                }
            });
        }
    }
}
