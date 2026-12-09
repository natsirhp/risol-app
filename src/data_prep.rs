//! SimData data-preparation integration (D1): discovers SimData, runs
//! `scripts/check_data_prep.py`, validates candidate filled CSVs before import,
//! and writes into SimData only when explicitly confirmed.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataPrepMethod {
    pub id: String,
    pub name: String,
    pub template: String,
    pub target: String,
    pub status: String,
    pub rows: usize,
    pub missing: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataPrepCounts {
    pub ready: usize,
    pub missing_rows: usize,
    pub unverified: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataPrepReport {
    pub root: String,
    pub templates_dir: String,
    pub counts: DataPrepCounts,
    pub methods: Vec<DataPrepMethod>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidateResult {
    pub ok: bool,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub rows: usize,
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub errors: Vec<String>,
}

/// Locate the SimData directory (`SIMDATA_ROOT` env var or standard local paths).
pub fn find_simdata_root() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("SIMDATA_ROOT") {
        let pb = PathBuf::from(p);
        if pb.join("scripts").join("check_data_prep.py").exists() {
            return Some(pb);
        }
    }
    let mut candidates = vec![
        PathBuf::from(r"C:\Claude\05_Code\SimData"),
        PathBuf::from("SimData"),
        PathBuf::from("../SimData"),
        PathBuf::from("../../SimData"),
    ];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("SimData"));
        }
    }
    candidates
        .into_iter()
        .find(|p| p.join("scripts").join("check_data_prep.py").exists())
}

fn find_python(simdata_root: &Path) -> PathBuf {
    if let Ok(p) = std::env::var("RISOL_PYTHON") {
        let pb = PathBuf::from(p);
        if pb.exists() {
            return pb;
        }
    }
    let venv_win = simdata_root.join(".venv").join("Scripts").join("python.exe");
    if venv_win.exists() {
        return venv_win;
    }
    let venv_unix = simdata_root.join(".venv").join("bin").join("python");
    if venv_unix.exists() {
        return venv_unix;
    }
    PathBuf::from("python")
}

fn run_checker(simdata_root: &Path, args: &[&str]) -> Result<String, String> {
    let py = find_python(simdata_root);
    let script = simdata_root.join("scripts").join("check_data_prep.py");
    let mut cmd = Command::new(&py);
    cmd.arg(&script).args(args).current_dir(simdata_root);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let out = cmd.output().map_err(|e| format!("Failed to run {}: {e}", py.display()))?;
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    if stdout.trim().is_empty() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if stderr.is_empty() { "Data checker produced no output.".into() } else { stderr });
    }
    Ok(stdout)
}

/// Run `check_data_prep.py --json` and parse the per-method status report.
pub fn run_check(simdata_root: &Path) -> Result<DataPrepReport, String> {
    let json = run_checker(simdata_root, &["--json"])?;
    serde_json::from_str(&json).map_err(|e| format!("Invalid checker JSON: {e}"))
}

/// Validate a candidate filled CSV without writing into SimData.
pub fn validate_csv(simdata_root: &Path, method_id: &str, csv_path: &Path) -> Result<ValidateResult, String> {
    let csv_str = csv_path.to_string_lossy();
    let json = run_checker(simdata_root, &["--validate", method_id, &csv_str, "--json"])?;
    serde_json::from_str(&json).map_err(|e| format!("Invalid validation JSON: {e}"))
}

/// Write a validated CSV into SimData's target path (call only after user confirmation).
pub fn import_csv(simdata_root: &Path, method_id: &str, csv_path: &Path) -> Result<ValidateResult, String> {
    let csv_str = csv_path.to_string_lossy();
    let json = run_checker(simdata_root, &["--import", method_id, &csv_str, "--json"])?;
    serde_json::from_str(&json).map_err(|e| format!("Invalid import JSON: {e}"))
}

