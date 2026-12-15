//! Single-phase state core: the parts of CoolProp's `AbstractState` /
//! `HelmholtzEOSMixtureBackend` that do not need the saturated-liquid and
//! saturated-vapor sub-states.  [`crate::HeosState`] owns one `Core` for the
//! bulk state and two for SatL / SatV.
//!
//! Caching follows CoolProp: an update clears every cached property; the
//! residual Helmholtz derivatives are computed all at once on first use; the
//! phase flag survives `clear()` (as `_phase` does in CoolProp).

use crate::error::{Result, value_err};
use crate::fluid::Fluid;
use crate::helmholtz::HelmholtzDerivatives;
use crate::math::DetMath;
use crate::numerics::{
    DBL_EPSILON, HUGE, Resid1D, brent, halley, householder4, pow2, solve_cubic, valid,
};
use std::sync::Arc;

/// CoolProp phase flags (same numbering as `CoolProp::phases`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Phase {
    /// Subcritical liquid.
    Liquid = 0,
    /// Supercritical (p > pc, T > Tc).
    Supercritical = 1,
    /// Supercritical gas (p < pc, T > Tc).
    SupercriticalGas = 2,
    /// Supercritical liquid (p > pc, T < Tc).
    SupercriticalLiquid = 3,
    /// At the critical point.
    CriticalPoint = 4,
    /// Subcritical gas.
    Gas = 5,
    /// Two-phase.
    TwoPhase = 6,
    /// Unknown.
    Unknown = 7,
}

impl Phase {
    /// CoolProp's integer value of the phase.
    pub fn index(self) -> u8 {
        self as u8
    }
    pub(crate) fn is_supercritical(self) -> bool {
        matches!(
            self,
            Phase::Supercritical | Phase::SupercriticalLiquid | Phase::SupercriticalGas
        )
    }
    pub(crate) fn is_homogeneous(self) -> bool {
        matches!(self, Phase::Liquid | Phase::Gas | Phase::CriticalPoint) || self.is_supercritical()
    }
}

/// Property keys for partial derivatives (subset of `CoolProp::parameters`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Param {
    /// Temperature \[K\].
    T,
    /// Pressure \[Pa\].
    P,
    /// Molar density [mol/m³].
    Dmolar,
    /// Mass density [kg/m³].
    Dmass,
    /// Molar enthalpy [J/mol].
    Hmolar,
    /// Mass enthalpy [J/kg].
    Hmass,
    /// Molar entropy [J/mol/K].
    Smolar,
    /// Mass entropy [J/kg/K].
    Smass,
    /// Molar internal energy [J/mol].
    Umolar,
    /// Mass internal energy [J/kg].
    Umass,
    /// Molar Gibbs energy [J/mol].
    Gmolar,
    /// Mass Gibbs energy [J/kg].
    Gmass,
    /// Molar isobaric heat capacity [J/mol/K].
    Cpmolar,
    /// Mass isobaric heat capacity [J/kg/K].
    Cpmass,
    /// Molar isochoric heat capacity [J/mol/K].
    Cvmolar,
    /// Mass isochoric heat capacity [J/kg/K].
    Cvmass,
    /// Speed of sound [m/s].
    SpeedSound,
    /// Reciprocal reduced temperature τ = Tr/T [-].
    Tau,
    /// Reduced density δ = ρ/ρr [-].
    Delta,
}

impl Param {
    pub(crate) fn short(self) -> &'static str {
        match self {
            Param::T => "T",
            Param::P => "P",
            Param::Dmolar => "Dmolar",
            Param::Dmass => "Dmass",
            Param::Hmolar => "Hmolar",
            Param::Hmass => "Hmass",
            Param::Smolar => "Smolar",
            Param::Smass => "Smass",
            Param::Umolar => "Umolar",
            Param::Umass => "Umass",
            Param::Gmolar => "Gmolar",
            Param::Gmass => "Gmass",
            Param::Cpmolar => "Cpmolar",
            Param::Cpmass => "Cpmass",
            Param::Cvmolar => "Cvmolar",
            Param::Cvmass => "Cvmass",
            Param::SpeedSound => "speed_of_sound",
            Param::Tau => "tau",
            Param::Delta => "delta",
        }
    }
}

/// Values cached between updates (CoolProp `CachedElement`s).
#[derive(Debug, Clone, Default)]
pub(crate) struct Cache {
    pub hmolar: Option<f64>,
    pub smolar: Option<f64>,
    pub umolar: Option<f64>,
    pub cpmolar: Option<f64>,
    pub cvmolar: Option<f64>,
    pub speed_sound: Option<f64>,
    pub gibbsmolar: Option<f64>,
    pub viscosity: Option<f64>,
    pub conductivity: Option<f64>,
    pub rho_l_anc: Option<f64>,
    pub rho_v_anc: Option<f64>,
    pub t_l_anc: Option<f64>,
    pub t_v_anc: Option<f64>,
    pub rho_l_molar: Option<f64>,
    pub rho_v_molar: Option<f64>,
    pub ar: Option<HelmholtzDerivatives>,
    pub a0: Option<HelmholtzDerivatives>,
}

/// Single-phase state core.
#[derive(Debug, Clone)]
pub(crate) struct Core {
    pub fluid: Arc<Fluid>,
    pub phase: Phase,
    pub imposed: Option<Phase>,
    pub rhomolar: f64,
    pub t: f64,
    pub p: f64,
    pub q: f64,
    pub tau: f64,
    pub delta: f64,
    pub c: Cache,
}

impl Core {
    pub fn new(fluid: Arc<Fluid>) -> Core {
        Core {
            fluid,
            phase: Phase::Unknown,
            imposed: None,
            rhomolar: -HUGE,
            t: -HUGE,
            p: -HUGE,
            q: -HUGE,
            tau: HUGE,
            delta: HUGE,
            c: Cache::default(),
        }
    }

