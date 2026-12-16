//! [`TabularState`]: the `HeosState`-shaped state on top of the tables.

use super::sample::{
    P_CP, P_K, P_MU, P_RHO, P_T, S_CPL, S_CPV, S_HL, S_HV, S_KL, S_KV, S_ML, S_MV, S_RL, S_RV,
    S_SL, S_SV, S_TL, S_TV,
};
use super::{FallbackReason, Point, TabularFluid};
use crate::core::{Core, Param, Phase};
use crate::error::{Result, value_err};
use crate::fluid::Fluid;
use crate::numerics::DBL_EPSILON;
use crate::state::{HeosState, InputPair};
use std::sync::Arc;

/// HEOS's two-phase mixing rule (`HeosState::two_phase_mix`): the pure
/// saturated value within machine epsilon of Q = 0 / 1, the linear mix
/// otherwise.
pub(crate) fn mix(q: f64, l: f64, v: f64) -> f64 {
    if q.abs() < DBL_EPSILON {
        l
    } else if (q - 1.0).abs() < DBL_EPSILON {
        v
    } else {
        q * v + (1.0 - q) * l
    }
}

// Not boxed: the point is rewritten by every update; a box would allocate.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Copy)]
enum Mode {
    /// No successful update yet.
    Empty,
    /// The last update was answered by the embedded HEOS state.
    Heos,
    Table(Point),
}

/// A thermodynamic state answered from a fluid's [`TabularFluid`] tables,
/// with the same methods (and the same semantics, phase flags and error
/// kinds) as [`HeosState`].
///
/// - Values that are tabulated — T, ρ, cp, μ, k and their (P, h) partials
///   in single-phase states, and every saturated quantity — come from the
///   tables; u = h − p/ρ, so u and its partials are consistent with ρ.
/// - Values that are not (s, cv, w, the Helmholtz derivatives, partials
///   other than ∂/∂P|h and ∂/∂h|P of T, ρ, cp, u) are evaluated directly by
///   HEOS's equation of state at the table's (T, ρ): no flash, ~1 µs, and
///   the same expression HEOS uses at its own (T, ρ).  Inside the dome they
///   are evaluated at the bulk (T, ρ) exactly as HEOS does.
/// - Updates the tables cannot serve (see [`FallbackReason`]) are passed to
///   an embedded [`HeosState`]; every getter then delegates to it, so the
///   result is HEOS's, bit for bit.
#[derive(Debug, Clone)]
pub struct TabularState {
    tab: Arc<TabularFluid>,
    heos: HeosState,
    direct: Core,
    direct_ready: bool,
    mode: Mode,
    last_fallback: Option<FallbackReason>,
}

impl TabularState {
    /// A fresh state on `tab`.
    pub fn new(tab: Arc<TabularFluid>) -> TabularState {
        let fluid = tab.fluid().clone();
        TabularState {
            heos: HeosState::new(fluid.clone()),
            direct: Core::new(fluid),
            direct_ready: false,
            mode: Mode::Empty,
            last_fallback: None,
            tab,
        }
    }

    /// A fresh state on the shared default tables of the named fluid.
    pub fn by_name(name: &str) -> Result<TabularState> {
        Ok(TabularState::new(TabularFluid::shared(&Fluid::by_name(
            name,
        )?)?))
    }

    /// The tables.
    #[must_use]
    pub fn tables(&self) -> &Arc<TabularFluid> {
        &self.tab
    }

    /// The fluid.
    #[must_use]
    pub fn fluid(&self) -> &Arc<Fluid> {
        self.tab.fluid()
    }

    /// Why the last update went to HEOS (`None`: answered by the tables).
    #[must_use]
    pub fn last_fallback(&self) -> Option<FallbackReason> {
        self.last_fallback
    }

    /// Whether the last update was answered by the tables.
    #[must_use]
    pub fn is_tabular(&self) -> bool {
        matches!(self.mode, Mode::Table(_))
    }

    fn mm(&self) -> f64 {
        self.tab.fluid().molar_mass()
    }

