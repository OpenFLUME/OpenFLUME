//! Node sampling: every table value is computed here, from HEOS, as a pure
//! function of the node's coordinates.
//!
//! Each call works on fresh [`HeosState`]s / [`Core`]s, so no iterate,
//! guess or cache can leak from one node into another: the value stored at
//! a node does not depend on which tile was built first, on which thread, or
//! on what was computed before.  That is the determinism guarantee of the
//! tabular backend.

use crate::core::{Core, Param, Phase};
use crate::error::{Result, saturation_err, value_err};
use crate::fluid::Fluid;
use crate::state::{HeosState, InputPair};
use std::sync::Arc;

/// Properties tabulated on the 2-D grids, in this order.  All are strictly
/// positive and are interpolated as logarithms (see [`super::region`]).
pub(crate) const NPROP: usize = 5;
pub(crate) const P_T: usize = 0;
pub(crate) const P_RHO: usize = 1;
pub(crate) const P_CP: usize = 2;
pub(crate) const P_MU: usize = 3;
pub(crate) const P_K: usize = 4;

/// Relative step of the central differences that give the (T, ρ) slopes of
/// the transport correlations.  Transport models have no analytic
/// derivatives in HEOS; with smooth correlations a 1e-5 step leaves a
/// truncation error ~1e-11 and a rounding error ~1e-11 (relative), far below
/// the interpolation error of the grid.
const TRANSPORT_FD_REL: f64 = 1e-5;

/// Values (mass units) and (P, h) partials of the tabulated properties at
/// one state.  Missing transport (no model, or the model rejects the state)
/// is NaN.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sample {
    pub v: [f64; NPROP],
    /// ∂/∂P at constant h.
    pub dp: [f64; NPROP],
    /// ∂/∂h at constant P.
    pub dh: [f64; NPROP],
}

/// The (T, ρ, p) of a single-phase state, as left by a HEOS flash.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Trp {
    pub t: f64,
    pub rhomolar: f64,
    pub p: f64,
}

/// Single-phase HmassP flash.  A two-phase verdict is an error: a 2-D node
/// must lie strictly on one side of the dome.
pub(crate) fn flash_ph(fluid: &Arc<Fluid>, p: f64, h: f64) -> Result<Trp> {
    let mut s = HeosState::new(fluid.clone());
    s.update(InputPair::HmassP, h, p)?;
    if !s.core.phase.is_homogeneous() {
        return Err(value_err!("table node is not single-phase"));
    }
    Ok(Trp {
        t: s.core.t,
        rhomolar: s.core.rhomolar,
        p: s.core.p,
    })
}

/// PT flash, also returning the mass enthalpy.
pub(crate) fn flash_pt(fluid: &Arc<Fluid>, p: f64, t: f64) -> Result<(Trp, f64)> {
    let mut s = HeosState::new(fluid.clone());
    s.update(InputPair::PT, p, t)?;
    let h = s.hmass()?;
    Ok((
        Trp {
            t: s.core.t,
            rhomolar: s.core.rhomolar,
            p: s.core.p,
        },
        h,
    ))
}

/// PT flash with the gas phase imposed, for states below the triple
/// pressure.  HEOS's unconstrained PT flash rejects every (p < p_triple, T)
/// input of fluids whose melting line starts at the triple point (the
/// melting check runs first and has no curve there), while its own HmassP
/// flash solves those states as an imposed-phase gas; this is the same
/// evaluation.
pub(crate) fn flash_pt_gas(fluid: &Arc<Fluid>, p: f64, t: f64) -> Result<(Trp, f64)> {
    let mut s = HeosState::new(fluid.clone());
    s.core.specify_phase(Phase::Gas);
    s.update(InputPair::PT, p, t)?;
    let h = s.hmass()?;
    Ok((
        Trp {
            t: s.core.t,
            rhomolar: s.core.rhomolar,
            p: s.core.p,
        },
        h,
    ))
}

/// Saturated liquid and vapour states at `p` from HEOS's PQ flash (one flash
/// positions both).
pub(crate) fn flash_sat(fluid: &Arc<Fluid>, p: f64) -> Result<(Trp, Trp)> {
    let mut s = HeosState::new(fluid.clone());
    s.update(InputPair::PQ, p, 0.0)?;
    let l = Trp {
        t: s.sat_l.t,
        rhomolar: s.sat_l.rhomolar,
        p: s.sat_l.p,
    };
    let v = Trp {
        t: s.sat_v.t,
        rhomolar: s.sat_v.rhomolar,
        p: s.sat_v.p,
    };
    if !(l.t.is_finite() && l.rhomolar > 0.0 && v.t.is_finite() && v.rhomolar > 0.0) {
        return Err(saturation_err!("invalid saturation state"));
    }
    Ok((l, v))
}

