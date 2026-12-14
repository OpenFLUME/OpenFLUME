//! Display units, presets and conversion (port of `src/ui/units.ts`).
//!
//! Units are a DISPLAY preference only: the stored model is always SI, inputs
//! are typed in the display unit and converted on commit.  Temperature units
//! are affine, everything else is a plain factor.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::js_fmt::{rounded_to_precision_string, to_fixed};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QuantityKind {
    Pressure,
    Temperature,
    Length,
    Area,
    Volume,
    MassFlow,
    MassFlux,
    VolumetricFlow,
    Density,
    Velocity,
    Power,
    HeatFlux,
    ThermalConductivity,
    HeatTransferCoeff,
    SpecificHeat,
    SpecificEnergy,
    SpecificEntropy,
    Viscosity,
    Time,
    Angle,
    Dimensionless,
}

use QuantityKind as Q;

/// Every quantity kind, in the order the Setup → Units table lists them.
pub const ALL_QUANTITIES: [QuantityKind; 21] = [
    Q::Pressure,
    Q::Temperature,
    Q::Length,
    Q::Area,
    Q::Volume,
    Q::MassFlow,
    Q::MassFlux,
    Q::VolumetricFlow,
    Q::Density,
    Q::Velocity,
    Q::Power,
    Q::HeatFlux,
    Q::ThermalConductivity,
    Q::HeatTransferCoeff,
    Q::SpecificHeat,
    Q::SpecificEnergy,
    Q::SpecificEntropy,
    Q::Viscosity,
    Q::Time,
    Q::Angle,
    Q::Dimensionless,
];

impl QuantityKind {
    /// Human-readable name for settings rows and axis titles.
    pub fn label(self) -> &'static str {
        match self {
            Q::Pressure => "Pressure",
            Q::Temperature => "Temperature",
            Q::Length => "Length",
            Q::Area => "Area",
            Q::Volume => "Volume",
            Q::MassFlow => "Mass flow",
            Q::MassFlux => "Mass flux",
            Q::VolumetricFlow => "Volumetric flow",
            Q::Density => "Density",
            Q::Velocity => "Velocity",
            Q::Power => "Power",
            Q::HeatFlux => "Heat flux",
            Q::ThermalConductivity => "Thermal conductivity",
            Q::HeatTransferCoeff => "Heat transfer coefficient",
            Q::SpecificHeat => "Specific heat",
            Q::SpecificEnergy => "Specific energy",
            Q::SpecificEntropy => "Specific entropy",
            Q::Viscosity => "Viscosity",
            Q::Time => "Time",
            Q::Angle => "Angle",
            Q::Dimensionless => "Dimensionless",
        }
    }
}

/// How a unit maps to SI.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Conversion {
    /// `si = v * factor`
    Factor(f64),
    Celsius,
    Fahrenheit,
    Rankine,
    Degrees,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UnitDef {
    /// Persisted id (equal to the symbol except for the temperature units).
    pub id: &'static str,
    pub symbol: &'static str,
    pub conversion: Conversion,
}

impl UnitDef {
    pub fn to_si(&self, v: f64) -> f64 {
        match self.conversion {
            Conversion::Factor(f) => v * f,
            Conversion::Celsius => v + 273.15,
            Conversion::Fahrenheit => ((v + 459.67) * 5.0) / 9.0,
            Conversion::Rankine => (v * 5.0) / 9.0,
            Conversion::Degrees => v * (std::f64::consts::PI / 180.0),
        }
    }

    /// Display units per SI unit for a DIFFERENCE (offsets do not apply): the
    /// exact `factor` a delta is multiplied by.
    pub fn delta_factor(&self) -> f64 {
        match self.conversion {
            Conversion::Factor(f) => 1.0 / f,
            Conversion::Celsius => 1.0,
            Conversion::Fahrenheit | Conversion::Rankine => 9.0 / 5.0,
            Conversion::Degrees => 180.0 / std::f64::consts::PI,
        }
    }

    pub fn from_si(&self, v: f64) -> f64 {
        match self.conversion {
            Conversion::Factor(f) => v / f,
            Conversion::Celsius => v - 273.15,
            Conversion::Fahrenheit => (v * 9.0) / 5.0 - 459.67,
            Conversion::Rankine => (v * 9.0) / 5.0,
            Conversion::Degrees => v * (180.0 / std::f64::consts::PI),
        }
    }
}

