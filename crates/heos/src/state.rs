//! The mutable thermodynamic state ([`HeosState`]), CoolProp's
//! `AbstractState` for one HEOS fluid.

use crate::core::{Core, Param, Phase};
use crate::error::{HeosError, Result, value_err};
use crate::fluid::Fluid;
use crate::numerics::DBL_EPSILON;
use std::sync::Arc;

/// Input pairs accepted by [`HeosState::update`] (CoolProp `input_pairs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InputPair {
    /// Pressure \[Pa\], temperature \[K\].
    PT,
    /// Mass density [kg/m³], temperature \[K\].
    DmassT,
    /// Molar density [mol/m³], temperature \[K\].
    DmolarT,
    /// Mass enthalpy [J/kg], pressure \[Pa\].
    HmassP,
    /// Molar enthalpy [J/mol], pressure \[Pa\].
    HmolarP,
    /// Pressure \[Pa\], mass entropy [J/kg/K].
    PSmass,
    /// Pressure \[Pa\], molar entropy [J/mol/K].
    PSmolar,
    /// Pressure \[Pa\], mass internal energy [J/kg].
    PUmass,
    /// Pressure \[Pa\], molar internal energy [J/mol].
    PUmolar,
    /// Mass density [kg/m³], mass internal energy [J/kg].
    DmassUmass,
    /// Molar density [mol/m³], molar internal energy [J/mol].
    DmolarUmolar,
    /// Pressure \[Pa\], vapor quality [-].
    PQ,
    /// Vapor quality [-], temperature \[K\].
    QT,
}

/// A thermodynamic state of one fluid, updated in place by a flash
/// calculation ([`HeosState::update`]) and queried through getters.
///
/// Like CoolProp's `AbstractState`, a state caches derived properties until
/// the next update; reuse one state per thread for repeated flashes (no heap
/// allocation on the hot paths).  `HeosState` is `Send` but not `Sync`.
#[derive(Debug, Clone)]
pub struct HeosState {
    pub(crate) core: Core,
    pub(crate) sat_l: Core,
    pub(crate) sat_v: Core,
    /// Iterate handed from the Akasaka solver to the 1-D fallback.
    pub(crate) akasaka_guess: Option<(f64, f64, f64)>,
}

impl HeosState {
    /// A fresh state for `fluid`.
    pub fn new(fluid: Arc<Fluid>) -> HeosState {
        let mut sat_l = Core::new(fluid.clone());
        sat_l.specify_phase(Phase::Liquid);
        let mut sat_v = Core::new(fluid.clone());
        sat_v.specify_phase(Phase::Gas);
        HeosState {
            core: Core::new(fluid),
            sat_l,
            sat_v,
            akasaka_guess: None,
        }
    }

    /// A fresh state for a fluid looked up by name or alias.
    pub fn by_name(name: &str) -> Result<HeosState> {
        Ok(HeosState::new(Fluid::by_name(name)?))
    }

    /// The fluid of this state.
    #[must_use]
    pub fn fluid(&self) -> &Arc<Fluid> {
        &self.core.fluid
    }