    /// Flash to the state given by an input pair (same contract as
    /// [`HeosState::update`]).
    pub fn update(&mut self, pair: InputPair, v1: f64, v2: f64) -> Result<()> {
        self.direct_ready = false;
        let mm = self.mm();
        use InputPair::*;
        let r = match pair {
            HmassP => self.tab.lookup_ph(v2, v1),
            HmolarP => self.tab.lookup_ph(v2, v1 / mm),
            PT => self.tab.lookup_pt(v1, v2),
            PQ => self.tab.lookup_pq(v1, v2),
            QT => self.tab.lookup_qt(v1, v2),
            PUmass => self.tab.lookup_pu(v1, v2),
            PUmolar => self.tab.lookup_pu(v1, v2 / mm),
            _ => Err(FallbackReason::UnsupportedInput),
        };
        self.tab.record(r.map(|_| ()));
        match r {
            Ok(pt) => {
                self.mode = Mode::Table(pt);
                self.last_fallback = None;
                Ok(())
            }
            Err(reason) => {
                self.mode = Mode::Heos;
                self.last_fallback = Some(reason);
                // A fresh HEOS state per fallback: a reused HeosState can be
                // left unusable by a failed flash (an Air HmassP failure at
                // p_c < p < p_sat,max leaves its imposed phase set, and every
                // later PT update fails with "p is not a valid number"), and
                // a fresh one makes fallback results independent of the
                // state's history, like the table values.
                self.heos = HeosState::new(self.tab.fluid().clone());
                self.heos.update(pair, v1, v2)
            }
        }
    }

    // ------------------------------------------------------------------
    // Direct EOS evaluation at the table's (T, ρ)
    // ------------------------------------------------------------------

    fn point(&self) -> Option<&Point> {
        match &self.mode {
            Mode::Table(p) => Some(p),
            _ => None,
        }
    }

    /// The HEOS core positioned at the current (T, ρ, p) with the current
    /// phase flag (bulk state inside the dome, as HEOS).
    fn direct(&mut self) -> Result<&mut Core> {
        if !self.direct_ready {
            let (t, rhomolar, p, phase, q) = match self.point() {
                Some(&Point::Single {
                    p, t, it, phase, ..
                }) => (t, it.v[P_RHO] / self.mm(), p, phase, -1.0),
                Some(&Point::Two { p, q, t, rho, .. }) => {
                    (t, rho / self.mm(), p, Phase::TwoPhase, q)
                }
                None => return Err(value_err!("state has not been updated")),
            };
            self.direct.update_tdp_unchecked(t, rhomolar, p)?;
            self.direct.phase = phase;
            self.direct.q = q;
            self.direct_ready = true;
        }
        Ok(&mut self.direct)
    }

    /// A one-off core at (T, ρmolar, p) (saturated sides of the dome).
    fn core_at(&self, t: f64, rhomolar: f64, p: f64) -> Result<Core> {
        let mut c = Core::new(self.tab.fluid().clone());
        c.update_tdp_unchecked(t, rhomolar, p)?;
        Ok(c)
    }

    // ------------------------------------------------------------------
    // Basic getters
    // ------------------------------------------------------------------

    /// Temperature \[K\].
    #[must_use]
    pub fn t(&self) -> f64 {
        match self.mode {
            Mode::Table(Point::Single { t, .. }) | Mode::Table(Point::Two { t, .. }) => t,
            _ => self.heos.t(),
        }
    }
    /// Pressure \[Pa\].
    #[must_use]
    pub fn p(&self) -> f64 {
        match self.mode {
            Mode::Table(Point::Single { p, .. }) | Mode::Table(Point::Two { p, .. }) => p,
            _ => self.heos.p(),
        }
    }
    /// Vapor quality [-] (HEOS's flag −1 for single-phase states).
    #[must_use]
    pub fn q(&self) -> f64 {
        match self.mode {
            Mode::Table(Point::Single { .. }) => -1.0,
            Mode::Table(Point::Two { q, .. }) => q,
            _ => self.heos.q(),
        }
    }
    /// Phase flag.
    #[must_use]
    pub fn phase(&self) -> Phase {
        match self.mode {
            Mode::Table(Point::Single { phase, .. }) => phase,
            Mode::Table(Point::Two { .. }) => Phase::TwoPhase,
            _ => self.heos.phase(),
        }
    }
    /// Mass density [kg/m³].
    #[must_use]
    pub fn rhomass(&self) -> f64 {
        match self.mode {
            Mode::Table(Point::Single { it, .. }) => it.v[P_RHO],
            Mode::Table(Point::Two { rho, .. }) => rho,
            _ => self.heos.rhomass(),
        }
    }
    /// Molar density [mol/m³].
    #[must_use]
    pub fn rhomolar(&self) -> f64 {
        match self.mode {
            Mode::Table(_) => self.rhomass() / self.mm(),
            _ => self.heos.rhomolar(),
        }
    }
    /// Molar mass [kg/mol].
    #[must_use]
    pub fn molar_mass(&self) -> f64 {
        self.mm()
    }
    /// Molar gas constant [J/mol/K].
    #[must_use]
    pub fn gas_constant(&self) -> f64 {
        self.tab.fluid().gas_constant()
    }
    /// τ = Tr/T.
    #[must_use]
    pub fn tau(&self) -> f64 {
        match self.mode {
            Mode::Table(_) => self.tab.fluid().t_reducing() / self.t(),
            _ => self.heos.tau(),
        }
    }
    /// δ = ρ/ρr.
    #[must_use]
    pub fn delta(&self) -> f64 {
        match self.mode {
            Mode::Table(_) => self.rhomolar() / self.tab.fluid().rhomolar_reducing(),
            _ => self.heos.delta(),
        }
    }

