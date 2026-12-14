//! Near-critical flashes (0.99 ≤ p/pc ≤ 1.01, 0.99 ≤ T/Tc ≤ 1.01, off the
//! exact p = pc line) against native CoolProp 7.2.0
//! (`tools/typescript-reference/overlay/scripts/rust-port/heos-near-critical.py`
//! → `tests/reference_near_critical/<fluid>.json.gz`): PT on a 5 × 6 grid
//! of p/pc × T/Tc, HmassP round trips from every PT state, and HmassP inside
//! the dome at p/pc = 0.99, 0.999.  Same comparison code and tolerances as
//! the coolprop-wasm tables (`common/mod.rs`).  The reference is a native
//! build, not coolprop-wasm, and five commits behind the source the port
//! follows (see the generator's header).
//!
//! Finding (2026-12-14): CoolProp refuses 20 of the 919 rows and the port
//! refuses the same rows with the same messages, so they pass as "both
//! threw" and carry no numeric evidence.  Oxygen: HmassP round trip at
//! p/pc = 1.0001 from T/Tc = 1.001 ("2D Newton method was unable to find a
//! solution").  R21: PT at T/Tc = 0.999 for p/pc ≥ 0.999 ("p is not a valid
//! number") and six HmassP round trips.  Air (pseudo-pure): PT at p/pc = 0.99,
//! T/Tc = 0.999 ("Two-phase inputs not supported for pseudo-pure"), all six
//! HmassP round trips at p/pc = 1.0001, and the dome HmassP point at
//! quality 0.1 at p/pc = 0.99 and 0.999 ("2D Newton method …").  The
//! count is asserted so that a change in either side shows up.

mod common;

const FLUIDS: &[&str] = &[
    "Nitrogen",
    "Water",
    "ParaHydrogen",
    "Hydrogen",
    "NitrousOxide",
    "CarbonDioxide",
    "Oxygen",
    "Helium",
    "Methane",
    "R21",
    "Ammonia",
    "Air",
    "Argon",
    "n-Dodecane",
];

#[test]
fn near_critical_flashes_match_native_coolprop() {
    let dir =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/reference_near_critical");
    let mut summary = common::Summary::default();
    let mut failed = Vec::new();
    for fluid in FLUIDS {
        let rep = common::compare_doc(fluid, &common::load_from(&dir, fluid));
        common::print_report(&rep);
        summary.add(&rep);
        if !rep.failures.is_empty() {
            failed.push(format!("{fluid} ({})", rep.failures.len()));
        }
    }
    summary.print();
    assert_eq!(
        summary
            .uncompared
            .get(common::UNCOMPARED_UPDATE_BOTH_ERRORED),
        Some(&20),
        "rows refused by both CoolProp and the port (see the module docs)"
    );
    assert!(
        failed.is_empty(),
        "fluids with mismatches: {}",
        failed.join(", ")
    );
}
