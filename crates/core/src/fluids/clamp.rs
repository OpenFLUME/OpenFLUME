//! The valid P–h / P–T box of an EOS fluid and the clamps built on it
//! (`getFluidLimits`, `clampToValidPH`, `clampToValidPT` of `realFluid.ts`).
//!
//! The clamp algorithms are EOS-independent: they need only a handful of
//! `PropsSI`-style queries, which an EOS backend supplies through
//! [`EosProbe`].  Writing them once here (rather than inside the adapter)
//! keeps the logic and its rationale with the verified code; an adapter
//! implements `RealFluidApi::{limits, clamp_to_valid_ph, clamp_to_valid_pt}`
//! by delegating to a [`PhClamper`].

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use super::FluidResult;
use crate::js_compat::{js_max, js_min};

/// The `PropsSI` surface the limits and clamps need.  Every method may fail
/// (the TypeScript wraps each call in `try/catch` and keeps a default).
pub trait EosProbe: Send + Sync {
    /// Minimum valid temperature `TMIN` \[K\].
    fn t_min(&self) -> FluidResult<f64>;
    /// Maximum valid temperature `TMAX` \[K\].
    fn t_max(&self) -> FluidResult<f64>;
    /// Triple-point temperature `TTRIPLE` \[K\].
    fn t_triple(&self) -> FluidResult<f64>;
    /// Saturation pressure at `(T, Q)` \[Pa\].
    fn p_sat_tq(&self, t: f64, quality: f64) -> FluidResult<f64>;
    /// Mass enthalpy at saturation `(T, Q)` \[J/kg\].
    fn h_tq(&self, t: f64, quality: f64) -> FluidResult<f64>;
    /// Mass enthalpy at `(T, P)` \[J/kg\].
    fn h_tp(&self, t: f64, p: f64) -> FluidResult<f64>;
    /// Mass density at saturation `(T, Q)` [kg/m³].
    fn rho_tq(&self, t: f64, quality: f64) -> FluidResult<f64>;
    /// Melting temperature at pressure `p` \[K\]; `None` when the fluid has no
    /// melting line or the query is rejected.
    fn melting_temperature(&self, p: f64) -> Option<f64>;
}

/// Cached per-fluid limits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FluidLimits {
    pub pmin: f64,
    pub pmax: f64,
    pub hmin: f64,
    pub hmax: f64,
    pub tmin: f64,
    pub tmax: f64,
}