    // ------------------------------------------------------------------
    // Caloric properties
    // ------------------------------------------------------------------

    /// Mass enthalpy [J/kg].
    pub fn hmass(&mut self) -> Result<f64> {
        match self.mode {
            Mode::Table(Point::Single { h, .. }) | Mode::Table(Point::Two { h, .. }) => Ok(h),
            _ => self.heos.hmass(),
        }
    }
    /// Molar enthalpy [J/mol].
    pub fn hmolar(&mut self) -> Result<f64> {
        match self.mode {
            Mode::Table(_) => Ok(self.hmass()? * self.mm()),
            _ => self.heos.hmolar(),
        }
    }
    /// Mass internal energy [J/kg]: `h − p/ρ` of the table state (the
    /// EOS identity, consistent with the tabulated ρ), or the input.
    pub fn umass(&mut self) -> Result<f64> {
        match self.mode {
            Mode::Table(Point::Single { p, h, u, it, .. }) => Ok(u.unwrap_or(h - p / it.v[P_RHO])),
            Mode::Table(Point::Two { p, q, u, sat, .. }) => Ok(u.unwrap_or_else(|| {
                mix(
                    q,
                    sat.v[S_HL] - p / sat.v[S_RL],
                    sat.v[S_HV] - p / sat.v[S_RV],
                )
            })),
            _ => self.heos.umass(),
        }
    }
    /// Molar internal energy [J/mol].
    pub fn umolar(&mut self) -> Result<f64> {
        match self.mode {
            Mode::Table(_) => Ok(self.umass()? * self.mm()),
            _ => self.heos.umolar(),
        }
    }
    /// Mass entropy [J/kg/K].
    pub fn smass(&mut self) -> Result<f64> {
        match self.mode {
            Mode::Table(Point::Single { .. }) => {
                let mm = self.mm();
                Ok(self.direct()?.smolar_homog()? / mm)
            }
            Mode::Table(Point::Two { q, sat, .. }) => Ok(mix(q, sat.v[S_SL], sat.v[S_SV])),
            _ => self.heos.smass(),
        }
    }
    /// Molar entropy [J/mol/K].
    pub fn smolar(&mut self) -> Result<f64> {
        match self.mode {
            Mode::Table(_) => Ok(self.smass()? * self.mm()),
            _ => self.heos.smolar(),
        }
    }
    /// Molar Gibbs energy [J/mol].
    pub fn gibbsmolar(&mut self) -> Result<f64> {
        match self.mode {
            Mode::Table(Point::Single { .. }) => self.direct()?.gibbsmolar_homog(),
            Mode::Table(Point::Two { q, p, sat, .. }) => {
                let mm = self.mm();
                let mut l = self.core_at(sat.v[S_TL], sat.v[S_RL] / mm, p)?;
                let mut v = self.core_at(sat.v[S_TV], sat.v[S_RV] / mm, p)?;
                Ok(q * v.gibbsmolar_homog()? + (1.0 - q) * l.gibbsmolar_homog()?)
            }
            _ => self.heos.gibbsmolar(),
        }
    }
    /// Mass isobaric heat capacity [J/kg/K]; inside the dome HEOS's value at
    /// the bulk (T, ρ).
    pub fn cpmass(&mut self) -> Result<f64> {
        match self.mode {
            Mode::Table(Point::Single { it, .. }) => Ok(it.v[P_CP]),
            Mode::Table(Point::Two { q, sat, .. }) if q.abs() < DBL_EPSILON => Ok(sat.v[S_CPL]),
            Mode::Table(Point::Two { q, sat, .. }) if (q - 1.0).abs() < DBL_EPSILON => {
                Ok(sat.v[S_CPV])
            }
            Mode::Table(Point::Two { .. }) => {
                let mm = self.mm();
                Ok(self.direct()?.cpmolar()? / mm)
            }
            _ => self.heos.cpmass(),
        }
    }
    /// Molar isobaric heat capacity [J/mol/K].
    pub fn cpmolar(&mut self) -> Result<f64> {
        match self.mode {
            Mode::Table(_) => Ok(self.cpmass()? * self.mm()),
            _ => self.heos.cpmolar(),
        }
    }
    /// Mass isochoric heat capacity [J/kg/K].
    pub fn cvmass(&mut self) -> Result<f64> {
        match self.mode {
            Mode::Table(_) => {
                let mm = self.mm();
                Ok(self.direct()?.cvmolar()? / mm)
            }
            _ => self.heos.cvmass(),
        }
    }
    /// Molar isochoric heat capacity [J/mol/K].
    pub fn cvmolar(&mut self) -> Result<f64> {
        match self.mode {
            Mode::Table(_) => self.direct()?.cvmolar(),
            _ => self.heos.cvmolar(),
        }
    }
    /// Ideal-gas mass isobaric heat capacity [J/kg/K].
    pub fn cp0mass(&mut self) -> Result<f64> {
        match self.mode {
            Mode::Table(_) => {
                let mm = self.mm();
                Ok(self.direct()?.cp0molar()? / mm)
            }
            _ => self.heos.cp0mass(),
        }
    }
    /// Speed of sound [m/s]; an error inside the two-phase dome.
    pub fn speed_sound(&mut self) -> Result<f64> {
        match self.mode {
            Mode::Table(Point::Single { .. }) => self.direct()?.speed_sound_homog(),
            Mode::Table(Point::Two { q, p, sat, .. }) => {
                let mm = self.mm();
                if q.abs() < DBL_EPSILON {
                    self.core_at(sat.v[S_TL], sat.v[S_RL] / mm, p)?
                        .speed_sound_homog()
                } else if (q - 1.0).abs() < DBL_EPSILON {
                    self.core_at(sat.v[S_TV], sat.v[S_RV] / mm, p)?
                        .speed_sound_homog()
                } else {
                    Err(value_err!(
                        "Speed of sound is not defined for two-phase states because it depends on the distribution of phases."
                    ))
                }
            }
            _ => self.heos.speed_sound(),
        }
    }

