//! R26: oil assays cut into pseudo-components, and pseudo-component constants estimated from any two of NBP, SG, MW.
//!
//! The methods are SimData's (`scripts/make_pseudo.py`, `scripts/estimate_pseudo.py`, registry entries
//! `assay_cut_splitting`, `pseudo_mw`, `pseudo_tc`, `pseudo_pc`, `pseudo_omega`, `pseudo_proxy` in
//! `catalog/correlations.yaml`): equal-volume cuts of the TBP curve, cut Tb by linear interpolation at the cut
//! mid-volume, cut SG from the assay; MW (Riazi-Daubert), Tc and Pc (Lee-Kesler) and omega (Kesler-Lee) from the
//! coefficients in SimData `components/assay/pseudo_coefficients.csv`. The hydrocarbon in `components.csv`
//! (formula with C and H only) with the nearest boiling point is the proxy that supplies ideal-gas data.
//! No coefficient lives here.

use crate::data_prep::CatalogComponent;
use crate::process::{Component, PseudoProps};
use serde::{Deserialize, Serialize};

/// Which correlation gives Tc and Pc (MW is Riazi-Daubert and omega Kesler-Lee for both).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CritMethod {
    #[default]
    LeeKesler,
    Twu,
}

impl CritMethod {
    pub const ALL: [CritMethod; 2] = [CritMethod::LeeKesler, CritMethod::Twu];
    pub fn label(self) -> &'static str {
        match self {
            CritMethod::LeeKesler => "Lee-Kesler",
            CritMethod::Twu => "Twu",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            CritMethod::LeeKesler => "lee_kesler",
            CritMethod::Twu => "twu",
        }
    }
}

/// One assay as typed by the user: a TBP curve (volume % distilled, temperature in K) and a bulk SG.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Assay {
    pub name: String,
    /// (volume % distilled, TBP temperature [K]), increasing. A D86 curve is converted to these on entry.
    pub points: Vec<(f64, f64)>,
    /// Specific gravity of the whole oil (60/60 °F), used for every cut.
    pub sg: f64,
    pub cuts: usize,
    #[serde(default)]
    pub method: CritMethod,
}

impl Default for Assay {
    fn default() -> Self {
        // The rows of SimData `components/assay/tbp_template.csv`; temperatures to be typed by the user.
        Self { name: "Crude-1".into(), points: Vec::new(), sg: 0.0, cuts: 8, method: CritMethod::LeeKesler }
    }
}

/// One row of SimData `components/assay/d86_tbp_coefficients.csv`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct D86Point {
    pub vol_percent: f64,
    pub a: f64,
    pub b: f64,
    pub d86_min_c: f64,
    pub d86_max_c: f64,
}

/// The D86 -> TBP reference points (Riazi-Daubert 1986, via SimData).
pub fn d86_points() -> Result<&'static [D86Point], String> {
    static CACHE: std::sync::OnceLock<Result<Vec<D86Point>, String>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| {
            let root = crate::data_prep::find_simdata_root().ok_or("SimData not found")?;
            let txt = std::fs::read_to_string(root.join("components/assay/d86_tbp_coefficients.csv")).map_err(|e| format!("d86_tbp_coefficients.csv: {e}"))?;
            let mut lines = txt.lines();
            let head = crate::data_prep::parse_csv_row(lines.next().unwrap_or_default());
            let col = |n: &str| head.iter().position(|h| h == n).ok_or(format!("d86_tbp_coefficients.csv has no {n} column"));
            let idx = [col("vol_percent")?, col("a")?, col("b")?, col("d86_min_c")?, col("d86_max_c")?];
            let mut out = Vec::new();
            for l in lines.filter(|l| !l.trim().is_empty()) {
                let f = crate::data_prep::parse_csv_row(l);
                let n = |i: usize| f.get(idx[i]).and_then(|v| v.trim().parse::<f64>().ok()).ok_or(format!("bad row: {l}"));
                out.push(D86Point { vol_percent: n(0)?, a: n(1)?, b: n(2)?, d86_min_c: n(3)?, d86_max_c: n(4)? });
            }
            Ok(out)
        })
        .as_ref()
        .map(|v| v.as_slice())
        .map_err(Clone::clone)
}

