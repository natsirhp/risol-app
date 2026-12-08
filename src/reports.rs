//! R21 Engineering reports: Stream, Block, Environment, Column, Heat & Material Balance,
//! Utility Summary, Equipment List, and Warnings, exported to HTML, CSV, XLSX, and PDF.

use std::fmt::Write as _;

use crate::flowsheet::{stream_table, StreamTable};
use crate::model::Document;
use crate::process::{StreamRole, UnitOpKind};
use crate::unitset::{DisplayQuantity, UnitCtx};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportKind {
    Stream,
    Block,
    Environment,
    Column,
    HeatAndMaterialBalance,
    UtilitySummary,
    EquipmentList,
    Warnings,
}

impl ReportKind {
    pub const ALL: [ReportKind; 8] = [
        ReportKind::Stream,
        ReportKind::Block,
        ReportKind::Environment,
        ReportKind::Column,
        ReportKind::HeatAndMaterialBalance,
        ReportKind::UtilitySummary,
        ReportKind::EquipmentList,
        ReportKind::Warnings,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ReportKind::Stream => "Stream Report",
            ReportKind::Block => "Block Report",
            ReportKind::Environment => "Environment & Components",
            ReportKind::Column => "Column Report",
            ReportKind::HeatAndMaterialBalance => "Heat & Material Balance",
            ReportKind::UtilitySummary => "Utility Summary",
            ReportKind::EquipmentList => "Equipment List",
            ReportKind::Warnings => "Warnings & Messages",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            ReportKind::Stream => "stream",
            ReportKind::Block => "block",
            ReportKind::Environment => "environment",
            ReportKind::Column => "column",
            ReportKind::HeatAndMaterialBalance => "hmb",
            ReportKind::UtilitySummary => "utility",
            ReportKind::EquipmentList => "equipment",
            ReportKind::Warnings => "warnings",
        }
    }

    pub fn from_key(s: &str) -> Option<Self> {
        let low = s.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|k| k.key() == low || k.label().eq_ignore_ascii_case(&low))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportHeader {
    pub project: String,
    pub case_name: String,
    pub author: String,
    pub revision: String,
    pub notes: String,
}