    // ------------------------------------------------------------------
    // Transport
    // ------------------------------------------------------------------

    fn transport(&mut self, k: usize) -> Result<f64> {
        let (sl, sv) = if k == P_MU {
            (S_ML, S_MV)
        } else {
            (S_KL, S_KV)
        };
        let tabulated = match self.mode {
            Mode::Table(Point::Single { it, .. }) => Some(it.v[k]),
            Mode::Table(Point::Two { q, sat, .. }) if q.abs() < DBL_EPSILON => Some(sat.v[sl]),
            Mode::Table(Point::Two { q, sat, .. }) if (q - 1.0).abs() < DBL_EPSILON => {
                Some(sat.v[sv])
            }
            _ => None,
        };
        if let Some(v) = tabulated.filter(|v| v.is_finite()) {
            return Ok(v);
        }
        // Not tabulated here (no model, the model rejects the state, or a
        // mixture state): HEOS's own evaluation at the bulk (T, ρ), which
        // also yields HEOS's NoModel / range errors.
        let c = self.direct()?;
        if k == P_MU {
            c.calc_viscosity()
        } else {
            c.calc_conductivity()
        }
    }

    /// Dynamic viscosity [Pa·s].
    pub fn viscosity(&mut self) -> Result<f64> {
        match self.mode {
            Mode::Table(_) => self.transport(P_MU),
            _ => self.heos.viscosity(),
        }
    }
    /// Thermal conductivity [W/m/K].
    pub fn conductivity(&mut self) -> Result<f64> {
        match self.mode {
            Mode::Table(_) => self.transport(P_K),
            _ => self.heos.conductivity(),
        }
    }
    /// Surface tension [N/m]; only defined for two-phase states.
    pub fn surface_tension(&mut self) -> Result<f64> {
        match self.mode {
            Mode::Table(Point::Two { t, .. }) => self.tab.fluid().surface_tension_at(t),
            Mode::Table(Point::Single { .. }) => Err(value_err!(
                "surface tension is only defined within the two-phase region; Try PQ or QT inputs"
            )),
            _ => self.heos.surface_tension(),
        }
    }

