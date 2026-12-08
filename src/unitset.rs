//! The unit set results are shown in (SI is stored and written; the set only decides what the tags, the stream table and the
//! RiSol dialogs display). The units of each set are SimData's `units/unit_sets.yaml` (SI, Metric engineering, US English,
//! Field / refinery); "Custom" starts from SI and applies the overrides the person chose, by SimData quantity name
//! (`temperature`, `pressure`, `molar_flow`, `mass_flow`, `energy_rate`, `power`), exactly as the engine does.

use crate::contract::UnitSetName;
use std::collections::BTreeMap;

/// The quantities FlowDraft shows results in (SimData quantity ids).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DisplayQuantity {
    Temperature,
    Pressure,
    MassFlow,
    MolarFlow,
    /// Heat duty (`energy_rate`).
    Duty,
    /// Shaft power (`power`).
    Power,
    VolumetricFlow,
    StdLiquidVolFlow,
    StdVapourVolFlow,
    Density,
    DynamicViscosity,
    KinematicViscosity,
    ThermalConductivity,
    SurfaceTension,
    MassHeatCapacity,
    MassEnthalpy,
    HeatingValueVol,
}

impl DisplayQuantity {
    pub const CORE: [DisplayQuantity; 6] = [
        DisplayQuantity::Temperature,
        DisplayQuantity::Pressure,
        DisplayQuantity::MassFlow,
        DisplayQuantity::MolarFlow,
        DisplayQuantity::Duty,
        DisplayQuantity::Power,
    ];

    pub const ALL: [DisplayQuantity; 17] = [
        DisplayQuantity::Temperature,
        DisplayQuantity::Pressure,
        DisplayQuantity::MassFlow,
        DisplayQuantity::MolarFlow,
        DisplayQuantity::Duty,
        DisplayQuantity::Power,
        DisplayQuantity::VolumetricFlow,
        DisplayQuantity::StdLiquidVolFlow,
        DisplayQuantity::StdVapourVolFlow,
        DisplayQuantity::Density,
        DisplayQuantity::DynamicViscosity,
        DisplayQuantity::KinematicViscosity,
        DisplayQuantity::ThermalConductivity,
        DisplayQuantity::SurfaceTension,
        DisplayQuantity::MassHeatCapacity,
        DisplayQuantity::MassEnthalpy,
        DisplayQuantity::HeatingValueVol,
    ];