impl Default for ReportHeader {
    fn default() -> Self {
        Self {
            project: "RiSol Process Simulation".into(),
            case_name: "Base Case".into(),
            author: "".into(),
            revision: "Rev 0".into(),
            notes: "".into(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ReportTable {
    pub title: String,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

pub fn build_report(doc: &Document, page: usize, kind: ReportKind) -> ReportTable {
    let u = UnitCtx::new(doc.unit_set, &doc.custom_units);
    let sf = doc.sig_figs.unwrap_or(4);
    let results = doc.results.as_ref();
    let p = &doc.pages[page.min(doc.pages.len().saturating_sub(1))];

    match kind {
        ReportKind::Stream => {
            let st = stream_table(doc);
            let mut headers = vec!["Property".into()];
            headers.extend(st.columns.iter().cloned());
            let mut rows: Vec<Vec<String>> = st
                .rows
                .into_iter()
                .map(|(lbl, cells)| {
                    let mut r = vec![lbl];
                    r.extend(cells);
                    r
                })
                .collect();
            if let Some(res) = results {
                let col_streams: Vec<Option<&crate::flowsheet::StreamResult>> = st
                    .columns
                    .iter()
                    .map(|name| {
                        p.connectors
                            .iter()
                            .find(|c| c.stream.as_ref().is_some_and(|s| &s.name == name))
                            .and_then(|c| res.streams.get(&c.id.0.to_string()))
                    })
                    .collect();
                let num_of = |sr: &crate::flowsheet::StreamResult, k: &str| {
                    sr.extra.get(k).and_then(|v| v.as_f64().or_else(|| v.get("siValue").and_then(|x| x.as_f64())))
                };
                for (lbl, key, dq) in [
                    ("Enthalpy Flow", "enthalpy_flow", Some(DisplayQuantity::Duty)),
                    ("Mass Cp", "mass_cp", Some(DisplayQuantity::MassHeatCapacity)),
                    ("Dynamic Viscosity (Liq)", "dynamic_viscosity_liquid", Some(DisplayQuantity::DynamicViscosity)),
                    ("Dynamic Viscosity (Vap)", "dynamic_viscosity_vapour", Some(DisplayQuantity::DynamicViscosity)),
                    ("Surface Tension", "surface_tension", Some(DisplayQuantity::SurfaceTension)),
                    ("Net Heating Value (Vol)", "net_ideal_gas_heating_value_vol", Some(DisplayQuantity::HeatingValueVol)),
                ] {
                    if col_streams.iter().flatten().any(|sr| num_of(sr, key).is_some()) {
                        let unit_lbl = dq.map(|q| format!(" ({})", u.unit(q))).unwrap_or_default();
                        let mut row = vec![format!("{lbl}{unit_lbl}")];
                        for sr_opt in &col_streams {
                            let cell = sr_opt
                                .and_then(|sr| num_of(sr, key))
                                .map(|v| match dq {
                                    Some(q) => u.format_with_sig_figs(v, q, sf).split_whitespace().next().unwrap_or("—").to_string(),
                                    None => format!("{v:.4}"),
                                })
                                .unwrap_or_else(|| "—".into());
                            row.push(cell);
                        }
                        rows.push(row);
                    }
                }
                if col_streams.iter().flatten().any(|sr| sr.extra.get("speciation").and_then(|sp| sp.get("pH")).is_some()) {
                    let mut row = vec!["Aqueous pH".into()];
                    for sr_opt in &col_streams {
                        let ph = sr_opt
                            .and_then(|sr| sr.extra.get("speciation"))
                            .and_then(|sp| sp.get("pH"))
                            .and_then(|v| v.as_f64().or_else(|| v.get("siValue").and_then(|x| x.as_f64())))
                            .map(|v| format!("{v:.3}"))
                            .unwrap_or_else(|| "—".into());
                        row.push(ph);
                    }
                    rows.push(row);
                }
            }
            ReportTable { title: kind.label().into(), headers, rows }
        }
        ReportKind::Block => {
            let headers = vec!["Tag".into(), "Type".into(), "Duty".into(), "Power".into(), "Status".into()];
            let mut rows = Vec::new();
            for s in p.shapes.iter().filter(|s| s.unit_op.is_some()) {
                let op = s.unit_op.as_ref().unwrap();
                let tag = if s.tag().is_empty() { format!("B-{}", s.id.0) } else { s.tag() };
                let br = results.and_then(|r| r.blocks.get(&s.id.0.to_string()));
                let duty = br.and_then(|b| b.duty).map(|v| u.format_with_sig_figs(v, DisplayQuantity::Duty, sf)).unwrap_or_else(|| "—".into());
                let power = br.and_then(|b| b.power).map(|v| u.format_with_sig_figs(v, DisplayQuantity::Power, sf)).unwrap_or_else(|| "—".into());
                let status = br.and_then(|b| b.status.as_deref()).unwrap_or("unsolved").to_string();
                rows.push(vec![tag, op.catalog.clone().unwrap_or_else(|| op.kind.as_str().into()), duty, power, status]);
            }
            ReportTable { title: kind.label().into(), headers, rows }
        }
        ReportKind::Environment => {
            let headers = vec!["Item".into(), "Value".into()];
            let mut rows = vec![
                vec!["Property Package".into(), doc.environment.property_package.clone()],
                vec!["Unit Set".into(), format!("{:?}", doc.unit_set)],
                vec!["Reference T / P".into(), format!("{} K / {} Pa", doc.ref_conditions.std_vap_temp_k, doc.ref_conditions.std_vap_pressure_pa)],
                vec!["Sig Figs".into(), doc.sig_figs.unwrap_or(4).to_string()],
                vec!["Components".into(), doc.components.iter().map(|c| c.id.as_str()).collect::<Vec<_>>().join(", ")],
            ];
            for k in &doc.environment.binary_interactions {
                rows.push(vec![format!("BIP {} - {}", k.a, k.b), format!("{:.6}", k.kij)]);
            }
            ReportTable { title: kind.label().into(), headers, rows }
        }
        ReportKind::Column => {
            let headers = vec![
                "Column / Stage".into(),
                format!("Stages / T ({})", u.unit(DisplayQuantity::Temperature)),
                format!("Cond / P ({})", u.unit(DisplayQuantity::Pressure)),
                format!("Reb / L ({})", u.unit(DisplayQuantity::MolarFlow)),
                format!("Cond Duty / V ({})", u.unit(DisplayQuantity::MolarFlow)),
                "Reb Duty / Eff · %Flood".into(),
                "Liq x | Vap y".into(),
            ];
            let mut rows = Vec::new();
            let fval = |v: &serde_json::Value| v.as_f64().or_else(|| v.get("siValue").and_then(|x| x.as_f64()));
            for s in p.shapes.iter() {
                if let Some(op) = s.unit_op.as_ref().filter(|o| o.kind == UnitOpKind::Column) {
                    let tag = if s.tag().is_empty() { format!("T-{}", s.id.0) } else { s.tag() };
                    let (stages, cond, reb) = op
                        .column
                        .as_ref()
                        .map(|c| (c.stages.to_string(), c.condenser.clone(), c.reboiler.to_string()))
                        .unwrap_or_else(|| ("—".into(), "—".into(), "—".into()));
                    let br = results.and_then(|r| r.blocks.get(&s.id.0.to_string()));
                    let qc = br.and_then(|b| b.extra.get("condenser_duty")).and_then(fval).map(|v| u.format_with_sig_figs(v, DisplayQuantity::Duty, sf)).unwrap_or_else(|| "—".into());
                    let qr = br.and_then(|b| b.extra.get("reboiler_duty")).and_then(fval).map(|v| u.format_with_sig_figs(v, DisplayQuantity::Duty, sf)).unwrap_or_else(|| "—".into());
                    let max_fl = br.and_then(|b| b.extra.get("max_flooding_pct")).and_then(fval).map(|v| format!(" · {v:.1}%")).unwrap_or_default();
                    rows.push(vec![tag.clone(), stages, cond, reb, qc, format!("{qr}{max_fl}"), "—".into()]);
                    if let Some(st_arr) = br.and_then(|b| b.extra.get("stages")).and_then(|v| v.as_array()) {
                        for st in st_arr {
                            let idx = st.get("stage").and_then(|v| v.as_u64()).map(|n| format!("{tag} Stage {n}")).unwrap_or_else(|| format!("{tag} Stage"));
                            let t_s = st.get("T").and_then(fval).map(|v| u.format_with_sig_figs(v, DisplayQuantity::Temperature, sf)).unwrap_or_else(|| "—".into());
                            let p_s = st.get("P").and_then(fval).map(|v| u.format_with_sig_figs(v, DisplayQuantity::Pressure, sf)).unwrap_or_else(|| "—".into());
                            let l_s = st.get("L").and_then(fval).map(|v| u.format_with_sig_figs(v, DisplayQuantity::MolarFlow, sf)).unwrap_or_else(|| "—".into());
                            let v_s = st.get("V").and_then(fval).map(|v| u.format_with_sig_figs(v, DisplayQuantity::MolarFlow, sf)).unwrap_or_else(|| "—".into());
                            let eff_s = st.get("efficiency").and_then(fval).map(|v| format!("{v:.3}")).unwrap_or_else(|| "—".into());
                            let fl_s = st.get("flooding_pct").and_then(fval).map(|v| format!(" · {v:.1}%")).unwrap_or_default();
                            let xy = st
                                .get("x")
                                .and_then(|v| v.as_object())
                                .map(|xo| {
                                    xo.iter()
                                        .filter_map(|(c, xv)| {
                                            let xf = fval(xv)?;
                                            let yf = st.get("y").and_then(|y| y.get(c)).and_then(fval);
                                            Some(match yf {
                                                Some(yv) => format!("{c}:{xf:.3}/{yv:.3}"),
                                                None => format!("{c}:{xf:.3}"),
                                            })
                                        })
                                        .collect::<Vec<_>>()
                                        .join(" ")
                                })
                                .unwrap_or_else(|| "—".into());
                            rows.push(vec![idx, t_s, p_s, l_s, v_s, format!("{eff_s}{fl_s}"), xy]);
                        }
                    }
                }
            }
            ReportTable { title: kind.label().into(), headers, rows }
        }
        ReportKind::HeatAndMaterialBalance => {
            let headers = vec!["Category".into(), "Object".into(), "Molar Flow".into(), "Mass Flow".into(), "Enthalpy / Duty".into()];
            let mut rows = Vec::new();
            for c in &p.connectors {
                let Some(st) = c.stream.as_ref().filter(|s| s.role == StreamRole::Material) else { continue };
                let sr = results.and_then(|r| r.streams.get(&c.id.0.to_string()));
                let mf = sr.and_then(|r| r.flow_molar).map(|v| u.format_with_sig_figs(v, DisplayQuantity::MolarFlow, sf)).unwrap_or_else(|| "—".into());
                let ms = sr.and_then(|r| r.flow_mass).map(|v| u.format_with_sig_figs(v, DisplayQuantity::MassFlow, sf)).unwrap_or_else(|| "—".into());
                let hf = sr.and_then(|r| r.extra.get("enthalpy_flow")).and_then(|v| v.as_f64()).map(|v| u.format_with_sig_figs(v, DisplayQuantity::Duty, sf)).unwrap_or_else(|| "—".into());
                rows.push(vec!["Stream".into(), st.name.clone(), mf, ms, hf]);
            }
            for s in p.shapes.iter().filter(|s| s.unit_op.is_some()) {
                let br = results.and_then(|r| r.blocks.get(&s.id.0.to_string()));
                if let Some(q) = br.and_then(|b| b.duty.or(b.power)) {
                    rows.push(vec!["Block".into(), s.tag(), "—".into(), "—".into(), u.format_with_sig_figs(q, DisplayQuantity::Duty, sf)]);
                }
            }
            ReportTable { title: kind.label().into(), headers, rows }
        }
        ReportKind::UtilitySummary => {
            let headers = vec!["Equipment".into(), "Service".into(), "Load".into(), "Type".into()];
            let mut rows = Vec::new();
            for s in p.shapes.iter().filter(|s| s.unit_op.is_some()) {
                let br = results.and_then(|r| r.blocks.get(&s.id.0.to_string()));
                if let Some(q) = br.and_then(|b| b.duty) {
                    let kind_lbl = if q >= 0.0 { "Heating" } else { "Cooling" };
                    rows.push(vec![s.tag(), "Thermal".into(), u.format_with_sig_figs(q, DisplayQuantity::Duty, sf), kind_lbl.into()]);
                }
                if let Some(w) = br.and_then(|b| b.power) {
                    let kind_lbl = if w >= 0.0 { "Power Input" } else { "Power Generated" };
                    rows.push(vec![s.tag(), "Shaft".into(), u.format_with_sig_figs(w, DisplayQuantity::Power, sf), kind_lbl.into()]);
                }
            }
            ReportTable { title: kind.label().into(), headers, rows }
        }
        ReportKind::EquipmentList => {
            let headers = vec!["Tag".into(), "UnitOp".into(), "Description".into(), "Key Params".into()];
            let mut rows = Vec::new();
            for s in p.shapes.iter().filter(|s| s.unit_op.is_some()) {
                let op = s.unit_op.as_ref().unwrap();
                let desc = s.data.iter().find(|f| f.label == "Description").map(|f| f.value.clone()).unwrap_or_default();
                let params = op
                    .params
                    .iter()
                    .filter(|pm| !pm.value.trim().is_empty())
                    .map(|pm| format!("{}={} {}", pm.label, pm.value, pm.unit).trim().to_string())
                    .collect::<Vec<_>>()
                    .join("; ");
                rows.push(vec![s.tag(), op.catalog.clone().unwrap_or_else(|| op.kind.as_str().into()), desc, params]);
            }
            ReportTable { title: kind.label().into(), headers, rows }
        }
        ReportKind::Warnings => {
            let headers = vec!["Severity".into(), "Code".into(), "Object".into(), "Message".into()];
            let mut rows = Vec::new();
            if let Some(r) = results {
                if let Some(run) = &r.run {
                    for w in &run.warnings {
                        rows.push(vec![format!("{:?}", w.severity), w.code.clone(), w.object.clone(), w.message.clone()]);
                    }
                }
                for m in &r.messages {
                    if rows.is_empty() {
                        rows.push(vec![format!("{:?}", m.level), "—".into(), m.target.clone().unwrap_or_default(), m.text.clone()]);
                    }
                }
            }
            ReportTable { title: kind.label().into(), headers, rows }
        }
    }
}

pub fn to_html(table: &ReportTable, hdr: &ReportHeader) -> String {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let mut out = String::new();
    let _ = writeln!(out, "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{}</title>", esc(&table.title));
    let _ = writeln!(
        out,
        "<style>body{{font-family:Segoe UI,Arial,sans-serif;margin:28px;color:#1b242c}}h1{{color:#1d4f91;margin-bottom:4px}}.meta{{font-size:13px;color:#555;margin-bottom:18px}}table{{border-collapse:collapse;width:100%;font-size:13px}}th,td{{border:1px solid #d0d7de;padding:6px 10px;text-align:left}}th{{background:#f0f4f8;font-weight:600}}tr:nth-child(even){{background:#fafbfc}}</style></head><body>"
    );
    let _ = writeln!(out, "<h1>{}</h1>", esc(&table.title));
    let _ = writeln!(
        out,
        "<div class=\"meta\"><b>Project:</b> {} &nbsp;|&nbsp; <b>Case:</b> {} &nbsp;|&nbsp; <b>Author:</b> {} &nbsp;|&nbsp; <b>Revision:</b> {}</div>",
        esc(&hdr.project),
        esc(&hdr.case_name),
        esc(&hdr.author),
        esc(&hdr.revision)
    );
    if !hdr.notes.trim().is_empty() {
        let _ = writeln!(out, "<p class=\"meta\">{}</p>", esc(&hdr.notes));
    }
    let _ = writeln!(out, "<table><thead><tr>");
    for h in &table.headers {
        let _ = write!(out, "<th>{}</th>", esc(h));
    }
    let _ = writeln!(out, "</tr></thead><tbody>");
    for r in &table.rows {
        let _ = write!(out, "<tr>");
        for cell in r {
            let _ = write!(out, "<td>{}</td>", esc(cell));
        }
        let _ = writeln!(out, "</tr>");
    }
    let _ = writeln!(out, "</tbody></table></body></html>");
    out
}

fn to_stream_table(headers: &[String], rows: &[Vec<String>]) -> StreamTable {
    let cols = if headers.len() > 1 { headers[1..].to_vec() } else { headers.to_vec() };
    let st_rows = rows
        .iter()
        .map(|r| {
            let k = r.first().cloned().unwrap_or_default();
            let v = if r.len() > 1 { r[1..].to_vec() } else { Vec::new() };
            (k, v)
        })
        .collect();
    StreamTable { columns: cols, rows: st_rows }
}

pub fn to_csv(table: &ReportTable, hdr: &ReportHeader) -> String {
    let mut out = format!("# {},Project: {},Case: {},Author: {},Revision: {}\n", table.title, hdr.project, hdr.case_name, hdr.author, hdr.revision);
    let st = to_stream_table(&table.headers, &table.rows);
    out.push_str(&st.to_csv());
    out
}

pub fn to_xlsx(table: &ReportTable, hdr: &ReportHeader) -> Vec<u8> {
    let mut rows = vec![vec![format!("Project: {}", hdr.project), format!("Case: {}", hdr.case_name), format!("Author: {}", hdr.author), format!("Rev: {}", hdr.revision)]];
    rows.extend(table.rows.clone());
    let st = to_stream_table(&table.headers, &rows);
    st.to_xlsx()
}

pub fn to_pdf(table: &ReportTable, hdr: &ReportHeader) -> Vec<u8> {
    let esc_pdf = |s: &str| {
        s.chars()
            .map(|c| match c {
                '\\' => "\\\\".into(),
                '(' => "\\(".into(),
                ')' => "\\)".into(),
                c if c.is_ascii() => c.to_string(),
                _ => " ".into(),
            })
            .collect::<String>()
    };
    let mut lines = vec![
        format!("{} - {} ({})", table.title, hdr.project, hdr.case_name),
        format!("Author: {}   Revision: {}", hdr.author, hdr.revision),
        String::new(),
        table.headers.join(" | "),
        "-".repeat(80),
    ];
    for r in &table.rows {
        lines.push(r.join(" | "));
    }
    let mut stream = String::from("BT\n/F1 10 Tf\n");
    let mut y = 760.0_f32;
    for line in lines.iter().take(48) {
        let _ = writeln!(stream, "1 0 0 1 42 {y:.1} Tm ({}) Tj", esc_pdf(line));
        y -= 14.0;
    }
    stream.push_str("ET\n");
    let stream_bytes = stream.as_bytes();
    let objs = [
        "1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n".to_string(),
        "2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n".to_string(),
        "3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >> endobj\n".to_string(),
        "4 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> endobj\n".to_string(),
        format!("5 0 obj << /Length {} >> stream\n{stream}endstream endobj\n", stream_bytes.len()),
    ];
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![0usize];
    for o in &objs {
        offsets.push(pdf.len());
        pdf.extend_from_slice(o.as_bytes());
    }
    let xref_pos = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for off in offsets.iter().skip(1) {
        pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(format!("trailer << /Size {} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n", objs.len() + 1).as_bytes());
    pdf
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::example::{example_document};

    #[test]
    fn r21_reports_render_html_csv_xlsx_pdf() {
        let doc = example_document();
        let hdr = ReportHeader::default();
        for kind in ReportKind::ALL {
            let tbl = build_report(&doc, 0, kind);
            assert!(!tbl.headers.is_empty());
            let html = to_html(&tbl, &hdr);
            assert!(html.contains("<table") && html.contains("<h1>"));
            let csv = to_csv(&tbl, &hdr);
            assert!(csv.contains(&hdr.project));
            let xlsx = to_xlsx(&tbl, &hdr);
            assert!(xlsx.starts_with(b"PK\x03\x04"));
            let pdf = to_pdf(&tbl, &hdr);
            assert!(pdf.starts_with(b"%PDF-1.4") && pdf.ends_with(b"%%EOF\n"));
        }
    }

    #[test]
    fn p4_column_report_emits_stage_table_and_stream_props() {
        use crate::example::process_example_document;
        use crate::flowsheet::{apply_results, BlockResult, ResultStatus, ResultsFile, StreamResult};

        let mut doc = process_example_document();
        let stream_id = doc.pages[0].connectors[0].id;
        let col_shape_id = doc.pages[0].shapes.iter().find(|s| s.unit_op.as_ref().is_some_and(|u| u.kind == UnitOpKind::Column)).map(|s| s.id);
        let blk_id = col_shape_id.unwrap_or_else(|| doc.pages[0].shapes.iter().find(|s| s.unit_op.is_some()).unwrap().id);
        if col_shape_id.is_none() {
            doc.pages[0].shape_mut(blk_id).unwrap().unit_op.as_mut().unwrap().kind = UnitOpKind::Column;
        }

        let mut sr = StreamResult { t: Some(310.0), p: Some(150_000.0), flow_molar: Some(5.0), ..Default::default() };
        sr.extra.insert("enthalpy_flow".into(), serde_json::json!(42_000.0));
        sr.extra.insert("dynamic_viscosity_liquid".into(), serde_json::json!(0.0005));
        sr.extra.insert("surface_tension".into(), serde_json::json!(0.02));
        sr.extra.insert("speciation".into(), serde_json::json!({ "pH": 8.25 }));

        let mut br = BlockResult::default();
        br.extra.insert(
            "stages".into(),
            serde_json::json!([
                { "stage": 1, "T": 340.0, "P": 150000.0, "L": 12.0, "V": 18.0, "x": { "water": 0.2 }, "y": { "water": 0.45 } },
                { "stage": 2, "T": 360.0, "P": 155000.0, "L": 15.0, "V": 20.0, "x": { "water": 0.6 }, "y": { "water": 0.75 } }
            ]),
        );

        let mut res = ResultsFile::new(ResultStatus::Converged);
        res.streams.insert(stream_id.0.to_string(), sr);
        res.blocks.insert(blk_id.0.to_string(), br);
        apply_results(&mut doc, &res);

        let col_rep = build_report(&doc, 0, ReportKind::Column);
        assert!(col_rep.rows.iter().any(|r| r.iter().any(|c| c.contains("Stage 1"))), "{:?}", col_rep.rows);
        assert!(col_rep.rows.iter().any(|r| r.iter().any(|c| c.contains("Stage 2"))), "{:?}", col_rep.rows);

        let st_rep = build_report(&doc, 0, ReportKind::Stream);
        assert!(st_rep.rows.iter().any(|r| r[0].contains("Surface Tension") || r[0].contains("Aqueous pH")), "{:?}", st_rep.rows);
    }
}