/// TBP [K] from a D86 temperature [K] at one of the reference recovery points; refuses other points and
/// temperatures outside the published range of that point.
pub fn d86_to_tbp_k(vol_percent: f64, t_d86_k: f64) -> Result<f64, String> {
    let pts = d86_points()?;
    let p = pts
        .iter()
        .find(|p| (p.vol_percent - vol_percent).abs() < 1e-9)
        .ok_or_else(|| format!("D86 converts only at {} vol%", pts.iter().map(|p| format!("{}", p.vol_percent)).collect::<Vec<_>>().join(", ")))?;
    let tc = crate::units::convert(t_d86_k, "K", "\u{b0}C")?;
    if tc < p.d86_min_c || tc > p.d86_max_c {
        return Err(format!("D86 {tc:.1} \u{b0}C at {} % is outside the published range {}-{} \u{b0}C", p.vol_percent, p.d86_min_c, p.d86_max_c));
    }
    Ok(p.a * t_d86_k.powf(p.b))
}

/// One cut, ready to become a component.
#[derive(Clone, Debug, PartialEq)]
pub struct Cut {
    pub id: String,
    pub vol_from: f64,
    pub vol_to: f64,
    pub tb: f64,
    pub sg: f64,
    pub mw: f64,
    pub tc: f64,
    pub pc: f64,
    pub omega: f64,
    pub proxy: String,
    pub mole_fraction: f64,
    pub zra: f64,
    pub cp: [f64; 3],
    pub method: CritMethod,
}

/// Coefficients of SimData `components/assay/pseudo_coefficients.csv`: correlation -> coefficient -> value.
pub fn coefficients() -> Result<&'static std::collections::HashMap<String, std::collections::HashMap<String, f64>>, String> {
    use std::collections::HashMap;
    static CACHE: std::sync::OnceLock<Result<HashMap<String, HashMap<String, f64>>, String>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| {
            let root = crate::data_prep::find_simdata_root().ok_or("SimData not found")?;
            let txt = std::fs::read_to_string(root.join("components/assay/pseudo_coefficients.csv")).map_err(|e| format!("pseudo_coefficients.csv: {e}"))?;
            let mut lines = txt.lines();
            let head = crate::data_prep::parse_csv_row(lines.next().unwrap_or_default());
            let col = |n: &str| head.iter().position(|h| h == n).ok_or(format!("pseudo_coefficients.csv has no {n} column"));
            let (ci, ki, vi) = (col("correlation")?, col("coefficient")?, col("value")?);
            let mut out: HashMap<String, HashMap<String, f64>> = HashMap::new();
            for l in lines.filter(|l| !l.trim().is_empty()) {
                let f = crate::data_prep::parse_csv_row(l);
                let v: f64 = f.get(vi).and_then(|v| v.trim().parse().ok()).ok_or(format!("bad value in: {l}"))?;
                out.entry(f[ci].clone()).or_default().insert(f[ki].clone(), v);
            }
            if out.is_empty() {
                return Err("SimData pseudo_coefficients.csv is empty".into());
            }
            Ok(out)
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// A pseudo-component's constants (SI except SG).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Estimate {
    pub tb_k: f64,
    pub sg: f64,
    pub mw: f64,
    pub tc_k: f64,
    pub pc_pa: f64,
    pub omega: f64,
    pub zra: f64,
    /// Ideal-gas Cp = cp[0] + cp[1]*T + cp[2]*T^2 [J/(mol K)].
    pub cp: [f64; 3],
}

