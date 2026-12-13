//! Port of `src/core/__tests__/validateReactions.test.ts`. All five cases run
//! `validate_network` on reacting configs and are `#[ignore]`d until the
//! `validate` port lands.

macro_rules! pending_validate {
    ($($name:ident),* $(,)?) => {$(
        #[test]
        #[ignore = "pending: validate port"]
        fn $name() {
            // TS: validateReactions.test.ts `it` of the same title —
            // validate_network on a species config with an Arrhenius reaction;
            // the valid case reports no errors, the others an error naming the
            // unknown species / negative stoichiometry / zero product
            // stoichiometry / negative pre-exponential factor A.
            unimplemented!("re-enable when `validate` lands");
        }
    )*};
}

pending_validate! {
    passes_for_a_valid_reacting_config,
    errors_on_unknown_species_in_reactants,
    errors_on_unknown_species_in_products,
    errors_on_negative_stoichiometry_in_reactants,
    errors_on_zero_stoichiometry_in_products,
    errors_on_negative_pre_exponential_factor_a,
}