    // ------------------------------------------------------------------
    // Derivatives
    // ------------------------------------------------------------------

    /// (∂/∂P|h, ∂/∂h_mass|P) of `of` from the tables (single-phase only).
    fn table_ph_partials(&self, of: Param) -> Option<(f64, f64)> {
        let Some(&Point::Single { p, it, .. }) = self.point() else {
            return None;
        };
        let mm = self.mm();
        let rho = it.v[P_RHO];
        Some(match of {
            Param::T => (it.dp[P_T], it.dh[P_T]),
            Param::Dmass => (it.dp[P_RHO], it.dh[P_RHO]),
            Param::Dmolar => (it.dp[P_RHO] / mm, it.dh[P_RHO] / mm),
            Param::Cpmass => (it.dp[P_CP], it.dh[P_CP]),
            Param::Cpmolar => (it.dp[P_CP] * mm, it.dh[P_CP] * mm),
            Param::Hmass => (0.0, 1.0),
            Param::Hmolar => (0.0, mm),
            Param::P => (1.0, 0.0),
            // u = h − p/ρ.
            Param::Umass | Param::Umolar => {
                let du_dp = -1.0 / rho + p / (rho * rho) * it.dp[P_RHO];
                let du_dh = 1.0 + p / (rho * rho) * it.dh[P_RHO];
                if of == Param::Umass {
                    (du_dp, du_dh)
                } else {
                    (du_dp * mm, du_dh * mm)
                }
            }
            _ => return None,
        })
    }

    /// First partial derivative ∂Of/∂Wrt at constant `constant`.
    ///
    /// In single-phase table states, ∂/∂P|h and ∂/∂h|P (mass or molar h) of
    /// T, ρ, cp, u, h, P are the exact derivatives of the interpolant (what
    /// a Jacobian of the tabulated values needs); every other combination,
    /// and every two-phase state, is HEOS's analytic derivative at the
    /// table's (bulk) (T, ρ).
    pub fn first_partial_deriv(&mut self, of: Param, wrt: Param, constant: Param) -> Result<f64> {
        if !matches!(self.mode, Mode::Table(_)) {
            return self.heos.first_partial_deriv(of, wrt, constant);
        }
        let is_h = |p: Param| matches!(p, Param::Hmass | Param::Hmolar);
        let hscale = |p: Param, mm: f64| if p == Param::Hmolar { 1.0 / mm } else { 1.0 };
        let mm = self.mm();
        if let Some((dp, dh)) = self.table_ph_partials(of) {
            if wrt == Param::P && is_h(constant) {
                return Ok(dp);
            }
            if is_h(wrt) && constant == Param::P {
                return Ok(dh * hscale(wrt, mm));
            }
        }
        self.direct()?.first_partial_deriv(of, wrt, constant)
    }

    /// Second partial derivative: HEOS's analytic value at the table's
    /// (T, ρ) (not differentiated through the tables).
    pub fn second_partial_deriv(
        &mut self,
        of: Param,
        wrt1: Param,
        c1: Param,
        wrt2: Param,
        c2: Param,
    ) -> Result<f64> {
        match self.mode {
            Mode::Table(_) => self.direct()?.second_partial_deriv(of, wrt1, c1, wrt2, c2),
            _ => self.heos.second_partial_deriv(of, wrt1, c1, wrt2, c2),
        }
    }