    /// Flash to the state given by an input pair (CoolProp `update`).
    pub fn update(&mut self, pair: InputPair, v1: f64, v2: f64) -> Result<()> {
        // pre_update: clear, then convert mass-based inputs to molar ones.
        self.core.clear();
        let mm = self.core.mm();
        use InputPair::*;
        let (pair, v1, v2) = match pair {
            DmassT => (DmolarT, v1 / mm, v2),
            HmassP => (HmolarP, v1 * mm, v2),
            PSmass => (PSmolar, v1, v2 * mm),
            PUmass => (PUmolar, v1, v2 * mm),
            DmassUmass => (DmolarUmolar, v1 / mm, v2 * mm),
            other => (other, v1, v2),
        };
        match pair {
            PT => {
                self.core.p = v1;
                self.core.t = v2;
                self.pt_flash()?;
            }
            DmolarT => {
                self.core.rhomolar = v1;
                self.core.t = v2;
                self.dhsu_t_flash(Param::Dmolar)?;
            }
            HmolarP => {
                self.core.c.hmolar = Some(v1);
                self.core.p = v2;
                self.hsu_p_flash(Param::Hmolar)?;
            }
            PSmolar => {
                self.core.p = v1;
                self.core.c.smolar = Some(v2);
                self.hsu_p_flash(Param::Smolar)?;
            }
            PUmolar => {
                self.core.p = v1;
                self.core.c.umolar = Some(v2);
                self.hsu_p_flash(Param::Umolar)?;
            }
            DmolarUmolar => {
                self.core.rhomolar = v1;
                self.core.c.umolar = Some(v2);
                self.hsu_d_flash(Param::Umolar)?;
            }
            QT => {
                self.core.q = v1;
                self.core.t = v2;
                if !(0.0..=1.0).contains(&self.core.q) {
                    return Err(HeosError::OutOfRange(
                        "Input vapor quality [Q] must be between 0 and 1".into(),
                    ));
                }
                self.qt_flash()?;
            }
            PQ => {
                self.core.p = v1;
                self.core.q = v2;
                if !(0.0..=1.0).contains(&self.core.q) {
                    return Err(HeosError::OutOfRange(
                        "Input vapor quality [Q] must be between 0 and 1".into(),
                    ));
                }
                self.pq_flash()?;
            }
            DmassT | HmassP | PSmass | PUmass | DmassUmass => unreachable!(),
        }
        self.core.post_update(true)
    }

    // ------------------------------------------------------------------
    // Basic getters
    // ------------------------------------------------------------------

    /// Temperature \[K\].
    #[must_use]
    pub fn t(&self) -> f64 {
        self.core.t
    }
    /// Pressure \[Pa\].
    #[must_use]
    pub fn p(&self) -> f64 {
        self.core.p
    }
    /// Vapor quality [-] (CoolProp's flag values such as -1 or ±1000
    /// outside the dome).
    #[must_use]
    pub fn q(&self) -> f64 {
        self.core.q
    }
    /// Phase flag.
    #[must_use]
    pub fn phase(&self) -> Phase {
        self.core.phase
    }
    /// Molar density [mol/m³].
    #[must_use]
    pub fn rhomolar(&self) -> f64 {
        self.core.rhomolar
    }
    /// Mass density [kg/m³].
    #[must_use]
    pub fn rhomass(&self) -> f64 {
        self.core.rhomolar * self.core.mm()
    }
    /// Molar mass [kg/mol].
    #[must_use]
    pub fn molar_mass(&self) -> f64 {
        self.core.mm()
    }
    /// Molar gas constant [J/mol/K].
    #[must_use]
    pub fn gas_constant(&self) -> f64 {
        self.core.r()
    }
    /// τ = Tr/T.
    #[must_use]
    pub fn tau(&self) -> f64 {
        self.core.tau
    }
    /// δ = ρ/ρr.
    #[must_use]
    pub fn delta(&self) -> f64 {
        self.core.delta
    }

    fn is_two_phase(&self) -> bool {
        self.core.phase == Phase::TwoPhase
    }

    fn two_phase_mix(&mut self, f: fn(&mut Core) -> Result<f64>) -> Result<f64> {
        let q = self.core.q;
        if q.abs() < DBL_EPSILON {
            f(&mut self.sat_l)
        } else if (q - 1.0).abs() < DBL_EPSILON {
            f(&mut self.sat_v)
        } else {
            Ok(q * f(&mut self.sat_v)? + (1.0 - q) * f(&mut self.sat_l)?)
        }
    }

