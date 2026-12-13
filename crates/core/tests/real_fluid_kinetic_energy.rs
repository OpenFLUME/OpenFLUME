//! Port of `realFluidKineticEnergy.test.ts`: `settings.kineticEnergy` with the
//! `realFluid` model, unlocked by the coupled steady h-system.
//!
//! Every case is a whole-network solve (an adiabatic accelerating N₂ duct,
//! steady and transient) whose assertions read solver results; the only fluid
//! calls are the `RealFluid::new("Nitrogen")` enthalpy/density look-ups that
//! rebuild the stagnation enthalpy `h₀ = h + v²/2` from the solved node states
//! (`enthalpy_pt`, `density`), which are ported and covered by
//! `real_fluid.rs` / `real_fluid_golden.rs`.  The cases wait for the solver.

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
    validates_and_converges_through_the_coupled_h_system:
        "pending: validate + solver port" => "real-fluid kineticEnergy › validates and converges through the coupled h-system",
    transports_stagnation_enthalpy_and_cools_the_static_state:
        "pending: solver port" => "real-fluid kineticEnergy › transports stagnation enthalpy and cools the static state",
    transient_extended_system_also_transports_stagnation_enthalpy:
        "pending: validate + transient port" => "real-fluid kineticEnergy › transient extended system also transports stagnation enthalpy",
}