/// Twu Tc [K] and Pc [bar] (SimData `twu_tc_pc`).
fn twu(tb: f64, sg: f64) -> Result<(f64, f64), String> {
    let k = coefficients()?;
    let q = |n: &str| k.get("twu_tc_pc").and_then(|m| m.get(n)).copied().ok_or(format!("SimData pseudo_coefficients.csv lacks twu_tc_pc.{n}"));
    let tc0 = tb / (q("t0")? + q("t1")? * tb + q("t2")? * tb * tb + q("t3")? * tb.powi(3) + q("t4")? * tb.powf(q("t5")?));
    let phi = 1.0 - tb / tc0;
    let sg0 = q("g0")? + q("g1")? * phi + q("g2")? * phi.powi(3) + q("g3")? * phi.powi(12);
    let pc0 = (q("p0")? + q("p1")? * phi.sqrt() + q("p2")? * phi + q("p3")? * phi * phi + q("p4")? * phi.powi(4)).powi(2);
    let vc0 = (q("v0")? + q("v1")? * phi + q("v2")? * phi.powi(3) + q("v3")? * phi.powi(14)).powf(q("v4")?);
    let rt = tb.powf(-0.5);
    let dst = (q("e_t")? * (sg0 - sg)).exp() - 1.0;
    let ft = dst * (q("ft0")? * rt + (q("ft1")? + q("ft2")? * rt) * dst);
    let tc = tc0 * ((1.0 + 2.0 * ft) / (1.0 - 2.0 * ft)).powi(2);
    let dsp = (q("e_p")? * (sg0 - sg)).exp() - 1.0;
    let dsv = (q("e_v")? * (sg0 * sg0 - sg * sg)).exp() - 1.0;
    let fv = dsv * (q("fv0")? * rt + (q("fv1")? + q("fv2")? * rt) * dsv);
    let vc = vc0 * ((1.0 + 2.0 * fv) / (1.0 - 2.0 * fv)).powi(2);
    let fp = dsp * ((q("fp0")? + q("fp1")? * rt + q("fp2")? * tb) + (q("fp3")? + q("fp4")? * rt + q("fp5")? * tb) * dsp);
    let pc = pc0 * (tc / tc0) * (vc0 / vc) * ((1.0 + 2.0 * fp) / (1.0 - 2.0 * fp)).powi(2);
    Ok((tc, pc * q("out")?))
}

/// Fill the blanks from any two of NBP, SG and MW (given values are kept), Tc/Pc by Lee-Kesler. See [`estimate_with`].
pub fn estimate(tb: Option<f64>, sg: Option<f64>, mw: Option<f64>, tc: Option<f64>, pc_pa: Option<f64>, omega: Option<f64>) -> Result<Estimate, String> {
    estimate_with(CritMethod::LeeKesler, tb, sg, mw, tc, pc_pa, omega)
}