    /// Molar enthalpy [J/mol].
    pub fn hmolar(&mut self) -> Result<f64> {
        if let Some(h) = self.core.c.hmolar {
            return Ok(h);
        }
        if self.is_two_phase() {
            let h = self.two_phase_mix(Core::hmolar_homog)?;
            self.core.c.hmolar = Some(h);
            Ok(h)
        } else if self.core.phase.is_homogeneous() {
            self.core.hmolar_homog()
        } else {
            Err(value_err!("phase is invalid in calc_hmolar"))
        }
    }
    /// Mass enthalpy [J/kg].
    pub fn hmass(&mut self) -> Result<f64> {
        Ok(self.hmolar()? / self.core.mm())
    }
    /// Molar entropy [J/mol/K].
    pub fn smolar(&mut self) -> Result<f64> {
        if let Some(s) = self.core.c.smolar {
            return Ok(s);
        }
        if self.is_two_phase() {
            let s = self.two_phase_mix(Core::smolar_homog)?;
            self.core.c.smolar = Some(s);
            Ok(s)
        } else if self.core.phase.is_homogeneous() {
            self.core.smolar_homog()
        } else {
            Err(value_err!("phase is invalid in calc_smolar"))
        }
    }
    /// Mass entropy [J/kg/K].
    pub fn smass(&mut self) -> Result<f64> {
        Ok(self.smolar()? / self.core.mm())
    }
    /// Molar internal energy [J/mol].
    pub fn umolar(&mut self) -> Result<f64> {
        if let Some(u) = self.core.c.umolar {
            return Ok(u);
        }
        if self.is_two_phase() {
            let u = self.two_phase_mix(Core::umolar_homog)?;
            self.core.c.umolar = Some(u);
            Ok(u)
        } else if self.core.phase.is_homogeneous() {
            self.core.umolar_homog()
        } else {
            Err(value_err!("phase is invalid in calc_umolar"))
        }
    }
    /// Mass internal energy [J/kg].
    pub fn umass(&mut self) -> Result<f64> {
        Ok(self.umolar()? / self.core.mm())
    }
    /// Molar Gibbs energy [J/mol].
    pub fn gibbsmolar(&mut self) -> Result<f64> {
        if let Some(g) = self.core.c.gibbsmolar {
            return Ok(g);
        }
        if self.is_two_phase() {
            let q = self.core.q;
            let g =
                q * self.sat_v.gibbsmolar_homog()? + (1.0 - q) * self.sat_l.gibbsmolar_homog()?;
            self.core.c.gibbsmolar = Some(g);
            Ok(g)
        } else if self.core.phase.is_homogeneous() {
            self.core.gibbsmolar_homog()
        } else {
            Err(value_err!("phase is invalid in calc_gibbsmolar"))
        }
    }
    /// Molar isobaric heat capacity [J/mol/K] (evaluated at the bulk T and
    /// density, also inside the dome, as CoolProp does).
    pub fn cpmolar(&mut self) -> Result<f64> {
        self.core.cpmolar()
    }
    /// Mass isobaric heat capacity [J/kg/K].
    pub fn cpmass(&mut self) -> Result<f64> {
        Ok(self.core.cpmolar()? / self.core.mm())
    }
    /// Molar isochoric heat capacity [J/mol/K].
    pub fn cvmolar(&mut self) -> Result<f64> {
        self.core.cvmolar()
    }
    /// Mass isochoric heat capacity [J/kg/K].
    pub fn cvmass(&mut self) -> Result<f64> {
        Ok(self.core.cvmolar()? / self.core.mm())
    }
    /// Ideal-gas mass isobaric heat capacity [J/kg/K].
    pub fn cp0mass(&mut self) -> Result<f64> {
        Ok(self.core.cp0molar()? / self.core.mm())
    }
    /// Speed of sound [m/s]; an error inside the two-phase dome.
    pub fn speed_sound(&mut self) -> Result<f64> {
        if let Some(w) = self.core.c.speed_sound {
            return Ok(w);
        }
        if self.is_two_phase() {
            let q = self.core.q;
            if q.abs() < DBL_EPSILON {
                self.sat_l.speed_sound_homog()
            } else if (q - 1.0).abs() < DBL_EPSILON {
                self.sat_v.speed_sound_homog()
            } else {
                Err(value_err!(
                    "Speed of sound is not defined for two-phase states because it depends on the distribution of phases."
                ))
            }
        } else if self.core.phase.is_homogeneous() {
            self.core.speed_sound_homog()
        } else {
            Err(value_err!("phase is invalid in calc_speed_sound"))
        }
    }
    /// Dynamic viscosity [Pa·s].
    pub fn viscosity(&mut self) -> Result<f64> {
        if let Some(v) = self.core.c.viscosity {
            return Ok(v);
        }
        let v = self.core.calc_viscosity()?;
        self.core.c.viscosity = Some(v);
        Ok(v)
    }
    /// Thermal conductivity [W/m/K].
    pub fn conductivity(&mut self) -> Result<f64> {
        if let Some(v) = self.core.c.conductivity {
            return Ok(v);
        }
        let v = self.core.calc_conductivity()?;
        self.core.c.conductivity = Some(v);
        Ok(v)
    }
    /// Surface tension [N/m]; only defined for two-phase (and critical)
    /// states, e.g. after a PQ or QT update.
    pub fn surface_tension(&mut self) -> Result<f64> {
        if matches!(self.core.phase, Phase::TwoPhase | Phase::CriticalPoint) {
            self.core.fluid.surface_tension_at(self.core.t)
        } else {
            Err(value_err!(
                "surface tension is only defined within the two-phase region; Try PQ or QT inputs"
            ))
        }
    }

