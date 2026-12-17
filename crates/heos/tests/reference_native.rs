//! Fluids on which coolprop-wasm hangs or aborts are verified against native
//! CoolProp spot checks (`tests/reference_native/`, see `common/mod.rs`).

mod common;

use openflume_heos::{Fluid, HeosError, HeosState, InputPair};

#[test]
fn methyl_oleate_matches_native_coolprop() {
    let rep = common::compare_native("MethylOleate");
    common::print_report(&rep);
    assert!(
        rep.failures.is_empty(),
        "MethylOleate: {} mismatches against native CoolProp",
        rep.failures.len()
    );
    assert!(
        rep.cells > 5_000,
        "table unexpectedly small: {} cells",
        rep.cells
    );
}

/// MethylOleate has no viscosity or conductivity model: every transport cell
/// of the native table is an error, and the port reports `NoModel`.
#[test]
fn methyl_oleate_has_no_transport_models() {
    let f = Fluid::by_name("MethylOleate").unwrap();
    assert!(!f.has_viscosity_model() && !f.has_conductivity_model());
    let mut s = HeosState::new(f);
    s.update(InputPair::PT, 1e5, 400.0).unwrap();
    assert!(matches!(s.viscosity(), Err(HeosError::NoModel(_))));
    assert!(matches!(s.conductivity(), Err(HeosError::NoModel(_))));
}
