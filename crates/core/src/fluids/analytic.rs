//! The built-in analytic (non-EOS) fluid models.
//!
//!   [`IncompressibleLiquid`]  constant ρ, μ, cp.
//!   [`IdealGas`]              PV = ρRT with constant μ, cp.
//!   [`ExpandableLiquid`]      ρ varies linearly with T (thermal expansion),
//!                             else like [`IncompressibleLiquid`].

use std::any::Any;

use super::{
    ANALYTIC_FLUID_CAPABILITIES, FluidCapabilities, FluidError, FluidModel, FluidPhase,
    FluidResult, PHDerivatives, PHState,
};
use crate::dual::Dual;

fn no_saturation_curve(name: &str) -> FluidError {
    FluidError::unsupported(format!("{name} does not have a saturation curve"))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IncompressibleLiquid {
    pub rho: f64,
    pub mu: f64,
    cp: f64,
}

impl IncompressibleLiquid {
    pub fn new(rho: f64, mu: f64, cp: f64) -> Self {
        Self { rho, mu, cp }
    }

    /// `IncompressibleLiquid.WATER`.
    pub fn water() -> Self {
        Self::new(998.0, 1.0e-3, 4182.0)
    }
}

impl FluidModel for IncompressibleLiquid {
    fn capabilities(&self) -> FluidCapabilities {
        ANALYTIC_FLUID_CAPABILITIES
    }

    fn density(&self, _p: f64, _t: f64) -> FluidResult<f64> {
        Ok(self.rho)
    }

    fn viscosity(&self, _p: f64, _t: f64) -> FluidResult<f64> {
        Ok(self.mu)
    }

    fn cp(&self, _p: f64, _t: f64) -> FluidResult<f64> {
        Ok(self.cp)
    }

    fn cv(&self, _p: f64, _t: f64) -> FluidResult<f64> {
        Ok(self.cp)
    }

    fn enthalpy(&self, _p: f64, t: f64) -> FluidResult<f64> {
        Ok(self.cp * t)
    }

    fn internal_energy(&self, _p: f64, t: f64) -> FluidResult<f64> {
        Ok(self.cp * t)
    }

    fn temperature_from_enthalpy(&self, _p: f64, h: f64) -> FluidResult<f64> {
        Ok(h / self.cp)
    }

    fn temperature_from_internal_energy(&self, _p: f64, u: f64) -> FluidResult<f64> {
        Ok(u / self.cp)
    }

    fn supports_dual_pt(&self) -> bool {
        true
    }

    fn density_dual(&self, _p: Dual, _t: f64) -> FluidResult<Dual> {
        Ok(crate::dual::constant(self.rho))
    }

    fn viscosity_dual(&self, _p: Dual, _t: f64) -> FluidResult<Dual> {
        Ok(crate::dual::constant(self.mu))
    }

    fn saturation_temperature(&self, _p: f64) -> FluidResult<f64> {
        Err(no_saturation_curve("IncompressibleLiquid"))
    }

    fn h_sat_liquid(&self, _p: f64) -> FluidResult<f64> {
        Err(no_saturation_curve("IncompressibleLiquid"))
    }

    fn h_sat_vapor(&self, _p: f64) -> FluidResult<f64> {
        Err(no_saturation_curve("IncompressibleLiquid"))
    }

    fn rho_sat_liquid(&self, _p: f64) -> FluidResult<f64> {
        Ok(self.rho)
    }

    fn rho_sat_vapor(&self, _p: f64) -> FluidResult<f64> {
        Err(FluidError::unsupported(
            "IncompressibleLiquid does not have a vapor phase",
        ))
    }

    fn critical_pressure(&self) -> f64 {
        f64::INFINITY
    }

    fn critical_temperature(&self) -> f64 {
        f64::INFINITY
    }

    fn state_ph(&self, _p: f64, h: f64) -> FluidResult<PHState> {
        Ok(PHState {
            t: h / self.cp,
            rho: self.rho,
            quality: None,
            mu: self.mu,
            k: None,
            cp: None,
            phase: FluidPhase::Liquid,
        })
    }

    fn enthalpy_pt(&self, _p: f64, t: f64) -> FluidResult<f64> {
        Ok(self.cp * t)
    }

    fn enthalpy_pq(&self, _p: f64, _quality: f64) -> FluidResult<f64> {
        Err(FluidError::unsupported(
            "IncompressibleLiquid does not support quality-based enthalpy",
        ))
    }

    fn internal_energy_ph(&self, _p: f64, h: f64) -> FluidResult<f64> {
        Ok(h) // u = h for incompressible liquid (pv work negligible)
    }

    fn enthalpy_from_internal_energy(&self, _p: f64, u: f64) -> FluidResult<f64> {
        Ok(u)
    }

    fn supports_derivatives_ph(&self) -> bool {
        true
    }

    fn derivatives_ph(&self, _p: f64, _h: f64) -> FluidResult<PHDerivatives> {
        Ok(PHDerivatives {
            drho_dp_h: 0.0,
            drho_dh_p: 0.0,
            dt_dp_h: 0.0,
            dt_dh_p: 1.0 / self.cp,
            dcp_dp_h: Some(0.0),
            dcp_dh_p: Some(0.0),
            phase: FluidPhase::Liquid,
        })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IdealGas {
    /// Specific gas constant [J/(kg·K)].
    pub r: f64,
    pub gamma: f64,
    pub mu: f64,
    cp: f64,
}

impl IdealGas {
    pub fn new(r: f64, gamma: f64, mu: f64, cp: f64) -> Self {
        Self { r, gamma, mu, cp }
    }

    /// `IdealGas.AIR`.
    pub fn air() -> Self {
        Self::new(287.0, 1.4, 1.8e-5, 1005.0)
    }
}

impl FluidModel for IdealGas {
    fn capabilities(&self) -> FluidCapabilities {
        ANALYTIC_FLUID_CAPABILITIES
    }

    fn gas_constant(&self) -> Option<f64> {
        Some(self.r)
    }

    fn gamma(&self) -> Option<f64> {
        Some(self.gamma)
    }

    fn density(&self, p: f64, t: f64) -> FluidResult<f64> {
        Ok(p / (self.r * t))
    }

    fn viscosity(&self, _p: f64, _t: f64) -> FluidResult<f64> {
        Ok(self.mu)
    }

    fn cp(&self, _p: f64, _t: f64) -> FluidResult<f64> {
        Ok(self.cp)
    }

    fn cv(&self, _p: f64, _t: f64) -> FluidResult<f64> {
        Ok(self.cp - self.r)
    }

    fn enthalpy(&self, _p: f64, t: f64) -> FluidResult<f64> {
        Ok(self.cp * t)
    }

    fn internal_energy(&self, _p: f64, t: f64) -> FluidResult<f64> {
        Ok((self.cp - self.r) * t)
    }

    fn temperature_from_enthalpy(&self, _p: f64, h: f64) -> FluidResult<f64> {
        Ok(h / self.cp)
    }

    fn temperature_from_internal_energy(&self, _p: f64, u: f64) -> FluidResult<f64> {
        Ok(u / (self.cp - self.r))
    }

    fn supports_dual_pt(&self) -> bool {
        true
    }

    fn density_dual(&self, p: Dual, t: f64) -> FluidResult<Dual> {
        Ok(crate::dual::div(p, crate::dual::constant(self.r * t)))
    }

    fn viscosity_dual(&self, _p: Dual, _t: f64) -> FluidResult<Dual> {
        Ok(crate::dual::constant(self.mu))
    }

    fn saturation_temperature(&self, _p: f64) -> FluidResult<f64> {
        Err(no_saturation_curve("IdealGas"))
    }

    fn h_sat_liquid(&self, _p: f64) -> FluidResult<f64> {
        Err(no_saturation_curve("IdealGas"))
    }

    fn h_sat_vapor(&self, _p: f64) -> FluidResult<f64> {
        Err(no_saturation_curve("IdealGas"))
    }

    fn rho_sat_liquid(&self, _p: f64) -> FluidResult<f64> {
        Err(FluidError::unsupported(
            "IdealGas does not have a liquid phase",
        ))
    }

    fn rho_sat_vapor(&self, p: f64) -> FluidResult<f64> {
        // For an ideal gas, the "vapor" density is just the ideal gas density
        // at some reference T.  This is meaningless for saturation, but
        // return something consistent.
        self.density(p, 300.0) // arbitrary reference
    }

    fn critical_pressure(&self) -> f64 {
        f64::INFINITY
    }

    fn critical_temperature(&self) -> f64 {
        f64::INFINITY
    }

    fn state_ph(&self, p: f64, h: f64) -> FluidResult<PHState> {
        let t = h / self.cp;
        Ok(PHState {
            t,
            rho: self.density(p, t)?,
            quality: None,
            mu: self.mu,
            k: None,
            cp: None,
            phase: FluidPhase::Vapor,
        })
    }

    fn enthalpy_pt(&self, _p: f64, t: f64) -> FluidResult<f64> {
        Ok(self.cp * t)
    }

    fn enthalpy_pq(&self, _p: f64, _quality: f64) -> FluidResult<f64> {
        Err(FluidError::unsupported(
            "IdealGas does not support quality-based enthalpy",
        ))
    }

    fn internal_energy_ph(&self, p: f64, h: f64) -> FluidResult<f64> {
        let t = h / self.cp;
        self.internal_energy(p, t)
    }

    fn enthalpy_from_internal_energy(&self, p: f64, u: f64) -> FluidResult<f64> {
        let t = u / (self.cp - self.r);
        self.enthalpy(p, t)
    }

    fn supports_derivatives_ph(&self) -> bool {
        true
    }

    fn derivatives_ph(&self, p: f64, h: f64) -> FluidResult<PHDerivatives> {
        // T = h/cp, ρ = P/(R·T):
        //   ∂ρ/∂P|h = 1/(R·T)
        //   ∂ρ/∂h|P = −P/(R·T²)·(1/cp) = −ρ/(T·cp)
        let t = h / self.cp;
        let rho = p / (self.r * t);
        Ok(PHDerivatives {
            drho_dp_h: 1.0 / (self.r * t),
            drho_dh_p: -rho / (t * self.cp),
            dt_dp_h: 0.0,
            dt_dh_p: 1.0 / self.cp,
            dcp_dp_h: Some(0.0),
            dcp_dh_p: Some(0.0),
            phase: FluidPhase::Vapor,
        })
    }

    fn speed_of_sound(&self, _p: f64, t: f64) -> FluidResult<f64> {
        Ok((self.gamma * self.r * t).sqrt())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Thermal-expansion liquid: density varies linearly with temperature.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExpandableLiquid {
    pub rho0: f64,
    pub beta: f64,
    pub t0: f64,
    pub mu: f64,
    cp: f64,
}

impl ExpandableLiquid {
    pub fn new(rho0: f64, beta: f64, t0: f64, mu: f64, cp: f64) -> Self {
        Self {
            rho0,
            beta,
            t0,
            mu,
            cp,
        }
    }

    /// `ExpandableLiquid.WATER_EXPANDABLE`.
    pub fn water_expandable() -> Self {
        Self::new(998.0, 2.07e-4, 293.0, 1.0e-3, 4182.0)
    }

    fn rho_at(&self, t: f64) -> f64 {
        self.rho0 * (1.0 - self.beta * (t - self.t0))
    }
}

impl FluidModel for ExpandableLiquid {
    fn capabilities(&self) -> FluidCapabilities {
        ANALYTIC_FLUID_CAPABILITIES
    }

    fn density(&self, _p: f64, t: f64) -> FluidResult<f64> {
        Ok(self.rho_at(t))
    }

    fn viscosity(&self, _p: f64, _t: f64) -> FluidResult<f64> {
        Ok(self.mu)
    }

    fn cp(&self, _p: f64, _t: f64) -> FluidResult<f64> {
        Ok(self.cp)
    }

    fn cv(&self, _p: f64, _t: f64) -> FluidResult<f64> {
        Ok(self.cp)
    }

    fn enthalpy(&self, _p: f64, t: f64) -> FluidResult<f64> {
        Ok(self.cp * t)
    }

    fn internal_energy(&self, _p: f64, t: f64) -> FluidResult<f64> {
        Ok(self.cp * t)
    }

    fn temperature_from_enthalpy(&self, _p: f64, h: f64) -> FluidResult<f64> {
        Ok(h / self.cp)
    }

    fn temperature_from_internal_energy(&self, _p: f64, u: f64) -> FluidResult<f64> {
        Ok(u / self.cp)
    }

    fn supports_dual_pt(&self) -> bool {
        true
    }

    fn density_dual(&self, _p: Dual, t: f64) -> FluidResult<Dual> {
        // Density does not depend on P for ExpandableLiquid; only on T.  When
        // used in a P-column derivative, T is constant, so derivative is 0.
        Ok(crate::dual::constant(self.rho_at(t)))
    }

    fn viscosity_dual(&self, _p: Dual, _t: f64) -> FluidResult<Dual> {
        Ok(crate::dual::constant(self.mu))
    }

    fn saturation_temperature(&self, _p: f64) -> FluidResult<f64> {
        Err(no_saturation_curve("ExpandableLiquid"))
    }

    fn h_sat_liquid(&self, _p: f64) -> FluidResult<f64> {
        Err(no_saturation_curve("ExpandableLiquid"))
    }

    fn h_sat_vapor(&self, _p: f64) -> FluidResult<f64> {
        Err(no_saturation_curve("ExpandableLiquid"))
    }

    fn rho_sat_liquid(&self, _p: f64) -> FluidResult<f64> {
        Ok(self.rho0)
    }

    fn rho_sat_vapor(&self, _p: f64) -> FluidResult<f64> {
        Err(FluidError::unsupported(
            "ExpandableLiquid does not have a vapor phase",
        ))
    }

    fn critical_pressure(&self) -> f64 {
        f64::INFINITY
    }

    fn critical_temperature(&self) -> f64 {
        f64::INFINITY
    }

    fn state_ph(&self, _p: f64, h: f64) -> FluidResult<PHState> {
        let t = h / self.cp;
        Ok(PHState {
            t,
            rho: self.rho_at(t),
            quality: None,
            mu: self.mu,
            k: None,
            cp: None,
            phase: FluidPhase::Liquid,
        })
    }

    fn enthalpy_pt(&self, _p: f64, t: f64) -> FluidResult<f64> {
        Ok(self.cp * t)
    }

    fn enthalpy_pq(&self, _p: f64, _quality: f64) -> FluidResult<f64> {
        Err(FluidError::unsupported(
            "ExpandableLiquid does not support quality-based enthalpy",
        ))
    }

    fn internal_energy_ph(&self, _p: f64, h: f64) -> FluidResult<f64> {
        Ok(h)
    }

    fn enthalpy_from_internal_energy(&self, _p: f64, u: f64) -> FluidResult<f64> {
        Ok(u)
    }

    fn supports_derivatives_ph(&self) -> bool {
        true
    }

    fn derivatives_ph(&self, _p: f64, _h: f64) -> FluidResult<PHDerivatives> {
        // T = h/cp, ρ = ρ0·(1 − β·(T − T0)):  ∂ρ/∂h|P = −ρ0·β/cp.
        Ok(PHDerivatives {
            drho_dp_h: 0.0,
            drho_dh_p: (-self.rho0 * self.beta) / self.cp,
            dt_dp_h: 0.0,
            dt_dh_p: 1.0 / self.cp,
            dcp_dp_h: Some(0.0),
            dcp_dh_p: Some(0.0),
            phase: FluidPhase::Liquid,
        })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