    /// Derivative of `of` along the saturation curve with respect to T or p
    /// (valid after a PQ / QT update or in the dome).
    ///
    /// At Q = 0 / Q = 1 the derivatives of T, h, ρ, s, cp, u (mass or molar)
    /// are the exact slopes of the saturation curve the table interpolates,
    /// so they are consistent with its PQ values; other quantities, and
    /// 0 < Q < 1, use HEOS's Clausius–Clapeyron expression with the bulk
    /// partials at the table's (T, ρ).
    pub fn first_saturation_deriv(&mut self, of: Param, wrt: Param) -> Result<f64> {
        let (p, q, t, sat) = match self.mode {
            Mode::Table(Point::Two { p, q, t, sat, .. }) => (p, q, t, sat),
            Mode::Table(Point::Single { .. }) => {
                return Err(value_err!(
                    "first_saturation_deriv requires a saturated state (PQ / QT update)"
                ));
            }
            _ => return self.heos.first_saturation_deriv(of, wrt),
        };
        let mm = self.mm();
        let side = if q.abs() < DBL_EPSILON {
            Some(false)
        } else if (q - 1.0).abs() < DBL_EPSILON {
            Some(true)
        } else {
            None
        };
        if let Some(v) = side {
            let (it, ih, ir, is, icp) = if v {
                (S_TV, S_HV, S_RV, S_SV, S_CPV)
            } else {
                (S_TL, S_HL, S_RL, S_SL, S_CPL)
            };
            // d/dx with x = ln p.
            let d = |i: usize| sat.dv[i];
            let rho = sat.v[ir];
            let du = d(ih) - p / rho + p / (rho * rho) * d(ir);
            let dx = match of {
                Param::T => Some(d(it)),
                Param::P => Some(p),
                Param::Hmass => Some(d(ih)),
                Param::Hmolar => Some(d(ih) * mm),
                Param::Dmass => Some(d(ir)),
                Param::Dmolar => Some(d(ir) / mm),
                Param::Smass => Some(d(is)),
                Param::Smolar => Some(d(is) * mm),
                Param::Cpmass => Some(d(icp)),
                Param::Cpmolar => Some(d(icp) * mm),
                Param::Umass => Some(du),
                Param::Umolar => Some(du * mm),
                _ => None,
            };
            if let Some(dx) = dx {
                return match wrt {
                    Param::P => Ok(dx / p),
                    Param::T => Ok(dx / d(it)),
                    _ => Err(value_err!(
                        "Not possible to take first saturation derivative with respect to {}",
                        wrt.short()
                    )),
                };
            }
        }
        // HEOS's expression (HeosState::first_saturation_deriv) on the
        // table's saturated states and bulk partials.
        let dtdp_sat =
            t * (mm / sat.v[S_RV] - mm / sat.v[S_RL]) / ((sat.v[S_HV] - sat.v[S_HL]) * mm);
        let c = self.direct()?;
        match (of, wrt) {
            (Param::T, Param::P) => Ok(dtdp_sat),
            (Param::P, Param::T) => Ok(1.0 / dtdp_sat),
            (_, Param::T) => Ok(c.first_partial_deriv(of, Param::T, Param::P)?
                + c.first_partial_deriv(of, Param::P, Param::T)? / dtdp_sat),
            (_, Param::P) => Ok(c.first_partial_deriv(of, Param::P, Param::T)?
                + c.first_partial_deriv(of, Param::T, Param::P)? * dtdp_sat),
            _ => Err(value_err!(
                "Not possible to take first saturation derivative with respect to {}",
                wrt.short()
            )),
        }
    }

    /// Saturated-liquid density [mol/m³] of the last two-phase update.
    #[must_use]
    pub fn saturated_liquid_rhomolar(&self) -> f64 {
        match self.mode {
            Mode::Table(Point::Two { sat, .. }) => sat.v[S_RL] / self.mm(),
            Mode::Table(_) => f64::NAN,
            _ => self.heos.saturated_liquid_rhomolar(),
        }
    }
    /// Saturated-vapor density [mol/m³] of the last two-phase update.
    #[must_use]
    pub fn saturated_vapor_rhomolar(&self) -> f64 {
        match self.mode {
            Mode::Table(Point::Two { sat, .. }) => sat.v[S_RV] / self.mm(),
            Mode::Table(_) => f64::NAN,
            _ => self.heos.saturated_vapor_rhomolar(),
        }
    }

    /// Residual and ideal-gas Helmholtz derivatives at the table's (T, ρ).
    pub fn helmholtz_derivatives(
        &mut self,
    ) -> (crate::HelmholtzDerivatives, crate::HelmholtzDerivatives) {
        if matches!(self.mode, Mode::Table(_))
            && let Ok(c) = self.direct()
        {
            let ar = *c.ar();
            return (ar, c.a0_all());
        }
        self.heos.helmholtz_derivatives()
    }

    /// Melting temperature \[K\] at pressure `p`.
    pub fn melting_temperature(&self, p: f64) -> Result<f64> {
        self.heos.melting_temperature(p)
    }
    /// Melting pressure \[Pa\] at temperature `t`.
    pub fn melting_pressure(&self, t: f64) -> Result<f64> {
        self.heos.melting_pressure(t)
    }
}