/// Fill the blanks from any two of NBP, SG and MW (given values are kept). SimData `scripts/estimate_pseudo.py`.
pub fn estimate_with(method: CritMethod, tb: Option<f64>, sg: Option<f64>, mw: Option<f64>, tc: Option<f64>, pc_pa: Option<f64>, omega: Option<f64>) -> Result<Estimate, String> {
    let k = coefficients()?;
    let get = |c: &str, n: &str| k.get(c).and_then(|m| m.get(n)).copied().ok_or(format!("SimData pseudo_coefficients.csv lacks {c}.{n}"));
    let pos = |v: Option<f64>| v.filter(|x| x.is_finite() && *x > 0.0);
    let (tb, sg, mw) = (pos(tb), pos(sg), pos(mw));
    let (a, b, c) = (get("riazi_daubert_tb_mw", "a")?, get("riazi_daubert_tb_mw", "b")?, get("riazi_daubert_tb_mw", "c")?);
    let (tb, sg, mw) = match (tb, sg, mw) {
        (Some(t), Some(s), None) => (t, s, a * t.powf(b) * s.powf(-c)),
        (None, Some(s), Some(m)) => ((m / a * s.powf(c)).powf(1.0 / b), s, m),
        (Some(t), None, Some(m)) => (t, (a * t.powf(b) / m).powf(1.0 / c), m),
        (Some(t), Some(s), Some(m)) => (t, s, m),
        _ => return Err("Give at least two of NBP, SG and MW.".into()),
    };
    let (tc, pc_pa) = if method == CritMethod::Twu && (pos(tc).is_none() || pos(pc_pa).is_none()) {
        let (t_tc, t_pc_bar) = twu(tb, sg)?;
        (pos(tc).or(Some(t_tc)), pos(pc_pa).or(Some(crate::units::convert(t_pc_bar, "bar(a)", "Pa")?)))
    } else {
        (tc, pc_pa)
    };
    let t = |n: &str| get("lee_kesler_tc", n);
    let tc = match pos(tc) {
        Some(v) => v,
        None => t("c0")? + t("c1")? * sg + (t("c2")? + t("c3")? * sg) * tb + (t("c4")? + t("c5")? * sg) * t("c6")? / tb,
    };
    let p = |n: &str| get("lee_kesler_pc", n);
    let pc_bar = match pos(pc_pa) {
        Some(v) => crate::units::convert(v, "Pa", "bar(a)")?,
        None => {
            let lnp = p("k0")? + p("k1")? / sg - (p("a0")? + p("a1")? / sg + p("a2")? / (sg * sg)) * p("s1")? * tb
                + (p("b0")? + p("b1")? / sg + p("b2")? / (sg * sg)) * p("s2")? * tb * tb
                - (p("d0")? + p("d1")? / (sg * sg)) * p("s3")? * tb * tb * tb;
            lnp.exp() * p("out")?
        }
    };
    let w = |n: &str| get("kesler_lee_omega", n);
    let omega = match omega.filter(|x| x.is_finite()) {
        Some(v) => v,
        None => {
            let tbr = tb / tc;
            if tbr < w("sw")? {
                ((w("pref")? / pc_bar).ln() + w("n0")? + w("n1")? / tbr + w("n2")? * tbr.ln() + w("n3")? * tbr.powi(6))
                    / (w("e0")? + w("e1")? / tbr + w("e2")? * tbr.ln() + w("e3")? * tbr.powi(6))
            } else {
                let kw = (w("kw_tb_factor")? * tb).powf(1.0 / 3.0) / sg;
                w("h0")? + w("h1")? * kw + w("h2")? * kw * kw + w("h3")? * tbr + (w("h4")? + w("h5")? * kw) / tbr
            }
        }
    };
    let pc_pa = crate::units::convert(pc_bar, "bar(a)", "Pa")?;
    let zra = get("rackett_z_from_omega", "z0")? + get("rackett_z_from_omega", "z1")? * omega;
    let c = |n: &str| get("kesler_lee_cp_ig", n);
    let kw = (c("kw_tb")? * tb).powf(1.0 / 3.0) / sg;
    let cf = ((c("cf0")? - kw) * (c("cf1")? - kw) / (c("cf2")? * omega)).powi(2);
    let cp_a = (c("a0")? + c("a1")? * kw + c("a2")? * cf + c("a3")? * omega * cf) * c("conv")? * mw;
    let cp_b = (-(c("b0")? + c("b1")? * kw + c("b2")? * kw * kw) * c("bs")? + cf * (c("b3")? + c("b4")? * omega) * c("bs")?) * c("conv")? * mw * c("tr")?;
    let cp_c = (c("c0")? + cf * (c("c1")? + c("c2")? * omega) * c("cs")?) * c("conv")? * mw * c("tr")?.powi(2);
    if !(tb > 0.0 && sg > 0.0 && mw > 0.0 && tc > tb && pc_pa > 0.0 && omega.is_finite()) {
        return Err(format!("The estimate is not physical (NBP {tb:.1} K, Tc {tc:.1} K, Pc {pc_pa:.0} Pa); check the inputs."));
    }
    Ok(Estimate { tb_k: tb, sg, mw, tc_k: tc, pc_pa, omega, zra, cp: [cp_a, cp_b, cp_c] })
}

/// The SimData hydrocarbon (formula C and H only) with the nearest normal boiling point: it supplies ideal-gas data.
pub fn nearest_hydrocarbon(catalog: &[CatalogComponent], tb: f64) -> Option<&CatalogComponent> {
    let mut best: Option<&CatalogComponent> = None;
    for c in catalog.iter().filter(|c| is_hydrocarbon_formula(&c.formula) && c.tb.is_some() && c.tc.is_some() && c.pc.is_some() && c.omega.is_some() && c.mw > 0.0) {
        if best.is_none_or(|b| (c.tb.unwrap() - tb).abs() < (b.tb.unwrap() - tb).abs()) {
            best = Some(c);
        }
    }
    best
}