const fn lin(symbol: &'static str, factor: f64) -> UnitDef {
    UnitDef {
        id: symbol,
        symbol,
        conversion: Conversion::Factor(factor),
    }
}

const IN: f64 = 0.0254;
const FT: f64 = 0.3048;
const LBM: f64 = 0.45359237;
const BTU: f64 = 1055.05585262;

static PRESSURE: [UnitDef; 6] = [
    lin("Pa", 1.0),
    lin("kPa", 1e3),
    lin("MPa", 1e6),
    lin("bar", 1e5),
    lin("atm", 101325.0),
    lin("psi", 6894.757293168),
];
static TEMPERATURE: [UnitDef; 4] = [
    lin("K", 1.0),
    UnitDef {
        id: "C",
        symbol: "°C",
        conversion: Conversion::Celsius,
    },
    UnitDef {
        id: "F",
        symbol: "°F",
        conversion: Conversion::Fahrenheit,
    },
    UnitDef {
        id: "R",
        symbol: "°R",
        conversion: Conversion::Rankine,
    },
];
static LENGTH: [UnitDef; 6] = [
    lin("m", 1.0),
    lin("mm", 1e-3),
    lin("cm", 1e-2),
    lin("µm", 1e-6),
    lin("in", IN),
    lin("ft", FT),
];
static AREA: [UnitDef; 5] = [
    lin("m²", 1.0),
    lin("cm²", 1e-4),
    lin("mm²", 1e-6),
    lin("µm²", 1e-12),
    lin("in²", IN * IN),
];
static VOLUME: [UnitDef; 8] = [
    lin("m³", 1.0),
    lin("L", 1e-3),
    lin("mL", 1e-6),
    lin("µL", 1e-9),
    lin("nL", 1e-12),
    lin("in³", IN * IN * IN),
    lin("ft³", FT * FT * FT),
    lin("gal(US)", 3.785411784e-3),
];
static MASS_FLOW: [UnitDef; 5] = [
    lin("kg/s", 1.0),
    lin("g/s", 1e-3),
    lin("kg/h", 1.0 / 3600.0),
    lin("lbm/s", LBM),
    lin("lbm/h", LBM / 3600.0),
];
// Mass flux G = ṁ/A.  1 lbm/(ft²·s) = 0.45359237 / 0.3048² kg/(m²·s).
static MASS_FLUX: [UnitDef; 2] = [lin("kg/(m²·s)", 1.0), lin("lbm/(ft²·s)", LBM / (FT * FT))];
static VOLUMETRIC_FLOW: [UnitDef; 7] = [
    lin("m³/s", 1.0),
    lin("L/min", 1e-3 / 60.0),
    lin("mL/min", 1e-6 / 60.0),
    lin("µL/min", 1e-9 / 60.0),
    lin("nL/min", 1e-12 / 60.0),
    lin("gpm(US)", 3.785411784e-3 / 60.0),
    lin("ft³/s", FT * FT * FT),
];
static DENSITY: [UnitDef; 3] = [
    lin("kg/m³", 1.0),
    lin("g/cm³", 1000.0),
    lin("lbm/ft³", 16.018463374),
];
static VELOCITY: [UnitDef; 2] = [lin("m/s", 1.0), lin("ft/s", FT)];
static POWER: [UnitDef; 3] = [lin("W", 1.0), lin("kW", 1000.0), lin("BTU/s", BTU)];
// 1 BTU_IT/(hr·ft²) = (1055.05585262/3600) / 0.3048² W/m².
static HEAT_FLUX: [UnitDef; 3] = [
    lin("W/m²", 1.0),
    lin("kW/m²", 1000.0),
    lin("BTU/(hr·ft²)", BTU / 3600.0 / (FT * FT)),
];
static THERMAL_CONDUCTIVITY: [UnitDef; 2] =
    [lin("W/(m·K)", 1.0), lin("BTU/(hr·ft·°F)", 1.730734666)];
static HEAT_TRANSFER_COEFF: [UnitDef; 2] =
    [lin("W/(m²·K)", 1.0), lin("BTU/(hr·ft²·°F)", 5.678263337)];
