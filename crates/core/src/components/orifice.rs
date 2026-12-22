use std::any::Any;

use super::{BranchComponent, ComponentResult, DropContext};
use crate::dual::Dual;
use crate::fluids::{FluidModel, FluidModelExt};
use crate::js_compat::js_pow;
use crate::scalar::Scalar;

/// ISO/AGA-style expansibility (expansion) factor for a simple restriction
/// (β → 0, no pipe-area recovery):
///
/// ```text
///   Y(r, κ) = √[ (κ/(κ−1)) · (r^{2/κ} − r^{(κ+1)/κ}) / (1 − r) ]
/// ```
///
/// `Y → 1` as `r → 1` (recovers incompressible Bernoulli).  `kappa` omitted or
/// not > 1 means the fluid has no isentropic exponent — `Y = 1`.
pub fn expansibility_y(r: f64, kappa: Option<f64>) -> f64 {
    let Some(kappa) = kappa else { return 1.0 };
    if !(kappa > 1.0) || !kappa.is_finite() {
        return 1.0;
    }
    if !(r > 0.0) || r >= 1.0 {
        return 1.0;
    }
    let omr = 1.0 - r;
    if omr < 1e-10 {
        return 1.0;
    }
    let term = js_pow(r, 2.0 / kappa) - js_pow(r, (kappa + 1.0) / kappa);
    if !(term > 0.0) {
        return 0.0;
    }
    (((kappa / (kappa - 1.0)) * term) / omr).sqrt()
}

/// Zero-flow linearisation threshold \[kg/s\] for the orifice momentum row —
/// the same value as `solver::pressure_drop::ZERO_FLOW_THRESHOLD`.
pub const ORIFICE_ZERO_FLOW: f64 = 1e-7;

/// Momentum-row residual, in pressure units, of a restriction of effective
/// area `cd_a` \[m²\] whose mass-flow law gives `m_exp` ≥ 0 \[kg/s\] from the
/// pressure-upstream (high) node of density `rho_hi`:
///
/// ```text
///   R = [ sgn(P_from − P_to) · ṁ_exp² − q(ṁ) ] / (2 ρ_hi (C_d A)²)
/// ```
///
/// the form of [`Orifice::residual_pa`] for any law, generic over the
/// scalar so a law with exact partials keeps an exact Jacobian.
pub fn flow_law_residual_pa<S: Scalar>(
    cd_a: f64,
    mdot: S,
    m_exp: S,
    from_is_high: bool,
    rho_hi: S,
) -> S {
    let abs_m = if mdot.value() >= 0.0 { mdot } else { -mdot };
    let q = if abs_m.value() > ORIFICE_ZERO_FLOW {
        mdot * abs_m
    } else {
        mdot * ORIFICE_ZERO_FLOW
    };
    let rho = if rho_hi.value() > 0.0 {
        rho_hi
    } else {
        S::constant(1.0)
    };
    let sign = if from_is_high { 1.0 } else { -1.0 };
    (m_exp * m_exp * sign - q) / (rho * (2.0 * cd_a * cd_a))
}

/// Critical (choking) pressure ratio `r* = (2/(κ+1))^{κ/(κ−1)}`.
pub fn critical_pressure_ratio(kappa: f64) -> f64 {
    js_pow(2.0 / (kappa + 1.0), kappa / (kappa - 1.0))
}

/// Isentropic exponent κ used by the orifice Y-factor.
///
///   - Ideal gas: the constant `gamma`.
///   - Real fluid: κ = a² ρ / P  (since a² = (∂P/∂ρ)_s).
///   - Liquid / no sound-speed model: `None` → Y = 1.
///
/// Never fails: a failed EOS flash (two-phase dome, no a(P,T)) degrades to
/// `None` rather than aborting the Newton iteration.
pub fn orifice_kappa(fluid: &dyn FluidModel, p: f64, t: f64, rho: f64) -> Option<f64> {
    if let Some(gamma) = fluid.gamma()
        && gamma.is_finite()
        && gamma > 1.0
    {
        return Some(gamma);
    }
    if !(p > 0.0) || !(rho > 0.0) {
        return None;
    }
    let a = fluid.speed_of_sound(p, t).ok()?;
    if !(a > 0.0) || !a.is_finite() {
        return None;
    }
    let kappa = (a * a * rho) / p;
    (kappa.is_finite() && kappa > 1.0).then_some(kappa)
}

