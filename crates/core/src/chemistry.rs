//! Minimal Arrhenius chemistry model for node-local stiff ODE integration.
//!
//! Reaction form:  `k = A · T^b · exp(-Ea / (R·T))`
//! Stoichiometry declared as reactants / products maps (species name → coefficient).
//! Optional per-reaction `heat_of_reaction` (J/kg of mixture) for energy coupling.

use crate::math::DetMath;
use indexmap::IndexMap;

use crate::constants::R_UNIVERSAL;
use crate::js_compat::{js_max, js_pow};

pub use crate::schema::ArrheniusReaction;

/// Species production rates ω_i [kg/m³/s] (in `speciesNames` order) and the
/// temperature source dT/dt [K/s] of [`compute_chemistry_rates`].
#[derive(Debug, Clone, PartialEq)]
pub struct ChemistryRates {
    pub omega: IndexMap<String, f64>,
    pub d_t_dt: f64,
}

/// Compute species production rates ω_i (kg/m³/s) and temperature source
/// for a minimal Arrhenius mechanism.
///
/// To keep units consistent with dy/dt = ω/ρ, we treat the rate law in
/// pseudo-molar units scaled by a reference molecular weight W_ref ≈ 0.03 kg/mol.
/// This is adequate for the scaffolding/demonstration scope.
///
/// `mixture_r` and `cp_mix` are in J/kg/K. A species missing from `y` counts as
/// zero. A reaction whose `heat_of_reaction` is set but whose first reactant is
/// not among `species_names` (or that has no reactant) yields a NaN `d_t_dt`,
/// exactly as the TypeScript `-undefined` does.
pub fn compute_chemistry_rates(
    y: &IndexMap<String, f64>,
    t: f64,
    p: f64,
    reactions: &[ArrheniusReaction],
    species_names: &[String],
    mixture_r: f64,
    cp_mix: f64,
    r_universal: f64,
) -> ChemistryRates {
    let mut omega: IndexMap<String, f64> = IndexMap::new();
    for sp in species_names {
        omega.insert(sp.clone(), 0.0);
    }

    let mut d_t_dt = 0.0;
    let rho = p / (mixture_r * t);

    for rxn in reactions {
        let k = rxn.a * js_pow(t, rxn.b) * (-rxn.ea / (r_universal * t)).dexp();

        let mut rate = k; // s⁻¹ for first-order in mass-fraction space
        for (sp, coeff) in &rxn.reactants {
            rate *= js_pow(y.get(sp).copied().unwrap_or(0.0), *coeff);
        }

        // Mass production rates (kg/m³/s): omega_i = nu_i · rate · rho
        for sp in species_names {
            let nu_react = rxn.reactants.get(sp).copied().unwrap_or(0.0);
            let nu_prod = rxn.products.get(sp).copied().unwrap_or(0.0);
            let nu = nu_prod - nu_react;
            if let Some(w) = omega.get_mut(sp) {
                *w += nu * rate * rho;
            }
        }

        if let Some(heat) = rxn.heat_of_reaction {
            let progress_rate = match rxn.reactants.keys().next().and_then(|s| omega.get(s)) {
                Some(w) => -w, // kg/m³/s consumed
                None => f64::NAN,
            };
            d_t_dt += (heat * progress_rate) / (rho * cp_mix);
        }
    }

    ChemistryRates { omega, d_t_dt }
}

/// [`compute_chemistry_rates`] with the CODATA universal gas constant.
pub fn compute_chemistry_rates_default(
    y: &IndexMap<String, f64>,
    t: f64,
    p: f64,
    reactions: &[ArrheniusReaction],
    species_names: &[String],
    mixture_r: f64,
    cp_mix: f64,
) -> ChemistryRates {
    compute_chemistry_rates(
        y,
        t,
        p,
        reactions,
        species_names,
        mixture_r,
        cp_mix,
        R_UNIVERSAL,
    )
}

/// Build an ODE RHS dy/dt = f(t, y) for the node-local chemistry sub-step.
/// State vector: `[Y_1, ..., Y_Ns, T]` (last element is temperature).
pub fn make_chemistry_rhs<'a>(
    p: f64,
    reactions: &'a [ArrheniusReaction],
    species_names: &'a [String],
    mixture_r: f64,
    cp_mix: f64,
) -> impl Fn(f64, &[f64]) -> Vec<f64> + 'a {
    move |_t: f64, y: &[f64]| {
        let ns = species_names.len();
        let mut mass_fractions: IndexMap<String, f64> = IndexMap::new();
        for (i, name) in species_names.iter().enumerate() {
            mass_fractions.insert(name.clone(), js_max(0.0, y[i]));
        }
        let t = y[ns];
        let rates = compute_chemistry_rates_default(
            &mass_fractions,
            t,
            p,
            reactions,
            species_names,
            mixture_r,
            cp_mix,
        );
        let rho = p / (mixture_r * t);
        let mut dy = vec![0.0; ns + 1];
        for (i, name) in species_names.iter().enumerate() {
            dy[i] = rates.omega[name] / rho;
        }
        dy[ns] = rates.d_t_dt;
        dy
    }
}