// Only exact, well-defined conversions (1 BTU_IT/(lbm·°F) = 4186.8 J/(kg·K)).
static SPECIFIC_HEAT: [UnitDef; 3] = [
    lin("J/(kg·K)", 1.0),
    lin("kJ/(kg·K)", 1000.0),
    lin("BTU/(lbm·°F)", 4186.8),
];
// 1 BTU_IT/lbm = 2326 J/kg exactly.
static SPECIFIC_ENERGY: [UnitDef; 4] = [
    lin("J/kg", 1.0),
    lin("kJ/kg", 1000.0),
    lin("MJ/kg", 1e6),
    lin("BTU/lbm", 2326.0),
];
// Dimensionally identical to specific heat but kept separate so labels and
// unit preferences can differ; US customary is per degree Rankine.
static SPECIFIC_ENTROPY: [UnitDef; 3] = [
    lin("J/(kg·K)", 1.0),
    lin("kJ/(kg·K)", 1000.0),
    lin("BTU/(lbm·°R)", 4186.8),
];
// 1 lbm/(ft·s) = 0.45359237 / 0.3048 Pa·s.
static VISCOSITY: [UnitDef; 4] = [
    lin("Pa·s", 1.0),
    lin("cP", 1e-3),
    lin("µPa·s", 1e-6),
    lin("lbm/(ft·s)", LBM / FT),
];
static TIME: [UnitDef; 3] = [lin("s", 1.0), lin("min", 60.0), lin("h", 3600.0)];
static ANGLE: [UnitDef; 2] = [
    UnitDef {
        id: "deg",
        symbol: "deg",
        conversion: Conversion::Degrees,
    },
    lin("rad", 1.0),
];
// The id `rad` is a plain factor; keep its symbol equal to the id.
static DIMENSIONLESS: [UnitDef; 1] = [lin("-", 1.0)];

/// Every unit of a quantity; the first is the SI base unit.
pub fn units(kind: QuantityKind) -> &'static [UnitDef] {
    match kind {
        Q::Pressure => &PRESSURE,
        Q::Temperature => &TEMPERATURE,
        Q::Length => &LENGTH,
        Q::Area => &AREA,
        Q::Volume => &VOLUME,
        Q::MassFlow => &MASS_FLOW,
        Q::MassFlux => &MASS_FLUX,
        Q::VolumetricFlow => &VOLUMETRIC_FLOW,
        Q::Density => &DENSITY,
        Q::Velocity => &VELOCITY,
        Q::Power => &POWER,
        Q::HeatFlux => &HEAT_FLUX,
        Q::ThermalConductivity => &THERMAL_CONDUCTIVITY,
        Q::HeatTransferCoeff => &HEAT_TRANSFER_COEFF,
        Q::SpecificHeat => &SPECIFIC_HEAT,
        Q::SpecificEnergy => &SPECIFIC_ENERGY,
        Q::SpecificEntropy => &SPECIFIC_ENTROPY,
        Q::Viscosity => &VISCOSITY,
        Q::Time => &TIME,
        Q::Angle => &ANGLE,
        Q::Dimensionless => &DIMENSIONLESS,
    }
}

/// The unit with `unit_id`, or the SI base unit when the id is unknown (a
/// stale persisted preference must never break a field).
pub fn unit_def(kind: QuantityKind, unit_id: &str) -> &'static UnitDef {
    let defs = units(kind);
    defs.iter().find(|d| d.id == unit_id).unwrap_or(&defs[0])
}

pub fn base_unit(kind: QuantityKind) -> &'static str {
    units(kind)[0].id
}

pub fn convert_to_si(kind: QuantityKind, value: f64, unit_id: &str) -> f64 {
    unit_def(kind, unit_id).to_si(value)
}

pub fn convert_from_si(kind: QuantityKind, value: f64, unit_id: &str) -> f64 {
    unit_def(kind, unit_id).from_si(value)
}

/// One display unit per quantity.  Persisted as a JSON object keyed by the
/// quantity's camelCase name (the same shape the web build wrote).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct UnitPreferences(BTreeMap<QuantityKind, String>);

impl UnitPreferences {
    /// The preferred unit id; a missing entry falls back to the base unit.
    pub fn get(&self, kind: QuantityKind) -> &str {
        self.0
            .get(&kind)
            .map(String::as_str)
            .unwrap_or_else(|| base_unit(kind))
    }

    pub fn set(&mut self, kind: QuantityKind, unit_id: impl Into<String>) {
        self.0.insert(kind, unit_id.into());
    }

    pub fn unit(&self, kind: QuantityKind) -> &'static UnitDef {
        unit_def(kind, self.get(kind))
    }

    /// Fill any kind missing from `self` from the SI preset: preferences
    /// persisted by an older build may lack kinds added later.
    pub fn merged_over_si(mut stored: UnitPreferences) -> UnitPreferences {
        let mut out = si_preset();
        out.0.append(&mut stored.0);
        out
    }
}