    #[inline]
    pub fn r(&self) -> f64 {
        self.fluid.eos.r_u
    }
    #[inline]
    pub fn mm(&self) -> f64 {
        self.fluid.eos.molar_mass
    }
    #[inline]
    pub fn tr(&self) -> f64 {
        self.fluid.eos.reduce.t
    }
    #[inline]
    pub fn rhor(&self) -> f64 {
        self.fluid.eos.reduce.rhomolar
    }

    /// `AbstractState::clear` (the phase flag is kept).
    pub fn clear(&mut self) {
        self.c = Cache::default();
        self.rhomolar = -HUGE;
        self.t = -HUGE;
        self.p = -HUGE;
        self.q = -HUGE;
    }

    pub fn specify_phase(&mut self, ph: Phase) {
        self.imposed = Some(ph);
        self.phase = ph;
    }
    pub fn unspecify_phase(&mut self) {
        self.imposed = None;
    }

    /// `post_update`.
    pub fn post_update(&mut self, optional_checks: bool) -> Result<()> {
        if !valid(self.p) {
            return Err(value_err!("p is not a valid number"));
        }
        if !valid(self.t) {
            return Err(value_err!("T is not a valid number"));
        }
        if self.rhomolar < 0.0 {
            return Err(value_err!("rhomolar is less than zero"));
        }
        if !valid(self.rhomolar) {
            return Err(value_err!("rhomolar is not a valid number"));
        }
        if optional_checks {
            if !valid(self.q) {
                return Err(value_err!("Q is not a valid number"));
            }
            if self.phase == Phase::Unknown {
                return Err(value_err!("_phase is unknown"));
            }
        }
        self.tau = self.tr() / self.t;
        self.delta = self.rhomolar / self.rhor();
        Ok(())
    }

    // ------------------------------------------------------------------
    // Helmholtz energy access
    // ------------------------------------------------------------------

    #[inline]
    pub fn ar(&mut self) -> &HelmholtzDerivatives {
        if self.c.ar.is_none() {
            let d = self.fluid.eos.alphar.all(self.tau, self.delta);
            self.c.ar = Some(d);
        }
        self.c.ar.as_ref().unwrap()
    }

    #[inline]
    pub fn a0_all(&mut self) -> HelmholtzDerivatives {
        if self.c.a0.is_none() {
            let d = self.fluid.eos.alpha0.all(self.tau, self.delta);
            self.c.a0 = Some(d);
        }
        self.c.a0.unwrap()
    }

    /// Checked ideal-gas derivative (`calc_alpha0_deriv_nocache`).
    pub fn a0(&mut self, ntau: u8, ndelta: u8) -> Result<f64> {
        let d = self.a0_all();
        let v = match (ntau, ndelta) {
            (0, 0) => d.alphar,
            (0, 1) => d.dalphar_ddelta,
            (1, 0) => d.dalphar_dtau,
            (0, 2) => d.d2alphar_ddelta2,
            (1, 1) => d.d2alphar_ddelta_dtau,
            (2, 0) => d.d2alphar_dtau2,
            (0, 3) => d.d3alphar_ddelta3,
            (1, 2) => d.d3alphar_ddelta2_dtau,
            (2, 1) => d.d3alphar_ddelta_dtau2,
            (3, 0) => d.d3alphar_dtau3,
            _ => return Err(value_err!("")),
        };
        if !valid(v) {
            return Err(value_err!(
                "calc_alpha0_deriv_nocache returned invalid number with inputs nTau: {ntau}, nDelta: {ndelta}, tau: {}, delta: {}",
                self.tau,
                self.delta
            ));
        }
        Ok(v)
    }

    pub fn alphar_nocache(&self, tau: f64, delta: f64) -> HelmholtzDerivatives {
        self.fluid.eos.alphar.all(tau, delta)
    }

    pub fn alpha0_nocache(&self, tau: f64, delta: f64) -> HelmholtzDerivatives {
        self.fluid.eos.alpha0.all(tau, delta)
    }

    fn alpha0_checked(&self, d: f64, ntau: u8, ndelta: u8, tau: f64, delta: f64) -> Result<f64> {
        if !valid(d) {
            return Err(value_err!(
                "calc_alpha0_deriv_nocache returned invalid number with inputs nTau: {ntau}, nDelta: {ndelta}, tau: {tau}, delta: {delta}"
            ));
        }
        Ok(d)
    }

    // ------------------------------------------------------------------
    // Updates
    // ------------------------------------------------------------------

    /// `update_DmolarT_direct`.
    pub fn update_dmolar_t_direct(&mut self, rhomolar: f64, t: f64) -> Result<()> {
        if rhomolar < 0.0 {
            return Err(value_err!(
                "The molar density of {rhomolar:.6} mol/m3 is below the minimum of 0.000000 mol/m3"
            ));
        }
        if t < 0.0 {
            return Err(value_err!(
                "The temperature of {t:.6} K is below the minimum of 0.000000 K"
            ));
        }
        self.clear();
        self.rhomolar = rhomolar;
        self.t = t;
        self.p = self.calc_pressure();
        self.post_update(false)
    }

    /// `update_TDmolarP_unchecked`.
    pub fn update_tdp_unchecked(&mut self, t: f64, rhomolar: f64, p: f64) -> Result<()> {
        self.clear();
        self.rhomolar = rhomolar;
        self.t = t;
        self.p = p;
        self.post_update(false)
    }