/// Orifice: one restriction, one mass-flow law
///
/// ```text
///   ṁ = C_d A Y(r, κ) √(2 ρ_up ΔP_eff)
/// ```
///
/// Y is the expansibility factor above. κ comes from the branch fluid
/// ([`orifice_kappa`]): constant γ for ideal gas, a²ρ/P for a real fluid with
/// a sound-speed model, omitted (Y = 1) for incompressible liquids.
///
/// When κ is available the solver uses this as an ṁ − ṁ_expected residual
/// (choking: r is clamped at r*). When it is not, the equivalent inverted
/// Bernoulli `pressure_drop` is used so the analytic dual Jacobian stays
/// exact for liquids. ρ is the density of the pressure-upstream node, the
/// state that enters the vena contracta.
///
/// A two-phase upstream node (0 < x < 1, or a `realMixture` node with a
/// component inside its own dome) has neither κ nor a single-phase
/// density. Its flow is the homogeneous-equilibrium (HEM) law
/// `ṁ = C_d A G(P_down)` on the real-fluid isentrope through the upstream
/// state, choked at the maximum flux G*; a mixture expands at its frozen
/// composition with each condensable in phase equilibrium
/// ([`hem_mass_flux`](super::isentrope::hem_mass_flux); Dyer et al.,
/// AIAA 2007-5702, eq. 29). G → √(2ρ ΔP) as ΔP → 0, so the law continues
/// the Bernoulli row at small drops. HEM is the equilibrium limit: it lets
/// the mixture flash as fast as the pressure falls. Henry & Fauske
/// (J. Heat Transfer 93(2):179–187, 1971, doi:10.1115/1.3449782) model the
/// departure from it in nozzles, orifices and short tubes as a throat quality
/// that lags the equilibrium quality, a model formulated for low inlet
/// quality that reduces to HEM when the lag vanishes. A lagging quality
/// keeps the mixture denser and the flux above G*, so G* is a lower bound
/// for a short restriction at low inlet quality. A liquid upstream node
/// keeps the single-phase row at the real back pressure: a liquid jet
/// through a sharp-edged orifice flashes downstream of the orifice and does
/// not choke inside it (Simoneau, NASA TM X-71760, 1975; the choked-flow
/// validation report).
#[derive(Debug, Clone, PartialEq)]
pub struct Orifice {
    pub area: f64,
    pub cd: f64,
}

impl Orifice {
    pub fn new(area: f64, cd: f64) -> Self {
        Self { area, cd }
    }

    pub fn drop_generic<S: Scalar>(&self, mdot: S, rho: S) -> S {
        let c = self.cd * self.area;
        let denom = rho * 2.0 * (c * c);
        (mdot * mdot.abs()) / denom
    }

    /// Universal orifice mass flow: `ṁ = Cd·A·Y(r,κ)·√(2 ρ ΔP_eff)`.
    ///
    /// `kappa` omitted → Y = 1 (Bernoulli). When κ > 1 and the pressure ratio
    /// is below r*, ΔP_eff uses the critical downstream pressure so ṁ is
    /// independent of further back-pressure drop (choked).
    pub fn mass_flow_from_state(
        &self,
        p_up: f64,
        p_down: f64,
        rho: f64,
        kappa: Option<f64>,
    ) -> f64 {
        if !(p_up > 0.0) || !(rho > 0.0) {
            return 0.0;
        }
        if p_down >= p_up {
            return 0.0;
        }
        let mut r = p_down / p_up;
        if let Some(k) = kappa
            && k.is_finite()
            && k > 1.0
        {
            let r_crit = critical_pressure_ratio(k);
            if r < r_crit {
                r = r_crit;
            }
        }
        let y = expansibility_y(r, kappa);
        let dp = p_up * (1.0 - r);
        if !(dp > 0.0) || !(y > 0.0) {
            return 0.0;
        }
        self.cd * self.area * y * (2.0 * rho * dp).sqrt()
    }

