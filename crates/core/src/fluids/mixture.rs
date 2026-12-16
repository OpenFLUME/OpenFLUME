//! Composition-dependent fluid models, used only when species are declared
//! (see `chemistry`).  They coexist with the single-substance
//! [`FluidModel`](super::FluidModel).

use indexmap::IndexMap;

use super::{FluidError, FluidResult};
use crate::constants::R_UNIVERSAL;
use crate::js_compat::js_max;

/// Mass fractions keyed by species name; species absent from the map count as
/// 0.
pub type MassFractions = IndexMap<String, f64>;

pub trait MixtureFluidModel {
    /// Mixture gas constant (J/kg/K) from mass fractions.
    fn r_mix(&self, y: &MassFractions) -> f64;
    /// Mixture molecular weight (kg/mol) from mass fractions.
    fn w_mix(&self, y: &MassFractions) -> f64;
    fn density_mix(&self, p: f64, t: f64, y: &MassFractions) -> f64;
    fn viscosity_mix(&self, p: f64, t: f64, y: &MassFractions) -> f64;
    fn cp_mix(&self, p: f64, t: f64, y: &MassFractions) -> f64;
    fn cv_mix(&self, p: f64, t: f64, y: &MassFractions) -> f64;
    /// Mixture specific enthalpy (J/kg) at (P,T,Y).
    fn enthalpy_mix(&self, p: f64, t: f64, y: &MassFractions) -> f64;
    /// Mixture specific internal energy (J/kg) at (P,T,Y).
    fn internal_energy_mix(&self, p: f64, t: f64, y: &MassFractions) -> f64;
    fn temperature_from_enthalpy_mix(&self, p: f64, h: f64, y: &MassFractions) -> f64;
    fn gamma_mix(&self, p: f64, t: f64, y: &MassFractions) -> f64;
}

/// Ideal-gas mixture built from per-species properties.
///
/// Mixture rules:
/// ```text
///   W_mix = 1 / Σ (Y_i / W_i)
///   R_mix = R_universal / W_mix
///   ρ     = P / (R_mix·T)
///   cp    = Σ Y_i·cp_i
///   h     = Σ Y_i·(cp_i·T + h_form_i)   [formation enthalpy absorbed into reference]
///   μ     = Σ Y_i·μ_i                   (mass-weighted, adequate for dilute/scaffolding)
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct IdealGasMixture {
    pub species_names: Vec<String>,
    /// kg/mol
    pub molecular_weights: Vec<f64>,
    /// J/kg/K
    pub cp: Vec<f64>,
    /// J/kg
    pub formation_enthalpy: Vec<f64>,
    /// Pa·s
    pub viscosity: Vec<f64>,
    /// J/mol/K
    pub r_universal: f64,
}

impl IdealGasMixture {
    /// Omitted `cp` defaults to 1005 J/kg/K per species, `formation_enthalpy`
    /// to 0, `viscosity` to 1.8e-5 Pa·s.
    pub fn new(
        names: &[&str],
        molecular_weights: &[f64],
        cp: Option<&[f64]>,
        formation_enthalpy: Option<&[f64]>,
        viscosity: Option<&[f64]>,
    ) -> FluidResult<Self> {
        if names.len() != molecular_weights.len() {
            return Err(FluidError::property(
                "names and molecularWeights must have the same length",
            ));
        }
        let n = names.len();
        // The property arrays come from the model file: a ragged one would
        // index out of bounds in every mixture property below.
        for (key, col) in [
            ("cp", cp),
            ("formationEnthalpy", formation_enthalpy),
            ("viscosity", viscosity),
        ] {
            if col.is_some_and(|c| c.len() != n) {
                return Err(FluidError::property(format!(
                    "{key} must have the same length as names"
                )));
            }
        }
        Ok(Self {
            species_names: names.iter().map(|s| (*s).to_string()).collect(),
            molecular_weights: molecular_weights.to_vec(),
            cp: cp.map_or_else(|| vec![1005.0; n], <[f64]>::to_vec),
            formation_enthalpy: formation_enthalpy.map_or_else(|| vec![0.0; n], <[f64]>::to_vec),
            viscosity: viscosity.map_or_else(|| vec![1.8e-5; n], <[f64]>::to_vec),
            r_universal: R_UNIVERSAL,
        })
    }

    fn array_from_y(&self, y: &MassFractions) -> Vec<f64> {
        self.species_names
            .iter()
            .map(|n| y.get(n).copied().unwrap_or(0.0))
            .collect()
    }
}

impl MixtureFluidModel for IdealGasMixture {
    fn w_mix(&self, y: &MassFractions) -> f64 {
        let y = self.array_from_y(y);
        let mut sum = 0.0;
        for i in 0..y.len() {
            sum += y[i] / self.molecular_weights[i];
        }
        1.0 / js_max(sum, 1e-30)
    }

    fn r_mix(&self, y: &MassFractions) -> f64 {
        self.r_universal / self.w_mix(y)
    }

    fn density_mix(&self, p: f64, t: f64, y: &MassFractions) -> f64 {
        p / (self.r_mix(y) * t)
    }

    fn viscosity_mix(&self, _p: f64, _t: f64, y: &MassFractions) -> f64 {
        let y = self.array_from_y(y);
        let mut mu = 0.0;
        for i in 0..y.len() {
            mu += y[i] * self.viscosity[i];
        }
        mu
    }

    fn cp_mix(&self, _p: f64, _t: f64, y: &MassFractions) -> f64 {
        let y = self.array_from_y(y);
        let mut c = 0.0;
        for i in 0..y.len() {
            c += y[i] * self.cp[i];
        }
        c
    }

    fn cv_mix(&self, p: f64, t: f64, y: &MassFractions) -> f64 {
        self.cp_mix(p, t, y) - self.r_mix(y)
    }

    fn enthalpy_mix(&self, _p: f64, t: f64, y: &MassFractions) -> f64 {
        let y = self.array_from_y(y);
        let mut h = 0.0;
        for i in 0..y.len() {
            h += y[i] * (self.cp[i] * t + self.formation_enthalpy[i]);
        }
        h
    }

    fn internal_energy_mix(&self, p: f64, t: f64, y: &MassFractions) -> f64 {
        self.enthalpy_mix(p, t, y) - self.r_mix(y) * t
    }

    fn temperature_from_enthalpy_mix(&self, _p: f64, h: f64, y: &MassFractions) -> f64 {
        let y = self.array_from_y(y);
        let mut cp_mix = 0.0;
        let mut h_form_mix = 0.0;
        for i in 0..y.len() {
            cp_mix += y[i] * self.cp[i];
            h_form_mix += y[i] * self.formation_enthalpy[i];
        }
        if cp_mix <= 0.0 {
            return 300.0;
        }
        (h - h_form_mix) / cp_mix
    }

    fn gamma_mix(&self, p: f64, t: f64, y: &MassFractions) -> f64 {
        let cp = self.cp_mix(p, t, y);
        let cv = self.cv_mix(p, t, y);
        if cv > 0.0 { cp / cv } else { 1.4 }
    }
}