/// Melting-or-minimum temperature HEOS's single-phase HmassP flash uses as
/// its lower bracket (`hsu_p_flash`: `Tmelt(p)` above the melting line's
/// minimum pressure, else `Tmin`; HEOS subtracts a further 1 mK, which the
/// table does not use, so the table's lowest isotherm is one HEOS accepts).
pub(crate) fn t_lower(fluid: &Fluid, p: f64) -> Result<f64> {
    match fluid.melting_line() {
        Some(m) if p > m.pmin => m.t_of_p(p),
        _ => Ok(fluid.eos.tmin),
    }
}

/// A scratch core positioned at (T, ρ, p).
pub(crate) fn core_at(fluid: &Arc<Fluid>, s: Trp) -> Result<Core> {
    let mut c = Core::new(fluid.clone());
    c.update_tdp_unchecked(s.t, s.rhomolar, s.p)?;
    Ok(c)
}

fn transport(c: &mut Core, which: usize) -> f64 {
    let r = if which == P_MU {
        c.calc_viscosity()
    } else {
        c.calc_conductivity()
    };
    match r {
        Ok(v) if v.is_finite() && v > 0.0 => v,
        _ => f64::NAN,
    }
}

/// Transport value and its slopes ∂/∂T|ρ, ∂/∂ρmolar|T by central
/// differences on fresh cores.
fn transport_with_slopes(fluid: &Arc<Fluid>, s: Trp, which: usize) -> (f64, f64, f64) {
    let Ok(mut c) = core_at(fluid, s) else {
        return (f64::NAN, f64::NAN, f64::NAN);
    };
    let v = transport(&mut c, which);
    if !v.is_finite() {
        return (f64::NAN, f64::NAN, f64::NAN);
    }
    let at = |t: f64, rho: f64| -> f64 {
        let mut c = Core::new(fluid.clone());
        match c.update_dmolar_t_direct(rho, t) {
            Ok(()) => transport(&mut c, which),
            Err(_) => f64::NAN,
        }
    };
    let dt = TRANSPORT_FD_REL * s.t;
    let dr = TRANSPORT_FD_REL * s.rhomolar;
    let v_t = (at(s.t + dt, s.rhomolar) - at(s.t - dt, s.rhomolar)) / (2.0 * dt);
    let v_r = (at(s.t, s.rhomolar + dr) - at(s.t, s.rhomolar - dr)) / (2.0 * dr);
    (v, v_t, v_r)
}

/// All tabulated properties and their (P, h) partials at a single-phase
/// state.  Thermodynamic partials are HEOS's analytic
/// `first_partial_deriv`; transport partials chain the (T, ρ) differences
/// above with the analytic ∂T, ∂ρ.
pub(crate) fn sample(fluid: &Arc<Fluid>, s: Trp, want_mu: bool, want_k: bool) -> Result<Sample> {
    let mut c = core_at(fluid, s)?;
    let mm = c.mm();
    let mut v = [f64::NAN; NPROP];
    let mut dp = [f64::NAN; NPROP];
    let mut dh = [f64::NAN; NPROP];
    v[P_T] = s.t;
    dp[P_T] = c.first_partial_deriv(Param::T, Param::P, Param::Hmass)?;
    dh[P_T] = c.first_partial_deriv(Param::T, Param::Hmass, Param::P)?;
    v[P_RHO] = s.rhomolar * mm;
    dp[P_RHO] = c.first_partial_deriv(Param::Dmass, Param::P, Param::Hmass)?;
    dh[P_RHO] = c.first_partial_deriv(Param::Dmass, Param::Hmass, Param::P)?;
    v[P_CP] = c.cpmolar()? / mm;
    dp[P_CP] = c.first_partial_deriv(Param::Cpmass, Param::P, Param::Hmass)?;
    dh[P_CP] = c.first_partial_deriv(Param::Cpmass, Param::Hmass, Param::P)?;
    for k in [P_T, P_RHO, P_CP] {
        if !(v[k].is_finite() && v[k] > 0.0 && dp[k].is_finite() && dh[k].is_finite()) {
            return Err(value_err!("non-finite table node"));
        }
    }
    // dρmolar = dρmass / M.
    let (drm_dp, drm_dh) = (dp[P_RHO] / mm, dh[P_RHO] / mm);
    for (k, want) in [(P_MU, want_mu), (P_K, want_k)] {
        if !want {
            continue;
        }
        let (val, v_t, v_r) = transport_with_slopes(fluid, s, k);
        if val.is_finite() && v_t.is_finite() && v_r.is_finite() {
            v[k] = val;
            dp[k] = v_t * dp[P_T] + v_r * drm_dp;
            dh[k] = v_t * dh[P_T] + v_r * drm_dh;
        }
    }
    Ok(Sample { v, dp, dh })
}

