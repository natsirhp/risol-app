//! Engineering units and conversion to and from SI.
//!
//! Documents keep numbers in the unit the person typed (`value` + `unit`);
//! the model file sent to a simulator is always SI. Every unit is
//! `si = value * factor + offset`, which covers the offset scales
//! (degrees Celsius / Fahrenheit, gauge pressure) as well as plain
//! multiples. Units that FlowDraft does not know are passed through
//! unchanged by the exporter.

/// What a unit measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dimension {
    /// An absolute temperature (K, °C, °F).
    Temperature,
    /// A temperature difference (delta_K, delta_C, delta_F).
    TemperatureDifference,
    /// Absolute pressure; gauge units add atmospheric pressure.
    Pressure,
    /// A pressure drop or rise (delta_bar ...): no gauge offset.
    PressureDifference,
    MassFlow,
    MolarFlow,
    VolumetricFlow,
    MolarEnthalpy,
    MolarEntropy,
    Power,
    Length,
    Area,
    Volume,
    Density,
    DynamicViscosity,
    KinematicViscosity,
    ThermalConductivity,
    SurfaceTension,
    MassHeatCapacity,
    MassEnthalpy,
    HeatingValueVol,
    /// A dimensionless fraction (`-`, `%`, `ppm`).
    Fraction,
}

impl Dimension {
    pub const ALL: [Dimension; 22] = [
        Dimension::Temperature,
        Dimension::TemperatureDifference,
        Dimension::Pressure,
        Dimension::PressureDifference,
        Dimension::MassFlow,
        Dimension::MolarFlow,
        Dimension::VolumetricFlow,
        Dimension::MolarEnthalpy,
        Dimension::MolarEntropy,
        Dimension::Power,
        Dimension::Length,
        Dimension::Area,
        Dimension::Volume,
        Dimension::Density,
        Dimension::DynamicViscosity,
        Dimension::KinematicViscosity,
        Dimension::ThermalConductivity,
        Dimension::SurfaceTension,
        Dimension::MassHeatCapacity,
        Dimension::MassEnthalpy,
        Dimension::HeatingValueVol,
        Dimension::Fraction,
    ];

    /// The SI unit the model file uses for this dimension.
    pub fn si_unit(&self) -> &'static str {
        match self {
            Dimension::Temperature | Dimension::TemperatureDifference => "K",
            Dimension::Pressure | Dimension::PressureDifference => "Pa",
            Dimension::MassFlow => "kg/s",
            Dimension::MolarFlow => "mol/s",
            Dimension::VolumetricFlow => "m3/s",
            Dimension::MolarEnthalpy => "J/mol",
            Dimension::MolarEntropy => "J/(mol*K)",
            Dimension::Power => "W",
            Dimension::Length => "m",
            Dimension::Area => "m2",
            Dimension::Volume => "m3",
            Dimension::Density => "kg/m3",
            Dimension::DynamicViscosity => "Pa*s",
            Dimension::KinematicViscosity => "m2/s",
            Dimension::ThermalConductivity => "W/(m*K)",
            Dimension::SurfaceTension => "N/m",
            Dimension::MassHeatCapacity => "J/(kg*K)",
            Dimension::MassEnthalpy => "J/kg",
            Dimension::HeatingValueVol => "J/m3",
            Dimension::Fraction => "-",
        }
    }
}

/// Standard atmosphere in Pa (gauge pressure is relative to it).
pub const ATMOSPHERE_PA: f64 = 101_325.0;

/// One unit: `si = value * factor + offset`.
#[derive(Debug, PartialEq)]
pub struct Unit {
    /// The name stored in files and shown in the unit selector.
    pub name: &'static str,
    /// Other spellings accepted when reading (compared case-insensitively
    /// without spaces).
    pub aliases: &'static [&'static str],
    pub dimension: Dimension,
    pub factor: f64,
    pub offset: f64,
}

const PSI: f64 = 6_894.757_293_168;
const MMBTU_H: f64 = 1_055_055_852.62 / 3600.0;

macro_rules! unit {
    ($name:expr, [$($a:expr),*], $dim:expr, $f:expr, $o:expr) => {
        Unit { name: $name, aliases: &[$($a),*], dimension: $dim, factor: $f, offset: $o }
    };
}

