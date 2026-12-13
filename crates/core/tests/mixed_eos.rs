//! Port of `mixedEos.test.ts` — an idealGas hot duct thermally coupled through
//! a solid wall to a realFluid (CoolProp Water) coolant loop.  Every case is a
//! whole-network solve over a real fluid.
//!
//! Fluid-level behaviour it relies on (per-node property dispatch through the
//! `FluidModel` trait, capabilities declaring the energy unknown) is covered
//! in `fluid_capabilities.rs`.

#[test]
#[ignore = "pending: validate port"]
fn validates_unlike_eos_classes_are_accepted_wall_only_coupling() {
    unimplemented!("mixedEos › validates");
}

#[test]
#[ignore = "pending: heos adapter + solver port"]
fn steady_segregated_solve_converges_with_per_node_property_dispatch() {
    unimplemented!("mixedEos › steady segregated");
}

#[test]
#[ignore = "pending: heos adapter + solver port"]
fn steady_coupled_h_system_kinetic_energy_carries_both_eos_classes() {
    unimplemented!("mixedEos › steady coupled h-system (KE)");
}

#[test]
#[ignore = "pending: heos adapter + transient port"]
fn transient_extended_system_marches_the_mixed_network_to_the_steady_state() {
    unimplemented!("mixedEos › transient");
}