/// Values only (no partials) of the tabulated properties at a state: the
/// reference of the cell-centre check.
pub(crate) fn values(
    fluid: &Arc<Fluid>,
    s: Trp,
    want_mu: bool,
    want_k: bool,
) -> Result<[f64; NPROP]> {
    let mut c = core_at(fluid, s)?;
    let mm = c.mm();
    let mut v = [f64::NAN; NPROP];
    v[P_T] = s.t;
    v[P_RHO] = s.rhomolar * mm;
    v[P_CP] = c.cpmolar()? / mm;
    if want_mu {
        v[P_MU] = transport(&mut c, P_MU);
    }
    if want_k {
        v[P_K] = transport(&mut c, P_K);
    }
    Ok(v)
}

/// Saturation-line quantities, in this order.  `*_L` is the bubble side
/// (Q = 0), `*_V` the dew side (Q = 1).
pub(crate) const S_TL: usize = 0;
pub(crate) const S_TV: usize = 1;
pub(crate) const S_HL: usize = 2;
pub(crate) const S_HV: usize = 3;
pub(crate) const S_RL: usize = 4;
pub(crate) const S_RV: usize = 5;
pub(crate) const S_SL: usize = 6;
pub(crate) const S_SV: usize = 7;
pub(crate) const S_CPL: usize = 8;
pub(crate) const S_CPV: usize = 9;
pub(crate) const S_ML: usize = 10;
pub(crate) const S_MV: usize = 11;
pub(crate) const S_KL: usize = 12;
pub(crate) const S_KV: usize = 13;
pub(crate) const NSAT: usize = 14;
/// Which saturation quantities are interpolated as logarithms (the
/// positive ones whose variation is multiplicative: T, ρ, cp, μ, k).
pub(crate) const SAT_LOG: [bool; NSAT] = [
    true, true, false, false, true, true, false, false, true, true, true, true, true, true,
];

fn side_values(fluid: &Arc<Fluid>, s: Trp, phase: Phase, want: (bool, bool)) -> Result<[f64; 6]> {
    let mut c = core_at(fluid, s)?;
    c.specify_phase(phase);
    let mm = c.mm();
    let h = c.hmolar_homog()? / mm;
    let sm = c.smolar_homog()? / mm;
    let cp = c.cpmolar()? / mm;
    let mu = if want.0 {
        transport(&mut c, P_MU)
    } else {
        f64::NAN
    };
    let k = if want.1 {
        transport(&mut c, P_K)
    } else {
        f64::NAN
    };
    Ok([s.rhomolar * mm, h, sm, cp, mu, k])
}

/// The saturation quantities at `p`, exactly as HEOS reports them after a PQ
/// flash (hmass/smass/cpmass/viscosity/conductivity of the Q = 0 and Q = 1
/// states).
pub(crate) fn sample_sat(fluid: &Arc<Fluid>, p: f64, want: (bool, bool)) -> Result<[f64; NSAT]> {
    let (l, v) = flash_sat(fluid, p)?;
    let a = side_values(fluid, l, Phase::Liquid, want)?;
    let b = side_values(fluid, v, Phase::Gas, want)?;
    let mut o = [f64::NAN; NSAT];
    o[S_TL] = l.t;
    o[S_TV] = v.t;
    o[S_RL] = a[0];
    o[S_RV] = b[0];
    o[S_HL] = a[1];
    o[S_HV] = b[1];
    o[S_SL] = a[2];
    o[S_SV] = b[2];
    o[S_CPL] = a[3];
    o[S_CPV] = b[3];
    o[S_ML] = a[4];
    o[S_MV] = b[4];
    o[S_KL] = a[5];
    o[S_KV] = b[5];
    for i in [S_TL, S_TV, S_HL, S_HV, S_RL, S_RV, S_SL, S_SV, S_CPL, S_CPV] {
        if !o[i].is_finite() {
            return Err(saturation_err!("non-finite saturation node"));
        }
    }
    Ok(o)
}