    /// SimData's quantity id (the key of `customUnits`).
    pub fn id(&self) -> &'static str {
        match self {
            DisplayQuantity::Temperature => "temperature",
            DisplayQuantity::Pressure => "pressure",
            DisplayQuantity::MassFlow => "mass_flow",
            DisplayQuantity::MolarFlow => "molar_flow",
            DisplayQuantity::Duty => "energy_rate",
            DisplayQuantity::Power => "power",
            DisplayQuantity::VolumetricFlow => "actual_volume_flow",
            DisplayQuantity::StdLiquidVolFlow => "std_liquid_volume_flow",
            DisplayQuantity::StdVapourVolFlow => "std_vapour_volume_flow",
            DisplayQuantity::Density => "density",
            DisplayQuantity::DynamicViscosity => "dynamic_viscosity",
            DisplayQuantity::KinematicViscosity => "kinematic_viscosity",
            DisplayQuantity::ThermalConductivity => "thermal_conductivity",
            DisplayQuantity::SurfaceTension => "surface_tension",
            DisplayQuantity::MassHeatCapacity => "mass_heat_capacity",
            DisplayQuantity::MassEnthalpy => "mass_enthalpy",
            DisplayQuantity::HeatingValueVol => "heating_value_vol",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            DisplayQuantity::Temperature => "Temperature",
            DisplayQuantity::Pressure => "Pressure",
            DisplayQuantity::MassFlow => "Mass flow",
            DisplayQuantity::MolarFlow => "Molar flow",
            DisplayQuantity::Duty => "Heat duty",
            DisplayQuantity::Power => "Shaft power",
            DisplayQuantity::VolumetricFlow => "Actual vol flow",
            DisplayQuantity::StdLiquidVolFlow => "Std liq vol flow",
            DisplayQuantity::StdVapourVolFlow => "Std vap vol flow",
            DisplayQuantity::Density => "Density",
            DisplayQuantity::DynamicViscosity => "Dynamic viscosity",
            DisplayQuantity::KinematicViscosity => "Kinematic viscosity",
            DisplayQuantity::ThermalConductivity => "Thermal conductivity",
            DisplayQuantity::SurfaceTension => "Surface tension",
            DisplayQuantity::MassHeatCapacity => "Mass Cp",
            DisplayQuantity::MassEnthalpy => "Mass enthalpy",
            DisplayQuantity::HeatingValueVol => "Net HV (vol)",
        }
    }

    pub fn dimension(&self) -> crate::units::Dimension {
        use crate::units::Dimension as D;
        match self {
            DisplayQuantity::Temperature => D::Temperature,
            DisplayQuantity::Pressure => D::Pressure,
            DisplayQuantity::MassFlow => D::MassFlow,
            DisplayQuantity::MolarFlow => D::MolarFlow,
            DisplayQuantity::Duty | DisplayQuantity::Power => D::Power,
            DisplayQuantity::VolumetricFlow | DisplayQuantity::StdLiquidVolFlow | DisplayQuantity::StdVapourVolFlow => D::VolumetricFlow,
            DisplayQuantity::Density => D::Density,
            DisplayQuantity::DynamicViscosity => D::DynamicViscosity,
            DisplayQuantity::KinematicViscosity => D::KinematicViscosity,
            DisplayQuantity::ThermalConductivity => D::ThermalConductivity,
            DisplayQuantity::SurfaceTension => D::SurfaceTension,
            DisplayQuantity::MassHeatCapacity => D::MassHeatCapacity,
            DisplayQuantity::MassEnthalpy => D::MassEnthalpy,
            DisplayQuantity::HeatingValueVol => D::HeatingValueVol,
        }
    }
}