    /// `update(DmolarT_INPUTS, …)` on a state with an imposed phase (how
    /// CoolProp updates its SatL / SatV sub-states).
    pub fn update_dmolar_t_imposed(&mut self, rhomolar: f64, t: f64) -> Result<()> {
        self.clear();
        self.rhomolar = rhomolar;
        self.t = t;
        let imposed = self.imposed.expect("imposed phase");
        self.phase = imposed;
        let tc = self.fluid.t_critical();
        if self.t < tc {
            self.c.rho_v_anc = Some(self.fluid.anc.rho_v.evaluate(self.t)?);
            self.c.rho_l_anc = Some(self.fluid.anc.rho_l.evaluate(self.t)?);
            match self.phase {
                Phase::Liquid => self.q = -1000.0,
                Phase::Gas => self.q = 1000.0,
                Phase::SupercriticalLiquid => self.q = -1000.0,
                _ => {
                    return Err(value_err!(
                        "Temperature specified is not the imposed phase region."
                    ));
                }
            }
        } else if self.t > tc && self.t > self.fluid.eos.ttriple {
            self.q = 1e9;
        }
        if !valid(self.p) {
            self.calc_pressure();
            self.q = -1.0;
        }
        if self.phase != Phase::TwoPhase {
            self.recalculate_singlephase_phase();
        }
        self.post_update(true)
    }

    /// `update_TP_guessrho`.
    pub fn update_tp_guessrho(&mut self, t: f64, p: f64, rho_guess: f64) -> Result<()> {
        self.clear();
        let rho = self.solver_rho_tp(t, p, rho_guess)?;
        self.update_dmolar_t_direct(rho, t)
    }

    pub fn recalculate_singlephase_phase(&mut self) {
        let pc = self.fluid.p_critical();
        let tc = self.fluid.t_critical();
        self.phase = if self.p > pc {
            if self.t > tc {
                Phase::Supercritical
            } else {
                Phase::SupercriticalLiquid
            }
        } else if self.t > tc {
            Phase::SupercriticalGas
        } else if self.rhomolar > self.fluid.rhomolar_critical() {
            Phase::Liquid
        } else {
            Phase::Gas
        };
    }

    // ------------------------------------------------------------------
    // Thermodynamic properties (homogeneous)
    // ------------------------------------------------------------------

    pub fn calc_pressure(&mut self) -> f64 {
        self.delta = self.rhomolar / self.rhor();
        self.tau = self.tr() / self.t;
        let dar = self.ar().dalphar_ddelta;
        self.p = self.rhomolar * self.r() * self.t * (1.0 + self.delta * dar);
        self.p
    }

    pub fn hmolar_homog(&mut self) -> Result<f64> {
        if let Some(h) = self.c.hmolar {
            return Ok(h);
        }
        self.delta = self.rhomolar / self.rhor();
        self.tau = self.tr() / self.t;
        let da0 = self.a0(1, 0)?;
        let ar = *self.ar();
        let h = self.r()
            * self.t
            * (1.0 + self.tau * (da0 + ar.dalphar_dtau) + self.delta * ar.dalphar_ddelta);
        self.c.hmolar = Some(h);
        Ok(h)
    }

    pub fn smolar_homog(&mut self) -> Result<f64> {
        if let Some(s) = self.c.smolar {
            return Ok(s);
        }
        self.delta = self.rhomolar / self.rhor();
        self.tau = self.tr() / self.t;
        // CoolProp evaluates the ideal part uncached (and unchecked) here.
        let a0 = self.alpha0_nocache(self.tau, self.delta);
        let ar = *self.ar();
        let s = self.r() * (self.tau * (a0.dalphar_dtau + ar.dalphar_dtau) - a0.alphar - ar.alphar);
        self.c.smolar = Some(s);
        Ok(s)
    }

    pub fn umolar_homog(&mut self) -> Result<f64> {
        if let Some(u) = self.c.umolar {
            return Ok(u);
        }
        self.delta = self.rhomolar / self.rhor();
        self.tau = self.tr() / self.t;
        let da0 = self.a0(1, 0)?;
        let ar = *self.ar();
        let u = self.r() * self.t * self.tau * (da0 + ar.dalphar_dtau);
        self.c.umolar = Some(u);
        Ok(u)
    }

    pub fn gibbsmolar_homog(&mut self) -> Result<f64> {
        if let Some(g) = self.c.gibbsmolar {
            return Ok(g);
        }
        self.delta = self.rhomolar / self.rhor();
        self.tau = self.tr() / self.t;
        let ar = *self.ar();
        let a0 = self.a0(0, 0)?;
        let g = self.r() * self.t * (1.0 + a0 + ar.alphar + self.delta * ar.dalphar_ddelta);
        self.c.gibbsmolar = Some(g);
        Ok(g)
    }

    pub fn cvmolar(&mut self) -> Result<f64> {
        if let Some(v) = self.c.cvmolar {
            return Ok(v);
        }
        self.delta = self.rhomolar / self.rhor();
        self.tau = self.tr() / self.t;
        let d2ar = self.ar().d2alphar_dtau2;
        let d2a0 = self.a0(2, 0)?;
        let v = -self.r() * self.tau.dpowf(2.0) * (d2ar + d2a0);
        self.c.cvmolar = Some(v);
        Ok(v)
    }

    pub fn cpmolar(&mut self) -> Result<f64> {
        if let Some(v) = self.c.cpmolar {
            return Ok(v);
        }
        self.delta = self.rhomolar / self.rhor();
        self.tau = self.tr() / self.t;
        let d2a0 = self.a0(2, 0)?;
        let ar = *self.ar();
        let (tau, delta) = (self.tau, self.delta);
        let v = self.r()
            * (-tau.dpowf(2.0) * (ar.d2alphar_dtau2 + d2a0)
                + (1.0 + delta * ar.dalphar_ddelta - delta * tau * ar.d2alphar_ddelta_dtau)
                    .dpowf(2.0)
                    / (1.0
                        + 2.0 * delta * ar.dalphar_ddelta
                        + delta.dpowf(2.0) * ar.d2alphar_ddelta2));
        self.c.cpmolar = Some(v);
        Ok(v)
    }

    pub fn cp0molar(&mut self) -> Result<f64> {
        self.delta = self.rhomolar / self.rhor();
        self.tau = self.tr() / self.t;
        let d2a0 = self.a0(2, 0)?;
        Ok(self.r() * (1.0 + (-self.tau.dpowf(2.0)) * d2a0))
    }

