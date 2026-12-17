//! The mutable-state surface an EOS backend supplies to the
//! [`EosFluid`](super::EosFluid) adapter.
//!
//! The adapter's work is EOS-independent: caches, the state pool, the HEM dome
//! algebra, the saturation-derivative assembly, the PT two-phase guard, the
//! clamp probes and every fallback chain.  It needs only a CoolProp
//! `AbstractState`-like object, which this trait describes.  The method set is
//! exactly what the adapter calls, with `openflume_heos::HeosState`'s
//! signatures and semantics.  A backend with the same state API (the tabular
//! P–h backend) plugs in by implementing [`EosState`] and [`EosSource`] for
//! its types, and then gets every cache and fallback unchanged.
//!
//! Contract the adapter relies on (stated for `HeosState`, verified by
//! `tests/real_fluid_threads.rs`): `update` clears every previous result, so a
//! pooled state is interchangeable with a fresh one and results do not depend
//! on the pool's history.
//!
//! A FAILED `update` is the exception: HEOS can leave state behind that the
//! next `update` does not clear.  An Air HmassP flash at p_c < p < p_sat,max
//! (3.7878 MPa, 86.8 kJ/kg) fails with "unable to solve 1phase PY flash" and
//! leaves its imposed phase set, after which every PT update on that state
//! fails.  The impls below therefore replace the state with a fresh one
//! whenever `update` returns an error, so a failure can never leak into a
//! later call through the pool (`tests/real_fluid.rs`,
//! `failed_update_does_not_poison_pooled_state`).

use std::fmt;
use std::sync::Arc;

use openflume_heos::{
    FallbackReason, Fluid, HeosError, HeosState, InputPair, Param, Phase, TabularFluid,
    TabularState,
};

use crate::diagnostics::{TabularLookup, record_tabular_lookup};
use crate::fluids::PropertyBackend;

/// What the adapter needs to know about a backend's failures beyond their
/// text.
pub trait EosError: fmt::Display {
    /// The state is on, or inside, the saturation dome, or the saturation
    /// calculation that classifies it failed (`HeosError::Saturation`): a
    /// single-phase PT flash refuses it.
    fn is_saturation(&self) -> bool;
}

impl EosError for HeosError {
    fn is_saturation(&self) -> bool {
        matches!(self, HeosError::Saturation(_))
    }
}

/// The immutable, shareable fluid data a state is built from
/// (`openflume_heos::Fluid` for HEOS, the generated table for a tabular
/// backend).
pub trait EosSource: Send + Sync + fmt::Debug + 'static {
    type Error: EosError;

    /// Load the fluid by canonical catalogue name.
    fn load(name: &str) -> Result<Arc<Self>, Self::Error>;
    /// Critical pressure \[Pa\].
    fn p_critical(&self) -> f64;
    /// Critical temperature \[K\].
    fn t_critical(&self) -> f64;
    /// Minimum valid temperature `TMIN` \[K\].
    fn t_min(&self) -> f64;
    /// Maximum valid temperature `TMAX` \[K\].
    fn t_max(&self) -> f64;
    /// Triple-point temperature `TTRIPLE` \[K\].
    fn t_triple(&self) -> f64;
    /// Melting temperature at `p` \[K\]: `None` when the fluid has no melting
    /// line, `Some(Err)` when the query is rejected.
    fn melting_temperature(&self, p: f64) -> Option<Result<f64, Self::Error>>;
}

/// A mutable EOS state (CoolProp `AbstractState`): flash with
/// [`update`](Self::update), then read.
pub trait EosState: Send + 'static {
    type Source: EosSource<Error = Self::Error>;
    type Error: EosError;

    /// The backend this state implements (reported by `metadata()`).
    const BACKEND: PropertyBackend;

    /// A fresh state on `source`.
    fn new(source: Arc<Self::Source>) -> Self;
    fn update(&mut self, pair: InputPair, v1: f64, v2: f64) -> Result<(), Self::Error>;
    fn t(&self) -> f64;
    fn p(&self) -> f64;
    /// Vapour quality; outside `[0, 1]` for single-phase states.
    fn q(&self) -> f64;
    fn phase(&self) -> Phase;
    fn rhomass(&self) -> f64;
    fn hmass(&mut self) -> Result<f64, Self::Error>;
    fn umass(&mut self) -> Result<f64, Self::Error>;
    fn smass(&mut self) -> Result<f64, Self::Error>;
    fn cpmass(&mut self) -> Result<f64, Self::Error>;
    fn cvmass(&mut self) -> Result<f64, Self::Error>;
    fn speed_sound(&mut self) -> Result<f64, Self::Error>;
    fn viscosity(&mut self) -> Result<f64, Self::Error>;
    fn conductivity(&mut self) -> Result<f64, Self::Error>;
    fn surface_tension(&mut self) -> Result<f64, Self::Error>;
    fn first_partial_deriv(
        &mut self,
        of: Param,
        wrt: Param,
        constant: Param,
    ) -> Result<f64, Self::Error>;
    /// Valid after a PQ or QT update.
    fn first_saturation_deriv(&mut self, of: Param, wrt: Param) -> Result<f64, Self::Error>;
}

