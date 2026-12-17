//! Scientific tier: every fluid with a reference table is compared against
//! CoolProp (see `common/mod.rs` for the acceptance rules).  Set
//! `HEOS_FLUID=<name>` to restrict the run to one fluid.

mod common;

#[test]
fn all_fluids_match_coolprop() {
    let only = std::env::var("HEOS_FLUID").ok();
    let mut failed = Vec::new();
    let mut summary = common::Summary::default();
    for fluid in common::reference_fluids() {
        if only.as_deref().is_some_and(|o| o != fluid) {
            continue;
        }
        let rep = common::compare_fluid(&fluid);
        common::print_report(&rep);
        summary.add(&rep);
        if !rep.failures.is_empty() {
            failed.push(format!("{fluid} ({})", rep.failures.len()));
        }
    }
    summary.print();
    assert!(
        failed.is_empty(),
        "fluids with mismatches: {}",
        failed.join(", ")
    );
}