    pub fn speed_sound_homog(&mut self) -> Result<f64> {
        if let Some(v) = self.c.speed_sound {
            return Ok(v);
        }
        self.delta = self.rhomolar / self.rhor();
        self.tau = self.tr() / self.t;
        let d2a0 = self.a0(2, 0)?;
        let ar = *self.ar();
        let (tau, delta) = (self.tau, self.delta);
        let w = (self.r() * self.t / self.mm()
            * (1.0 + 2.0 * delta * ar.dalphar_ddelta + delta.dpowf(2.0) * ar.d2alphar_ddelta2
                - (1.0 + delta * ar.dalphar_ddelta - delta * tau * ar.d2alphar_ddelta_dtau)
                    .dpowf(2.0)
                    / (tau.dpowf(2.0) * (ar.d2alphar_dtau2 + d2a0))))
            .sqrt();
        self.c.speed_sound = Some(w);
        Ok(w)
    }

    // ------------------------------------------------------------------
    // "nocache" evaluations at arbitrary (T, rho)
    // ------------------------------------------------------------------

    pub fn calc_pressure_nocache(&self, t: f64, rhomolar: f64) -> f64 {
        let delta = rhomolar / self.rhor();
        let tau = self.tr() / t;
        let dar = self.alphar_nocache(tau, delta).dalphar_ddelta;
        rhomolar * self.r() * t * (1.0 + delta * dar)
    }

    pub fn calc_hmolar_nocache(&self, t: f64, rhomolar: f64) -> Result<f64> {
        let delta = rhomolar / self.rhor();
        let tau = self.tr() / t;
        let ar = self.alphar_nocache(tau, delta);
        let da0 = self.alpha0_checked(
            self.alpha0_nocache(tau, delta).dalphar_dtau,
            1,
            0,
            tau,
            delta,
        )?;
        Ok(self.r() * t * (1.0 + tau * (da0 + ar.dalphar_dtau) + delta * ar.dalphar_ddelta))
    }

    pub fn calc_smolar_nocache(&self, t: f64, rhomolar: f64) -> Result<f64> {
        let delta = rhomolar / self.rhor();
        let tau = self.tr() / t;
        let ar = self.alphar_nocache(tau, delta);
        let a0d = self.alpha0_nocache(tau, delta);
        let da0 = self.alpha0_checked(a0d.dalphar_dtau, 1, 0, tau, delta)?;
        let a0 = self.alpha0_checked(a0d.alphar, 0, 0, tau, delta)?;
        Ok(self.r() * (tau * (da0 + ar.dalphar_dtau) - a0 - ar.alphar))
    }

    pub fn calc_umolar_nocache(&self, t: f64, rhomolar: f64) -> Result<f64> {
        let delta = rhomolar / self.rhor();
        let tau = self.tr() / t;
        let ar = self.alphar_nocache(tau, delta);
        let da0 = self.alpha0_checked(
            self.alpha0_nocache(tau, delta).dalphar_dtau,
            1,
            0,
            tau,
            delta,
        )?;
        Ok(self.r() * t * tau * (da0 + ar.dalphar_dtau))
    }

    // ------------------------------------------------------------------
    // Partial derivatives (AbstractState::calc_first/second_partial_deriv)
    // ------------------------------------------------------------------

