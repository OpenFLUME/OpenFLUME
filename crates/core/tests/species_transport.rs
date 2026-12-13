//! Port of `src/core/__tests__/speciesTransport.test.ts` — species transport
//! (no reactions). All five cases solve networks (`solve_steady` /
//! `solve_transient`, `validate_network`, the `Orifice` component and the
//! ideal-gas mixture) and are `#[ignore]`d until those ports land.

#[test]
#[ignore = "pending: solver + components + fluids port"]
fn pure_mixing_junction_outlet_composition_is_flow_weighted_average_within_1e_6() {
    // TS: two orifice inlets (N2/O2 streams, Cd 0.6, A 1e-3, 2e5 Pa, dP 1e4,
    // 300 K) into a mixing node; outlet mass fractions equal the mdot-weighted
    // average within 1e-6.
    unimplemented!("re-enable when `solver` lands");
}

#[test]
#[ignore = "pending: solver + components + fluids port"]
fn transport_with_no_reaction_is_conservative_species_mass_flux_in_equals_out_within_1e_9_relative()
{
    unimplemented!("re-enable when `solver` lands");
}

#[test]
#[ignore = "pending: transient + solver port"]
fn transient_species_residence_time_step_change_inlet_gives_exponential_within_1_percent() {
    unimplemented!("re-enable when `transient` lands");
}

#[test]
#[ignore = "pending: solver + fluids port"]
fn mixture_density_responds_correctly_to_composition_change_n2_vs_he() {
    unimplemented!("re-enable when `solver` lands");
}

#[test]
#[ignore = "pending: solver + fluids port"]
fn mixing_junction_energy_balance_uses_mixture_cp_not_the_carriers() {
    unimplemented!("re-enable when `solver` lands");
}
