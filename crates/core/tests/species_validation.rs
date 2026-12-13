//! Port of `src/core/__tests__/speciesValidation.test.ts`. All eight cases run
//! `validate_network` on small species configs and are `#[ignore]`d until the
//! `validate` port lands.

macro_rules! pending_validate {
    ($($name:ident => $what:literal),* $(,)?) => {$(
        #[test]
        #[ignore = "pending: validate port"]
        fn $name() {
            // TS: see the `it(...)` of the same title in speciesValidation.test.ts
            // — validate_network on the species config and assert on the issues
            // list ("passes" ⇒ no errors; "rejects …" ⇒ an error mentioning the
            // offending field).
            let _ = $what;
            unimplemented!("re-enable when `validate` lands");
        }
    )*};
}

pending_validate! {
    passes_with_valid_species_config_and_mass_fractions => "valid",
    rejects_species_with_real_fluid => "realFluid",
    rejects_species_with_incompressible => "incompressible",
    rejects_mismatched_array_lengths => "lengths",
    rejects_unknown_species_in_node_mass_fractions => "unknown species",
    rejects_mass_fractions_that_do_not_sum_to_1 => "sum",
    rejects_negative_mass_fraction => "negative",
    rejects_non_positive_molecular_weight => "molecular weight",
}