/// Compute the valid box of a fluid (`getFluidLimits`).  Never fails: each
/// probe that throws or returns a non-finite value leaves the documented
/// default in place.
pub fn compute_fluid_limits(probe: &dyn EosProbe) -> FluidLimits {
    let mut tmin = 1.0;
    let mut tmax = 5000.0;
    let mut pmin = 1.0;
    let mut pmax = 1e9;
    let mut hmin = -1e8;
    let mut hmax = 1e8;

    if let Ok(v) = probe.t_min() {
        tmin = v;
    }
    if let Ok(v) = probe.t_max() {
        tmax = v;
    }
    if let Ok(t_triple) = probe.t_triple()
        && t_triple.is_finite()
        && t_triple > 0.0
        && let Ok(p) = probe.p_sat_tq(t_triple, 0.0)
    {
        pmin = js_max(1.0, p);
    }
    // Tmax may be supercritical, so Q=1 is invalid there: keep the default.
    if tmax.is_finite()
        && tmax > 0.0
        && let Ok(p) = probe.p_sat_tq(tmax, 1.0)
    {
        pmax = js_min(1e9, p);
    }

    // Saturated liquid at Tmin (Q=0) is the physical minimum-enthalpy state
    // and an UNAMBIGUOUS query.  A (T, P) flash at (Tmin, Pmin) — Pmin being
    // Psat(Tmin) — sits exactly ON the saturation curve, which some HEOS
    // backends resolve to the VAPOR branch instead of the liquid one (e.g.
    // Ammonia returns ~1.49 MJ/kg there, its near-triple-point VAPOR
    // enthalpy, instead of the ~30 J/kg liquid value).  That silently
    // clamped every ordinary liquid-phase Ammonia node upward into the vapor
    // dome via clampToValidPH.  Q=0 sidesteps the ambiguity entirely.
    let mut hmin_probe = || -> FluidResult<()> {
        if tmin.is_finite() && tmin > 0.0 {
            hmin = probe.h_tq(tmin, 0.0)?;
        }
        if !hmin.is_finite() && tmin.is_finite() && tmin > 0.0 && pmin.is_finite() && pmin > 0.0 {
            hmin = probe.h_tp(tmin, pmin)?;
        }
        if !hmin.is_finite() {
            // Triple-point enthalpy can return Infinity for some fluids
            // (e.g. Water).  Fallback to 1 bar at Tmin+1 K.
            hmin = probe.h_tp(tmin + 1.0, 1e5)?;
        }
        Ok(())
    };
    let _ = hmin_probe();

    let mut hmax_probe = || -> FluidResult<()> {
        if tmax.is_finite() && tmax > 0.0 && pmax.is_finite() && pmax > 0.0 {
            hmax = probe.h_tp(tmax, js_min(pmax, 1e7))?;
        }
        if !hmax.is_finite() {
            hmax = probe.h_tp(tmax - 1.0, 1e5)?;
        }
        Ok(())
    };
    let _ = hmax_probe();

    FluidLimits {
        pmin: if pmin.is_finite() && pmin > 0.0 {
            pmin
        } else {
            1.0
        },
        pmax: if pmax.is_finite() && pmax > 0.0 {
            pmax
        } else {
            1e9
        },
        hmin: if hmin.is_finite() { hmin } else { -1e8 },
        hmax: if hmax.is_finite() { hmax } else { 1e8 },
        tmin: if tmin.is_finite() && tmin > 0.0 {
            tmin
        } else {
            1.0
        },
        tmax: if tmax.is_finite() && tmax > 0.0 {
            tmax
        } else {
            5000.0
        },
    }
}

const LIQUID_FLOOR_CACHE_CAPACITY: usize = 20000;

/// P–h / P–T clamps of one fluid: its [`FluidLimits`] plus the
/// compressed-liquid enthalpy floor.  Limits and the liquid-volume scale are
/// computed lazily on first use and cached; the floor cache is bounded and
/// keyed by exact `P`.
pub struct PhClamper {
    probe: Arc<dyn EosProbe>,
    limits: OnceLock<FluidLimits>,
    /// Specific volume of the saturated liquid at Tmin per fluid (the scale of
    /// the compression term v·ΔP in the floor); 1e-3 when unavailable.
    v_liq_at_tmin: OnceLock<f64>,
    floor_cache: Mutex<HashMap<u64, f64>>,
}

impl std::fmt::Debug for PhClamper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PhClamper")
            .field("limits", &self.limits.get())
            .finish_non_exhaustive()
    }
}

impl PhClamper {
    pub fn new(probe: Arc<dyn EosProbe>) -> Self {
        Self {
            probe,
            limits: OnceLock::new(),
            v_liq_at_tmin: OnceLock::new(),
            floor_cache: Mutex::new(HashMap::new()),
        }
    }

    pub fn limits(&self) -> FluidLimits {
        *self
            .limits
            .get_or_init(|| compute_fluid_limits(self.probe.as_ref()))
    }

    fn liquid_floor_band_j_per_kg(&self, p: f64) -> f64 {
        let v = *self.v_liq_at_tmin.get_or_init(|| {
            let mut v = 1e-3;
            if let Ok(rho) = self.probe.rho_tq(self.limits().tmin, 0.0)
                && rho.is_finite()
                && rho > 0.0
            {
                v = 1.0 / rho;
            }
            v
        });
        // h(T_lo, P) − h_f(Tmin) ≈ v (1 − βT) (P − Pmin) < v P; the factor 1.5
        // and the constant cover the (T_lo − Tmin) sensible term.
        1500.0 + 1.5 * v * p
    }