impl Default for UnitPreferences {
    fn default() -> Self {
        si_preset()
    }
}

fn preset(table: [&str; 21]) -> UnitPreferences {
    UnitPreferences(
        ALL_QUANTITIES
            .iter()
            .zip(table)
            .map(|(k, u)| (*k, u.to_string()))
            .collect(),
    )
}

pub fn si_preset() -> UnitPreferences {
    preset([
        "Pa",
        "K",
        "m",
        "m²",
        "m³",
        "kg/s",
        "kg/(m²·s)",
        "m³/s",
        "kg/m³",
        "m/s",
        "W",
        "W/m²",
        "W/(m·K)",
        "W/(m²·K)",
        "J/(kg·K)",
        "J/kg",
        "J/(kg·K)",
        "Pa·s",
        "s",
        "deg",
        "-",
    ])
}

pub fn metric_preset() -> UnitPreferences {
    preset([
        "bar",
        "C",
        "mm",
        "cm²",
        "L",
        "kg/h",
        "kg/(m²·s)",
        "L/min",
        "kg/m³",
        "m/s",
        "kW",
        "kW/m²",
        "W/(m·K)",
        "W/(m²·K)",
        "kJ/(kg·K)",
        "kJ/kg",
        "kJ/(kg·K)",
        "cP",
        "s",
        "deg",
        "-",
    ])
}

pub fn us_preset() -> UnitPreferences {
    preset([
        "psi",
        "F",
        "in",
        "in²",
        "gal(US)",
        "lbm/s",
        "lbm/(ft²·s)",
        "gpm(US)",
        "lbm/ft³",
        "ft/s",
        "BTU/s",
        "BTU/(hr·ft²)",
        "BTU/(hr·ft·°F)",
        "BTU/(hr·ft²·°F)",
        "BTU/(lbm·°F)",
        "BTU/lbm",
        "BTU/(lbm·°R)",
        "lbm/(ft·s)",
        "s",
        "deg",
        "-",
    ])
}

/// The named presets, in toolbar order.
pub const PRESET_NAMES: [&str; 3] = ["SI", "Metric engineering", "US customary"];

pub fn preset_by_name(name: &str) -> Option<UnitPreferences> {
    match name {
        "SI" => Some(si_preset()),
        "Metric engineering" => Some(metric_preset()),
        "US customary" => Some(us_preset()),
        _ => None,
    }
}

/// Name of the preset the preferences match exactly, else `"Custom"`.
pub fn active_unit_preset(preferences: &UnitPreferences) -> &'static str {
    for name in PRESET_NAMES {
        if preset_by_name(name).as_ref() == Some(preferences) {
            return name;
        }
    }
    "Custom"
}

/// Six significant digits, trailing zeros stripped (`formatNumber`).
pub fn format_number(v: f64) -> String {
    if !v.is_finite() {
        return openflume_core::js_compat::js_number_to_string(v);
    }
    if v == 0.0 {
        return "0".into();
    }
    rounded_to_precision_string(v, 6)
}

/// A value with its unit; base SI units auto-scale for the common kinds.
pub fn format_value(v: f64, kind: QuantityKind, unit_id: &str) -> String {
    let def = unit_def(kind, unit_id);
    let val = def.from_si(v);
    if unit_id == base_unit(kind) {
        let abs = val.abs();
        match kind {
            Q::Pressure => {
                return if abs >= 1e6 {
                    format!("{} MPa", to_fixed(val / 1e6, 2))
                } else if abs >= 1e3 {
                    format!("{} kPa", to_fixed(val / 1e3, 1))
                } else {
                    format!("{} Pa", to_fixed(val, 0))
                };
            }
            Q::MassFlow => {
                return if abs >= 1.0 {
                    format!("{} kg/s", to_fixed(val, 3))
                } else if abs >= 1e-3 {
                    format!("{} g/s", to_fixed(val * 1000.0, 2))
                } else {
                    format!("{} mg/s", to_fixed(val * 1e6, 1))
                };
            }
            Q::Temperature => return format!("{} K", to_fixed(val, 1)),
            Q::Velocity => return format!("{} m/s", to_fixed(val, 2)),
            Q::Density => return format!("{} kg/m³", to_fixed(val, 2)),
            _ => {}
        }
    }
    format!("{} {}", format_number(val), def.symbol)
}
