//! Capillary-channel validation: per-branch parameter ranges, and the
//! network-level wetting rules that keep the initial condition physical
//! (`crate::capillary` documents the model).

use crate::capillary::initial_node_wetness;
use crate::components::capillary_channel::{
    DEFAULT_STOP_VALVE_EXPANSION, DEFAULT_SURFACE_TENSION, rect_burst_pressure,
};
use crate::js_compat::{js_number_to_string, js_round};
use crate::schema::{BranchComponent, ChannelEnd, Param, ResolvedNetworkConfig};

fn finite(v: f64) -> bool {
    v.is_finite()
}

/// JS `Number.prototype.toFixed(digits)`: rounds the exact binary value
/// half-up (ties pick the larger magnitude), unlike Rust's half-to-even
/// formatting, and prints `-0.0` for small negatives.
pub(crate) fn js_to_fixed(x: f64, digits: usize) -> String {
    if x.is_nan() {
        return "NaN".to_string();
    }
    if x.is_infinite() || x.abs() >= 1e21 {
        return js_number_to_string(x);
    }
    let negative = x < 0.0;
    // Rust prints the exact decimal expansion; 40 places cover every tie.
    let exact = format!("{:.40}", x.abs());
    let (int_part, frac_part) = exact.split_once('.').unwrap_or((&exact, ""));
    let mut kept: Vec<u8> = int_part
        .bytes()
        .chain(frac_part.bytes().take(digits))
        .collect();
    let round_up = frac_part.as_bytes().get(digits).is_some_and(|d| *d >= b'5');
    if round_up {
        let mut i = kept.len();
        loop {
            if i == 0 {
                kept.insert(0, b'1');
                break;
            }
            i -= 1;
            if kept[i] == b'9' {
                kept[i] = b'0';
            } else {
                kept[i] += 1;
                break;
            }
        }
    }
    let int_len = kept.len() - digits;
    let mut out = String::new();
    if negative {
        out.push('-');
    }
    out.push_str(std::str::from_utf8(&kept[..int_len]).unwrap_or("0"));
    if digits > 0 {
        out.push('.');
        out.push_str(std::str::from_utf8(&kept[int_len..]).unwrap_or(""));
    }
    out
}

/// Parameter-range errors of one `capillaryChannel` branch (empty for any
/// other component).
pub fn capillary_channel_param_errors(id: &str, component: &BranchComponent) -> Vec<String> {
    let BranchComponent::CapillaryChannel {
        width,
        height,
        length,
        elevation_change,
        contact_angle,
        contact_angle_top,
        contact_angle_bottom,
        contact_angle_sides,
        surface_tension,
        capillary_pressure,
        gas_viscosity,
        initial_fill,
        stop_valve,
        ..
    } = component
    else {
        return Vec::new();
    };
    let mut errors: Vec<String> = Vec::new();
    let name = format!("Capillary channel {id}");
    let r = Param::resolved;
    for (f, v) in [("width", width), ("height", height), ("length", length)] {
        let v = r(v);
        if !(finite(v) && v > 0.0) {
            errors.push(format!("{name} {f} must be positive"));
        }
    }
    let angle = r(contact_angle);
    if !(finite(angle) && angle >= 0.0 && angle <= 180.0) {
        errors.push(format!("{name} contactAngle must be in [0, 180] degrees"));
    }
    for (f, v) in [
        ("contactAngleTop", contact_angle_top),
        ("contactAngleBottom", contact_angle_bottom),
        ("contactAngleSides", contact_angle_sides),
    ] {
        if let Some(v) = v.as_ref().map(r)
            && !(finite(v) && v >= 0.0 && v <= 180.0)
        {
            errors.push(format!("{name} {f} must be in [0, 180] degrees"));
        }
    }
    if let Some(v) = surface_tension.as_ref().map(r)
        && !(finite(v) && v >= 0.0)
    {
        errors.push(format!(
            "{name} surfaceTension must be a non-negative number (N/m)"
        ));
    }
    if let Some(v) = capillary_pressure.as_ref().map(r)
        && !finite(v)
    {
        errors.push(format!(
            "{name} capillaryPressure must be a finite number (Pa)"
        ));
    }
    if let Some(v) = gas_viscosity.as_ref().map(r)
        && !(finite(v) && v > 0.0)
    {
        errors.push(format!("{name} gasViscosity must be positive"));
    }
    if let Some(v) = initial_fill.as_ref().map(r)
        && !(finite(v) && v >= 0.0 && v <= 1.0)
    {
        errors.push(format!("{name} initialFill must be in [0, 1]"));
    }
    // `initialFillFrom` / `stopValve.end` are closed enums here.
    if let Some(v) = elevation_change.as_ref().map(r)
        && !finite(v)
    {
        errors.push(format!("{name} elevationChange must be a finite number"));
    }
    if let Some(sv) = stop_valve {
        if let Some(v) = sv.expansion_angle
            && !(finite(v) && v >= 0.0 && v <= 180.0)
        {
            errors.push(format!(
                "{name} stopValve.expansionAngle must be in [0, 180]"
            ));
        }
        if let Some(v) = sv.burst_pressure
            && !(finite(v) && v > 0.0)
        {
            errors.push(format!(
                "{name} stopValve.burstPressure must be positive (Pa)"
            ));
        }
        if sv.burst_pressure.is_none() && errors.is_empty() {
            let burst = rect_burst_pressure(
                r(width),
                r(height),
                surface_tension.as_ref().map_or(DEFAULT_SURFACE_TENSION, r),
                contact_angle_top.as_ref().map_or(angle, r),
                contact_angle_bottom.as_ref().map_or(angle, r),
                contact_angle_sides.as_ref().map_or(angle, r),
                sv.expansion_angle.unwrap_or(DEFAULT_STOP_VALVE_EXPANSION),
            );
            if !(burst > 0.0) {
                errors.push(format!(
                    "{name} stopValve cannot hold a meniscus: its geometric burst pressure is {} Pa (the wetting top/bottom walls out-pull the expanding sidewalls); use less wettable walls, a shallower channel relative to its width, or set stopValve.burstPressure",
                    js_to_fixed(burst, 1)
                ));
            }
        }
    }
    errors
}