#[derive(Clone, Debug, Default)]
pub struct CatalogComponent {
    pub id: String,
    /// The name shown: the common name from SimData `components/common_names.csv` when there is one ("isobutane"),
    /// else the SimData name (R29).
    pub name: String,
    /// The SimData (systematic) name, e.g. "2-methylpropane"; searchable and shown as the second name (R29).
    pub systematic_name: String,
    pub cas: String,
    pub family: String,
    pub mw: f64,
    pub formula: String,
    pub aliases: Vec<String>,
    pub hf_ig: Option<f64>,
    pub s_ig: Option<f64>,
    /// Normal boiling point, critical temperature [K], critical pressure [Pa] and acentric factor from SimData
    /// `components.csv` (`tb_k`, `tc_k`, `pc_pa`, `omega`); None where SimData has no value (shown as "—").
    pub tb: Option<f64>,
    pub tc: Option<f64>,
    pub pc: Option<f64>,
    pub omega: Option<f64>,
}


/// Split one CSV row respecting RFC-4180 double-quoted fields.
pub fn parse_csv_row(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cur.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                cur.push(ch);
            }
        } else if ch == '"' {
            in_quotes = true;
        } else if ch == ',' {
            fields.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    fields.push(cur.trim().to_string());
    fields
}

/// Cached SimData component catalog (`components/components.csv` + `aliases.csv`), with fallback if SimData is absent.
pub fn load_component_catalog() -> &'static [CatalogComponent] {
    static CACHE: std::sync::OnceLock<Vec<CatalogComponent>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        let mut out = Vec::new();
        if let Some(root) = find_simdata_root() {
            let mut alias_map: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
            let alias_path = root.join("components").join("aliases.csv");
            if let Ok(atxt) = std::fs::read_to_string(&alias_path) {
                for line in atxt.lines().skip(1) {
                    let parts = parse_csv_row(line);
                    if parts.len() >= 2 && !parts[0].is_empty() && !parts[1].is_empty() {
                        let list = alias_map.entry(parts[0].clone()).or_default();
                        if !list.iter().any(|a| a.eq_ignore_ascii_case(&parts[1])) {
                            list.push(parts[1].clone());
                        }
                    }
                }
            }
            // R29: common names (display + extra search names) from SimData components/common_names.csv
            let mut display_map: std::collections::HashMap<String, String> = std::collections::HashMap::new();
            if let Ok(ctxt) = std::fs::read_to_string(root.join("components").join("common_names.csv")) {
                let mut clines = ctxt.lines();
                let ccols = clines.next().map(parse_csv_row).unwrap_or_default();
                let ci = |n: &str| ccols.iter().position(|c| c == n);
                if let (Some(i_id), Some(i_kind), Some(i_name)) = (ci("id"), ci("kind"), ci("name")) {
                    for line in clines {
                        let parts = parse_csv_row(line);
                        let (Some(id), Some(kind), Some(name)) = (parts.get(i_id), parts.get(i_kind), parts.get(i_name)) else { continue };
                        if kind == "display" {
                            display_map.insert(id.clone(), name.clone());
                        }
                        let list = alias_map.entry(id.clone()).or_default();
                        if !list.iter().any(|a| a.eq_ignore_ascii_case(name)) {
                            list.push(name.clone());
                        }
                    }
                }
            }
            // R29: values for cells components.csv leaves blank (SimData components/supplement.csv: NIST, or Joback proven on relatives)
            let mut supplement: std::collections::HashMap<(String, String), f64> = std::collections::HashMap::new();
            if let Ok(stxt) = std::fs::read_to_string(root.join("components").join("supplement.csv")) {
                let mut slines = stxt.lines();
                let scols = slines.next().map(parse_csv_row).unwrap_or_default();
                let si = |n: &str| scols.iter().position(|c| c == n);
                if let (Some(i_id), Some(i_prop), Some(i_val)) = (si("id"), si("property"), si("value")) {
                    for line in slines {
                        let parts = parse_csv_row(line);
                        if let (Some(id), Some(prop), Some(v)) = (parts.get(i_id), parts.get(i_prop), parts.get(i_val).and_then(|v| v.parse::<f64>().ok())) {
                            supplement.insert((id.clone(), prop.clone()), v);
                        }
                    }
                }
            }
            // R24: molecular formulas from SimData components/formulas.csv (chemicals, by CAS)
            let mut formula_map: std::collections::HashMap<String, String> = std::collections::HashMap::new();
            if let Ok(ftxt) = std::fs::read_to_string(root.join("components").join("formulas.csv")) {
                let mut flines = ftxt.lines();
                let fcols = flines.next().map(parse_csv_row).unwrap_or_default();
                if let (Some(fi), Some(ff)) = (fcols.iter().position(|c| c == "id"), fcols.iter().position(|c| c == "formula")) {
                    for line in flines {
                        let parts = parse_csv_row(line);
                        if let (Some(id), Some(f)) = (parts.get(fi), parts.get(ff)) {
                            if !id.is_empty() && !f.is_empty() {
                                formula_map.insert(id.clone(), f.clone());
                            }
                        }
                    }
                }
            }
            let p = root.join("components").join("components.csv");
            if let Ok(txt) = std::fs::read_to_string(&p) {
                let mut lines = txt.lines();
                if let Some(hdr) = lines.next() {
                    let cols = parse_csv_row(hdr);
                    let idx = |name: &str| cols.iter().position(|c| c == name);
                    let i_hf = idx("hf_ig_j_per_mol");
                    let i_s0 = idx("s_ig_j_per_mol_k");
                    let (i_tb, i_tc, i_pc, i_om) = (idx("tb_k"), idx("tc_k"), idx("pc_pa"), idx("omega"));
                    if let (Some(i_id), Some(i_name), Some(i_cas), Some(i_fam), Some(i_mw)) =
                        (idx("id"), idx("name"), idx("cas"), idx("family"), idx("mw_g_per_mol"))
                    {
                        for line in lines {
                            if line.trim().is_empty() {
                                continue;
                            }
                            let parts = parse_csv_row(line);
                            if parts.len() > i_mw.max(i_fam).max(i_cas) {
                                let id = parts[i_id].clone();
                                if id.is_empty() {
                                    continue;
                                }
                                let mw = parts[i_mw].parse::<f64>().unwrap_or(0.0);
                                let formula = formula_map.get(&id).cloned().unwrap_or_default();
                                let mut aliases = alias_map.remove(&id).unwrap_or_default();
                                let systematic = parts[i_name].clone();
                                let shown = display_map.get(&id).cloned().unwrap_or_else(|| systematic.clone());
                                if shown != systematic && !aliases.iter().any(|a| a.eq_ignore_ascii_case(&systematic)) {
                                    aliases.push(systematic.clone());
                                }
                                let sup = |prop: &str| supplement.get(&(id.clone(), prop.to_string())).copied();
                                let hf_ig = i_hf.and_then(|k| parts.get(k)).and_then(|s| s.trim().parse::<f64>().ok()).or_else(|| sup("hf_ig_j_per_mol"));
                                let s_ig = i_s0.and_then(|k| parts.get(k)).and_then(|s| s.trim().parse::<f64>().ok()).or_else(|| sup("s_ig_j_per_mol_k"));
                                let num = |i: Option<usize>| i.and_then(|k| parts.get(k)).and_then(|s| s.trim().parse::<f64>().ok()).filter(|v| v.is_finite());
                                out.push(CatalogComponent {
                                    name: shown,
                                    systematic_name: systematic,
                                    cas: parts[i_cas].clone(),
                                    family: parts[i_fam].clone(),
                                    mw,
                                    formula,
                                    aliases,
                                    hf_ig,
                                    s_ig,
                                    tb: num(i_tb),
                                    tc: num(i_tc),
                                    pc: num(i_pc),
                                    omega: num(i_om),
                                    id,
                                });
                            }
                        }
                    }
                }
            }
        }
        if out.is_empty() {
            for (id, cas, fam, mw) in [
                ("methane", "74-82-8", "n-paraffin", 16.0425),
                ("ethane", "74-84-0", "n-paraffin", 30.0690),
                ("propane", "74-98-6", "n-paraffin", 44.0956),
                ("butane", "106-97-8", "n-paraffin", 58.1222),
                ("2_methylpropane", "75-28-5", "iso-paraffin", 58.1222),
                ("pentane", "109-66-0", "n-paraffin", 72.1488),
                ("hexane", "110-54-3", "n-paraffin", 86.1754),
                ("heptane", "142-82-5", "n-paraffin", 100.2019),
                ("water", "7732-18-5", "inert", 18.0153),
                ("carbon_dioxide", "124-38-9", "inert", 44.0095),
                ("hydrogen_sulfide", "7783-06-4", "inert", 34.0809),
                ("ammonia", "7664-41-7", "inert", 17.0305),
                ("nitrogen", "7727-37-9", "inert", 28.0134),
                ("hydrogen", "1333-74-0", "inert", 2.0159),
                ("methanol", "67-56-1", "alcohol", 32.0419),
                ("ethanol", "64-17-5", "alcohol", 46.0684),
                ("ethylene_glycol", "107-21-1", "glycol", 62.0678),
                ("methyldiethanolamine", "105-59-9", "amine", 119.1622),
                ("diethanolamine", "111-42-2", "amine", 105.1356),
                ("sodium_hydroxide", "1310-73-2", "base", 39.9971),
            ] {
                out.push(CatalogComponent {
                    id: id.into(),
                    name: id.replace('_', " "),
                    systematic_name: id.replace('_', " "),
                    cas: cas.into(),
                    family: fam.into(),
                    mw,
                    formula: String::new(), // only SimData formulas (components/formulas.csv)
                    aliases: Vec::new(),
                    hf_ig: None,
                    s_ig: None,
                    tb: None,
                    tc: None,
                    pc: None,
                    omega: None,
                });
            }
        }
        out
    })
}