/// The unit of `q` in a named set (not Custom), from SimData `units/unit_sets.yaml`.
fn set_unit(set: UnitSetName, q: DisplayQuantity) -> &'static str {
    use DisplayQuantity::*;
    match (set, q) {
        (UnitSetName::Si | UnitSetName::Custom, Temperature) => "K",
        (UnitSetName::Si | UnitSetName::Custom, Pressure) => "Pa",
        (UnitSetName::Si | UnitSetName::Custom, MassFlow) => "kg/s",
        (UnitSetName::Si | UnitSetName::Custom, MolarFlow) => "mol/s",
        (UnitSetName::Si | UnitSetName::Custom, Duty | Power) => "W",
        (UnitSetName::Si | UnitSetName::Custom, VolumetricFlow | StdLiquidVolFlow | StdVapourVolFlow) => "m3/s",
        (UnitSetName::Si | UnitSetName::Custom, Density) => "kg/m3",
        (UnitSetName::Si | UnitSetName::Custom, DynamicViscosity) => "Pa*s",
        (UnitSetName::Si | UnitSetName::Custom, KinematicViscosity) => "m2/s",
        (UnitSetName::Si | UnitSetName::Custom, ThermalConductivity) => "W/(m*K)",
        (UnitSetName::Si | UnitSetName::Custom, SurfaceTension) => "N/m",
        (UnitSetName::Si | UnitSetName::Custom, MassHeatCapacity) => "J/(kg*K)",
        (UnitSetName::Si | UnitSetName::Custom, MassEnthalpy) => "J/kg",
        (UnitSetName::Si | UnitSetName::Custom, HeatingValueVol) => "J/m3",
        (UnitSetName::Metric, Temperature) => "\u{b0}C",
        (UnitSetName::Metric, Pressure) => "bar(a)",
        (UnitSetName::Metric, MassFlow) => "kg/h",
        (UnitSetName::Metric, MolarFlow) => "kmol/h",
        (UnitSetName::Metric, Duty | Power) => "kW",
        (UnitSetName::Metric, VolumetricFlow | StdLiquidVolFlow | StdVapourVolFlow) => "m3/h",
        (UnitSetName::Metric, Density) => "kg/m3",
        (UnitSetName::Metric, DynamicViscosity) => "cP",
        (UnitSetName::Metric, KinematicViscosity) => "cSt",
        (UnitSetName::Metric, ThermalConductivity) => "W/(m*K)",
        (UnitSetName::Metric, SurfaceTension) => "mN/m",
        (UnitSetName::Metric, MassHeatCapacity) => "kJ/(kg*K)",
        (UnitSetName::Metric, MassEnthalpy) => "kJ/kg",
        (UnitSetName::Metric, HeatingValueVol) => "MJ/m3",
        (UnitSetName::Us, Temperature) => "\u{b0}F",
        (UnitSetName::Us, Pressure) => "psi(a)",
        (UnitSetName::Us, MassFlow) => "lb/h",
        (UnitSetName::Us, MolarFlow) => "lbmol/h",
        (UnitSetName::Us, Duty) => "Btu/h",
        (UnitSetName::Us, Power) => "hp",
        (UnitSetName::Us, VolumetricFlow) => "ft3/h",
        (UnitSetName::Us, StdLiquidVolFlow) => "sgpm",
        (UnitSetName::Us, StdVapourVolFlow) => "ft3/h",
        (UnitSetName::Us, Density) => "lb/ft3",
        (UnitSetName::Us, DynamicViscosity) => "cP",
        (UnitSetName::Us, KinematicViscosity) => "cSt",
        (UnitSetName::Us, ThermalConductivity) => "Btu/(h*ft*°F)",
        (UnitSetName::Us, SurfaceTension) => "lbf/ft",
        (UnitSetName::Us, MassHeatCapacity) => "Btu/(lb*°F)",
        (UnitSetName::Us, MassEnthalpy) => "Btu/lb",
        (UnitSetName::Us, HeatingValueVol) => "Btu/scf",
        (UnitSetName::Field, Temperature) => "\u{b0}C",
        (UnitSetName::Field, Pressure) => "kg/cm\u{b2}(g)",
        (UnitSetName::Field, MassFlow) => "t/d",
        (UnitSetName::Field, MolarFlow) => "kmol/h",
        (UnitSetName::Field, Duty) => "Gcal/h",
        (UnitSetName::Field, Power) => "kW",
        (UnitSetName::Field, VolumetricFlow) => "m3/h",
        (UnitSetName::Field, StdLiquidVolFlow) => "bbl/d",
        (UnitSetName::Field, StdVapourVolFlow) => "m3/h",
        (UnitSetName::Field, Density) => "kg/m3",
        (UnitSetName::Field, DynamicViscosity) => "cP",
        (UnitSetName::Field, KinematicViscosity) => "cSt",
        (UnitSetName::Field, ThermalConductivity) => "W/(m*K)",
        (UnitSetName::Field, SurfaceTension) => "mN/m",
        (UnitSetName::Field, MassHeatCapacity) => "kJ/(kg*K)",
        (UnitSetName::Field, MassEnthalpy) => "kJ/kg",
        (UnitSetName::Field, HeatingValueVol) => "MJ/m3",
        // "Field (default)": the plant set of a new simulation (R24): °C, kg/cm²(g), kg/h, kmol/h, kW, m³/h.
        (UnitSetName::FieldDefault, Temperature) => "\u{b0}C",
        (UnitSetName::FieldDefault, Pressure) => "kg/cm\u{b2}(g)",
        (UnitSetName::FieldDefault, MassFlow) => "kg/h",
        (UnitSetName::FieldDefault, MolarFlow) => "kmol/h",
        (UnitSetName::FieldDefault, Duty | Power) => "kW",
        (UnitSetName::FieldDefault, VolumetricFlow | StdLiquidVolFlow | StdVapourVolFlow) => "m3/h",
        (UnitSetName::FieldDefault, Density) => "kg/m3",
        (UnitSetName::FieldDefault, DynamicViscosity) => "cP",
        (UnitSetName::FieldDefault, KinematicViscosity) => "cSt",
        (UnitSetName::FieldDefault, ThermalConductivity) => "W/(m*K)",
        (UnitSetName::FieldDefault, SurfaceTension) => "mN/m",
        (UnitSetName::FieldDefault, MassHeatCapacity) => "kJ/(kg*K)",
        (UnitSetName::FieldDefault, MassEnthalpy) => "kJ/kg",
        (UnitSetName::FieldDefault, HeatingValueVol) => "MJ/m3",
    }
}