    fn get_dt_drho(&mut self, index: Param) -> Result<(f64, f64)> {
        let t = self.t;
        let rho = self.rhomolar;
        let rhor = self.rhor();
        let tr = self.tr();
        let dt_dtau = -t.dpowf(2.0) / tr;
        let r = self.r();
        let delta = rho / rhor;
        let tau = tr / t;
        let mm = self.mm();
        let ar = *self.ar();
        let (dar_dd, d2ar_dd2, d2ar_dddt, d2ar_dt2) = (
            ar.dalphar_ddelta,
            ar.d2alphar_ddelta2,
            ar.d2alphar_ddelta_dtau,
            ar.d2alphar_dtau2,
        );
        Ok(match index {
            Param::T => (1.0, 0.0),
            Param::Dmolar => (0.0, 1.0),
            Param::Dmass => (0.0, mm),
            Param::P => {
                let drho = r * t * (1.0 + 2.0 * delta * dar_dd + delta.dpowf(2.0) * d2ar_dd2);
                let dt = rho * r * (1.0 + delta * dar_dd - tau * delta * d2ar_dddt);
                (dt, drho)
            }
            Param::Hmass | Param::Hmolar => {
                let d2a0 = self.a0(2, 0)?;
                let mut dt = r
                    * (-tau.dpowf(2.0) * (d2a0 + d2ar_dt2)
                        + (1.0 + delta * dar_dd - tau * delta * d2ar_dddt));
                let mut drho = t * r / rho
                    * (tau * delta * d2ar_dddt + delta * dar_dd + delta.dpowf(2.0) * d2ar_dd2);
                if index == Param::Hmass {
                    drho /= mm;
                    dt /= mm;
                }
                (dt, drho)
            }
            Param::Smass | Param::Smolar => {
                let d2a0 = self.a0(2, 0)?;
                let mut dt = r / t * (-tau.dpowf(2.0) * (d2a0 + d2ar_dt2));
                let mut drho = r / rho * (-(1.0 + delta * dar_dd - tau * delta * d2ar_dddt));
                if index == Param::Smass {
                    drho /= mm;
                    dt /= mm;
                }
                (dt, drho)
            }
            Param::Umass | Param::Umolar => {
                let d2a0 = self.a0(2, 0)?;
                let mut dt = r * (-tau.dpowf(2.0) * (d2a0 + d2ar_dt2));
                let mut drho = t * r / rho * (tau * delta * d2ar_dddt);
                if index == Param::Umass {
                    drho /= mm;
                    dt /= mm;
                }
                (dt, drho)
            }
            Param::Gmass | Param::Gmolar => {
                let dtau_dt = 1.0 / dt_dtau;
                let da0 = self.a0(1, 0)?;
                let a0 = self.a0(0, 0)?;
                let da0_dd = self.a0(0, 1)?;
                let sdelta = self.delta;
                let mut dt = r * t * (da0 + ar.dalphar_dtau + sdelta * d2ar_dddt) * dtau_dt
                    + r * (1.0 + a0 + ar.alphar + sdelta * dar_dd);
                let ddelta_drho = 1.0 / rhor;
                let mut drho = t * r * (da0_dd + dar_dd + sdelta * d2ar_dd2 + dar_dd) * ddelta_drho;
                if index == Param::Gmass {
                    drho /= mm;
                    dt /= mm;
                }
                (dt, drho)
            }
            Param::Tau => (1.0 / dt_dtau, 0.0),
            Param::Delta => (0.0, 1.0 / rhor),
            Param::Cvmolar | Param::Cvmass => {
                let d3a0 = self.a0(3, 0)?;
                let d2a0 = self.a0(2, 0)?;
                let mut dt = r / t
                    * tau.dpowf(2.0)
                    * (tau * (d3a0 + ar.d3alphar_dtau3) + 2.0 * (d2a0 + d2ar_dt2));
                let mut drho = r / rho * (-tau.dpowf(2.0) * delta * ar.d3alphar_ddelta_dtau2);
                if index == Param::Cvmass {
                    drho /= mm;
                    dt /= mm;
                }
                (dt, drho)
            }
            Param::Cpmolar | Param::Cpmass => {
                let d3a0 = self.a0(3, 0)?;
                let d2a0 = self.a0(2, 0)?;
                let d3ar_ddt2 = ar.d3alphar_ddelta_dtau2;
                let d3ar_dd2t = ar.d3alphar_ddelta2_dtau;
                let mut dt = r / t
                    * tau.dpowf(2.0)
                    * (tau * (d3a0 + ar.d3alphar_dtau3)
                        + 2.0 * (d2a0 + d2ar_dt2)
                        + delta * d3ar_ddt2);
                dt += (t * r / rho
                    * (tau * delta * d2ar_dddt + delta * dar_dd + delta.dpowf(2.0) * d2ar_dd2))
                    * (rho * r * (1.0 + delta * dar_dd - tau * delta * d2ar_dddt))
                    * (r * (1.0 + 2.0 * delta * dar_dd + delta.dpowf(2.0) * d2ar_dd2
                        - 2.0 * delta * tau * d2ar_dddt
                        - tau * delta.dpowf(2.0) * d3ar_dd2t))
                    / (r * t * (1.0 + 2.0 * delta * dar_dd + delta.dpowf(2.0) * d2ar_dd2))
                        .dpowf(2.0);
                dt -= ((r / rho
                    * delta
                    * (delta * d2ar_dd2 - tau.dpowf(2.0) * d3ar_ddt2 + dar_dd
                        - tau * delta * d3ar_dd2t
                        - tau * d2ar_dddt))
                    * (rho * r * (1.0 + delta * dar_dd - tau * delta * d2ar_dddt))
                    + (t * r / rho
                        * (tau * delta * d2ar_dddt
                            + delta * dar_dd
                            + delta.dpowf(2.0) * d2ar_dd2))
                        * (rho * r / t * (tau.dpowf(2.0) * delta * d3ar_ddt2)))
                    / (r * t * (1.0 + 2.0 * delta * dar_dd + delta.dpowf(2.0) * d2ar_dd2));
                let mut drho = r / rho
                    * delta
                    * (delta * d2ar_dd2 - tau.dpowf(2.0) * d3ar_ddt2 + dar_dd
                        - tau * delta * d3ar_dd2t
                        - tau * d2ar_dddt);
                drho += (t * r / rho
                    * (tau * delta * d2ar_dddt + delta * dar_dd + delta.dpowf(2.0) * d2ar_dd2))
                    * (rho * r * (1.0 + delta * dar_dd - tau * delta * d2ar_dddt))
                    * (t * r / rho
                        * (2.0 * delta * dar_dd
                            + 4.0 * delta.dpowf(2.0) * d2ar_dd2
                            + delta.dpowf(3.0) * ar.d3alphar_ddelta3))
                    / (r * t * (1.0 + 2.0 * delta * dar_dd + delta.dpowf(2.0) * d2ar_dd2))
                        .dpowf(2.0);
                drho -= ((r
                    * t
                    * (delta / rho).dpowf(2.0)
                    * (tau * d3ar_dd2t + 2.0 * d2ar_dd2 + delta * ar.d3alphar_ddelta3))
                    * (rho * r * (1.0 + delta * dar_dd - tau * delta * d2ar_dddt))
                    + (t * r / rho
                        * (tau * delta * d2ar_dddt
                            + delta * dar_dd
                            + delta.dpowf(2.0) * d2ar_dd2))
                        * (r * (1.0 + 2.0 * delta * dar_dd + delta.dpowf(2.0) * d2ar_dd2
                            - 2.0 * delta * tau * d2ar_dddt
                            - tau * delta.dpowf(2.0) * d3ar_dd2t)))
                    / (r * t * (1.0 + 2.0 * delta * dar_dd + delta.dpowf(2.0) * d2ar_dd2));
                if index == Param::Cpmass {
                    drho /= mm;
                    dt /= mm;
                }
                (dt, drho)
            }
            Param::SpeedSound => {
                let d2a0 = self.a0(2, 0)?;
                let d3a0 = self.a0(3, 0)?;
                let d3a0_ddt2 = self.a0(2, 1)?;
                let aa = 1.0 + delta * dar_dd - delta * tau * d2ar_dddt;
                let bb = tau.dpowf(2.0) * (d2a0 + d2ar_dt2);
                let daa_dtau = -delta * tau * ar.d3alphar_ddelta_dtau2;
                let dbb_dtau =
                    tau.dpowf(2.0) * (d3a0 + ar.d3alphar_dtau3) + 2.0 * tau * (d2a0 + d2ar_dt2);
                let w = self.speed_sound_homog()?;
                let dt = 1.0 / 2.0 / w / t
                    * (w.dpowf(2.0)
                        - r * tr / mm
                            * (2.0 * delta * d2ar_dddt
                                + delta.dpowf(2.0) * ar.d3alphar_ddelta2_dtau
                                - (2.0 * aa / bb * daa_dtau - (aa / bb).dpowf(2.0) * dbb_dtau)));
                let daa_ddelta = dar_dd + delta * d2ar_dd2
                    - tau * (d2ar_dddt + delta * ar.d3alphar_ddelta2_dtau);
                let dbb_ddelta = tau.dpowf(2.0) * (d3a0_ddt2 + ar.d3alphar_ddelta_dtau2);
                let drho = r * t / 2.0 / mm / w / rhor
                    * (2.0 * (dar_dd + delta * d2ar_dd2)
                        + (2.0 * delta * d2ar_dd2 + delta.dpowf(2.0) * ar.d3alphar_ddelta3)
                        - (2.0 * aa / bb * daa_ddelta - (aa / bb).dpowf(2.0) * dbb_ddelta));
                (dt, drho)
            }
        })
    }