use Dimension as D;

/// Every unit FlowDraft knows, grouped by dimension. The first unit of a
/// dimension is the default offered in the interface.
pub static UNITS: &[Unit] = &[
    // Temperature
    unit!("K", ["kelvin"], D::Temperature, 1.0, 0.0),
    unit!("°C", ["C", "degC", "celsius"], D::Temperature, 1.0, 273.15),
    unit!("°F", ["F", "degF", "fahrenheit"], D::Temperature, 5.0 / 9.0, 459.67 * 5.0 / 9.0),
    // Temperature difference
    unit!("delta_K", ["ΔK", "dK"], D::TemperatureDifference, 1.0, 0.0),
    unit!("delta_C", ["Δ°C", "dC"], D::TemperatureDifference, 1.0, 0.0),
    unit!("delta_F", ["Δ°F", "dF"], D::TemperatureDifference, 5.0 / 9.0, 0.0),
    // Pressure (plain bar / kPa / psi mean absolute)
    unit!("Pa", [], D::Pressure, 1.0, 0.0),
    unit!("kPa(a)", ["kPa", "kPaa"], D::Pressure, 1e3, 0.0),
    unit!("kPa(g)", ["kPag"], D::Pressure, 1e3, ATMOSPHERE_PA),
    unit!("MPa", ["MPa(a)"], D::Pressure, 1e6, 0.0),
    unit!("bar(a)", ["bar", "bara"], D::Pressure, 1e5, 0.0),
    unit!("bar(g)", ["barg"], D::Pressure, 1e5, ATMOSPHERE_PA),
    unit!("psi(a)", ["psi", "psia"], D::Pressure, PSI, 0.0),
    unit!("psi(g)", ["psig"], D::Pressure, PSI, ATMOSPHERE_PA),
    unit!("atm", [], D::Pressure, ATMOSPHERE_PA, 0.0),
    // Field set (SimData units/units.csv: factors from pint, 98066.5 Pa per kgf/cm2)
    unit!("kg/cm\u{b2}(a)", ["kg/cm2a", "kgf/cm2(a)"], D::Pressure, 98_066.5, 0.0),
    unit!("kg/cm\u{b2}(g)", ["kg/cm2g", "kgf/cm2(g)"], D::Pressure, 98_066.5, ATMOSPHERE_PA),
    // Pressure difference
    unit!("delta_Pa", [], D::PressureDifference, 1.0, 0.0),
    unit!("delta_kPa", ["ΔkPa", "dkPa"], D::PressureDifference, 1e3, 0.0),
    unit!("delta_bar", ["Δbar", "dbar"], D::PressureDifference, 1e5, 0.0),
    unit!("delta_psi", ["Δpsi", "dpsi"], D::PressureDifference, PSI, 0.0),
    // kgf/cm² factor from SimData units.csv (kg/cm²(a): 98066.5 Pa), without the gauge offset
    unit!("delta_kg/cm\u{b2}", ["Δkg/cm2", "delta_kg/cm2", "dkg/cm2"], D::PressureDifference, 98_066.5, 0.0),
    // Mass flow
    unit!("kg/s", [], D::MassFlow, 1.0, 0.0),
    unit!("kg/h", [], D::MassFlow, 1.0 / 3600.0, 0.0),
    unit!("t/h", [], D::MassFlow, 1000.0 / 3600.0, 0.0),
    unit!("t/d", [], D::MassFlow, 1000.0 / 86_400.0, 0.0),
    unit!("lb/h", [], D::MassFlow, 0.453_592_37 / 3600.0, 0.0),
    unit!("lb/min", [], D::MassFlow, 0.453_592_37 / 60.0, 0.0),
    // Molar flow
    unit!("mol/s", [], D::MolarFlow, 1.0, 0.0),
    unit!("kmol/s", [], D::MolarFlow, 1e3, 0.0),
    unit!("kmol/h", [], D::MolarFlow, 1000.0 / 3600.0, 0.0),
    unit!("mol/h", [], D::MolarFlow, 1.0 / 3600.0, 0.0),
    unit!("lbmol/h", ["lbmol/hr"], D::MolarFlow, 0.125_997_880_555_555_55, 0.0),
    unit!("MMSCFD", [], D::MolarFlow, 13.834_387_802_979_357, 0.0),
    // Volumetric flow
    unit!("m3/s", ["m^3/s", "m3liq/s"], D::VolumetricFlow, 1.0, 0.0),
    unit!("m3/h", ["m^3/h", "Sm3/h", "m3std/h"], D::VolumetricFlow, 1.0 / 3600.0, 0.0),
    unit!("L/min", [], D::VolumetricFlow, 1e-3 / 60.0, 0.0),
    unit!("gpm", ["USGPM", "gal/min"], D::VolumetricFlow, 6.309_019_64e-5, 0.0),
    unit!("sgpm", ["gpm(std)"], D::VolumetricFlow, 6.309_019_64e-5, 0.0),
    unit!("ft3/h", ["ft^3/h"], D::VolumetricFlow, 0.028_316_846_592 / 3600.0, 0.0),
    unit!("bbl/h", ["bbl/hr"], D::VolumetricFlow, 0.158_987_294_928 / 3600.0, 0.0),
    unit!("bbl/d", ["bpd"], D::VolumetricFlow, 0.158_987_294_928 / 86_400.0, 0.0),
    // Molar enthalpy
    unit!("J/mol", [], D::MolarEnthalpy, 1.0, 0.0),
    unit!("kJ/mol", [], D::MolarEnthalpy, 1e3, 0.0),
    unit!("kJ/kmol", [], D::MolarEnthalpy, 1.0, 0.0),
    unit!("Btu/lbmol", [], D::MolarEnthalpy, 2.326, 0.0),
    // Molar entropy
    unit!("J/(mol*K)", ["J/mol-K"], D::MolarEntropy, 1.0, 0.0),
    unit!("kJ/(kmol*K)", ["kJ/kmol-K"], D::MolarEntropy, 1.0, 0.0),
    unit!("Btu/(lbmol*°F)", ["Btu/lbmol-F"], D::MolarEntropy, 4.1868, 0.0),
    // Power / duty
    unit!("W", [], D::Power, 1.0, 0.0),
    unit!("kW", [], D::Power, 1e3, 0.0),
    unit!("MW", [], D::Power, 1e6, 0.0),
    unit!("MMBtu/h", [], D::Power, MMBTU_H, 0.0),
    unit!("Btu/h", [], D::Power, MMBTU_H / 1e6, 0.0),
    unit!("hp", ["horsepower"], D::Power, 745.699_871_582_270_1, 0.0),
    unit!("Gcal/h", ["Gcal/hr"], D::Power, 1_162_222.222_222_222_2, 0.0),
    // Length, area, volume
    unit!("m", [], D::Length, 1.0, 0.0),
    unit!("mm", [], D::Length, 1e-3, 0.0),
    unit!("cm", [], D::Length, 1e-2, 0.0),
    unit!("in", [], D::Length, 0.0254, 0.0),
    unit!("ft", [], D::Length, 0.3048, 0.0),
    unit!("m2", ["m²"], D::Area, 1.0, 0.0),
    unit!("m3", ["m³"], D::Volume, 1.0, 0.0),
    unit!("L", ["litre", "liter"], D::Volume, 1e-3, 0.0),
    // Density
    unit!("kg/m3", ["kg/m^3"], D::Density, 1.0, 0.0),
    unit!("g/cm3", ["g/mL"], D::Density, 1e3, 0.0),
    unit!("lb/ft3", ["lb/ft^3"], D::Density, 16.018_463_373_960_14, 0.0),
    // Dynamic viscosity
    unit!("Pa*s", ["Pa.s"], D::DynamicViscosity, 1.0, 0.0),
    unit!("mPa*s", [], D::DynamicViscosity, 1e-3, 0.0),
    unit!("cP", [], D::DynamicViscosity, 1e-3, 0.0),
    // Kinematic viscosity
    unit!("m2/s", ["m^2/s"], D::KinematicViscosity, 1.0, 0.0),
    unit!("cSt", [], D::KinematicViscosity, 1e-6, 0.0),
    unit!("St", [], D::KinematicViscosity, 1e-4, 0.0),
    // Thermal conductivity
    unit!("W/(m*K)", ["W/m-K"], D::ThermalConductivity, 1.0, 0.0),
    unit!("Btu/(h*ft*°F)", ["Btu/(h*ft*F)"], D::ThermalConductivity, 1.730_734_666_371_39, 0.0),
    // Surface tension
    unit!("N/m", [], D::SurfaceTension, 1.0, 0.0),
    unit!("mN/m", ["dyn/cm"], D::SurfaceTension, 1e-3, 0.0),
    unit!("lbf/ft", [], D::SurfaceTension, 14.593_902_937_206_364, 0.0),
    // Mass heat capacity
    unit!("J/(kg*K)", ["J/kg-K"], D::MassHeatCapacity, 1.0, 0.0),
    unit!("kJ/(kg*K)", ["kJ/kg-K"], D::MassHeatCapacity, 1e3, 0.0),
    unit!("Btu/(lb*°F)", ["Btu/(lb*F)"], D::MassHeatCapacity, 4_186.8, 0.0),
    // Mass enthalpy
    unit!("J/kg", [], D::MassEnthalpy, 1.0, 0.0),
    unit!("kJ/kg", [], D::MassEnthalpy, 1e3, 0.0),
    unit!("Btu/lb", [], D::MassEnthalpy, 2_326.0, 0.0),
    // Volumetric heating value
    unit!("J/m3", ["J/m^3"], D::HeatingValueVol, 1.0, 0.0),
    unit!("kJ/m3", ["kJ/m^3"], D::HeatingValueVol, 1e3, 0.0),
    unit!("MJ/m3", ["MJ/m^3"], D::HeatingValueVol, 1e6, 0.0),
    unit!("Btu/scf", ["Btu/ft3"], D::HeatingValueVol, 37_258.946, 0.0),
    // Fractions
    unit!("-", ["", "frac", "fraction"], D::Fraction, 1.0, 0.0),
    unit!("%", ["percent"], D::Fraction, 0.01, 0.0),
    unit!("ppm", ["ppmw", "ppmv"], D::Fraction, 1e-6, 0.0),
];

