//! One engineering-number formatting philosophy (port of `src/ui/format.ts`):
//! `format_sig` for the significant-figure rule, `resolve_scale` to pick ONE
//! display unit for a column/axis/legend, `format_with_unit` for a single value
//! honouring the user's unit preferences.

use super::js_fmt::{to_exponential, to_precision};
use super::units::{QuantityKind, UnitDef, UnitPreferences, base_unit, unit_def, units};

/// Plain-notation window of [`format_sig`].
const EXP_HI: f64 = 1e7;
const EXP_LO: f64 = 1e-4;

/// `sig_figs` significant digits (trailing zeros stripped), thousands
/// separators at |v| ≥ 1000, exponential notation only outside `[1e-4, 1e7)`.
pub fn format_sig(value: f64, sig_figs: usize) -> String {
    if !value.is_finite() {
        return openflume_core::js_compat::js_number_to_string(value);
    }
    if value == 0.0 {
        return "0".into();
    }
    let abs = value.abs();
    let sig = sig_figs.max(1);
    if !(EXP_LO..EXP_HI).contains(&abs) {
        let text = to_exponential(value, sig - 1);
        let (mant, exp) = text.split_once('e').expect("exponent form");
        let mant = if mant.contains('.') {
            mant.trim_end_matches('0').trim_end_matches('.')
        } else {
            mant
        };
        return format!("{mant}e{exp}");
    }
    // toPrecision can itself emit exponent form inside our window; parsing it
    // back collapses it and strips insignificant trailing zeros.
    let rounded: f64 = to_precision(value, sig).parse().unwrap_or(value);
    let s = openflume_core::js_compat::js_number_to_string(rounded);
    if abs < 1000.0 {
        return s;
    }
    let (int, frac) = match s.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (s.as_str(), None),
    };
    let (neg, digits) = match int.strip_prefix('-') {
        Some(d) => (true, d),
        None => (false, int),
    };
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    format!(
        "{}{}{}",
        if neg { "-" } else { "" },
        out,
        frac.map(|f| format!(".{f}")).unwrap_or_default()
    )
}

/// Default significant figures of the result tables.
pub const DEFAULT_SIG_FIGS: usize = 4;

/// The unit chosen for a column / axis / legend.
#[derive(Debug, Clone, Copy)]
pub struct ScaleChoice {
    pub unit: &'static UnitDef,
}

impl ScaleChoice {
    pub fn unit_id(&self) -> &'static str {
        self.unit.id
    }
    pub fn unit_label(&self) -> &'static str {
        self.unit.symbol
    }
    /// Exact SI → display conversion (handles offset units correctly).
    pub fn convert(&self, si: f64) -> f64 {
        self.unit.from_si(si)
    }
}

/// The SI-prefix family eligible for auto-scaling.  bar/atm/psi, kg/h, L/min,
/// min/h, in/ft … are deliberately excluded: auto-scaling only picks a true
/// SI-prefix unit.  Kinds absent here are never auto-scaled.
fn auto_scale_family(kind: QuantityKind) -> &'static [&'static str] {
    use QuantityKind as Q;
    match kind {
        Q::Pressure => &["Pa", "kPa", "MPa"],
        Q::Length => &["m", "mm", "cm", "µm"],
        Q::Area => &["m²", "cm²", "mm²", "µm²"],
        Q::Volume => &["m³", "L", "mL", "µL", "nL"],
        Q::MassFlow => &["kg/s", "g/s"],
        Q::Density => &["kg/m³", "g/cm³"],
        Q::Power => &["W", "kW"],
        Q::HeatFlux => &["W/m²", "kW/m²"],
        Q::SpecificHeat => &["J/(kg·K)", "kJ/(kg·K)"],
        Q::SpecificEnergy => &["J/kg", "kJ/kg", "MJ/kg"],
        Q::SpecificEntropy => &["J/(kg·K)", "kJ/(kg·K)"],
        Q::Viscosity => &["Pa·s", "cP", "µPa·s"],
        _ => &[],
    }
}

/// Pick ONE display unit for a whole column from the max |value| (values are
/// SI).  A non-base preference is honoured verbatim; the base SI unit
/// auto-scales across the SI-prefix family so the largest magnitude lands in
/// `[1, 1000)` when possible.  Degenerate input falls back to the base unit.
pub fn resolve_scale(values: &[f64], kind: QuantityKind, unit_id: Option<&str>) -> ScaleChoice {
    let base_id = base_unit(kind);
    let pref = unit_id.unwrap_or(base_id);
    let choice = |id: &str| ScaleChoice {
        unit: unit_def(kind, id),
    };
    if pref != base_id {
        return choice(pref);
    }
    let family = auto_scale_family(kind);
    let mut candidates: Vec<&'static UnitDef> = family
        .iter()
        .filter_map(|id| units(kind).iter().find(|d| d.id == *id))
        .collect();
    if candidates.len() < 2 {
        return choice(base_id);
    }
    let max_abs = values
        .iter()
        .filter(|v| v.is_finite())
        .fold(0.0_f64, |m, v| m.max(v.abs()));
    if max_abs == 0.0 {
        return choice(base_id);
    }
    candidates.sort_by(|a, b| a.to_si(1.0).total_cmp(&b.to_si(1.0)));
    let mut picked = candidates[0];
    for def in &candidates {
        if max_abs / def.to_si(1.0) >= 1.0 {
            picked = def;
        }
    }
    choice(picked.id)
}

/// One SI value with its unit, honouring preferences (base-SI preferences
/// auto-scale through [`resolve_scale`]).
pub fn format_with_unit(
    value: f64,
    kind: QuantityKind,
    prefs: Option<&UnitPreferences>,
    sig_figs: usize,
) -> String {
    let unit_id = prefs
        .map(|p| p.get(kind))
        .unwrap_or_else(|| base_unit(kind));
    let scale = resolve_scale(&[value], kind, Some(unit_id));
    format_in_scale(value, &scale, sig_figs)
}

/// Format an SI value in a previously resolved scale.
pub fn format_in_scale(value: f64, scale: &ScaleChoice, sig_figs: usize) -> String {
    let num = format_sig(scale.convert(value), sig_figs);
    if scale.unit_label() == "-" {
        num
    } else {
        format!("{num} {}", scale.unit_label())
    }
}

/// Snap a comparison delta (current − baseline, display units) to +0 when it
/// is below what the display can show for the compared magnitude: the larger
/// of half the last displayed digit and 16 ULP of the reference.  Returns
/// canonical +0, never −0; non-finite deltas pass through.
pub fn clamp_display_delta(delta: f64, reference: f64, sig_figs: usize) -> f64 {
    if !delta.is_finite() {
        return delta;
    }
    if delta == 0.0 {
        return 0.0;
    }
    let r = reference.abs();
    let fp_floor = r.max(1.0) * f64::EPSILON * 16.0;
    let mag = if r > 0.0 {
        10f64.powf(r.log10().floor())
    } else {
        1.0
    };
    let display_floor = (mag * 10f64.powf(-((sig_figs.max(1) - 1) as f64))) / 2.0;
    if delta.abs() <= fp_floor.max(display_floor) {
        0.0
    } else {
        delta
    }
}