    /// First partial derivative ∂Of/∂Wrt at constant `constant`
    /// (CoolProp `first_partial_deriv`; evaluated from the bulk T and
    /// density, also inside the dome).
    pub fn first_partial_deriv(&mut self, of: Param, wrt: Param, constant: Param) -> Result<f64> {
        self.core.first_partial_deriv(of, wrt, constant)
    }

    /// Second partial derivative (CoolProp `second_partial_deriv`).
    pub fn second_partial_deriv(
        &mut self,
        of: Param,
        wrt1: Param,
        c1: Param,
        wrt2: Param,
        c2: Param,
    ) -> Result<f64> {
        self.core.second_partial_deriv(of, wrt1, c1, wrt2, c2)
    }

    /// Derivative of `of` along the saturation curve with respect to T or p
    /// (CoolProp `first_saturation_deriv`; valid after a PQ / QT update).
    pub fn first_saturation_deriv(&mut self, of: Param, wrt: Param) -> Result<f64> {
        let t = self.core.t;
        let dtdp_sat = t * (1.0 / self.sat_v.rhomolar - 1.0 / self.sat_l.rhomolar)
            / (self.sat_v.hmolar_homog()? - self.sat_l.hmolar_homog()?);
        match (of, wrt) {
            (Param::T, Param::P) => Ok(dtdp_sat),
            (Param::P, Param::T) => Ok(1.0 / dtdp_sat),
            (_, Param::T) => Ok(self.core.first_partial_deriv(of, Param::T, Param::P)?
                + self.core.first_partial_deriv(of, Param::P, Param::T)? / dtdp_sat),
            (_, Param::P) => Ok(self.core.first_partial_deriv(of, Param::P, Param::T)?
                + self.core.first_partial_deriv(of, Param::T, Param::P)? * dtdp_sat),
            _ => Err(value_err!(
                "Not possible to take first saturation derivative with respect to {}",
                wrt.short()
            )),
        }
    }

    /// Saturated-liquid density [mol/m³] of the last two-phase update.
    #[must_use]
    pub fn saturated_liquid_rhomolar(&self) -> f64 {
        self.sat_l.rhomolar
    }
    /// Saturated-vapor density [mol/m³] of the last two-phase update.
    #[must_use]
    pub fn saturated_vapor_rhomolar(&self) -> f64 {
        self.sat_v.rhomolar
    }

    /// Residual and ideal-gas Helmholtz-energy derivatives at the current
    /// state (for verification against CoolProp's low-level getters).
    pub fn helmholtz_derivatives(
        &mut self,
    ) -> (crate::HelmholtzDerivatives, crate::HelmholtzDerivatives) {
        let ar = *self.core.ar();
        (ar, self.core.a0_all())
    }

    /// Melting-line evaluation (CoolProp `melting_line`): temperature \[K\]
    /// at pressure `p`.
    pub fn melting_temperature(&self, p: f64) -> Result<f64> {
        match self.core.fluid.melting_line() {
            Some(m) => m.t_of_p(p),
            None => Err(value_err!("Melting line curve not set")),
        }
    }
    /// Melting pressure \[Pa\] at temperature `t`.
    pub fn melting_pressure(&self, t: f64) -> Result<f64> {
        match self.core.fluid.melting_line() {
            Some(m) => m.p_of_t(t),
            None => Err(value_err!("Melting line curve not set")),
        }
    }
}