/// A transport read that returned a non-finite value, as an error.
///
/// HEOS (like CoolProp 7.2.0, checked: `AbstractState("HEOS", "Helium")` at
/// 344 kPa, 5.78 K gives `conductivity() = nan` and `PropsSI` fails) can
/// answer NaN without raising where a correlation is undefined, for example
/// Helium's thermal conductivity in part of the dense gas near 5–6 K.  The
/// state impls turn that into `HeosError::OutOfRange`, so every adapter site
/// sees a typed failure (which they treat as "no value": `safe_conductivity`
/// → `None`, the transport bundle → 0, `reporting_pt` → `Err`) instead of a
/// NaN that could reach a residual.
fn finite_transport(v: Result<f64, HeosError>, what: &str) -> Result<f64, HeosError> {
    match v {
        Ok(x) if !x.is_finite() => Err(HeosError::OutOfRange(format!(
            "{what} is not finite at this state ({x}): the correlation is undefined here"
        ))),
        other => other,
    }
}

impl EosSource for Fluid {
    type Error = HeosError;

    fn load(name: &str) -> Result<Arc<Self>, HeosError> {
        Fluid::by_name(name)
    }
    fn p_critical(&self) -> f64 {
        Fluid::p_critical(self)
    }
    fn t_critical(&self) -> f64 {
        Fluid::t_critical(self)
    }
    fn t_min(&self) -> f64 {
        Fluid::t_min(self)
    }
    fn t_max(&self) -> f64 {
        Fluid::t_max(self)
    }
    fn t_triple(&self) -> f64 {
        Fluid::t_triple(self)
    }
    fn melting_temperature(&self, p: f64) -> Option<Result<f64, HeosError>> {
        self.melting_line().map(|line| line.t_of_p(p))
    }
}

impl EosState for HeosState {
    type Source = Fluid;
    type Error = HeosError;

    const BACKEND: PropertyBackend = PropertyBackend::Heos;

    #[inline]
    fn new(source: Arc<Fluid>) -> Self {
        HeosState::new(source)
    }
    #[inline]
    fn update(&mut self, pair: InputPair, v1: f64, v2: f64) -> Result<(), HeosError> {
        let r = HeosState::update(self, pair, v1, v2);
        if r.is_err() {
            // See the module doc: a failed flash may leave state the next
            // update does not clear.
            *self = HeosState::new(self.fluid().clone());
        }
        r
    }
    #[inline]
    fn t(&self) -> f64 {
        HeosState::t(self)
    }
    #[inline]
    fn p(&self) -> f64 {
        HeosState::p(self)
    }
    #[inline]
    fn q(&self) -> f64 {
        HeosState::q(self)
    }
    #[inline]
    fn phase(&self) -> Phase {
        HeosState::phase(self)
    }
    #[inline]
    fn rhomass(&self) -> f64 {
        HeosState::rhomass(self)
    }
    #[inline]
    fn hmass(&mut self) -> Result<f64, HeosError> {
        HeosState::hmass(self)
    }
    #[inline]
    fn umass(&mut self) -> Result<f64, HeosError> {
        HeosState::umass(self)
    }
    #[inline]
    fn smass(&mut self) -> Result<f64, HeosError> {
        HeosState::smass(self)
    }
    #[inline]
    fn cpmass(&mut self) -> Result<f64, HeosError> {
        HeosState::cpmass(self)
    }
    #[inline]
    fn cvmass(&mut self) -> Result<f64, HeosError> {
        HeosState::cvmass(self)
    }
    #[inline]
    fn speed_sound(&mut self) -> Result<f64, HeosError> {
        HeosState::speed_sound(self)
    }
    #[inline]
    fn viscosity(&mut self) -> Result<f64, HeosError> {
        finite_transport(HeosState::viscosity(self), "viscosity")
    }
    #[inline]
    fn conductivity(&mut self) -> Result<f64, HeosError> {
        finite_transport(HeosState::conductivity(self), "thermal conductivity")
    }
    #[inline]
    fn surface_tension(&mut self) -> Result<f64, HeosError> {
        HeosState::surface_tension(self)
    }
    #[inline]
    fn first_partial_deriv(
        &mut self,
        of: Param,
        wrt: Param,
        constant: Param,
    ) -> Result<f64, HeosError> {
        HeosState::first_partial_deriv(self, of, wrt, constant)
    }
    #[inline]
    fn first_saturation_deriv(&mut self, of: Param, wrt: Param) -> Result<f64, HeosError> {
        HeosState::first_saturation_deriv(self, of, wrt)
    }
}