/// Network-level capillary rules:
///  - a dry node may only be touched by capillaryChannel branches (every
///    other component assumes liquid throughout);
///  - the initial liquid column of each channel starts at a wet node, and
///    no channel starts with gas enclosed between two wet ends.
///
/// (`initiallyWet` is a typed boolean here, so the TypeScript type check has
/// no counterpart.)
pub fn validate_capillary_network(config: &ResolvedNetworkConfig) -> Vec<String> {
    let mut errors: Vec<String> = Vec::new();
    let caps: Vec<_> = config
        .branches
        .iter()
        .filter(|b| matches!(b.component, BranchComponent::CapillaryChannel { .. }))
        .collect();
    if caps.is_empty() {
        return errors;
    }

    let wet = initial_node_wetness(&config.nodes, &config.branches);
    for b in &config.branches {
        if matches!(b.component, BranchComponent::CapillaryChannel { .. }) {
            continue;
        }
        for n in [&b.from, &b.to] {
            if wet.get(n.as_str()) == Some(&false) {
                errors.push(format!(
                    "Node {n} starts dry (initiallyWet: false) but branch {} ({}) is not a capillaryChannel; only capillary channels can hold gas",
                    b.id,
                    b.component.type_name()
                ));
            }
        }
    }

    for b in caps {
        let BranchComponent::CapillaryChannel {
            initial_fill,
            initial_fill_from,
            ..
        } = &b.component
        else {
            continue;
        };
        let fill = initial_fill.as_ref().map_or(0.0, Param::resolved);
        if !finite(fill) {
            continue; // reported by the parameter checks
        }
        let from_end = initial_fill_from.unwrap_or(ChannelEnd::From) == ChannelEnd::From;
        let fill_end_node = if from_end { &b.from } else { &b.to };
        let other_node = if *fill_end_node == b.from {
            &b.to
        } else {
            &b.from
        };
        let fill_end_wet = wet.get(fill_end_node.as_str()) == Some(&true);
        let other_wet = wet.get(other_node.as_str()) == Some(&true);
        if fill > 0.0 && !fill_end_wet {
            errors.push(format!(
                "Capillary channel {} starts {}% filled from node {fill_end_node}, which is dry; set initiallyWet: true on {fill_end_node} or change initialFillFrom",
                b.id,
                js_number_to_string(js_round(fill * 100.0))
            ));
        } else if fill > 0.0 && fill < 1.0 && other_wet {
            errors.push(format!(
                "Capillary channel {} starts partly filled with both end nodes wet, enclosing gas; make {other_node} dry or set initialFill to 0 or 1",
                b.id
            ));
        } else if fill == 0.0 && fill_end_wet && other_wet {
            errors.push(format!(
                "Capillary channel {} starts empty between two wet nodes ({}, {}), enclosing gas; set initialFill: 1 for a primed channel or make one end dry",
                b.id, b.from, b.to
            ));
        }
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::js_to_fixed;

    #[test]
    fn to_fixed_matches_javascript() {
        // (value, digits, JS `value.toFixed(digits)`)
        let cases: [(f64, usize, &str); 14] = [
            (0.25, 1, "0.3"), // exact tie: JS picks the larger n (Rust formats "0.2")
            (0.75, 1, "0.8"),
            (-0.25, 1, "-0.3"),
            (1.25, 1, "1.3"),
            (2.5, 0, "3"),
            (-1234.5678, 1, "-1234.6"),
            (-0.04, 1, "-0.0"),
            (-0.0, 1, "0.0"),
            (0.0, 1, "0.0"),
            (9.96, 1, "10.0"),
            (99.95, 1, "100.0"), // 99.95 = 99.9500000000000028…: above the tie
            (-1e-9, 1, "-0.0"),
            (123456.0, 1, "123456.0"),
            (0.05, 1, "0.1"), // 0.05 is above the tie in binary
        ];
        for (x, d, want) in cases {
            let got = js_to_fixed(x, d);
            assert_eq!(got, want, "({x}).toFixed({d})");
        }
        assert_eq!(js_to_fixed(f64::NAN, 1), "NaN");
        assert_eq!(js_to_fixed(f64::INFINITY, 1), "Infinity");
        assert_eq!(js_to_fixed(f64::NEG_INFINITY, 1), "-Infinity");
        assert_eq!(js_to_fixed(1e21, 1), "1e+21");
    }
}
