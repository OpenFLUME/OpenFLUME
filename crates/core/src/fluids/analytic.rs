//! The built-in analytic (non-EOS) fluid models.
//!
//!   [`IncompressibleLiquid`]  constant ρ, μ, cp.
//!   [`IdealGas`]              PV = ρRT with constant μ, cp.
//!   [`ExpandableLiquid`]      ρ varies linearly with T (thermal expansion),
//!                             else like [`IncompressibleLiquid`].

use std::any::Any;

use super::{
    ANALYTIC_FLUID_CAPABILITIES, FluidCapabilities, FluidError, FluidMetadata, FluidModel,
    FluidPhase, FluidResult, IdealGasConstants, PHDerivatives, PHState, PTState, PTStateDual,
    PropertyBackend, ReportingProperty, SatProperty,
};
use crate::dual::Dual;

fn no_saturation_curve(name: &str) -> FluidError {
    FluidError::unsupported(format!("{name} does not have a saturation curve"))
}

fn no_quality_enthalpy(name: &str) -> FluidError {
    FluidError::unsupported(format!("{name} does not support quality-based enthalpy"))
}

/// Metadata of an analytic closure: no substance name, no critical point.
fn analytic_metadata(ideal_gas: Option<IdealGasConstants>) -> FluidMetadata<'static> {
    FluidMetadata {
        name: None,
        backend: PropertyBackend::Analytic,
        critical_pressure: f64::INFINITY,
        critical_temperature: f64::INFINITY,
        ideal_gas,
    }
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
    fn metadata(&self) -> FluidMetadata<'_> {
        analytic_metadata(None)
    }

    fn capabilities(&self) -> FluidCapabilities {
        ANALYTIC_FLUID_CAPABILITIES
    }

    /// `h = cp T`: caloric, no flow work.
    fn enthalpy_includes_flow_work(&self) -> bool {
        false
    }

    fn state_pt(&self, _p: f64, t: f64) -> FluidResult<PTState> {
        Ok(PTState {
            rho: self.rho,
            h: self.cp * t,
            u: self.cp * t,
            cp: self.cp,
            cv: self.cp,
            mu: self.mu,
        })
    }

    fn state_pt_dual(&self, _p: Dual, _t: f64) -> FluidResult<PTStateDual> {
        Ok(PTStateDual {
            rho: crate::dual::constant(self.rho),
            mu: crate::dual::constant(self.mu),
        })
    }

    fn temperature_from_enthalpy(&self, _p: f64, h: f64) -> FluidResult<f64> {
        Ok(h / self.cp)
    }

    fn temperature_from_internal_energy(&self, _p: f64, u: f64) -> FluidResult<f64> {
        Ok(u / self.cp)
    }

    fn saturation(&self, _p: f64) -> FluidResult<super::SatProps> {
        Err(no_saturation_curve("IncompressibleLiquid"))
    }

    fn saturation_property(&self, _p: f64, prop: SatProperty) -> FluidResult<f64> {
        match prop {
            SatProperty::Rhof => Ok(self.rho),
            SatProperty::Rhog => Err(FluidError::unsupported(
                "IncompressibleLiquid does not have a vapor phase",
            )),
            _ => Err(no_saturation_curve("IncompressibleLiquid")),
        }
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

    fn enthalpy_pq(&self, _p: f64, _quality: f64) -> FluidResult<f64> {
        Err(no_quality_enthalpy("IncompressibleLiquid"))
    }

    fn internal_energy_ph(&self, _p: f64, h: f64) -> FluidResult<f64> {
        Ok(h) // u = h for incompressible liquid (pv work negligible)
    }

    fn enthalpy_from_internal_energy(&self, _p: f64, u: f64) -> FluidResult<f64> {
        Ok(u)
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

    fn density_at(&self, p: f64, t: f64) -> f64 {
        p / (self.r * t)
    }
}

impl FluidModel for IdealGas {
    fn metadata(&self) -> FluidMetadata<'_> {
        analytic_metadata(Some(IdealGasConstants {
            r: self.r,
            gamma: self.gamma,
        }))
    }

    fn capabilities(&self) -> FluidCapabilities {
        ANALYTIC_FLUID_CAPABILITIES
    }

    fn state_pt(&self, p: f64, t: f64) -> FluidResult<PTState> {
        Ok(PTState {
            rho: self.density_at(p, t),
            h: self.cp * t,
            u: (self.cp - self.r) * t,
            cp: self.cp,
            cv: self.cp - self.r,
            mu: self.mu,
        })
    }

    fn state_pt_dual(&self, p: Dual, t: f64) -> FluidResult<PTStateDual> {
        Ok(PTStateDual {
            rho: crate::dual::div(p, crate::dual::constant(self.r * t)),
            mu: crate::dual::constant(self.mu),
        })
    }

    fn reporting_pt(&self, _p: f64, t: f64, prop: ReportingProperty) -> FluidResult<f64> {
        match prop {
            ReportingProperty::SpeedOfSound => Ok((self.gamma * self.r * t).sqrt()),
            other => Err(other.unsupported()),
        }
    }

    fn temperature_from_enthalpy(&self, _p: f64, h: f64) -> FluidResult<f64> {
        Ok(h / self.cp)
    }

    fn temperature_from_internal_energy(&self, _p: f64, u: f64) -> FluidResult<f64> {
        Ok(u / (self.cp - self.r))
    }

    fn saturation(&self, _p: f64) -> FluidResult<super::SatProps> {
        Err(no_saturation_curve("IdealGas"))
    }

    fn saturation_property(&self, p: f64, prop: SatProperty) -> FluidResult<f64> {
        match prop {
            SatProperty::Rhof => Err(FluidError::unsupported(
                "IdealGas does not have a liquid phase",
            )),
            // For an ideal gas, the "vapor" density is just the ideal gas
            // density at some reference T.  This is meaningless for
            // saturation, but return something consistent.
            SatProperty::Rhog => Ok(self.density_at(p, 300.0)), // arbitrary reference
            _ => Err(no_saturation_curve("IdealGas")),
        }
    }

    fn state_ph(&self, p: f64, h: f64) -> FluidResult<PHState> {
        let t = h / self.cp;
        Ok(PHState {
            t,
            rho: self.density_at(p, t),
            quality: None,
            mu: self.mu,
            k: None,
            cp: None,
            phase: FluidPhase::Vapor,
        })
    }

    fn enthalpy_pq(&self, _p: f64, _quality: f64) -> FluidResult<f64> {
        Err(no_quality_enthalpy("IdealGas"))
    }

    fn internal_energy_ph(&self, _p: f64, h: f64) -> FluidResult<f64> {
        let t = h / self.cp;
        Ok((self.cp - self.r) * t)
    }

    fn enthalpy_from_internal_energy(&self, _p: f64, u: f64) -> FluidResult<f64> {
        let t = u / (self.cp - self.r);
        Ok(self.cp * t)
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
    fn metadata(&self) -> FluidMetadata<'_> {
        analytic_metadata(None)
    }

    fn capabilities(&self) -> FluidCapabilities {
        ANALYTIC_FLUID_CAPABILITIES
    }

    /// `h = cp T`: caloric, no flow work.
    fn enthalpy_includes_flow_work(&self) -> bool {
        false
    }

    fn state_pt(&self, _p: f64, t: f64) -> FluidResult<PTState> {
        Ok(PTState {
            rho: self.rho_at(t),
            h: self.cp * t,
            u: self.cp * t,
            cp: self.cp,
            cv: self.cp,
            mu: self.mu,
        })
    }

    fn state_pt_dual(&self, _p: Dual, t: f64) -> FluidResult<PTStateDual> {
        // Density does not depend on P for ExpandableLiquid; only on T.  When
        // used in a P-column derivative, T is constant, so derivative is 0.
        Ok(PTStateDual {
            rho: crate::dual::constant(self.rho_at(t)),
            mu: crate::dual::constant(self.mu),
        })
    }

    fn temperature_from_enthalpy(&self, _p: f64, h: f64) -> FluidResult<f64> {
        Ok(h / self.cp)
    }

    fn temperature_from_internal_energy(&self, _p: f64, u: f64) -> FluidResult<f64> {
        Ok(u / self.cp)
    }

    fn saturation(&self, _p: f64) -> FluidResult<super::SatProps> {
        Err(no_saturation_curve("ExpandableLiquid"))
    }

    fn saturation_property(&self, _p: f64, prop: SatProperty) -> FluidResult<f64> {
        match prop {
            SatProperty::Rhof => Ok(self.rho0),
            SatProperty::Rhog => Err(FluidError::unsupported(
                "ExpandableLiquid does not have a vapor phase",
            )),
            _ => Err(no_saturation_curve("ExpandableLiquid")),
        }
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

    fn enthalpy_pq(&self, _p: f64, _quality: f64) -> FluidResult<f64> {
        Err(no_quality_enthalpy("ExpandableLiquid"))
    }

    fn internal_energy_ph(&self, _p: f64, h: f64) -> FluidResult<f64> {
        Ok(h)
    }

    fn enthalpy_from_internal_energy(&self, _p: f64, u: f64) -> FluidResult<f64> {
        Ok(u)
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