/// `C7H16`, `C6H6`, `CH4`: carbon and hydrogen only.
pub fn is_hydrocarbon_formula(f: &str) -> bool {
    let f = f.trim();
    let Some(rest) = f.strip_prefix('C') else { return false };
    let digits_end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
    let rest = &rest[digits_end..];
    let Some(rest) = rest.strip_prefix('H') else { return false };
    rest.chars().all(|c| c.is_ascii_digit())
}

fn interp(points: &[(f64, f64)], x: f64) -> f64 {
    for w in points.windows(2) {
        let ((x0, y0), (x1, y1)) = (w[0], w[1]);
        if x0 <= x && x <= x1 {
            if x1 == x0 {
                return y0;
            }
            return y0 + (x - x0) / (x1 - x0) * (y1 - y0);
        }
    }
    points.last().map(|p| p.1).unwrap_or(f64::NAN)
}

/// Check the curve the way `make_pseudo.py` does.
pub fn check(assay: &Assay) -> Result<Vec<(f64, f64)>, String> {
    let mut pts: Vec<(f64, f64)> = assay.points.iter().copied().filter(|p| p.0.is_finite() && p.1.is_finite() && p.1 > 0.0).collect();
    if pts.len() < 2 {
        return Err("The curve needs at least two points with a temperature.".into());
    }
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    if pts.windows(2).any(|w| w[0].1 > w[1].1) {
        return Err("Temperature must rise with volume distilled; check the curve.".into());
    }
    if !(assay.sg > 0.0) {
        return Err("Give the oil's specific gravity.".into());
    }
    if assay.cuts == 0 {
        return Err("Ask for at least one cut.".into());
    }
    Ok(pts)
}

/// Cut the assay (SimData method; see the module notes).
pub fn cut(assay: &Assay, catalog: &[CatalogComponent]) -> Result<Vec<Cut>, String> {
    let pts = check(assay)?;
    let proxies: Vec<&CatalogComponent> = catalog
        .iter()
        .filter(|c| is_hydrocarbon_formula(&c.formula) && c.tb.is_some() && c.tc.is_some() && c.pc.is_some() && c.omega.is_some() && c.mw > 0.0)
        .collect();
    if proxies.is_empty() {
        return Err("SimData has no hydrocarbon with Tb, Tc, Pc and omega to stand in for the cuts.".into());
    }
    let n = assay.cuts;
    let tag = id_tag(&assay.name);
    let mut cuts = Vec::with_capacity(n);
    for k in 0..n {
        let v0 = 100.0 * k as f64 / n as f64;
        let v1 = 100.0 * (k + 1) as f64 / n as f64;
        let tb = interp(&pts, 0.5 * (v0 + v1));
        let mut best = proxies[0];
        for c in &proxies[1..] {
            if (c.tb.unwrap() - tb).abs() < (best.tb.unwrap() - tb).abs() {
                best = c;
            }
        }
        let e = estimate_with(assay.method, Some(tb), Some(assay.sg), None, None, None, None)?;
        cuts.push(Cut {
            id: format!("{tag}_pc{:02}", k + 1),
            vol_from: v0,
            vol_to: v1,
            tb,
            sg: assay.sg,
            mw: e.mw,
            tc: e.tc_k,
            pc: e.pc_pa,
            omega: e.omega,
            proxy: best.id.clone(),
            mole_fraction: 0.0,
            zra: e.zra,
            cp: e.cp,
            method: assay.method,
        });
    }
    let w: Vec<f64> = cuts.iter().map(|c| (c.vol_to - c.vol_from) / 100.0 * c.sg / c.mw).collect();
    let total: f64 = w.iter().sum();
    for (c, wi) in cuts.iter_mut().zip(w) {
        c.mole_fraction = wi / total;
    }
    Ok(cuts)
}