fn norm(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_lowercase()
}

/// Look a unit up by its name or one of its aliases.
pub fn find(name: &str) -> Option<&'static Unit> {
    let n = norm(name);
    UNITS.iter().find(|u| norm(u.name) == n || u.aliases.iter().any(|a| norm(a) == n))
}

/// The dimension a unit measures, if FlowDraft knows the unit.
pub fn dimension_of(unit: &str) -> Option<Dimension> {
    find(unit).map(|u| u.dimension)
}

/// The names of all units of a dimension (for the unit selector).
pub fn units_for(dimension: Dimension) -> Vec<&'static str> {
    UNITS.iter().filter(|u| u.dimension == dimension).map(|u| u.name).collect()
}

/// Convert a value in `unit` to SI.
pub fn to_si(value: f64, unit: &str) -> Result<f64, String> {
    let u = find(unit).ok_or_else(|| format!("unknown unit \"{unit}\""))?;
    Ok(value * u.factor + u.offset)
}

/// Convert an SI value to `unit`.
pub fn from_si(si: f64, unit: &str) -> Result<f64, String> {
    let u = find(unit).ok_or_else(|| format!("unknown unit \"{unit}\""))?;
    Ok((si - u.offset) / u.factor)
}

/// Convert between two units of the same dimension.
pub fn convert(value: f64, from: &str, to: &str) -> Result<f64, String> {
    let (a, b) = (find(from).ok_or_else(|| format!("unknown unit \"{from}\""))?, find(to).ok_or_else(|| format!("unknown unit \"{to}\""))?);
    if a.dimension != b.dimension {
        return Err(format!("cannot convert {from} to {to}: different quantities"));
    }
    from_si(to_si(value, from)?, to)
}

