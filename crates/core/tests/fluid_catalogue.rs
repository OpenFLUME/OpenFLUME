//! The static generated CoolProp HEOS catalogue and its query layer.
//! Backend-independent: no real-fluid model is ever constructed.

use openflume_core::fluids::{
    CURATED_REAL_FLUIDS, FLUID_CATALOGUE, FLUID_CATALOGUE_COUNT, SUPPORTED_REAL_FLUIDS, Transport,
    canonicalize_fluid_name, fluid_has_conductivity_model, fluid_has_viscosity_model,
    get_fluid_catalogue_entry, is_catalogue_fluid, is_curated_real_fluid,
};

mod generated_fluid_catalogue_shape {
    use super::*;

    #[test]
    fn contains_every_heos_fluid_of_the_shipped_build_124() {
        // Pinned to the generation source: get_global_param_string('fluids_list').
        assert_eq!(FLUID_CATALOGUE.len(), 124);
        assert_eq!(FLUID_CATALOGUE_COUNT, 124);
    }

    #[test]
    fn is_sorted_by_canonical_name_with_unique_entries() {
        let names: Vec<&str> = FLUID_CATALOGUE.iter().map(|e| e.name).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
        let mut dedup = names.clone();
        dedup.dedup();
        assert_eq!(dedup.len(), names.len());
    }

    #[test]
    fn every_entry_carries_cas_purity_flag_alias_list_and_transport_flags() {
        for entry in FLUID_CATALOGUE.iter() {
            assert!(!entry.cas.is_empty(), "{}", entry.name);
            assert!(matches!(
                entry.viscosity,
                Transport::Yes | Transport::No | Transport::Unknown
            ));
            assert!(matches!(
                entry.conductivity,
                Transport::Yes | Transport::No | Transport::Unknown
            ));
        }
    }

    #[test]
    fn contains_the_expected_landmark_fluids_and_excludes_incomp_only_names() {
        let has = |n: &str| FLUID_CATALOGUE.iter().any(|e| e.name == n);
        for landmark in [
            "Water",
            "Nitrogen",
            "R134a",
            "Air",
            "OrthoHydrogen",
            "HeavyWater",
        ] {
            assert!(has(landmark), "{landmark}");
        }
        // INCOMP backend fluids (e.g. the TD12 thermal oil) must NOT appear —
        // the catalogue is HEOS-only by design.
        assert!(!has("TD12"));
        assert!(!has("INCOMP::TD12"));
    }

    #[test]
    fn marks_the_pseudo_pure_mixtures_as_non_pure() {
        let mut pseudo: Vec<&str> = FLUID_CATALOGUE
            .iter()
            .filter(|e| !e.pure)
            .map(|e| e.name)
            .collect();
        pseudo.sort();
        assert_eq!(pseudo, ["Air", "R404A", "R407C", "R410A", "R507A", "SES36"]);
        assert_eq!(get_fluid_catalogue_entry("Air").unwrap().cas, "AIR.PPF");
    }

    #[test]
    fn flags_ortho_hydrogen_as_having_no_transport_models() {
        let e = get_fluid_catalogue_entry("OrthoHydrogen").unwrap();
        assert_eq!(e.viscosity, Transport::No);
        assert_eq!(e.conductivity, Transport::No);
        assert!(!fluid_has_viscosity_model("OrthoHydrogen"));
        // CoolProp has none for nitrous oxide; openflume-heos adds them.
        assert!(fluid_has_viscosity_model("NitrousOxide"));
        assert!(fluid_has_conductivity_model("NitrousOxide"));
        assert!(fluid_has_viscosity_model("Water"));
        assert!(fluid_has_conductivity_model("Water"));
    }

    #[test]
    fn keeps_the_curated_favorites_inside_the_catalogue() {
        assert_eq!(SUPPORTED_REAL_FLUIDS, CURATED_REAL_FLUIDS);
        for fav in CURATED_REAL_FLUIDS {
            assert!(get_fluid_catalogue_entry(fav).is_some(), "{fav}");
            assert!(is_curated_real_fluid(fav));
        }
        assert!(!is_curated_real_fluid("R134a"));
    }
}

mod canonicalize {
    use super::*;

    #[test]
    fn accepts_canonical_names_exactly() {
        assert_eq!(canonicalize_fluid_name("Nitrogen"), Some("Nitrogen"));
        assert_eq!(canonicalize_fluid_name("R1233zd(E)"), Some("R1233zd(E)"));
        assert_eq!(canonicalize_fluid_name("n-Dodecane"), Some("n-Dodecane"));
    }