    fn melting_temperature(&self, p: f64, pmin: f64) -> f64 {
        // At and just above the triple-point pressure the melting line is at
        // (or below) Tmin and the probe may reject the query; it must not
        // disable the probe for the pressures where it is needed.
        // `!(p > …)` rather than `p <= …`: also true for NaN, as in TypeScript.
        #[allow(clippy::neg_cmp_op_on_partial_ord)]
        let at_triple_point = !(p > 1.05 * pmin);
        if at_triple_point {
            return f64::NEG_INFINITY;
        }
        match self.probe.melting_temperature(p) {
            Some(tm) if tm.is_finite() => tm,
            _ => f64::NEG_INFINITY,
        }
    }

    /// Lowest enthalpy a COMPRESSED liquid can have at pressure `p`:
    /// `h(T_lo(P), P)` with `T_lo(P) = max(Tmin, T_melt(P))`.  The global
    /// `limits.hmin` is the saturated liquid at Tmin (the triple point), i.e.
    /// the floor at `P = Pmin` only.  A compressed liquid at the same
    /// temperature holds MORE enthalpy (`h` rises with `P` at fixed `T`) and
    /// below the melting line is not a liquid at all, so an iterate clamped to
    /// the global `hmin` at `P` of a few bar lies BELOW the liquid's floor,
    /// where the single-phase P–h flash fails ("Hmolar … is below the minimum
    /// value …", the quoted Tmin being the melting temperature at `P`).
    ///
    /// Returns the global `hmin` unless the state is within the band where the
    /// compressed-liquid floor can bind.  The `(T, P)` flash is made 10 mK
    /// above `T_lo`, not on the saturation curve (some backends resolve that
    /// to the vapor branch).  A vapor-branch misresolution is orders of
    /// magnitude above the band and is ignored.
    fn compressed_liquid_floor(&self, limits: &FluidLimits, p: f64) -> f64 {
        let key = p.to_bits();
        if let Some(hit) = self
            .floor_cache
            .lock()
            .ok()
            .and_then(|c| c.get(&key).copied())
        {
            return hit;
        }
        let mut floor = limits.hmin;
        let tlo = js_max(limits.tmin, self.melting_temperature(p, limits.pmin));
        let h_at = |dt: f64| self.probe.h_tp(tlo + dt, p);
        // Out of the fluid's range the flash can return Infinity instead of
        // failing; step further into the liquid once before giving up.
        let ht = match h_at(1e-2) {
            Ok(h) if !h.is_finite() => h_at(0.5),
            other => other,
        };
        if let Ok(ht) = ht
            && ht.is_finite()
            && ht >= limits.hmin
            && ht <= limits.hmin + self.liquid_floor_band_j_per_kg(p) + 10000.0
        {
            floor = ht;
        }
        if let Ok(mut cache) = self.floor_cache.lock() {
            if cache.len() >= LIQUID_FLOOR_CACHE_CAPACITY {
                cache.clear();
            }
            cache.insert(key, floor);
        }
        floor
    }

    /// Clamp `P`/`h` to the valid range for the fluid.  Returns
    /// `(clamped_p, clamped_h)`.
    pub fn clamp_to_valid_ph(&self, p: f64, h: f64) -> (f64, f64) {
        let limits = self.limits();
        let clamped_p = js_max(limits.pmin, js_min(limits.pmax, p));
        let mut clamped_h = js_max(limits.hmin, js_min(limits.hmax, h));
        if clamped_h < limits.hmin + self.liquid_floor_band_j_per_kg(clamped_p) {
            clamped_h = js_max(clamped_h, self.compressed_liquid_floor(&limits, clamped_p));
        }
        (clamped_p, clamped_h)
    }

