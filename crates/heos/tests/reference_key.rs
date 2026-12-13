//! Default-tier comparison of the key OpenFLUME fluids against the CoolProp
//! reference tables (see `common/mod.rs` for the acceptance rules).

mod common;

fn check(fluid: &str) {
    let rep = common::compare_fluid(fluid);
    common::print_report(&rep);
    assert!(
        rep.failures.is_empty(),
        "{fluid}: {} mismatches against CoolProp",
        rep.failures.len()
    );
}

macro_rules! key_fluid {
    ($($test:ident => $name:literal),* $(,)?) => {
        $(#[test] fn $test() { check($name); })*
        #[test]
        fn key_fluid_list_is_complete() {
            let names = [$($name),*];
            assert_eq!(names.as_slice(), common::KEY_FLUIDS);
        }
    };
}

key_fluid! {
    nitrogen => "Nitrogen",
    water => "Water",
    parahydrogen => "ParaHydrogen",
    hydrogen => "Hydrogen",
    nitrous_oxide => "NitrousOxide",
    carbon_dioxide => "CarbonDioxide",
    oxygen => "Oxygen",
    helium => "Helium",
    methane => "Methane",
    r21 => "R21",
    ammonia => "Ammonia",
    air => "Air",
}