/// A lower-case id fragment from the assay name ("Crude 1" -> "crude_1").
pub fn id_tag(name: &str) -> String {
    let s: String = name.trim().chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
    let s = s.trim_matches('_').to_string();
    if s.is_empty() { "assay".into() } else { s }
}

impl Cut {
    pub fn component(&self, assay: &str) -> Component {
        let name = format!("{} {:.0}-{:.0} % (NBP {:.0} K)", assay.trim(), self.vol_from, self.vol_to, self.tb);
        let mut c = Component::new(&self.id, &name, None);
        c.pseudo = Some(PseudoProps {
            assay: assay.trim().to_string(),
            tb_k: self.tb,
            sg: self.sg,
            mw: self.mw,
            tc_k: self.tc,
            pc_pa: self.pc,
            omega: self.omega,
            proxy: self.proxy.clone(),
            vol_from: self.vol_from,
            vol_to: self.vol_to,
            zra: Some(self.zra),
            cp_a: Some(self.cp[0]),
            cp_b: Some(self.cp[1]),
            cp_c: Some(self.cp[2]),
            method: self.method.key().into(),
        });
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r26_formula_filter() {
        assert!(is_hydrocarbon_formula("C7H16"));
        assert!(is_hydrocarbon_formula("CH4"));
        assert!(is_hydrocarbon_formula("C6H6"));
        assert!(!is_hydrocarbon_formula("C7H8O"));
        assert!(!is_hydrocarbon_formula("CHCl3"));
        assert!(!is_hydrocarbon_formula("H2O"));
        assert!(!is_hydrocarbon_formula(""));
    }

    /// The app cuts the SimData fixture exactly like `scripts/make_pseudo.py` did when it wrote
    /// `components/assay/fixtures/synthetic_tbp_pseudo_8cuts.csv`.
    #[test]
    fn r26_cuts_match_simdata_reference() {
        let Some(root) = crate::data_prep::find_simdata_root() else { return };
        let curve = std::fs::read_to_string(root.join("components/assay/fixtures/synthetic_tbp.csv")).unwrap();
        let points: Vec<(f64, f64)> = curve
            .lines()
            .skip(1)
            .filter_map(|l| {
                let f: Vec<&str> = l.split(',').collect();
                Some((f.first()?.parse().ok()?, f.get(1)?.parse().ok()?))
            })
            .collect();
        let assay = Assay { name: "synthetic".into(), points, sg: 0.85, cuts: 8, method: CritMethod::LeeKesler };
        let cuts = cut(&assay, crate::data_prep::load_component_catalog()).unwrap();
        let reference = std::fs::read_to_string(root.join("components/assay/fixtures/synthetic_tbp_pseudo_8cuts.csv")).unwrap();
        let mut lines = reference.lines();
        let head: Vec<String> = crate::data_prep::parse_csv_row(lines.next().unwrap());
        let col = |n: &str| head.iter().position(|h| h == n).unwrap();
        let rows: Vec<Vec<String>> = lines.map(crate::data_prep::parse_csv_row).collect();
        assert_eq!(rows.len(), cuts.len());
        for (r, c) in rows.iter().zip(&cuts) {
            let num = |n: &str| r[col(n)].parse::<f64>().unwrap();
            assert!((num("tb_k") - c.tb).abs() < 1e-3, "{r:?} {c:?}");
            assert_eq!(r[col("proxy_component")], c.proxy);
            assert!((num("mw_g_per_mol") - c.mw).abs() <= 1e-5 * c.mw, "{r:?} {c:?}");
            assert!((num("tc_k") - c.tc).abs() <= 1e-5 * c.tc);
            assert!((num("pc_pa") - c.pc).abs() <= 1e-5 * c.pc);
            assert!((num("omega") - c.omega).abs() <= 1e-5);
            assert!((num("mole_fraction") - c.mole_fraction).abs() < 2e-6, "{r:?} {c:?}");
        }
        let total: f64 = cuts.iter().map(|c| c.mole_fraction).sum();
        assert!((total - 1.0).abs() < 1e-12);
    }

    /// Same numbers as SimData `scripts/estimate_pseudo.py` wrote in `components/assay/fixtures/estimate_cases.csv`.
    #[test]
    fn r26_estimate_matches_simdata_cases() {
        let Some(root) = crate::data_prep::find_simdata_root() else { return };
        let txt = std::fs::read_to_string(root.join("components/assay/fixtures/estimate_cases.csv")).unwrap();
        let mut lines = txt.lines();
        let head = crate::data_prep::parse_csv_row(lines.next().unwrap());
        let col = |n: &str| head.iter().position(|h| h == n).unwrap();
        let mut n = 0;
        for l in lines {
            let f = crate::data_prep::parse_csv_row(l);
            let opt = |n: &str| f[col(n)].trim().parse::<f64>().ok();
            let num = |n: &str| f[col(n)].parse::<f64>().unwrap();
            let m = if f[col("method")] == "twu" { CritMethod::Twu } else { CritMethod::LeeKesler };
            let e = estimate_with(m, opt("in_tb_k"), opt("in_sg"), opt("in_mw"), None, None, None).unwrap();
            let close = |a: f64, b: f64| (a - b).abs() <= 1e-8 * b.abs();
            assert!(close(e.tb_k, num("tb_k")) && close(e.sg, num("sg")) && close(e.mw, num("mw_g_per_mol")), "{l} {e:?}");
            assert!(close(e.tc_k, num("tc_k")) && close(e.pc_pa, num("pc_bar") * 1e5) && close(e.omega, num("omega")), "{l} {e:?}");
            assert!(close(e.zra, num("zra")) && close(e.cp[0], num("cp_a")) && close(e.cp[1], num("cp_b")) && close(e.cp[2], num("cp_c")), "{l} {e:?}");
            n += 1;
        }
        assert_eq!(n, 8);
        // D86 -> TBP reproduces the published worked examples of the SimData table
        let txt = std::fs::read_to_string(root.join("components/assay/d86_tbp_coefficients.csv")).unwrap();
        let mut lines = txt.lines();
        let head = crate::data_prep::parse_csv_row(lines.next().unwrap());
        let col = |n: &str| head.iter().position(|h| h == n).unwrap();
        for l in lines {
            let f = crate::data_prep::parse_csv_row(l);
            let num = |n: &str| f[col(n)].parse::<f64>().unwrap();
            let t = d86_to_tbp_k(num("vol_percent"), crate::units::convert(num("example_d86_c"), "\u{b0}C", "K").unwrap()).unwrap();
            let tc = crate::units::convert(t, "K", "\u{b0}C").unwrap();
            assert!((tc - num("example_tbp_c")).abs() < 0.15, "{l}: {tc}");
        }
        assert!(d86_to_tbp_k(20.0, 400.0).is_err());
        assert!(d86_to_tbp_k(50.0, 1000.0).is_err());
        assert!(estimate(Some(400.0), None, None, None, None, None).is_err());
        // given values are kept
        let e = estimate(Some(400.0), Some(0.75), None, Some(600.0), None, Some(0.3)).unwrap();
        assert_eq!((e.tc_k, e.omega), (600.0, 0.3));
    }

    #[test]
    fn r26_bad_curves_are_refused() {
        let cat = crate::data_prep::load_component_catalog();
        let a = Assay { name: "x".into(), points: vec![(0.0, 400.0)], sg: 0.8, cuts: 4, method: CritMethod::LeeKesler };
        assert!(cut(&a, cat).is_err());
        let b = Assay { name: "x".into(), points: vec![(0.0, 400.0), (50.0, 350.0)], sg: 0.8, cuts: 4, method: CritMethod::LeeKesler };
        assert!(cut(&b, cat).unwrap_err().contains("rise"));
        let c = Assay { name: "x".into(), points: vec![(0.0, 400.0), (100.0, 500.0)], sg: 0.0, cuts: 4, method: CritMethod::LeeKesler };
        assert!(cut(&c, cat).is_err());
    }
}