/// Resolve a component identifier, name, alias, or legacy spelling (`n-butane`, `carbon dioxide`) to a catalog entry.
/// Component presets of the Environment > Components tab (SimData ids; a test checks each one exists) (R29).
pub const COMPONENT_PRESETS: [(&str, &[&str]); 3] = [
    ("Natural Gas", &["methane", "ethane", "propane", "butane", "carbon_dioxide", "nitrogen"]),
    ("LPG", &["ethane", "propane", "2_methylpropane", "butane", "pentane"]),
    ("Sour Gas", &["water", "ammonia", "hydrogen_sulfide", "carbon_dioxide"]),
];

pub fn find_catalog_component(ident: &str) -> Option<&'static CatalogComponent> {
    let key = ident.trim().to_ascii_lowercase();
    if key.is_empty() {
        return None;
    }
    let mut variants = vec![key.clone(), key.replace(' ', "_"), key.replace('_', " "), key.replace('-', "")];
    for pfx in ["n-", "n_", "n "] {
        if let Some(rest) = key.strip_prefix(pfx) {
            variants.push(rest.to_string());
        }
    }
    let cat = load_component_catalog();
    for v in &variants {
        if let Some(c) = cat.iter().find(|c| {
            c.id.eq_ignore_ascii_case(v)
                || c.name.eq_ignore_ascii_case(v)
                || c.cas.eq_ignore_ascii_case(v)
                || c.formula.eq_ignore_ascii_case(v)
                || c.aliases.iter().any(|a| a.eq_ignore_ascii_case(v))
        }) {
            return Some(c);
        }
    }
    None
}