/// A value converted to SI: `(si value, si unit name)`. Unknown units are
/// returned unchanged.
pub fn to_si_or_pass(value: f64, unit: &str) -> (f64, String) {
    match find(unit) {
        Some(u) => (value * u.factor + u.offset, u.dimension.si_unit().to_string()),
        None => (value, unit.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-9 * (1.0 + a.abs().max(b.abs()))
    }

    #[test]
    fn temperatures() {
        assert!(close(to_si(25.0, "°C").unwrap(), 298.15));
        assert!(close(to_si(212.0, "°F").unwrap(), 373.15));
        assert!(close(convert(100.0, "°C", "°F").unwrap(), 212.0));
        assert!(close(convert(-40.0, "°C", "°F").unwrap(), -40.0));
        assert!(close(to_si(300.0, "K").unwrap(), 300.0));
        // A temperature difference has no offset.
        assert!(close(to_si(10.0, "delta_C").unwrap(), 10.0));
        assert!(close(to_si(18.0, "delta_F").unwrap(), 10.0));
        // A pressure difference has no gauge offset either.
        assert!(close(to_si(0.2, "delta_bar").unwrap(), 20_000.0));
    }

    #[test]
    fn pressures_absolute_and_gauge() {
        assert!(close(to_si(1.0, "bar(a)").unwrap(), 1e5));
        assert!(close(to_si(1.0, "bar").unwrap(), 1e5), "plain bar is absolute");
        assert!(close(to_si(0.0, "bar(g)").unwrap(), 101_325.0));
        assert!(close(to_si(1.0, "bar(g)").unwrap(), 201_325.0));
        assert!(close(to_si(100.0, "kPa").unwrap(), 1e5));
        assert!(close(to_si(10.0, "psi(g)").unwrap(), 10.0 * 6894.757_293_168 + 101_325.0));
        assert!(close(convert(1.01325, "bar(a)", "bar(g)").unwrap(), 0.0));
        assert!(close(convert(14.695_948_775, "psi(a)", "kPa(a)").unwrap(), 101.325));
    }

    #[test]
    fn flows_and_power() {
        assert!(close(to_si(3600.0, "kg/h").unwrap(), 1.0));
        assert!(close(to_si(1.0, "t/d").unwrap(), 1000.0 / 86_400.0));
        assert!(close(to_si(3.6, "kmol/h").unwrap(), 1.0));
        assert!(close(to_si(2.0, "kW").unwrap(), 2000.0));
        assert!(close(to_si(1.0, "MW").unwrap(), 1e6));
        assert!((to_si(1.0, "MMBtu/h").unwrap() - 293_071.07).abs() < 0.01);
        assert!(close(to_si(50.0, "%").unwrap(), 0.5));
    }

    #[test]
    fn every_unit_round_trips() {
        for u in UNITS {
            for v in [-273.0, -1.5, 0.0, 1.0, 42.5, 1e6] {
                let si = to_si(v, u.name).unwrap();
                assert!(close(from_si(si, u.name).unwrap(), v), "{} {v}", u.name);
            }
            // Names and aliases find themselves, case and spaces aside.
            assert_eq!(find(u.name), Some(u), "{}", u.name);
            for a in u.aliases {
                assert_eq!(find(a).map(|x| x.name), Some(u.name), "alias {a}");
            }
        }
    }

    #[test]
    fn names_are_unique_and_every_dimension_has_units() {
        let mut seen = std::collections::HashSet::new();
        for u in UNITS {
            assert!(seen.insert(norm(u.name)), "duplicate {}", u.name);
            for a in u.aliases {
                assert!(seen.insert(norm(a)), "duplicate alias {a}");
            }
        }
        for d in Dimension::ALL {
            assert!(!units_for(d).is_empty(), "{d:?}");
        }
    }

    #[test]
    fn spellings_and_errors() {
        assert_eq!(find("BARG").map(|u| u.name), Some("bar(g)"));
        assert_eq!(find(" kg / h ").map(|u| u.name), Some("kg/h"));
        assert_eq!(find("degC").map(|u| u.name), Some("°C"));
        assert!(to_si(1.0, "furlong").is_err());
        assert!(convert(1.0, "bar(a)", "kg/h").unwrap_err().contains("different"));
        assert_eq!(to_si_or_pass(5.0, "furlong"), (5.0, "furlong".to_string()));
        assert_eq!(dimension_of("MMBtu/h"), Some(Dimension::Power));
    }
}