    #[test]
    fn resolves_registered_aliases_to_the_canonical_name() {
        assert_eq!(canonicalize_fluid_name("N2"), Some("Nitrogen"));
        assert_eq!(canonicalize_fluid_name("R718"), Some("Water"));
        assert_eq!(canonicalize_fluid_name("H2O"), Some("Water"));
        assert_eq!(canonicalize_fluid_name("N2O"), Some("NitrousOxide"));
    }

    #[test]
    fn resolves_unambiguous_case_insensitive_matches() {
        assert_eq!(canonicalize_fluid_name("nitrogen"), Some("Nitrogen"));
        assert_eq!(canonicalize_fluid_name("WATER"), Some("Water"));
    }

    #[test]
    fn trims_surrounding_whitespace_but_does_no_fuzzy_matching() {
        assert_eq!(canonicalize_fluid_name("  Nitrogen  "), Some("Nitrogen"));
        assert_eq!(canonicalize_fluid_name("Nitro"), None);
        assert_eq!(canonicalize_fluid_name("R-134a"), None);
    }

    #[test]
    fn rejects_unknown_empty_and_backend_qualified_strings() {
        assert_eq!(canonicalize_fluid_name(""), None);
        assert_eq!(canonicalize_fluid_name("Unobtanium"), None);
        assert_eq!(canonicalize_fluid_name("INCOMP::TD12"), None);
        assert_eq!(canonicalize_fluid_name("REFPROP::R134a"), None);
        // Arbitrary mixture strings are out of scope for this feature.
        assert_eq!(
            canonicalize_fluid_name("HEOS::Water[0.5]&Ammonia[0.5]"),
            None
        );
        assert_eq!(canonicalize_fluid_name("Water[0.5]&Ammonia[0.5]"), None);
    }

    #[test]
    fn is_catalogue_fluid_agrees_with_canonicalize_fluid_name() {
        assert!(is_catalogue_fluid("R134a"));
        assert!(!is_catalogue_fluid("Unobtanium"));
    }
}

mod validate_network_with_the_full_catalogue {
    use openflume_core::config::decode_network_config;
    use openflume_core::validate::validate_network;
    use serde_json::json;

    fn validate_real_fluid(name: &str) -> Vec<String> {
        let config = json!({
            "meta": { "name": "catalogue-test", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
            "fluid": { "model": "realFluid", "params": { "fluidName": name } },
            "nodes": [
                { "id": "A", "type": "boundary", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300 },
                { "id": "B", "type": "boundary", "x": 1, "y": 0, "pressure": 1e5, "temperature": 300 },
            ],
            "branches": [{
                "id": "b1", "from": "A", "to": "B",
                "component": { "type": "orifice", "area": 0.001, "cd": 0.6 },
            }],
        });
        validate_network(&decode_network_config(&config).unwrap())
    }

    #[test]
    fn accepts_canonical_catalogue_names_beyond_the_old_allowlist() {
        for name in ["R134a", "Ammonia", "R410A", "Air"] {
            assert_eq!(validate_real_fluid(name), Vec::<String>::new(), "{name}");
        }
    }

    #[test]
    fn accepts_a_registered_alias_without_rejecting_the_config() {
        assert_eq!(validate_real_fluid("R717"), Vec::<String>::new()); // Ammonia alias
    }

    #[test]
    fn rejects_unknown_fluid_names_with_a_catalogue_aware_message() {
        let errs = validate_real_fluid("Unobtanium");
        assert!(
            errs.iter()
                .any(|e| e.contains("\"Unobtanium\"") && e.contains("not a CoolProp HEOS fluid"))
        );
    }

    #[test]
    fn rejects_no_transport_catalogue_fluids_with_a_clear_zero_transport_error() {
        for name in ["OrthoHydrogen", "R41", "Xenon"] {
            let errs = validate_real_fluid(name);
            assert!(
                errs.iter()
                    .any(|e| e.contains(&format!("\"{name}\"")) && e.contains("no viscosity")),
                "{name}: {errs:?}"
            );
        }
    }

    #[test]
    fn grandfathers_the_curated_favorites() {
        for name in openflume_core::fluids::catalogue::CURATED_REAL_FLUIDS {
            assert_eq!(validate_real_fluid(name), Vec::<String>::new(), "{name}");
        }
    }

    #[test]
    fn does_not_require_a_real_fluid_backend() {
        // Validation consults the static catalogue only; no EOS is constructed.
        assert_eq!(validate_real_fluid("Water"), Vec::<String>::new());
    }
}