    fn get_dt_drho_second(&mut self, index: Param) -> Result<(f64, f64, f64)> {
        let t = self.t;
        let rho = self.rhomolar;
        let rhor = self.rhor();
        let tr = self.tr();
        let r = self.r();
        let delta = rho / rhor;
        let tau = tr / t;
        let mm = self.mm();
        let ar = *self.ar();
        // returns (dT2, drho_dT, drho2)
        Ok(match index {
            Param::T | Param::Dmass | Param::Dmolar => (0.0, 0.0, 0.0),
            Param::Tau => (2.0 * tr / t.dpowf(3.0), 0.0, 0.0),
            Param::Delta => (0.0, 0.0, 0.0),
            Param::P => {
                let drho2 = t * r / rho
                    * (2.0 * delta * ar.dalphar_ddelta
                        + 4.0 * delta.dpowf(2.0) * ar.d2alphar_ddelta2
                        + delta.dpowf(3.0) * ar.d3alphar_ddelta3);
                let dt2 = rho * r / t * (tau.dpowf(2.0) * delta * ar.d3alphar_ddelta_dtau2);
                let drho_dt = r
                    * (1.0
                        + 2.0 * delta * ar.dalphar_ddelta
                        + delta.dpowf(2.0) * ar.d2alphar_ddelta2
                        - 2.0 * delta * tau * ar.d2alphar_ddelta_dtau
                        - tau * delta.dpowf(2.0) * ar.d3alphar_ddelta2_dtau);
                (dt2, drho_dt, drho2)
            }
            Param::Hmass | Param::Hmolar => {
                let d3a0 = self.a0(3, 0)?;
                let d2a0 = self.a0(2, 0)?;
                let mut drho2 = r
                    * t
                    * (delta / rho).dpowf(2.0)
                    * (tau * ar.d3alphar_ddelta2_dtau
                        + 2.0 * ar.d2alphar_ddelta2
                        + delta * ar.d3alphar_ddelta3);
                let mut dt2 = r / t
                    * tau.dpowf(2.0)
                    * (tau * (d3a0 + ar.d3alphar_dtau3)
                        + 2.0 * (d2a0 + ar.d2alphar_dtau2)
                        + delta * ar.d3alphar_ddelta_dtau2);
                let mut drho_dt = r / rho
                    * delta
                    * (delta * ar.d2alphar_ddelta2 - tau.dpowf(2.0) * ar.d3alphar_ddelta_dtau2
                        + ar.dalphar_ddelta
                        - tau * delta * ar.d3alphar_ddelta2_dtau
                        - tau * ar.d2alphar_ddelta_dtau);
                if index == Param::Hmass {
                    drho2 /= mm;
                    drho_dt /= mm;
                    dt2 /= mm;
                }
                (dt2, drho_dt, drho2)
            }
            Param::Smass | Param::Smolar => {
                let d3a0 = self.a0(3, 0)?;
                let d2a0 = self.a0(2, 0)?;
                let mut drho2 = r / rho.dpowf(2.0)
                    * (1.0 - delta.dpowf(2.0) * ar.d2alphar_ddelta2
                        + tau * delta.dpowf(2.0) * ar.d3alphar_ddelta2_dtau);
                let mut dt2 = r
                    * (tau / t).dpowf(2.0)
                    * (tau * (d3a0 + ar.d3alphar_dtau3) + 3.0 * (d2a0 + ar.d2alphar_dtau2));
                let mut drho_dt =
                    r / (t * rho) * (-tau.dpowf(2.0) * delta * ar.d3alphar_ddelta_dtau2);
                if index == Param::Smass {
                    drho2 /= mm;
                    drho_dt /= mm;
                    dt2 /= mm;
                }
                (dt2, drho_dt, drho2)
            }
            Param::Umass | Param::Umolar => {
                let d3a0 = self.a0(3, 0)?;
                let d2a0 = self.a0(2, 0)?;
                let mut drho2 = r * t * tau * (delta / rho).dpowf(2.0) * ar.d3alphar_ddelta2_dtau;
                let mut dt2 = r / t
                    * tau.dpowf(2.0)
                    * (tau * (d3a0 + ar.d3alphar_dtau3) + 2.0 * (d2a0 + ar.d2alphar_dtau2));
                let mut drho_dt = r / rho * (-tau.dpowf(2.0) * delta * ar.d3alphar_ddelta_dtau2);
                if index == Param::Umass {
                    drho2 /= mm;
                    drho_dt /= mm;
                    dt2 /= mm;
                }
                (dt2, drho_dt, drho2)
            }
            other => {
                return Err(value_err!(
                    "input to get_dT_drho_second_derivatives[{}] is invalid",
                    other.short()
                ));
            }
        })
    }