/// The unit set of a document: its name and the overrides of "Custom".
#[derive(Clone, Copy, Debug)]
pub struct UnitCtx<'a> {
    pub set: UnitSetName,
    pub custom: &'a BTreeMap<String, String>,
}

static NO_OVERRIDES: BTreeMap<String, String> = BTreeMap::new();

impl<'a> UnitCtx<'a> {
    pub fn new(set: UnitSetName, custom: &'a BTreeMap<String, String>) -> Self {
        Self { set, custom }
    }

    /// The Metric (engineering) set: what tags and tables showed before unit sets were applied.
    pub fn metric() -> UnitCtx<'static> {
        UnitCtx { set: UnitSetName::Metric, custom: &NO_OVERRIDES }
    }

    /// The unit shown for `q`. Custom: the chosen unit when it is one FlowDraft knows and fits the quantity, else SI's.
    pub fn unit(&self, q: DisplayQuantity) -> String {
        if self.set == UnitSetName::Custom {
            if let Some(u) = self.custom.get(q.id()) {
                if crate::units::dimension_of(u) == Some(q.dimension()) {
                    return u.clone();
                }
            }
        }
        set_unit(self.set, q).to_string()
    }

    /// The unit this set shows for a parameter whose unit is `unit` (any unit of the same dimension): absolute T and P,
    /// flows, duty/power and the matching differences. None when the set has no opinion (fractions, lengths, unknown units).
    pub fn unit_for(&self, unit: &str) -> Option<String> {
        use crate::units::Dimension as D;
        let q = match crate::units::dimension_of(unit)? {
            D::Temperature => DisplayQuantity::Temperature,
            D::Pressure => DisplayQuantity::Pressure,
            D::MassFlow => DisplayQuantity::MassFlow,
            D::MolarFlow => DisplayQuantity::MolarFlow,
            D::Power => DisplayQuantity::Duty,
            D::VolumetricFlow => DisplayQuantity::StdLiquidVolFlow,
            D::Density => DisplayQuantity::Density,
            D::PressureDifference => return Some(self.pressure_difference_unit()),
            D::TemperatureDifference => return Some(self.temperature_difference_unit()),
            _ => return None,
        };
        Some(self.unit(q))
    }

    /// The pressure-drop unit that goes with this set's pressure unit (`bar(a)` -> `delta_bar`, `kg/cm²(g)` -> `delta_kg/cm²`).
    pub fn pressure_difference_unit(&self) -> String {
        let p = self.unit(DisplayQuantity::Pressure).to_lowercase();
        if p.starts_with("kg/cm") {
            "delta_kg/cm\u{b2}".into()
        } else if p.starts_with("bar") {
            "delta_bar".into()
        } else if p.starts_with("psi") {
            "delta_psi".into()
        } else if p.starts_with("kpa") {
            "delta_kPa".into()
        } else {
            "delta_Pa".into()
        }
    }

    /// The temperature-difference unit that goes with this set's temperature unit.
    pub fn temperature_difference_unit(&self) -> String {
        match self.unit(DisplayQuantity::Temperature).as_str() {
            "\u{b0}C" => "delta_C".into(),
            "\u{b0}F" => "delta_F".into(),
            _ => "delta_K".into(),
        }
    }

    /// The core units of this set by SimData quantity id (T, P, mass and molar flow, duty, power): the `customUnits` the
    /// engine gets for a set its contract does not name ("Field (default)" goes out as Custom with these). Only the core
    /// quantities go: the engine checks each symbol against SimData's spelling for that quantity, and the other quantities
    /// are display-only on this side.
    pub fn custom_map(&self) -> BTreeMap<String, String> {
        DisplayQuantity::CORE.iter().map(|q| (q.id().to_string(), self.unit(*q))).collect()
    }

    /// An SI value in the unit shown for `q`.
    pub fn show(&self, si: f64, q: DisplayQuantity) -> Option<f64> {
        crate::units::from_si(si, &self.unit(q)).ok()
    }

    /// Format an SI value with significant-figure / scientific-notation rules (§5.9).
    pub fn format_with_sig_figs(&self, si: f64, q: DisplayQuantity, sig_figs: u8) -> String {
        let u = self.unit(q);
        let v = self.show(si, q).unwrap_or(si);
        if !v.is_finite() {
            return "—".into();
        }
        let abs = v.abs();
        if abs > 0.0 && (abs < 1e-3 || abs >= 1e6) {
            return format!("{v:.*e} {u}", (sig_figs.max(2) - 1) as usize);
        }
        let dp = (sig_figs as usize).min(6);
        let mut s = format!("{v:.dp$}");
        if s.contains('.') {
            while s.ends_with('0') {
                s.pop();
            }
            if s.ends_with('.') {
                s.pop();
            }
        }
        format!("{s} {u}")
    }
}