/// Return molecular weight (g/mol) for any SimData id, name, alias, or legacy identifier.
pub fn component_mw(ident: &str) -> Option<f64> {
    find_catalog_component(ident).map(|c| c.mw).filter(|mw| *mw > 0.0)
}

/// Return SimData COSTALD standard liquid density known-issue messages affecting any
/// component id or CAS in `comp_ids_or_cas` (read from `catalog/known_issues.csv`).
pub fn costald_known_issues(comp_ids_or_cas: &[&str]) -> Vec<String> {
    static ISSUES: std::sync::OnceLock<Vec<(String, String)>> = std::sync::OnceLock::new();
    let list = ISSUES.get_or_init(|| {
        let mut out = Vec::new();
        let Some(root) = find_simdata_root() else { return out };
        let Ok(txt) = std::fs::read_to_string(root.join("catalog").join("known_issues.csv")) else { return out };
        let mut lines = txt.lines();
        let Some(header_line) = lines.next() else { return out };
        let headers = parse_csv_row(header_line);
        let i_kind = headers.iter().position(|h| h == "kind");
        let i_subj = headers.iter().position(|h| h == "subject");
        let i_issue = headers.iter().position(|h| h == "issue");
        let (Some(ik), Some(isub), Some(ii)) = (i_kind, i_subj, i_issue) else { return out };
        for line in lines {
            if line.trim().is_empty() {
                continue;
            }
            let row = parse_csv_row(line);
            if row.get(ik).map(String::as_str) == Some("costald_density") {
                if let (Some(subj), Some(issue)) = (row.get(isub), row.get(ii)) {
                    out.push((subj.clone(), issue.clone()));
                }
            }
        }
        out
    });
    let mut hits = Vec::new();
    for key in comp_ids_or_cas {
        let cas = find_catalog_component(key).map(|c| c.cas.as_str()).unwrap_or(*key);
        for (subj, msg) in list {
            if subj == cas && !hits.iter().any(|h| h == msg) {
                hits.push(msg.clone());
            }
        }
    }
    hits
}

