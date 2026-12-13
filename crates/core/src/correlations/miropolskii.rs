//! Miropolskii film-boiling correlation (port of `correlations/miropolskii.ts`).

use std::f64::consts::PI;

use super::dittus_boelter::dittus_boelter_h;
use super::types::FALLBACK_H_FLOOR;
use crate::closure_params::ResolvedClosureParams;
use crate::fluids::{FluidResult, RealFluidApi};
use crate::js_compat::{js_max, js_min, js_pow};

/// JS truthiness of a number (`!x`): zero and NaN are falsy.
fn falsy(x: f64) -> bool {
    x == 0.0 || x.is_nan()
}

/// Miropolskii film-boiling correlation (Cross, Majumdar et al., J. Spacecraft
/// & Rockets 2002).  Falls back to Dittus–Boelter when the node is
/// single-phase.
///
/// (The TypeScript also takes the flow area, which it never reads; it is
/// dropped here.)
pub fn miropolskii_h(
    g: f64,
    d: f64,
    fluid: &dyn RealFluidApi,
    p: f64,
    h_node: f64,
    closure: &ResolvedClosureParams,
) -> FluidResult<f64> {
    let (c_p, c_h) = fluid.clamp_to_valid_ph(p, h_node);
    let ph = fluid.state_ph(c_p, c_h)?;

    let quality = match (ph.phase, ph.quality) {
        (crate::fluids::FluidPhase::TwoPhase, Some(q)) => q,
        _ => {
            // Single-phase fallback: use the single-phase state directly
            let mu = ph.mu;
            let k = ph.k.unwrap_or(0.0);
            let cp = ph.cp.unwrap_or(0.0);
            if falsy(k) || falsy(cp) || mu <= 0.0 {
                return Ok(FALLBACK_H_FLOOR);
            }
            return Ok(dittus_boelter_h(g, d, mu, k, cp, &closure.dittus_boelter));
        }
    };

    let sat = fluid.saturation_properties(p)?;
    let x = js_max(0.01, js_min(0.99, quality));

    let rhof = sat.rhof;
    let rhog = sat.rhog;
    let mug = sat.mug;
    let kg = sat.kg;
    let cpg = sat.cpg;

    if mug <= 0.0 || kg <= 0.0 || cpg <= 0.0 || rhof <= 0.0 || rhog <= 0.0 {
        return Ok(FALLBACK_H_FLOOR);
    }

    let mp = &closure.miropolskii;
    let re_g = (g * d) / mug;
    let pr_g = (cpg * mug) / kg;
    let y = 1.0
        - mp.y_coefficient
            * js_pow(rhof / rhog - 1.0, mp.y_density_exponent)
            * js_pow(1.0 - x, mp.y_quality_exponent);
    let nu = mp.leading_coefficient
        * js_pow(re_g * (x + (rhog / rhof) * (1.0 - x)), mp.reynolds_exponent)
        * js_pow(pr_g, mp.prandtl_exponent)
        * y;
    Ok((nu * kg) / d)
}

/// Convenience: compute Miropolskii h for a pipe branch (HeatedPipe boiling
/// option).  The signature is `components::heated_pipe::MiropolskiiPipeH`.
pub fn miropolskii_pipe_h(
    mdot: f64,
    diameter: f64,
    fluid: &dyn RealFluidApi,
    p: f64,
    h_node: f64,
    closure: &ResolvedClosureParams,
) -> FluidResult<f64> {
    let flow_area = (PI / 4.0) * diameter * diameter;
    let g = mdot.abs() / flow_area;
    miropolskii_h(g, diameter, fluid, p, h_node, closure)
}