    /// Momentum-row residual for the Y-factor closure, in pressure units:
    ///
    /// ```text
    ///   R = [ sgn(P_from − P_to) · ṁ_exp² − q(ṁ) ] / (2 ρ_hi (C_d A)²)
    ///     = sgn · Y² ΔP_eff − q(ṁ) / (2 ρ_hi (C_d A)²)
    /// ```
    ///
    /// with `ṁ_exp = mass_flow_from_state(P_hi, P_lo, ρ_hi, κ)` evaluated at
    /// the pressure-upstream (high) node and `q(ṁ) = ṁ|ṁ|`, replaced by its
    /// secant `m₀·ṁ` below `m₀ = 1e-7 kg/s` (the zero-flow linearisation every
    /// ΔP-form row uses).  Its root is `ṁ = sgn · ṁ_exp`, for either flow
    /// direction.  The ṁ-form `ṁ − sgn · ṁ_exp` has the same root but an
    /// unbounded slope `∂/∂P ∝ 1/√ΔP` at `ΔP → 0`, on which Newton cycles
    /// (`ΔP → −ΔP`) at a zero-flow (dead-end) orifice; in pressure units the
    /// row is smooth in P through `ΔP = 0`, like the liquid Bernoulli row.
    pub fn residual_pa(
        &self,
        mdot: f64,
        p_from: f64,
        p_to: f64,
        rho_hi: f64,
        kappa: Option<f64>,
    ) -> f64 {
        let from_is_high = p_from >= p_to;
        let (p_hi, p_lo) = if from_is_high {
            (p_from, p_to)
        } else {
            (p_to, p_from)
        };
        let m_exp = self.mass_flow_from_state(p_hi, p_lo, rho_hi, kappa);
        let abs_m = mdot.abs();
        let q = if abs_m > ORIFICE_ZERO_FLOW {
            mdot * abs_m
        } else {
            ORIFICE_ZERO_FLOW * mdot
        };
        let cd_a = self.cd * self.area;
        let rho = if rho_hi > 0.0 { rho_hi } else { 1.0 };
        ((if from_is_high { 1.0 } else { -1.0 }) * m_exp * m_exp - q) / (2.0 * rho * cd_a * cd_a)
    }

    /// Ideal-gas convenience: `ρ = P/(R T)`, `κ = γ`. Algebraically identical
    /// to the classical isentropic/choked mass-flux function. Kept so RK4
    /// references and unit tests can call one function without an EOS.
    pub fn mass_flow(&self, p_up: f64, p_down: f64, t_up: f64, r: f64, gamma: f64) -> f64 {
        if !(p_up > 0.0) || !(t_up > 0.0) || !(r > 0.0) {
            return 0.0;
        }
        self.mass_flow_from_state(p_up, p_down, p_up / (r * t_up), Some(gamma))
    }
}

impl BranchComponent for Orifice {
    fn type_name(&self) -> &'static str {
        "orifice"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn pressure_drop(
        &self,
        mdot: f64,
        rho: f64,
        _mu: f64,
        _ctx: &DropContext<'_>,
    ) -> ComponentResult<f64> {
        Ok(self.drop_generic(mdot, rho))
    }

    fn supports_dual(&self) -> bool {
        true
    }

    fn pressure_drop_dual(
        &self,
        mdot: Dual,
        rho: Dual,
        _mu: Dual,
        _ctx: &DropContext<'_>,
    ) -> ComponentResult<Dual> {
        Ok(self.drop_generic(mdot, rho))
    }

    fn area(&self) -> Option<f64> {
        Some(self.area)
    }
}