impl EosSource for TabularFluid {
    type Error = HeosError;

    fn load(name: &str) -> Result<Arc<Self>, HeosError> {
        TabularFluid::by_name(name)
    }
    fn p_critical(&self) -> f64 {
        TabularFluid::p_critical(self)
    }
    fn t_critical(&self) -> f64 {
        TabularFluid::t_critical(self)
    }
    fn t_min(&self) -> f64 {
        TabularFluid::t_min(self)
    }
    fn t_max(&self) -> f64 {
        TabularFluid::t_max(self)
    }
    fn t_triple(&self) -> f64 {
        TabularFluid::t_triple(self)
    }
    fn melting_temperature(&self, p: f64) -> Option<Result<f64, HeosError>> {
        TabularFluid::melting_temperature(self, p)
    }
}

fn tabular_lookup(fallback: Option<FallbackReason>) -> TabularLookup {
    match fallback {
        None => TabularLookup::Table,
        Some(FallbackReason::OutOfRange) => TabularLookup::OutOfRange,
        Some(FallbackReason::CriticalBand) => TabularLookup::CriticalBand,
        Some(FallbackReason::InvalidCell) => TabularLookup::InvalidCell,
        Some(FallbackReason::PhaseBoundary) => TabularLookup::PhaseBoundary,
        Some(FallbackReason::UnsupportedInput) => TabularLookup::UnsupportedInput,
    }
}

/// One-to-one forwarding to `TabularState`'s inherent methods, which mirror
/// `HeosState`'s (names, signatures, semantics; `openflume_heos::tabular`).
impl EosState for TabularState {
    type Source = TabularFluid;
    type Error = HeosError;

    const BACKEND: PropertyBackend = PropertyBackend::Tabular;

    #[inline]
    fn new(source: Arc<TabularFluid>) -> Self {
        TabularState::new(source)
    }
    #[inline]
    fn update(&mut self, pair: InputPair, v1: f64, v2: f64) -> Result<(), HeosError> {
        let r = TabularState::update(self, pair, v1, v2);
        record_tabular_lookup(tabular_lookup(self.last_fallback()));
        if r.is_err() {
            // Same rule as for `HeosState` (module doc).  The tabular state
            // already flashes every fallback on a fresh HEOS state; this also
            // drops the failed one.
            *self = TabularState::new(self.tables().clone());
        }
        r
    }
    #[inline]
    fn t(&self) -> f64 {
        TabularState::t(self)
    }
    #[inline]
    fn p(&self) -> f64 {
        TabularState::p(self)
    }
    #[inline]
    fn q(&self) -> f64 {
        TabularState::q(self)
    }
    #[inline]
    fn phase(&self) -> Phase {
        TabularState::phase(self)
    }
    #[inline]
    fn rhomass(&self) -> f64 {
        TabularState::rhomass(self)
    }
    #[inline]
    fn hmass(&mut self) -> Result<f64, HeosError> {
        TabularState::hmass(self)
    }
    #[inline]
    fn umass(&mut self) -> Result<f64, HeosError> {
        TabularState::umass(self)
    }
    #[inline]
    fn smass(&mut self) -> Result<f64, HeosError> {
        TabularState::smass(self)
    }
    #[inline]
    fn cpmass(&mut self) -> Result<f64, HeosError> {
        TabularState::cpmass(self)
    }
    #[inline]
    fn cvmass(&mut self) -> Result<f64, HeosError> {
        TabularState::cvmass(self)
    }
    #[inline]
    fn speed_sound(&mut self) -> Result<f64, HeosError> {
        TabularState::speed_sound(self)
    }
    #[inline]
    fn viscosity(&mut self) -> Result<f64, HeosError> {
        finite_transport(TabularState::viscosity(self), "viscosity")
    }
    #[inline]
    fn conductivity(&mut self) -> Result<f64, HeosError> {
        finite_transport(TabularState::conductivity(self), "thermal conductivity")
    }
    #[inline]
    fn surface_tension(&mut self) -> Result<f64, HeosError> {
        TabularState::surface_tension(self)
    }
    #[inline]
    fn first_partial_deriv(
        &mut self,
        of: Param,
        wrt: Param,
        constant: Param,
    ) -> Result<f64, HeosError> {
        TabularState::first_partial_deriv(self, of, wrt, constant)
    }
    #[inline]
    fn first_saturation_deriv(&mut self, of: Param, wrt: Param) -> Result<f64, HeosError> {
        TabularState::first_saturation_deriv(self, of, wrt)
    }
}