    pub fn first_partial_deriv(&mut self, of: Param, wrt: Param, constant: Param) -> Result<f64> {
        let (dof_dt, dof_drho) = self.get_dt_drho(of)?;
        let (dwrt_dt, dwrt_drho) = self.get_dt_drho(wrt)?;
        let (dc_dt, dc_drho) = self.get_dt_drho(constant)?;
        Ok((dof_dt * dc_drho - dof_drho * dc_dt) / (dwrt_dt * dc_drho - dwrt_drho * dc_dt))
    }

    pub fn second_partial_deriv(
        &mut self,
        of1: Param,
        wrt1: Param,
        c1: Param,
        wrt2: Param,
        c2: Param,
    ) -> Result<f64> {
        let (dof1_dt, dof1_drho) = self.get_dt_drho(of1)?;
        let (dwrt1_dt, dwrt1_drho) = self.get_dt_drho(wrt1)?;
        let (dc1_dt, dc1_drho) = self.get_dt_drho(c1)?;
        let (d2of1_dt2, d2of1_drhodt, d2of1_drho2) = self.get_dt_drho_second(of1)?;
        let (d2wrt1_dt2, d2wrt1_drhodt, d2wrt1_drho2) = self.get_dt_drho_second(wrt1)?;
        let (d2c1_dt2, d2c1_drhodt, d2c1_drho2) = self.get_dt_drho_second(c1)?;
        let (dwrt2_dt, dwrt2_drho) = self.get_dt_drho(wrt2)?;
        let (dc2_dt, dc2_drho) = self.get_dt_drho(c2)?;
        let n = dof1_dt * dc1_drho - dof1_drho * dc1_dt;
        let d = dwrt1_dt * dc1_drho - dwrt1_drho * dc1_dt;
        let dn_drho = dof1_dt * d2c1_drho2 + d2of1_drhodt * dc1_drho
            - dof1_drho * d2c1_drhodt
            - d2of1_drho2 * dc1_dt;
        let dd_drho = dwrt1_dt * d2c1_drho2 + d2wrt1_drhodt * dc1_drho
            - dwrt1_drho * d2c1_drhodt
            - d2wrt1_drho2 * dc1_dt;
        let dn_dt = dof1_dt * d2c1_drhodt + d2of1_dt2 * dc1_drho
            - dof1_drho * d2c1_dt2
            - d2of1_drhodt * dc1_dt;
        let dd_dt = dwrt1_dt * d2c1_drhodt + d2wrt1_dt2 * dc1_drho
            - dwrt1_drho * d2c1_dt2
            - d2wrt1_drhodt * dc1_dt;
        let dderiv1_drho = (d * dn_drho - n * dd_drho) / d.dpowf(2.0);
        let dderiv1_dt = (d * dn_dt - n * dd_dt) / d.dpowf(2.0);
        Ok((dderiv1_dt * dc2_drho - dderiv1_drho * dc2_dt)
            / (dwrt2_dt * dc2_drho - dwrt2_drho * dc2_dt))
    }

    // ------------------------------------------------------------------
    // Density solver for given (T, p)
    // ------------------------------------------------------------------

    /// `solver_rho_Tp_SRK`.
    pub fn solver_rho_tp_srk(&self, t: f64, p: f64, phase: Phase) -> Result<f64> {
        let r_u = self.r();
        let e = &self.fluid.eos;
        let (tci, pci, w) = (e.reduce.t, e.reduce.p, e.acentric);
        let m_i = 0.480 + 1.574 * w - 0.176 * w.dpowf(2.0);
        let b = 1.0 * (0.08664 * r_u * tci / pci) + 0.0;
        let a_i = 0.42747 * (r_u * tci).dpowf(2.0) / pci
            * (1.0 + m_i * (1.0 - (t / tci).sqrt())).dpowf(2.0);
        let a = 1.0 * 1.0 * (a_i * a_i).sqrt() * (1.0 - 0.0) + 0.0;
        let aa = a * p / (r_u * t).dpowf(2.0);
        let bb = b * p / (r_u * t);
        let (n, z0, z1, z2) = solve_cubic(1.0, -1.0, aa - bb - bb * bb, -aa * bb);
        if n == 1 {
            return Ok(p / (z0 * r_u * t));
        }
        let r0 = p / (z0 * r_u * t);
        let r1 = p / (z1 * r_u * t);
        let r2 = p / (z2 * r_u * t);
        if r0 > 0.0 && r1 <= 0.0 && r2 <= 0.0 {
            return Ok(r0);
        }
        if r0 <= 0.0 && r1 > 0.0 && r2 <= 0.0 {
            return Ok(r1);
        }
        if r0 <= 0.0 && r1 <= 0.0 && r2 > 0.0 {
            return Ok(r2);
        }
        match phase {
            Phase::Liquid | Phase::SupercriticalLiquid => Ok(r0.max(r1).max(r2)),
            Phase::Gas | Phase::SupercriticalGas | Phase::Supercritical => Ok(r0.min(r1).min(r2)),
            _ => Err(value_err!("Bad phase to solver_rho_Tp_SRK")),
        }
    }