/// Search SimData components by id, name, alias, formula, CAS, or family.
pub fn search_components(query: &str, limit: usize) -> Vec<&'static CatalogComponent> {
    let q = query.trim().to_ascii_lowercase();
    let cat = load_component_catalog();
    if q.is_empty() {
        return cat.iter().take(limit).collect();
    }
    let mut scored: Vec<(u8, &'static CatalogComponent)> = cat
        .iter()
        .filter_map(|c| {
            let id = c.id.to_ascii_lowercase();
            let name = c.name.to_ascii_lowercase();
            let cas = c.cas.to_ascii_lowercase();
            let fam = c.family.to_ascii_lowercase();
            let form = c.formula.to_ascii_lowercase();
            if id == q
                || name == q
                || form == q
                || cas == q
                || c.aliases.iter().any(|a| a.eq_ignore_ascii_case(&q))
            {
                Some((0, c))
            } else if id.starts_with(&q)
                || name.starts_with(&q)
                || form.starts_with(&q)
                || c.aliases.iter().any(|a| a.to_ascii_lowercase().starts_with(&q))
            {
                Some((1, c))
            } else if id.contains(&q)
                || name.contains(&q)
                || form.contains(&q)
                || cas.contains(&q)
                || fam.contains(&q)
                || c.aliases.iter().any(|a| a.to_ascii_lowercase().contains(&q))
            {
                Some((2, c))
            } else {
                None
            }
        })
        .collect();
    scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));
    scored.into_iter().take(limit).map(|(_, c)| c).collect()
}

#[cfg(test)]
mod r29_names {
    use super::*;

    fn have_simdata() -> bool {
        find_simdata_root().is_some()
    }

    #[test]
    fn every_preset_component_is_in_simdata() {
        if !have_simdata() {
            return;
        }
        for (preset, ids) in COMPONENT_PRESETS {
            for id in ids {
                assert!(load_component_catalog().iter().any(|c| c.id == *id), "{preset}: {id} is not a SimData id");
            }
        }
    }

    #[test]
    fn common_name_is_shown_and_both_names_search() {
        if !have_simdata() {
            return;
        }
        let c = find_catalog_component("2_methylpropane").expect("isobutane");
        assert_eq!(c.name, "isobutane");
        assert_eq!(c.systematic_name, "2-methylpropane");
        assert_eq!(search_components("isobutane", 5).first().map(|c| c.id.as_str()), Some("2_methylpropane"));
        assert_eq!(search_components("2-methylpropane", 5).first().map(|c| c.id.as_str()), Some("2_methylpropane"));
        assert_eq!(find_catalog_component("MEK").map(|c| c.id.as_str()), Some("2_butanone"));
    }

