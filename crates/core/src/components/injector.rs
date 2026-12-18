//! Two-phase injector orifice for self-pressurizing propellants (N₂O, CO₂,
//! ethane, …).
//!
//! The non-homogeneous non-equilibrium (NHNE) model of Dyer et al.
//! ("Modeling Feed System Flow Physics for Self-Pressurizing Propellants",
//! AIAA 2007-5702, doi:10.2514/6.2007-5702), in the corrected form of
//! Solomon (PhD thesis, Utah State University, 2011) as written by Waxman
//! (PhD thesis, Stanford University, 2014, eq. 2.76):
//!
//! ```text
//! ṁ = C_d A [ κ/(1+κ) · G_SPI + 1/(1+κ) · G_HEM ]
//! G_SPI = √(2 ρ₁ (P₁ − P₂))
//! G_HEM = ρ₂ √(2 (h₁ − h₂))          (ρ₂, h₂ at (P₂, s₁))
//! κ     = √((P₁ − P₂) / (P_v − P₂))  (P_v = P_sat(T₁))
//! ```
//!
//! κ is the ratio of bubble-growth time to liquid residence time: κ → ∞
//! (P₂ → P_v) gives the single-phase incompressible (SPI) flow, κ → 0 the
//! homogeneous equilibrium (HEM) flow.  The downstream state comes from the
//! real-fluid (HEOS) isentrope through the inlet state.  For P₂ ≥ P_v no
//! vapor forms and the flow is SPI.
//!
//! The HEM and Dyer fluxes have a maximum below P_v.  Lower downstream
//! pressures give that maximum (critical flow), so the mass flow never falls
//! as the chamber pressure drops.  The SPI option has no critical flow.

use std::any::Any;

use super::isentrope::{Isentrope, golden_max};
use super::{BranchComponent, ComponentResult, DropContext};
use crate::fluids::{FluidModel, FluidModelExt, FluidResult};
use crate::schema::InjectorModel;

/// Upstream (inlet) state of an injector.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InjectorInlet {
    /// Pressure P₁ \[Pa\].
    pub p: f64,
    /// Specific enthalpy h₁ \[J/kg\].
    pub h: f64,
    /// Density ρ₁ [kg/m³] (the mixture density for a two-phase inlet).
    pub rho: f64,
    /// Temperature T₁ \[K\].
    pub t: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Injector {
    pub area: f64,
    pub cd: f64,
    pub model: InjectorModel,
}

impl Injector {
    pub fn new(area: f64, cd: f64, model: InjectorModel) -> Self {
        Self { area, cd, model }
    }

    /// SPI mass flux √(2 ρ₁ (P₁ − P₂)) \[kg/(m²·s)\]; 0 for P₂ ≥ P₁.
    pub fn spi_flux(inlet: &InjectorInlet, p2: f64) -> f64 {
        let dp = inlet.p - p2;
        if !(dp > 0.0) {
            return 0.0;
        }
        (2.0 * inlet.rho * dp).sqrt()
    }

    /// Mass flux \[kg/(m²·s)\] of the selected model, before C_d.
    pub fn mass_flux(
        &self,
        inlet: &InjectorInlet,
        p2: f64,
        fluid: &dyn FluidModel,
    ) -> FluidResult<f64> {
        if !(inlet.p > p2) {
            return Ok(0.0);
        }
        let p_low = Self::lowest_pressure(fluid, p2);
        match self.model {
            InjectorModel::Spi => Ok(Self::spi_flux(inlet, p2)),
            InjectorModel::Hem => {
                let ise = Isentrope::new(fluid, inlet.p, inlet.h)?;
                Ok(ise.critical(p_low)?.1)
            }
            InjectorModel::Dyer => {
                let Some(pv) = Self::vapor_pressure(inlet, fluid) else {
                    return Ok(Self::spi_flux(inlet, p2));
                };
                if p2 >= pv {
                    return Ok(Self::spi_flux(inlet, p2));
                }
                let ise = Isentrope::new(fluid, inlet.p, inlet.h)?;
                let top = if pv < inlet.p { pv } else { inlet.p };
                let (_, g) = golden_max(|p| dyer_flux(inlet, &ise, pv, p), p_low, top)?;
                Ok(g)
            }
        }
    }

    /// Mass flow \[kg/s\] from `inlet` into downstream pressure `p2`.
    pub fn mass_flow(
        &self,
        inlet: &InjectorInlet,
        p2: f64,
        fluid: &dyn FluidModel,
    ) -> FluidResult<f64> {
        Ok(self.cd * self.area * self.mass_flux(inlet, p2, fluid)?)
    }

    /// P_v = P_sat(T₁), or `None` above the critical temperature.
    fn vapor_pressure(inlet: &InjectorInlet, fluid: &dyn FluidModel) -> Option<f64> {
        if !(inlet.t < fluid.critical_temperature()) {
            return None;
        }
        fluid.saturation_pressure(inlet.t).ok()
    }

    /// The lower end of the critical-flow search: the downstream pressure,
    /// raised to the fluid's lowest valid pressure (the triple point for an
    /// EOS fluid).
    fn lowest_pressure(fluid: &dyn FluidModel, p2: f64) -> f64 {
        match fluid.limits() {
            Some(l) if p2 < l.pmin => l.pmin,
            _ => p2,
        }
    }
}

/// Dyer flux at downstream pressure `p` < P_v.
fn dyer_flux(inlet: &InjectorInlet, ise: &Isentrope<'_>, pv: f64, p: f64) -> FluidResult<f64> {
    let spi = Injector::spi_flux(inlet, p);
    if !(pv - p > 0.0) {
        return Ok(spi);
    }
    let kappa = ((inlet.p - p) / (pv - p)).sqrt();
    let hem = ise.mass_flux(p)?;
    Ok(kappa / (1.0 + kappa) * spi + hem / (1.0 + kappa))
}

impl BranchComponent for Injector {
    fn type_name(&self) -> &'static str {
        "injector"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    /// The momentum row is the mass-flow closure in the solver kernel; this
    /// value is never used.
    fn pressure_drop(
        &self,
        _mdot: f64,
        _rho: f64,
        _mu: f64,
        _ctx: &DropContext<'_>,
    ) -> ComponentResult<f64> {
        Ok(0.0)
    }

    fn area(&self) -> Option<f64> {
        Some(self.area)
    }
}