    /// Clamp `P`/`T` to the valid range for the fluid.  Returns
    /// `(clamped_p, clamped_t)`.
    pub fn clamp_to_valid_pt(&self, p: f64, t: f64) -> (f64, f64) {
        let limits = self.limits();
        (
            js_max(limits.pmin, js_min(limits.pmax, p)),
            js_max(limits.tmin, js_min(limits.tmax, t)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fluids::FluidError;
    use crate::math::DetMath;

    /// A toy cryogenic liquid with a pressure-dependent melting line:
    /// `h(T, P) = cp (T − Tmin) + v (P − Psat(Tmin))` for the liquid.
    struct ToyProbe;

    const T_MIN: f64 = 63.15;
    const P_TRIPLE: f64 = 12.5e3;
    const CP: f64 = 2000.0;
    const V: f64 = 1.2e-3;

    impl EosProbe for ToyProbe {
        fn t_min(&self) -> FluidResult<f64> {
            Ok(T_MIN)
        }
        fn t_max(&self) -> FluidResult<f64> {
            Ok(2000.0)
        }
        fn t_triple(&self) -> FluidResult<f64> {
            Ok(T_MIN)
        }
        fn p_sat_tq(&self, t: f64, q: f64) -> FluidResult<f64> {
            if t > 126.0 {
                return Err(FluidError::property("supercritical"));
            }
            let _ = q;
            Ok(P_TRIPLE * (t / T_MIN).dpowi(8))
        }
        fn h_tq(&self, t: f64, _q: f64) -> FluidResult<f64> {
            Ok(CP * (t - T_MIN))
        }
        fn h_tp(&self, t: f64, p: f64) -> FluidResult<f64> {
            Ok(CP * (t - T_MIN) + V * (p - P_TRIPLE))
        }
        fn rho_tq(&self, _t: f64, _q: f64) -> FluidResult<f64> {
            Ok(1.0 / V)
        }
        fn melting_temperature(&self, p: f64) -> Option<f64> {
            Some(T_MIN + 4e-7 * (p - P_TRIPLE))
        }
    }

    fn clamper() -> PhClamper {
        PhClamper::new(Arc::new(ToyProbe))
    }

    #[test]
    fn limits_follow_the_probe_with_documented_fallbacks() {
        let l = clamper().limits();
        assert_eq!(l.tmin, T_MIN);
        assert_eq!(l.tmax, 2000.0);
        assert_eq!(l.pmin, P_TRIPLE);
        // Q = 1 at Tmax is rejected (supercritical) → default Pmax kept.
        assert_eq!(l.pmax, 1e9);
        assert_eq!(l.hmin, 0.0);
        assert_eq!(l.hmax, CP * (2000.0 - T_MIN) + V * (1e7 - P_TRIPLE));
    }

    #[test]
    fn compressed_liquid_floor_is_monotone_and_above_hmin() {
        let c = clamper();
        let l = c.limits();
        let mut prev = f64::NEG_INFINITY;
        for bar in [1.1, 1.5, 2.0, 3.0, 5.0, 8.0, 20.0, 50.0] {
            let p = bar * 1e5;
            let (cp, h) = c.clamp_to_valid_ph(p, l.hmin - 1e6);
            assert_eq!(cp, p);
            assert!(h >= l.hmin);
            assert!(h >= prev - 1e-6);
            prev = h;
        }
        assert!(prev > l.hmin);
    }

    #[test]
    fn in_range_states_are_untouched_and_nan_propagates() {
        let c = clamper();
        let h = 5.0e4;
        assert_eq!(c.clamp_to_valid_ph(4e5, h), (4e5, h));
        assert!(c.clamp_to_valid_ph(f64::NAN, h).0.is_nan());
        assert_eq!(c.clamp_to_valid_pt(1e-3, 1e6), (P_TRIPLE, 2000.0));
    }
}