    /// `solver_rho_Tp`.
    pub fn solver_rho_tp(&mut self, t: f64, p: f64, mut rho_guess: f64) -> Result<f64> {
        let phase = self.imposed.unwrap_or(self.phase);
        let rhor = self.rhor();
        if rho_guess < 0.0 {
            rho_guess = self.solver_rho_tp_srk(t, p, phase)?;
            if matches!(
                phase,
                Phase::Gas | Phase::SupercriticalGas | Phase::Supercritical
            ) {
                if rho_guess < 0.0 || !valid(rho_guess) {
                    rho_guess = p / (self.r() * t);
                }
            } else if phase == Phase::Liquid {
                let anc = self.fluid.anc.rho_l.evaluate(t)?;
                let first = (|| -> Result<f64> {
                    let rho = halley(&mut TpResid::new(self, t, p), anc, 1e-8, 100, 1e-12, 1.0)?;
                    if !valid(rho)
                        || self.first_partial_deriv(Param::P, Param::Dmolar, Param::T)? < 0.0
                        || self.second_partial_deriv(
                            Param::P,
                            Param::Dmolar,
                            Param::T,
                            Param::Dmolar,
                            Param::T,
                        )? < 0.0
                    {
                        return Err(value_err!("Liquid density is invalid"));
                    }
                    Ok(rho)
                })();
                return match first {
                    Ok(r) => Ok(r),
                    Err(_) => {
                        let rho = brent(
                            &mut TpResid::new(self, t, p),
                            anc * 0.9,
                            anc * 1.3,
                            DBL_EPSILON,
                            1e-8,
                            100,
                        )?;
                        if !valid(rho) {
                            return Err(value_err!(""));
                        }
                        Ok(rho)
                    }
                };
            } else if phase == Phase::SupercriticalLiquid {
                let anc = self.fluid.anc.rho_l.evaluate(t)?;
                let anc_tt = self.fluid.anc.rho_l.evaluate(self.fluid.eos.ttriple)?;
                let rhoc = self.fluid.rhomolar_critical();
                let r1 = brent(
                    &mut TpResid::new(self, t, p),
                    anc * 0.99,
                    rhoc * 4.0,
                    DBL_EPSILON,
                    1e-8,
                    100,
                );
                return match r1 {
                    Ok(rho) if valid(rho) => Ok(rho),
                    _ => {
                        let rho = brent(
                            &mut TpResid::new(self, t, p),
                            anc * 0.99,
                            anc_tt * 1.1,
                            DBL_EPSILON,
                            1e-8,
                            100,
                        )?;
                        if !valid(rho) {
                            return Err(value_err!(""));
                        }
                        Ok(rho)
                    }
                };
            }
        }
        let attempt = (|| -> Result<f64> {
            let rho = householder4(&mut TpResid::new(self, t, p), rho_guess, 1e-8, 20)?;
            if !valid(rho) || rho < 0.0 {
                return Err(value_err!(""));
            }
            if phase == Phase::Liquid {
                let dpdrho = self.first_partial_deriv(Param::P, Param::Dmolar, Param::T)?;
                let d2 = self.second_partial_deriv(
                    Param::P,
                    Param::Dmolar,
                    Param::T,
                    Param::Dmolar,
                    Param::T,
                )?;
                if dpdrho < 0.0 || d2 < 0.0 {
                    return householder4(&mut TpResid::new(self, t, p), 3.0 * rhor, 1e-8, 100);
                }
            } else if phase == Phase::Gas {
                let dpdrho = self.first_partial_deriv(Param::P, Param::Dmolar, Param::T)?;
                let d2 = self.second_partial_deriv(
                    Param::P,
                    Param::Dmolar,
                    Param::T,
                    Param::Dmolar,
                    Param::T,
                )?;
                if dpdrho < 0.0 || d2 > 0.0 {
                    return householder4(&mut TpResid::new(self, t, p), 1e-6, 1e-8, 100);
                }
            }
            Ok(rho)
        })();
        match attempt {
            Ok(r) => Ok(r),
            Err(e) => {
                if matches!(phase, Phase::Supercritical | Phase::SupercriticalGas) {
                    return brent(
                        &mut TpResid::new(self, t, p),
                        1e-10,
                        3.0 * rhor,
                        DBL_EPSILON,
                        1e-8,
                        100,
                    );
                } else if t > self.fluid.t_critical() {
                    return match brent(
                        &mut TpResid::new(self, t, p),
                        1e-10,
                        5.0 * rhor,
                        DBL_EPSILON,
                        1e-8,
                        100,
                    ) {
                        Ok(r) => Ok(r),
                        Err(_) => {
                            householder4(&mut TpResid::new(self, t, p), 3.0 * rhor, 1e-8, 100)
                        }
                    };
                }
                Err(value_err!(
                    "solver_rho_Tp was unable to find a solution for T={t:>10}, p={p:>10}, with guess value {rho_guess:>10} with error: {e}"
                ))
            }
        }
    }
}

/// `SolverTPResid`: (p_EOS(rho, T) − p)/p.
pub(crate) struct TpResid<'a> {
    pub core: &'a mut Core,
    t: f64,
    p: f64,
    delta: f64,
    rhor: f64,
    r_u: f64,
}

impl<'a> TpResid<'a> {
    pub fn new(core: &'a mut Core, t: f64, p: f64) -> Self {
        let rhor = core.rhor();
        let r_u = core.r();
        TpResid {
            core,
            t,
            p,
            delta: HUGE,
            rhor,
            r_u,
        }
    }
}

impl Resid1D for TpResid<'_> {
    fn call(&mut self, rhomolar: f64) -> Result<f64> {
        self.delta = rhomolar / self.rhor;
        self.core.update_dmolar_t_direct(rhomolar, self.t)?;
        Ok((self.core.p - self.p) / self.p)
    }
    fn deriv(&mut self, _x: f64) -> Result<f64> {
        let (t, d) = (self.t, self.delta);
        let ar = *self.core.ar();
        Ok(
            self.r_u * t * (1.0 + 2.0 * d * ar.dalphar_ddelta + pow2(d) * ar.d2alphar_ddelta2)
                / self.p,
        )
    }
    fn second_deriv(&mut self, _x: f64) -> Result<f64> {
        let (t, d) = (self.t, self.delta);
        let ar = *self.core.ar();
        Ok(self.r_u * t / self.rhor
            * (2.0 * ar.dalphar_ddelta
                + 4.0 * d * ar.d2alphar_ddelta2
                + pow2(d) * ar.d3alphar_ddelta3)
            / self.p)
    }
    fn third_deriv(&mut self, _x: f64) -> Result<f64> {
        let (t, d) = (self.t, self.delta);
        let ar = *self.core.ar();
        Ok(self.r_u * t / pow2(self.rhor)
            * (6.0 * ar.d2alphar_ddelta2
                + 6.0 * d * ar.d3alphar_ddelta3
                + pow2(d) * ar.d4alphar_ddelta4)
            / self.p)
    }
}
