//! The `PropsSI`-style queries of the P–h clamps ([`EosProbe`]) answered by
//! the adapter's EOS backend ([`EosState`]).
//!
//! coolprop-wasm's `PropsSI` never throws on a rejected state: it returns
//! `Infinity` (verified: `PropsSI("HMASS","T",200,"Q",0,"Water")`, a sub-triple
//! temperature, gives `Infinity`).  `getFluidLimits` and the compressed-liquid
//! floor are written around that — "Triple-point enthalpy can return Infinity
//! for some fluids (e.g. Water)" selects the fallback probe, "PropsSI returns
//! Infinity instead of throwing" selects the second floor probe — so every
//! failed flash here is reported as `Ok(+∞)`, not `Err`.  Returning `Err`
//! would abort those chains at the first rejected state instead of falling
//! through to the documented alternative.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use openflume_heos::InputPair;

use super::eos_state::{EosSource, EosState};
use super::pool::StatePool;
use crate::fluids::FluidResult;
use crate::fluids::clamp::EosProbe;

#[derive(Debug)]
pub(super) struct HeosProbe<S: EosState> {
    pool: Arc<StatePool<S>>,
    /// Set after the first rejected melting-line query: one failed probe per
    /// fluid, ever (`meltingProbe.set(fluidName, null)`).
    melting_disabled: AtomicBool,
}

impl<S: EosState> HeosProbe<S> {
    pub(super) fn new(pool: Arc<StatePool<S>>) -> Self {
        Self {
            pool,
            melting_disabled: AtomicBool::new(false),
        }
    }

    /// `PropsSI`: the value, or `+∞` when the flash or the read fails.
    fn props_si(&self, f: impl FnOnce(&mut S) -> Result<f64, S::Error>) -> FluidResult<f64> {
        let mut state = self.pool.take();
        Ok(f(&mut state).unwrap_or(f64::INFINITY))
    }
}

impl<S: EosState> EosProbe for HeosProbe<S> {
    fn t_min(&self) -> FluidResult<f64> {
        Ok(self.pool.fluid().t_min())
    }

    fn t_max(&self) -> FluidResult<f64> {
        Ok(self.pool.fluid().t_max())
    }

    fn t_triple(&self) -> FluidResult<f64> {
        Ok(self.pool.fluid().t_triple())
    }

    fn p_sat_tq(&self, t: f64, quality: f64) -> FluidResult<f64> {
        self.props_si(|s| {
            s.update(InputPair::QT, quality, t)?;
            Ok(s.p())
        })
    }

    fn h_tq(&self, t: f64, quality: f64) -> FluidResult<f64> {
        self.props_si(|s| {
            s.update(InputPair::QT, quality, t)?;
            s.hmass()
        })
    }

    fn h_tp(&self, t: f64, p: f64) -> FluidResult<f64> {
        self.props_si(|s| {
            s.update(InputPair::PT, p, t)?;
            s.hmass()
        })
    }

    fn rho_tq(&self, t: f64, quality: f64) -> FluidResult<f64> {
        self.props_si(|s| {
            s.update(InputPair::QT, quality, t)?;
            Ok(s.rhomass())
        })
    }

    fn melting_temperature(&self, p: f64) -> Option<f64> {
        if self.melting_disabled.load(Ordering::Relaxed) {
            return None;
        }
        let Some(t) = self.pool.fluid().melting_temperature(p) else {
            self.melting_disabled.store(true, Ordering::Relaxed);
            return None;
        };
        match t {
            Ok(t) => Some(t),
            Err(_) => {
                self.melting_disabled.store(true, Ordering::Relaxed);
                None
            }
        }
    }
}