/// Put a block parameter in the unit set's unit of its quantity: an empty cell just takes the unit, a number is converted
/// (rounded to 1e-9 so 25 bar(a) -> kg/cm²(g) -> bar(a) stays 25). Fractions, lengths and unknown units are left alone.
pub fn convert_param_to_set(p: &mut crate::process::UnitParam, ctx: &UnitCtx) {
    let Some(target) = ctx.unit_for(&p.unit) else { return };
    if target == p.unit {
        return;
    }
    if let Some(v) = p.number() {
        match crate::units::convert(v, &p.unit, &target) {
            Ok(nv) => p.value = round9(nv).to_string(),
            Err(_) => return,
        }
    }
    p.unit = target;
}

/// The same for a stream spec quantity.
pub fn convert_quantity_to_set(q: &mut crate::process::Quantity, ctx: &UnitCtx) {
    let Some(target) = ctx.unit_for(&q.unit) else { return };
    if target == q.unit {
        return;
    }
    if let Ok(nv) = crate::units::convert(q.value, &q.unit, &target) {
        q.value = round9(nv);
        q.unit = target;
    }
}

fn round9(v: f64) -> f64 {
    let r = (v * 1e9).round() / 1e9;
    if r == 0.0 { 0.0 } else { r }
}

/// A short unit for a tag line: absolute pressure drops its "(a)" ("bar(a)" -> "bar"), gauge keeps "(g)".
pub fn short_unit(unit: &str) -> String {
    unit.replace("(a)", "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_unit_of_every_set_is_known_and_fits_its_quantity() {
        let none = BTreeMap::new();
        for set in UnitSetName::ALL {
            let ctx = UnitCtx::new(set, &none);
            for q in DisplayQuantity::ALL {
                let u = ctx.unit(q);
                assert_eq!(crate::units::dimension_of(&u), Some(q.dimension()), "{set:?} {q:?}: {u}");
            }
        }
    }

    #[test]
    fn sets_show_the_numbers_of_unit_sets_yaml() {
        let none = BTreeMap::new();
        // 390.61 K, 3 MPa, 5000 kg/h, 234 kW
        let t = 390.61;
        let at = |set| UnitCtx::new(set, &none);
        assert!((at(UnitSetName::Metric).show(t, DisplayQuantity::Temperature).unwrap() - 117.46).abs() < 1e-9);
        assert!((at(UnitSetName::Us).show(t, DisplayQuantity::Temperature).unwrap() - 243.428).abs() < 1e-3);
        assert!((at(UnitSetName::Us).show(3.0e6, DisplayQuantity::Pressure).unwrap() - 435.113).abs() < 1e-2);
        assert!((at(UnitSetName::Metric).show(5000.0 / 3600.0, DisplayQuantity::MassFlow).unwrap() - 5000.0).abs() < 1e-9);
        assert!((at(UnitSetName::Field).show(1000.0 / 86_400.0, DisplayQuantity::MassFlow).unwrap() - 1.0).abs() < 1e-9);
        assert!((at(UnitSetName::Us).show(745.699_871_582_270_1, DisplayQuantity::Power).unwrap() - 1.0).abs() < 1e-9);
        assert!((at(UnitSetName::Field).show(1_162_222.222_222_222, DisplayQuantity::Duty).unwrap() - 1.0).abs() < 1e-9);
        // gauge pressure of the Field set: 1 kg/cm2(g) = 98066.5 Pa above one atmosphere
        assert!((at(UnitSetName::Field).show(98_066.5 + 101_325.0, DisplayQuantity::Pressure).unwrap() - 1.0).abs() < 1e-9);
        assert!((at(UnitSetName::Si).show(123.0, DisplayQuantity::Pressure).unwrap() - 123.0).abs() < 1e-12);
    }

    #[test]
    fn custom_starts_from_si_and_applies_known_overrides_only() {
        let mut custom = BTreeMap::new();
        custom.insert("temperature".to_string(), "\u{b0}C".to_string());
        custom.insert("pressure".to_string(), "bar(a)".to_string());
        custom.insert("mass_flow".to_string(), "kmol/h".to_string()); // wrong dimension: ignored
        let ctx = UnitCtx::new(UnitSetName::Custom, &custom);
        assert_eq!(ctx.unit(DisplayQuantity::Temperature), "\u{b0}C");
        assert_eq!(ctx.unit(DisplayQuantity::Pressure), "bar(a)");
        assert_eq!(ctx.unit(DisplayQuantity::MassFlow), "kg/s");
        assert_eq!(ctx.unit(DisplayQuantity::Power), "W");
        // overrides do nothing in a named set
        assert_eq!(UnitCtx::new(UnitSetName::Si, &custom).unit(DisplayQuantity::Temperature), "K");
    }

    #[test]
    fn field_default_is_the_plant_set_and_round_trips_gauge_pressure() {
        let none = BTreeMap::new();
        let ctx = UnitCtx::new(UnitSetName::FieldDefault, &none);
        assert_eq!(ctx.unit(DisplayQuantity::Temperature), "\u{b0}C");
        assert_eq!(ctx.unit(DisplayQuantity::Pressure), "kg/cm\u{b2}(g)");
        assert_eq!(ctx.unit(DisplayQuantity::MassFlow), "kg/h");
        assert_eq!(ctx.unit(DisplayQuantity::MolarFlow), "kmol/h");
        assert_eq!(ctx.unit(DisplayQuantity::Duty), "kW");
        assert_eq!(ctx.unit(DisplayQuantity::Power), "kW");
        // 25 bar(a) -> kg/cm²(g) -> back = 25 bar(a) within 1e-9
        let pa = crate::units::to_si(25.0, "bar(a)").unwrap();
        let g = ctx.show(pa, DisplayQuantity::Pressure).unwrap();
        assert!((g - 24.459_7).abs() < 1e-4, "{g}");
        let back = crate::units::from_si(crate::units::to_si(g, "kg/cm\u{b2}(g)").unwrap(), "bar(a)").unwrap();
        assert!((back - 25.0).abs() < 1e-9, "{back}");
        // 10 bar(a) = 9.1639 kg/cm²(g)
        assert!((ctx.show(1.0e6, DisplayQuantity::Pressure).unwrap() - 9.1639).abs() < 1e-4);
        // parameter units follow the set by dimension
        assert_eq!(ctx.unit_for("bar(g)").as_deref(), Some("kg/cm\u{b2}(g)"));
        assert_eq!(ctx.unit_for("W").as_deref(), Some("kW"));
        assert_eq!(ctx.unit_for("delta_bar").as_deref(), Some("delta_kg/cm\u{b2}"));
        assert_eq!(ctx.unit_for("-"), None);
        // the engine gets it as Custom with every unit spelled out
        assert_eq!(UnitSetName::FieldDefault.engine_name(), UnitSetName::Custom);
        assert_eq!(ctx.custom_map().get("pressure").map(String::as_str), Some("kg/cm\u{b2}(g)"));
    }

    #[test]
    fn short_units() {
        assert_eq!(short_unit("bar(a)"), "bar");
        assert_eq!(short_unit("psi(a)"), "psi");
        assert_eq!(short_unit("kg/cm\u{b2}(g)"), "kg/cm\u{b2}(g)");
    }
}
