//! Shared property-bundle assembly for the D-H-based correlation wrappers
//! (darrHartwig and ttWf; port of `correlations/dhSatBundle.ts`): the
//! saturation state at local P plus the vapor PT lookup clamped into the
//! single-phase validity window.

// `!(x > 0.0)` is deliberate: unlike `x <= 0.0` it is also true for NaN, which
// is how the TypeScript guards reject failed property evaluations.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use std::cell::RefCell;

use crate::dar_hartwig::{DhSatState, DhVaporProps};
use crate::fluids::{FluidError, FluidModel, FluidModelExt, FluidResult};
use crate::js_compat::{js_max, js_min};

/// The superheated-vapor `(T) → {ρ, μ, c_p, k}` lookup at one pressure.
///
/// The pure Darr–Hartwig/TT-WF cores take an infallible `Fn(f64) ->
/// DhVaporProps`, while the TypeScript lets `transportPropsPT` throw out of
/// the evaluation (the wrappers catch it).  Here a failed property call
/// returns NaN properties and records the FIRST error; the wrapper checks
/// [`VaporLookup::take_error`] after the (pure, side-effect-free) evaluation
/// and discards the result, which is observationally identical to the abort.
pub struct VaporLookup<'a> {
    fluid: &'a dyn FluidModel,
    p: f64,
    t_lo: f64,
    t_hi: f64,
    error: RefCell<Option<FluidError>>,
}

impl VaporLookup<'_> {
    /// Vapor properties at `t`, clamped into `[T_sat + 0.25, T_HI]`.
    pub fn props(&self, t: f64) -> DhVaporProps {
        let t = js_min(js_max(t, self.t_lo), self.t_hi);
        match self.fluid.transport_pt(self.p, t) {
            Ok(v) => DhVaporProps {
                rho: v.rho,
                mu: v.mu,
                cp: v.cp,
                k: v.k,
            },
            Err(e) => {
                let mut slot = self.error.borrow_mut();
                if slot.is_none() {
                    *slot = Some(e);
                }
                DhVaporProps {
                    rho: f64::NAN,
                    mu: f64::NAN,
                    cp: f64::NAN,
                    k: f64::NAN,
                }
            }
        }
    }

    /// The first property failure seen by [`props`](Self::props), if any.
    pub fn take_error(&self) -> Option<FluidError> {
        self.error.borrow_mut().take()
    }
}

pub struct DhSatBundle<'a> {
    pub sat: DhSatState,
    pub vapor: VaporLookup<'a>,
}

/// Saturation state at local P plus the vapor lookup.  `Ok(None)` on an
/// invalid saturation evaluation (callers substitute the fallback h floor and
/// count it); `Err` out of the property calls (at/above `Pc`, …) — both
/// callers map it to the same failure.
pub fn assemble_dh_sat_bundle(
    fluid: &dyn FluidModel,
    p: f64,
) -> FluidResult<Option<DhSatBundle<'_>>> {
    let sat0 = fluid.saturation(p)?; // fails at/above Pc
    let hfg = sat0.hg - sat0.hf;
    if !(hfg > 0.0)
        || !(sat0.rhof > 0.0)
        || !(sat0.rhog > 0.0)
        || !(sat0.muf > 0.0)
        || !(sat0.mug > 0.0)
        || !(sat0.cpf > 0.0)
        || !(sat0.cpg > 0.0)
        || !(sat0.kf > 0.0)
        || !(sat0.kg > 0.0)
    {
        return Ok(None);
    }
    let sigma = fluid.surface_tension(p)?;
    let sat = DhSatState {
        t_sat: sat0.tsat,
        hf: sat0.hf,
        hfg,
        rhof: sat0.rhof,
        rhog: sat0.rhog,
        muf: sat0.muf,
        mug: sat0.mug,
        cpf: sat0.cpf,
        cpg: sat0.cpg,
        kf: sat0.kf,
        kg: sat0.kg,
        sigma,
        t_cr: fluid.critical_temperature(),
        t_vap_max: 0.95
            * fluid
                .limits()
                .ok_or_else(|| FluidError::unsupported("saturation fluid without validity limits"))?
                .tmax,
    };
    // Vapor PT lookup, clamped into the single-phase validity window:
    // [T_sat + 0.25 K] keeps the single-phase guard clear of the dome
    // (property-call guard only — in-envelope states never bind; continuity
    // preserved since vapor props at T_sat + 0.25 ≈ saturated vapor),
    // [T_vap_max] the package ceiling.  T_v itself is separately clamped
    // (counted) in the pure core.
    let t_lo = sat.t_sat + 0.25;
    let t_hi = js_max(sat.t_vap_max, t_lo);
    Ok(Some(DhSatBundle {
        sat,
        vapor: VaporLookup {
            fluid,
            p,
            t_lo,
            t_hi,
            error: RefCell::new(None),
        },
    }))
}