    #[test]
    fn supplement_fills_blank_entropy() {
        if !have_simdata() {
            return;
        }
        assert!(find_catalog_component("squalane").and_then(|c| c.s_ig).is_some_and(|v| (v - 1266.84).abs() < 0.01));
        assert!(find_catalog_component("2_methylpropane").and_then(|c| c.s_ig).is_some_and(|v| (v - 295.34).abs() < 0.01));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r24_every_catalog_component_has_its_simdata_formula() {
        let Some(root) = find_simdata_root() else { return };
        if !root.join("components").join("formulas.csv").exists() {
            return;
        }
        let cat = load_component_catalog();
        assert_eq!(find_catalog_component("1_butene").map(|c| c.formula.as_str()), Some("C4H8"));
        assert_eq!(find_catalog_component("propane").map(|c| c.formula.as_str()), Some("C3H8"));
        let blank: Vec<&str> = cat.iter().filter(|c| c.formula.is_empty()).map(|c| c.id.as_str()).collect();
        assert!(blank.is_empty(), "no formula: {blank:?}");
    }

    #[test]
    fn checker_reports_methods_and_validates_csvs() {
        let Some(root) = find_simdata_root() else { return };
        let report = run_check(&root).expect("check_data_prep.py --json");
        assert!(report.methods.len() >= 13, "expected >= 13 methods, got {}", report.methods.len());
        assert!(report.methods.iter().any(|m| m.id == "amine_reactions"));
        assert!(report.methods.iter().any(|m| m.id == "sws107_streams"));

        let tmp = std::env::temp_dir().join("flowdraft_d1_test");
        let _ = std::fs::create_dir_all(&tmp);

        // Invalid CSV (missing provenance / empty verified_by) must fail validation.
        let bad = tmp.join("bad_amine.csv");
        std::fs::write(
            &bad,
            "system,reaction,parameter,value,units,form_of_equation,validity_range,source,DOI,table_page,verified_by\nMDEA,MDEA+H+,a,1.0,-,lnK=a,298-350K,Test,10.1/x,Table 1,\n",
        )
        .unwrap();
        let res_bad = validate_csv(&root, "amine_reactions", &bad).expect("validate bad");
        assert!(!res_bad.ok);
        assert!(!res_bad.errors.is_empty());

        // Valid CSV must pass validation without touching SimData.
        let good = tmp.join("good_amine.csv");
        std::fs::write(
            &good,
            "system,reaction,parameter,value,units,form_of_equation,validity_range,source,DOI,table_page,verified_by\nMDEA,MDEA+H+,a,1.0,-,lnK=a,298-350K,Test,10.1/x,Table 1,NP 2026-12-04\n",
        )
        .unwrap();
        let res_good = validate_csv(&root, "amine_reactions", &good).expect("validate good");
        assert!(res_good.ok, "errors: {:?}", res_good.errors);
        assert_eq!(res_good.rows, 1);
    }

    #[test]
    fn catalog_loads_all_simdata_components_aliases_and_quoted_rows() {
        let cat = load_component_catalog();
        assert!(cat.len() >= 400, "expected >= 400 SimData components, got {}", cat.len());

        // Quoted comma-containing name ("2,2-dimethylbutane") parses MW accurately without shifting columns.
        let dmb = find_catalog_component("22_dimethylbutane").expect("22_dimethylbutane missing");
        assert_eq!(dmb.systematic_name, "2,2-dimethylbutane");
        assert_eq!(dmb.name, "neohexane"); // R29: shown by its common name

        // Formula, alias, CAS, and chemical-name lookups resolve canonical SimData components.
        for (q, expected_id) in [
            ("CH4", "methane"),
            ("CO2", "carbon_dioxide"),
            ("H2S", "hydrogen_sulfide"),
            ("H2O", "water"),
            ("MEG", "ethylene_glycol"),
            ("heptane", "heptane"),
        ] {
            let hits = search_components(q, 10);
            assert!(hits.iter().any(|c| c.id == expected_id), "query {q:?} did not find {expected_id:?}: {:?}", hits.iter().map(|h| &h.id).collect::<Vec<_>>());
        }
        assert!(component_mw("carbon dioxide").is_some_and(|mw| (mw - 44.0095).abs() < 0.05));
        assert!(component_mw("n-butane").is_some_and(|mw| (mw - 58.1222).abs() < 0.05));
        let issues = costald_known_issues(&["methane", "ethane"]);
        assert!(!issues.is_empty(), "expected COSTALD known issue for methane (74-82-8)");
    }
}
