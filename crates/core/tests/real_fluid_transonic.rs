//! Port of `realFluidTransonic.test.ts`: CoolProp nitrogen through a choked
//! converging–diverging nozzle (steady coupled h-system, limited-upwind
//! momentum faces).
//!
//! All four cases solve the 18-station nozzle network (and compare with an
//! ideal-gas twin); the fluid-level calls they make — `speed_of_sound`,
//! `enthalpy_pt` at the solved node states for the Mach number and the
//! stagnation enthalpy — are covered by `real_fluid.rs` /
//! `real_fluid_golden.rs`.  The cases wait for the solver.

macro_rules! pending {
    ($($name:ident: $why:literal => $what:literal,)*) => {$(
        #[test]
        #[ignore = $why]
        fn $name() {
            unimplemented!($what);
        }
    )*};
}

pending! {
    validates_converges_and_matches_the_ideal_gas_twin_on_mass_flow:
        "pending: validate + solver port" => "real-fluid transonic › validates, converges, and matches the ideal-gas twin on mass flow",
    chokes_within_the_upwind_schemes_documented_margin_monotone_to_a_supersonic_exit:
        "pending: solver port" => "real-fluid transonic › chokes within the upwind scheme's documented margin, monotone to a supersonic exit",
    reaches_the_same_choked_root_from_a_flat_adversarial_seed:
        "pending: solver port" => "real-fluid transonic › reaches the same choked root from a flat adversarial seed",
    transports_stagnation_enthalpy_through_the_transonic_crossing:
        "pending: solver port" => "real-fluid transonic › transports stagnation enthalpy through the transonic crossing",
}
