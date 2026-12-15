//! Solid-property layer tests: NIST OFHC-copper preset validation, catalogue
//! presets, table mechanics, spec validation.
//!
//! Port of `src/core/__tests__/solidProperties.test.ts`, plus a replay of the
//! TypeScript registry tables / expression samples / validation messages
//! (`golden/gen_solid_property_cases.ts`).
//!
//! Provenance (full text in `solid_properties`): NIST Cryogenic Material
//! Properties Database, OFHC Copper (UNS C10100/C10200), rev. 02/03/2010 —
//! cp: log-log 8th-order polynomial, 4–300 K, stated fit error 10 % (T<15 K) /
//! 5 % (T≥15 K); k: rational polynomial per RRR, 4–300 K, stated 1–2 %. The
//! registry samples these fits adaptively to ≤0.1 % interpolation error.

use openflume_core::math::DetMath;
use openflume_core::schema::{Pair, SolidPropertySpec};
use openflume_core::solid_properties::*;
use serde_json::Value;

use SolidProperty::{Cp, K};

fn close(actual: f64, expected: f64, digits: i32) {
    let tol = 0.5 * 10f64.dpowi(-digits);
    assert!(
        (actual - expected).abs() < tol,
        "{actual} vs {expected} (digits {digits})"
    );
}

fn table(name: &str, p: SolidProperty) -> Vec<Pair> {
    get_solid_material_table(name, p).unwrap()
}

fn curve(name: &str, p: SolidProperty) -> PiecewiseLinearProperty {
    PiecewiseLinearProperty::new(&table(name, p)).unwrap()
}

fn material(name: &str) -> &'static SolidMaterial {
    solid_material(name).unwrap()
}

/// Dense table-vs-source-curve check.
fn expect_table_matches_fit(
    table: &[Pair],
    fit: &dyn Fn(f64) -> f64,
    lo: f64,
    hi: f64,
    tol: f64,
    label: &str,
) {
    let curve = PiecewiseLinearProperty::new(table).unwrap();
    let mut worst: f64 = 0.0;
    for i in 0..=2000 {
        let t = lo + ((hi - lo) * f64::from(i)) / 2000.0;
        worst = worst.max((curve.value(t) - fit(t)).abs() / fit(t));
    }
    assert!(
        worst < tol,
        "{label}: worst relative deviation {:.3} % ({} knots)",
        worst * 100.0,
        table.len()
    );
}

fn expect_clamps(curve: &PiecewiseLinearProperty, lo: f64, hi: f64) {
    assert_eq!(curve.value(lo / 2.0), curve.value(lo));
    assert_eq!(curve.value(hi * 1.5), curve.value(hi));
    assert_eq!(curve.slope(lo / 2.0), 0.0);
    assert_eq!(curve.slope(hi * 1.5), 0.0);
}

/// [T (K), canonical cp (J/kg/K), rel tolerance]: OFHC/pure copper cp,
/// consistent with NIST Monograph 177 (Simon-Drexler-Reed 1992, §7-1) and
/// standard cryogenic tables; tolerances = the NIST database's own stated fit
/// accuracy.
const CP_ANCHORS: [[f64; 3]; 5] = [
    [10.0, 0.86, 0.1], // low-T Debye T³ regime (NIST stated: 10 % below 15 K)
    [20.0, 7.5, 0.1],
    [77.0, 193.5, 0.05], // NIST stated: 5 % at/above 15 K
    [150.0, 324.0, 0.05],
    [300.0, 385.0, 0.05], // room-temperature handbook value 385 J/kg/K
];

fn kfit(t: f64, rrr: u32) -> f64 {
    nist_ofhc_copper_k_fit(t, rrr).unwrap()
}

mod nist_ofhc_copper_preset {
    use super::*;

    #[test]
    fn sampled_table_reproduces_the_nist_cp_fit_to_0_2_percent_everywhere_in_4_300_k() {
        expect_table_matches_fit(
            &table("ofhc-copper", Cp),
            &nist_ofhc_copper_cp_fit,
            4.0,
            300.0,
            0.002,
            "ofhc cp",
        );
    }

    #[test]
    fn cp_within_nist_stated_accuracy_of_canonical_value() {
        let cp = curve("ofhc-copper", Cp);
        for [t, canonical, tol] in CP_ANCHORS {
            let fit = nist_ofhc_copper_cp_fit(t);
            let tab = cp.value(t);
            assert!((fit - canonical).abs() / canonical < tol, "fit at {t} K");
            // + table interp allowance
            assert!(
                (tab - canonical).abs() / canonical < tol + 0.002,
                "table at {t} K"
            );
        }
    }

    #[test]
    fn k_table_reproduces_the_nist_k_fit_rrr_100_to_0_2_percent_room_temperature_anchor() {
        expect_table_matches_fit(
            &table("ofhc-copper", K),
            &|t| kfit(t, OFHC_COPPER_ASSUMED_RRR),
            4.0,
            300.0,
            0.002,
            "ofhc k",
        );
        let k = curve("ofhc-copper", K);
        // OFHC copper k(300 K) ≈ 390–400 W/m/K (RRR-insensitive at RT).
        assert!((k.value(300.0) - 395.0).abs() / 395.0 < 0.03);
    }

    #[test]
    fn k_rrr_dependence_has_the_right_sign_and_a_large_low_t_spread() {
        // Higher RRR ⇒ higher k at low T; spread at 20 K is a factor >2 (the
        // reason k is only believable to an RRR bracket at cryogenic
        // temperatures).
        assert!(kfit(20.0, 500) > kfit(20.0, 100));
        assert!(kfit(20.0, 100) > kfit(20.0, 50));
        assert!(kfit(20.0, 500) / kfit(20.0, 50) > 2.0);
        // …while at 300 K the RRR spread nearly vanishes (<3 %).
        assert!((kfit(300.0, 500) / kfit(300.0, 50) - 1.0).abs() < 0.03);
        assert!(nist_ofhc_copper_k_fit(20.0, 123).is_err());
        assert_eq!(
            nist_ofhc_copper_k_fit(20.0, 123).unwrap_err().to_string(),
            "No NIST OFHC k fit for RRR=123 (have 50/100/150/300/500)"
        );
    }

    #[test]
    fn fit_value_snapshot_drift_sentinel() {
        close(nist_ofhc_copper_cp_fit(300.0), 389.4015, 3);
        close(nist_ofhc_copper_cp_fit(77.0), 195.9209, 3);
        close(nist_ofhc_copper_cp_fit(20.0), 7.5061, 3);
        close(nist_ofhc_copper_cp_fit(4.0), 0.0994, 3);
        close(kfit(300.0, 100), 396.3, 0);
        close(kfit(20.0, 100), 2422.5, 0);
    }

    #[test]
    fn registry_entry_carries_provenance_and_the_assumed_rrr() {
        let m = material("ofhc-copper");
        assert!(m.provenance.source.contains("NIST"));
        assert!(m.provenance.url.contains("trc.nist.gov"));
        assert_eq!(m.provenance.validity_range_k, [4.0, 300.0]);
        assert_eq!(m.provenance.rrr_assumed, Some(OFHC_COPPER_ASSUMED_RRR));
    }

    #[test]
    fn legacy_ofhc_table_anchors_are_unchanged_by_the_catalogue_expansion() {
        let cp = curve("ofhc-copper", Cp);
        let k = curve("ofhc-copper", K);
        assert_eq!(cp.min_t(), 4.0);
        assert_eq!(cp.max_t(), 300.0);
        assert_eq!(k.min_t(), 4.0);
        assert_eq!(k.max_t(), 300.0);
        close(cp.value(300.0), 389.4015, 2);
        close(k.value(300.0), 396.3, 0);
        // ofhc-copper must remain the FIRST registry key: the UI seeds the
        // material mode with the first catalogue name.
        assert_eq!(SOLID_MATERIAL_NAMES[0], "ofhc-copper");
        assert_eq!(solid_materials()[0].0, "ofhc-copper");
    }
}

mod aluminum_6061_t6_preset {
    use super::*;

    #[test]
    fn tables_reproduce_the_nist_fits_to_0_2_percent_over_4_300_k() {
        expect_table_matches_fit(
            &table("aluminum-6061-t6", Cp),
            &nist_al6061_cp_fit,
            4.0,
            300.0,
            0.002,
            "6061 cp",
        );
        expect_table_matches_fit(
            &table("aluminum-6061-t6", K),
            &nist_al6061_k_fit,
            4.0,
            300.0,
            0.002,
            "6061 k",
        );
    }

    #[test]
    fn fit_value_snapshot_drift_sentinel() {
        close(nist_al6061_cp_fit(300.0), 953.8644, 3);
        close(nist_al6061_cp_fit(77.0), 348.1279, 3);
        close(nist_al6061_cp_fit(4.0), 0.292, 3);
        close(nist_al6061_k_fit(300.0), 155.3188, 3);
        close(nist_al6061_k_fit(20.0), 28.4275, 3);
    }

    #[test]
    fn room_temperature_anchors_vs_canonical_handbook_values() {
        // 6061-T6 at ~300 K: cp ≈ 896–960 J/(kg·K), k ≈ 150–167 W/(m·K).
        let cp = curve("aluminum-6061-t6", Cp);
        let k = curve("aluminum-6061-t6", K);
        assert!((cp.value(300.0) - 900.0).abs() / 900.0 < 0.1);
        assert!((k.value(300.0) - 155.0).abs() / 155.0 < 0.08);
    }

    #[test]
    fn clamps_outside_4_300_k_provenance_records_the_range() {
        expect_clamps(&curve("aluminum-6061-t6", Cp), 4.0, 300.0);
        expect_clamps(&curve("aluminum-6061-t6", K), 4.0, 300.0);
        let m = material("aluminum-6061-t6");
        assert_eq!(m.provenance.validity_range_k, [4.0, 300.0]);
        assert!(m.provenance.source.contains("NIST"));
        assert!(m.provenance.url.contains("6061"));
    }
}

mod stainless_steel_composites {
    use super::*;

    struct Case {
        name: &'static str,
        nist_cp: fn(f64) -> f64,
        nist_k: fn(f64) -> f64,
        anl_cp: fn(f64) -> f64,
        anl_k: fn(f64) -> f64,
        anl_cp_1000: f64,
        anl_k_1000: f64,
    }

    fn cases() -> [Case; 2] {
        [
            Case {
                name: "stainless-steel-304",
                nist_cp: nist_ss304_cp_fit,
                nist_k: nist_ss304_k_fit,
                anl_cp: anl_304l_cp_fit,
                anl_k: anl_304l_k_fit,
                // ANL-75-55 Table 2 / Table 10 printed values at 1000 K, in SI.
                anl_cp_1000: 0.1444 * 4184.0,
                anl_k_1000: 0.2429 * 100.0,
            },
            Case {
                name: "stainless-steel-316",
                nist_cp: nist_ss316_cp_fit,
                nist_k: nist_ss316_k_fit,
                anl_cp: anl_316l_cp_fit,
                anl_k: anl_316l_k_fit,
                anl_cp_1000: 0.1414 * 4184.0,
                anl_k_1000: 0.2496 * 100.0,
            },
        ]
    }

    #[test]
    fn tables_reproduce_the_nist_fits_over_the_cryogenic_region() {
        for c in cases() {
            expect_table_matches_fit(&table(c.name, Cp), &c.nist_cp, 4.0, 300.0, 0.002, c.name);
            expect_table_matches_fit(&table(c.name, K), &c.nist_k, 4.0, 300.0, 0.002, c.name);
        }
    }

    #[test]
    fn splice_at_300_k_preserves_the_nist_anchor_exactly_no_jump() {
        for c in cases() {
            let cp = curve(c.name, Cp);
            let k = curve(c.name, K);
            assert!((cp.value(300.0) - (c.nist_cp)(300.0)).abs() / (c.nist_cp)(300.0) < 0.002);
            assert!((k.value(300.0) - (c.nist_k)(300.0)).abs() / (c.nist_k)(300.0) < 0.002);
            for t in [300.0, 500.0] {
                let d_cp = (cp.value(t + 1e-3) - cp.value(t - 1e-3)).abs() / cp.value(t);
                let d_k = (k.value(t + 1e-3) - k.value(t - 1e-3)).abs() / k.value(t);
                assert!(d_cp < 1e-3 && d_k < 1e-3, "{} at {t}", c.name);
            }
            // The two sources do NOT agree at 300 K (that is why the splice
            // exists).
            assert!(((c.nist_cp)(300.0) / (c.anl_cp)(300.0) - 1.0).abs() > 0.005);
        }
    }

    #[test]
    fn above_500_k_the_table_is_the_pure_anl_correlation() {
        for c in cases() {
            expect_table_matches_fit(&table(c.name, Cp), &c.anl_cp, 500.0, 1600.0, 0.002, c.name);
            expect_table_matches_fit(&table(c.name, K), &c.anl_k, 500.0, 1600.0, 0.002, c.name);
        }
    }

    #[test]
    fn matches_the_anl_75_55_printed_table_anchors_at_1000_k() {
        for c in cases() {
            let cp = curve(c.name, Cp);
            let k = curve(c.name, K);
            assert!((cp.value(1000.0) - c.anl_cp_1000).abs() / c.anl_cp_1000 < 0.005);
            assert!((k.value(1000.0) - c.anl_k_1000).abs() / c.anl_k_1000 < 0.005);
        }
    }

    #[test]
    fn cp_and_k_increase_monotonically_over_300_1600_k_no_blend_artefact() {
        for c in cases() {
            let cp = curve(c.name, Cp);
            let k = curve(c.name, K);
            for i in 0..1300 {
                let t = 300.0 + f64::from(i);
                assert!(cp.value(t + 1.0) > cp.value(t), "{} cp at {t}", c.name);
                assert!(k.value(t + 1.0) > k.value(t), "{} k at {t}", c.name);
            }
        }
    }

    #[test]
    fn clamps_outside_4_1600_k_provenance_records_the_composite_sources() {
        for c in cases() {
            expect_clamps(&curve(c.name, Cp), 4.0, 1600.0);
            expect_clamps(&curve(c.name, K), 4.0, 1600.0);
            let m = material(c.name);
            assert_eq!(m.provenance.validity_range_k, [4.0, 1600.0]);
            assert!(m.provenance.source.contains("NIST"));
            assert!(m.provenance.source.contains("ANL-75-55"));
            assert!(m.provenance.notes.contains("300 K"));
        }
    }

    #[test]
    fn nist_316_two_fit_cp_join_at_50_k_is_within_0_2_percent() {
        let lo = nist_ss316_cp_fit(50.0 - 1e-9);
        let hi = nist_ss316_cp_fit(50.0 + 1e-9);
        assert!((hi / lo - 1.0).abs() < 0.002);
        let cp = curve("stainless-steel-316", Cp);
        assert!((cp.value(50.001) - cp.value(49.999)).abs() / cp.value(50.0) < 0.002);
    }

    #[test]
    fn fit_value_snapshot_drift_sentinel() {
        close(nist_ss304_cp_fit(300.0), 469.4488, 3);
        close(nist_ss304_k_fit(300.0), 15.3087, 3);
        close(nist_ss316_cp_fit(300.0), 490.2134, 3);
        close(nist_ss316_cp_fit(4.0), 1.9774, 3);
        close(anl_304l_cp_fit(300.0), 509.887, 2);
        close(anl_304l_k_fit(300.0), 12.97, 2);
        close(anl_316l_cp_fit(300.0), 498.825, 2);
        close(anl_316l_k_fit(300.0), 13.961, 2);
    }
}

mod inconel_718_preset {
    use super::*;

    // Recommended values from the source paper's Table 2 (cp converted
    // J/(g·K) → J/(kg·K)); tolerances cover the table's 4-digit print
    // rounding (measured deviations ≤0.08 %).
    const CP_ANCHORS_IN718: [[f64; 2]; 9] = [
        [298.0, 425.0],
        [400.0, 447.0],
        [500.0, 468.0],
        [600.0, 489.0],
        [700.0, 510.0],
        [800.0, 531.0],
        [1100.0, 635.0],
        [1200.0, 635.0],
        [1300.0, 635.0],
    ];
    const K_ANCHORS_IN718: [[f64; 2]; 8] = [
        [298.0, 9.94],
        [400.0, 11.59],
        [500.0, 13.24],
        [600.0, 14.91],
        [700.0, 16.61],
        [800.0, 18.34],
        [1200.0, 23.61],
        [1300.0, 24.47],
    ];

    #[test]
    fn cp_and_k_match_the_paper_table_2_recommended_values() {
        let cp = curve("inconel-718", Cp);
        let k = curve("inconel-718", K);
        for [t, r] in CP_ANCHORS_IN718 {
            assert!((cp.value(t) - r).abs() < 0.01 * r, "cp({t} K)");
        }
        for [t, r] in K_ANCHORS_IN718 {
            assert!((k.value(t) - r).abs() < 0.01 * r, "k({t} K)");
        }
    }

    #[test]
    fn tables_reproduce_the_piecewise_source_curve_to_0_2_percent_over_298_1375_k() {
        expect_table_matches_fit(
            &table("inconel-718", Cp),
            &inconel718_cp_fit,
            298.0,
            1375.0,
            0.002,
            "IN718 cp",
        );
        expect_table_matches_fit(
            &table("inconel-718", K),
            &inconel718_k_fit,
            298.0,
            1375.0,
            0.002,
            "IN718 k",
        );
    }

    #[test]
    fn is_continuous_at_the_branch_points_and_across_the_transformation_gaps() {
        let cp = curve("inconel-718", Cp);
        let k = curve("inconel-718", K);
        close(
            inconel718_cp_fit(800.0 - 1e-9),
            inconel718_cp_fit(800.0 + 1e-9),
            6,
        );
        for t in [800.0, INCONEL718_GAP_CP_K[0], INCONEL718_GAP_CP_K[1]] {
            assert!((cp.value(t + 0.01) - cp.value(t - 0.01)).abs() / cp.value(t) < 1e-3);
        }
        for t in [INCONEL718_GAP_K_K[0], INCONEL718_GAP_K_K[1]] {
            assert!((k.value(t + 0.01) - k.value(t - 0.01)).abs() / k.value(t) < 1e-3);
        }
        assert_eq!(INCONEL718_GAP_CP_K, [900.0, 1070.0]);
        assert_eq!(INCONEL718_GAP_K_K, [800.0, 1173.0]);
    }

    #[test]
    fn clamps_below_298_k_and_above_1375_k_provenance_records_source_and_gap() {
        let cp = curve("inconel-718", Cp);
        expect_clamps(&cp, 298.0, 1375.0);
        expect_clamps(&curve("inconel-718", K), 298.0, 1375.0);
        close(cp.value(250.0), 425.116, 2); // 298 K value
        let m = material("inconel-718");
        assert_eq!(m.provenance.validity_range_k, [298.0, 1375.0]);
        assert!(m.provenance.source.contains("Agazhanov"));
        assert!(m.provenance.url.contains("10.1088/1742-6596/1382/1/012175"));
        assert!(m.provenance.notes.contains("900–1070"));
        assert!(m.provenance.notes.contains("800–1173"));
    }
}

mod grcop_84_preset {
    use super::*;

    #[test]
    fn tables_reproduce_the_source_fits_to_0_2_percent_over_296_1173_k() {
        expect_table_matches_fit(
            &table("grcop-84", Cp),
            &grcop84_cp_fit,
            GRCOP84_TMIN,
            GRCOP84_TMAX,
            0.002,
            "GRCop-84 cp",
        );
        expect_table_matches_fit(
            &table("grcop-84", K),
            &grcop84_k_fit,
            GRCOP84_TMIN,
            GRCOP84_TMAX,
            0.002,
            "GRCop-84 k",
        );
    }

    #[test]
    fn fit_value_snapshot_drift_sentinel() {
        close(grcop84_cp_fit(296.0), 381.291, 2);
        close(grcop84_cp_fit(600.0), 419.879, 2);
        close(grcop84_k_fit(550.0), 304.921, 2);
        close(grcop84_k_fit(296.0), 284.305, 2);
    }

    #[test]
    fn k_over_mcc_liner_temperatures_sits_in_the_ellis_tm_2005_band() {
        // NASA/TM-2005-213566 quotes 305–320 W/m·K for MCC liners. The
        // regression mean at the regen seed wall (550 K) is the low end of
        // that band; it is not the old constant-320 stand-in.
        for t in [500.0, 550.0, 600.0, 700.0] {
            assert!(grcop84_k_fit(t) > 280.0 && grcop84_k_fit(t) < 330.0);
        }
        assert!(grcop84_k_fit(550.0) > 300.0 && grcop84_k_fit(550.0) < 320.0);
    }

    #[test]
    fn clamps_below_296_k_and_above_1173_k_provenance_records_source_and_alloy() {
        let cp = curve("grcop-84", Cp);
        expect_clamps(&cp, GRCOP84_TMIN, GRCOP84_TMAX);
        expect_clamps(&curve("grcop-84", K), GRCOP84_TMIN, GRCOP84_TMAX);
        assert_eq!(cp.value(250.0), cp.value(GRCOP84_TMIN));
        let m = material("grcop-84");
        assert_eq!(m.provenance.validity_range_k, [GRCOP84_TMIN, GRCOP84_TMAX]);
        assert!(m.provenance.source.contains("NASA/CR-2000-210055"));
        assert!(m.provenance.url.contains("20000064095"));
        assert!(m.provenance.notes.contains("Cu-8 at.% Cr-4 at.% Nb"));
        assert!(m.provenance.notes.contains("not C18150"));
        assert!(m.provenance.stated_fit_accuracy.contains("regression mean"));
    }
}

mod ptfe_and_g10_cr_presets {
    use super::*;

    #[test]
    fn ptfe_tables_reproduce_the_nist_fits_to_0_2_percent_over_4_300_k() {
        expect_table_matches_fit(
            &table("ptfe", Cp),
            &nist_ptfe_cp_fit,
            4.0,
            300.0,
            0.002,
            "PTFE cp",
        );
        expect_table_matches_fit(
            &table("ptfe", K),
            &nist_ptfe_k_fit,
            4.0,
            300.0,
            0.002,
            "PTFE k",
        );
    }

    #[test]
    fn g10_tables_reproduce_the_nist_fits_cp_shared_k_per_direction() {
        expect_table_matches_fit(
            &table("g10-cr-normal", Cp),
            &nist_g10_cp_fit,
            4.0,
            300.0,
            0.002,
            "G10 cp",
        );
        expect_table_matches_fit(
            &table("g10-cr-warp", Cp),
            &nist_g10_cp_fit,
            4.0,
            300.0,
            0.002,
            "G10 cp warp",
        );
        expect_table_matches_fit(
            &table("g10-cr-normal", K),
            &nist_g10_k_normal_fit,
            10.0,
            300.0,
            0.002,
            "G10 k normal",
        );
        expect_table_matches_fit(
            &table("g10-cr-warp", K),
            &nist_g10_k_warp_fit,
            12.0,
            300.0,
            0.002,
            "G10 k warp",
        );
    }

    #[test]
    fn fit_value_snapshot_drift_sentinel() {
        close(nist_ptfe_cp_fit(300.0), 1031.705, 2);
        close(nist_ptfe_k_fit(300.0), 0.272802, 4);
        close(nist_ptfe_cp_fit(20.0), 76.7918, 2);
        close(nist_g10_cp_fit(300.0), 998.7427, 2);
        close(nist_g10_k_normal_fit(300.0), 0.607983, 4);
        close(nist_g10_k_warp_fit(300.0), 0.863638, 4);
    }

    #[test]
    fn room_temperature_anchors_vs_canonical_values() {
        // PTFE at ~300 K: cp ≈ 1000–1050 J/(kg·K), k ≈ 0.25–0.30 W/(m·K).
        assert!((curve("ptfe", Cp).value(300.0) - 1025.0).abs() / 1025.0 < 0.05);
        assert!((curve("ptfe", K).value(300.0) - 0.27).abs() / 0.27 < 0.1);
    }

    #[test]
    fn g10_k_anisotropy_warp_exceeds_normal_and_the_k_ranges_honour_the_equation_ranges() {
        let kn = curve("g10-cr-normal", K);
        let kw = curve("g10-cr-warp", K);
        assert_eq!(kn.min_t(), 10.0);
        assert_eq!(kw.min_t(), 12.0);
        for t in [20.0, 77.0, 300.0] {
            assert!(kw.value(t) > kn.value(t));
        }
        assert_eq!(kn.value(4.0), kn.value(10.0));
        assert_eq!(kw.value(4.0), kw.value(12.0));
        assert_eq!(kn.value(400.0), kn.value(300.0));
        assert_eq!(kw.value(400.0), kw.value(300.0));
    }

    #[test]
    fn provenance_anisotropy_labels_and_ranges() {
        let n = material("g10-cr-normal");
        let w = material("g10-cr-warp");
        assert!(n.provenance.source.contains("NORMAL"));
        assert!(w.provenance.source.contains("WARP"));
        assert_eq!(n.provenance.validity_range_k, [10.0, 300.0]);
        assert_eq!(w.provenance.validity_range_k, [12.0, 300.0]);
        assert_eq!(material("ptfe").provenance.validity_range_k, [4.0, 300.0]);
    }
}

mod registry_wide_invariants {
    use super::*;

    #[test]
    fn every_material_has_provenance_positive_tables_and_a_validity_range_matching_its_table_extents()
     {
        for (name, m) in solid_materials() {
            let p = &m.provenance;
            assert!(!p.source.is_empty(), "{name}");
            assert!(
                p.url.starts_with("http://") || p.url.starts_with("https://"),
                "{name}"
            );
            assert!(!p.fit_form.is_empty(), "{name}");
            assert!(!p.stated_fit_accuracy.is_empty(), "{name}");
            assert!(!p.notes.is_empty(), "{name}");
            let cp = PiecewiseLinearProperty::new(&m.cp_table).unwrap();
            let k = m
                .k_table
                .as_ref()
                .map(|t| PiecewiseLinearProperty::new(t).unwrap());
            // validity_range_k is the intersection of the supported property ranges.
            let lo = cp
                .min_t()
                .max(k.as_ref().map_or(f64::NEG_INFINITY, |k| k.min_t()));
            let hi = cp
                .max_t()
                .min(k.as_ref().map_or(f64::INFINITY, |k| k.max_t()));
            assert_eq!(p.validity_range_k, [lo, hi], "{name}");
            for t in std::iter::once(&m.cp_table).chain(m.k_table.iter()) {
                for (i, knot) in t.iter().enumerate() {
                    assert!(knot[1] > 0.0, "{name} knot {i}");
                    if i > 0 {
                        assert!(knot[0] > t[i - 1][0], "{name} knot {i}");
                    }
                }
            }
        }
    }

    #[test]
    fn catalogue_breadth_at_least_two_materials_are_valid_above_1000_k() {
        let wide = solid_materials()
            .iter()
            .filter(|(_, m)| m.provenance.validity_range_k[1] > 1000.0)
            .count();
        assert!(wide >= 2);
    }

    #[test]
    fn names_constant_matches_the_registry_order() {
        let names: Vec<&str> = solid_materials().iter().map(|(n, _)| *n).collect();
        assert_eq!(names, SOLID_MATERIAL_NAMES);
    }
}

mod piecewise_linear_property_mechanics {
    use super::*;

    fn tri() -> PiecewiseLinearProperty {
        PiecewiseLinearProperty::new(&[[10.0, 100.0], [20.0, 300.0], [50.0, 600.0]]).unwrap()
    }

    #[test]
    fn interpolates_exactly_at_knots_and_linearly_between() {
        let tri = tri();
        assert_eq!(tri.value(10.0), 100.0);
        assert_eq!(tri.value(20.0), 300.0);
        close(tri.value(15.0), 200.0, 12);
        close(tri.value(35.0), 450.0, 12);
    }

    #[test]
    fn clamps_outside_the_knot_range_value_is_endpoint_slope_is_zero() {
        let tri = tri();
        assert_eq!(tri.value(5.0), 100.0);
        assert_eq!(tri.value(80.0), 600.0);
        assert_eq!(tri.slope(5.0), 0.0);
        assert_eq!(tri.slope(80.0), 0.0);
        close(tri.slope(15.0), 20.0, 12);
    }

    #[test]
    fn integral_is_the_exact_piecewise_quadratic_of_the_interpolant() {
        let tri = tri();
        // ∫_10^20 of (100 + 20·(T−10)) dT = 100·10 + 10·100 = 2000
        close(tri.integral(20.0), 2000.0, 10);
        // ∫_20^35 of (300 + 10·(T−20)) dT = 300·15 + 5·225 = 5625
        close(tri.integral(35.0), 2000.0 + 5625.0, 8);
        // Below minT: linear extension with clamped value: −100·5 from T=5
        close(tri.integral(5.0), -500.0, 10);
        // Above maxT: cumInt(50) + 600·30
        close(tri.integral(80.0), tri.integral(50.0) + 18000.0, 6);
    }

    #[test]
    fn d_integral_d_t_equals_value_fd_consistency_mid_segment() {
        let tri = tri();
        for t in [12.3, 27.7, 44.1] {
            let d = 1e-4;
            let fd = (tri.integral(t + d) - tri.integral(t - d)) / (2.0 * d);
            assert!((fd - tri.value(t)).abs() / tri.value(t) < 1e-9);
        }
    }

    #[test]
    fn constant_valued_table_behaves_as_the_constant_property() {
        let flat = PiecewiseLinearProperty::new(&[[4.0, 385.0], [300.0, 385.0]]).unwrap();
        close(flat.integral(200.0), 385.0 * (200.0 - 4.0), 10);
        assert_eq!(flat.value(123.4), 385.0);
    }

    #[test]
    fn needs_at_least_two_knots() {
        assert_eq!(
            PiecewiseLinearProperty::new(&[[1.0, 1.0]])
                .unwrap_err()
                .to_string(),
            "Property table needs at least 2 points"
        );
    }
}

mod spec_resolution_and_validation {
    use super::*;

    fn table_spec(rows: &[Pair]) -> SolidPropertySpec {
        SolidPropertySpec::Table {
            table: rows.to_vec(),
        }
    }

    fn material_spec(m: &str) -> SolidPropertySpec {
        SolidPropertySpec::Material {
            material: m.to_string(),
        }
    }

    #[test]
    fn resolve_solid_property_returns_a_number_for_constants_legacy_path() {
        assert_eq!(
            resolve_solid_property(&SolidPropertySpec::Constant(385.0), Cp, "test").unwrap(),
            ResolvedSolidProperty::Constant(385.0)
        );
    }

    #[test]
    fn resolve_solid_property_builds_curves_for_tables_and_materials() {
        let c1 = resolve_solid_property(&table_spec(&[[10.0, 100.0], [20.0, 300.0]]), Cp, "test")
            .unwrap();
        assert!(matches!(c1, ResolvedSolidProperty::Curve(_)));
        let c2 = resolve_solid_property(&material_spec("ofhc-copper"), Cp, "test").unwrap();
        let ResolvedSolidProperty::Curve(c2) = c2 else {
            panic!("curve expected")
        };
        close(c2.value(77.0), 195.9209, 0);
    }

    #[test]
    fn errors_on_malformed_specs_solver_side_defense() {
        let err = |spec: SolidPropertySpec| {
            resolve_solid_property(&spec, Cp, "nodeX")
                .unwrap_err()
                .to_string()
        };
        assert!(err(table_spec(&[[10.0, 100.0]])).contains("at least 2"));
        assert!(err(table_spec(&[[20.0, 100.0], [10.0, 300.0]])).contains("strictly increasing"));
        assert!(err(table_spec(&[[10.0, -5.0], [20.0, 300.0]])).contains("positive"));
        assert!(err(material_spec("unobtanium")).contains("unobtanium"));
        assert!(
            err(SolidPropertySpec::TimeTable {
                time_table: vec![[0.0, 1.0], [1.0, 2.0]]
            })
            .contains("time-varying")
        );
    }

    #[test]
    fn validate_solid_property_spec_messages_name_the_owner() {
        let v = |spec: Option<SolidPropertySpec>, p, owner: &str| {
            validate_solid_property_spec(spec.as_ref(), p, owner)
        };
        assert!(
            v(
                Some(SolidPropertySpec::Constant(385.0)),
                Cp,
                "Solid node s1"
            )
            .is_empty()
        );
        assert!(v(Some(SolidPropertySpec::Constant(-3.0)), Cp, "Solid node s1")[0].contains("s1"));
        assert!(v(None, Cp, "Solid node s1")[0].contains("required"));
        assert!(v(Some(material_spec("ofhc-copper")), Cp, "Solid node s1").is_empty());
        assert!(v(Some(material_spec("nope")), K, "Conductor c1")[0].contains("nope"));
    }

    #[test]
    fn shape_classification_follows_the_variant() {
        use SolidPropertyShape::*;
        let shape = |s: Option<&SolidPropertySpec>| solid_property_shape(s);
        assert_eq!(shape(Some(&SolidPropertySpec::Constant(1.0))), Constant);
        assert_eq!(shape(Some(&table_spec(&[[1.0, 1.0], [2.0, 2.0]]))), Table);
        assert_eq!(shape(Some(&material_spec("ptfe"))), Material);
        assert_eq!(shape(None), Unknown);
        let e = SolidPropertySpec::Expression {
            expression: "T".into(),
            t_range: [1.0, 2.0],
        };
        let t = SolidPropertySpec::TimeTable {
            time_table: vec![[0.0, 1.0], [1.0, 2.0]],
        };
        assert!(is_expression_spec(Some(&e)) && !is_time_table_spec(Some(&e)));
        assert!(is_time_table_spec(Some(&t)) && !is_expression_spec(Some(&t)));
    }
}

mod validate_network_integration {
    use openflume_core::config::decode_network_config;
    use openflume_core::validate::validate_network;
    use serde_json::{Value, json};

    fn base(solid_nodes: Value, conductors: Option<Value>) -> Value {
        let mut c = json!({
            "meta": { "name": "val", "version": 2 },
            "settings": { "mode": "transient", "dt": 1, "endTime": 2, "tolerance": 1e-6, "maxIterations": 50 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "f1", "type": "boundary", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300 },
                { "id": "f2", "type": "boundary", "x": 1, "y": 0, "pressure": 1e5, "temperature": 300 },
            ],
            "branches": [{ "id": "b", "from": "f1", "to": "f2",
                           "component": { "type": "flowSource", "massFlow": 0 } }],
            "solidNodes": solid_nodes,
        });
        if let Some(conductors) = conductors {
            c["conductors"] = conductors;
        }
        c
    }

    fn solid(id: &str, x: f64, cp: Value) -> Value {
        json!({ "id": id, "type": "solid", "x": x, "y": 5, "temperature": 300, "mass": 1, "cp": cp })
    }

    fn conductor(k: Value) -> Value {
        json!([{ "id": "c1", "from": "s1", "to": "s2",
                 "type": { "kind": "conduction", "k": k, "area": 0.01, "length": 0.1 } }])
    }

    fn validate(config: &Value) -> Vec<String> {
        validate_network(&decode_network_config(config).unwrap())
    }

    #[test]
    fn accepts_table_and_material_cp_rejects_bad_tables_legacy_messages_unchanged() {
        let ok = base(
            json!([
                solid("s1", 0.0, json!({ "material": "ofhc-copper" })),
                solid("s2", 1.0, json!({ "table": [[77, 190], [300, 385]] })),
            ]),
            Some(conductor(json!({ "material": "ofhc-copper" }))),
        );
        assert_eq!(validate(&ok), Vec::<String>::new());

        let bad_table = base(
            json!([solid(
                "s1",
                0.0,
                json!({ "table": [[300, 385], [77, 190]] })
            )]),
            None,
        );
        assert!(
            validate(&bad_table)
                .iter()
                .any(|e| e.contains("strictly increasing"))
        );

        let legacy = base(json!([solid("s1", 0.0, json!(-5))]), None);
        assert!(
            validate(&legacy)
                .iter()
                .any(|e| e.contains("must have positive cp in transient mode"))
        );

        let bad_k = base(
            json!([solid("s1", 0.0, json!(385)), solid("s2", 1.0, json!(385))]),
            Some(conductor(json!({ "material": "nope" }))),
        );
        assert!(
            validate(&bad_k)
                .iter()
                .any(|e| e.contains("nope") && e.contains("c1"))
        );
    }
}

/* ------------------------------------------------------------------ */
/* TypeScript cross-check                                              */
/* ------------------------------------------------------------------ */

mod typescript_golden {
    use super::*;

    fn golden() -> Value {
        serde_json::from_str(include_str!("golden/solid_property_cases.json")).unwrap()
    }

    /// JSON number, or one of the four string spellings of a non-finite value.
    fn num(v: &Value) -> f64 {
        match v {
            Value::Number(n) => n.as_f64().unwrap(),
            Value::String(s) => match s.as_str() {
                "NaN" => f64::NAN,
                "Infinity" => f64::INFINITY,
                "-Infinity" => f64::NEG_INFINITY,
                "-0" => -0.0,
                other => panic!("not a number: {other}"),
            },
            other => panic!("not a number: {other}"),
        }
    }

    fn pairs(v: &Value) -> Vec<Pair> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|p| [num(&p[0]), num(&p[1])])
            .collect()
    }

    /// Knot-for-knot agreement: same knot count and temperatures, values to a
    /// relative 1e-9: the libm `pow`/`log10` differ from V8's in the last ulp, and the
    /// 8th-order log-log polynomials (e.g. aluminium cp, coefficients ~1e3 with
    /// heavy cancellation) amplify that to ~1e-11.
    fn assert_same_knots(got: &[Pair], want: &[Pair], label: &str) {
        assert_eq!(got.len(), want.len(), "{label}: knot count");
        for (i, (g, w)) in got.iter().zip(want).enumerate() {
            assert!(
                (g[0] - w[0]).abs() <= 1e-9 * w[0].abs(),
                "{label} knot {i} T: {} vs {}",
                g[0],
                w[0]
            );
            assert!(
                (g[1] - w[1]).abs() <= 1e-9 * w[1].abs(),
                "{label} knot {i} value: {} vs {}",
                g[1],
                w[1]
            );
        }
    }

    #[test]
    fn registry_tables_and_provenance_match_the_typescript_registry() {
        let golden = golden();
        let materials = golden["materials"].as_object().unwrap();
        assert_eq!(materials.len(), SOLID_MATERIAL_NAMES.len());
        // Registry order is the key order of the TS record.
        let ts_names: Vec<&str> = materials.keys().map(String::as_str).collect();
        let mut sorted_ts = ts_names.clone();
        sorted_ts.sort_unstable();
        let mut sorted_rs = SOLID_MATERIAL_NAMES.to_vec();
        sorted_rs.sort_unstable();
        assert_eq!(sorted_ts, sorted_rs);
        for (name, want) in materials {
            let m = material(name);
            assert_same_knots(&m.cp_table, &pairs(&want["cp"]), &format!("{name} cp"));
            assert_same_knots(
                m.k_table.as_ref().unwrap(),
                &pairs(&want["k"]),
                &format!("{name} k"),
            );
            let p = &want["provenance"];
            assert_eq!(m.provenance.source, p["source"].as_str().unwrap(), "{name}");
            assert_eq!(m.provenance.url, p["url"].as_str().unwrap(), "{name}");
            assert_eq!(
                m.provenance.fit_form,
                p["fitForm"].as_str().unwrap(),
                "{name}"
            );
            assert_eq!(
                m.provenance.stated_fit_accuracy,
                p["statedFitAccuracy"].as_str().unwrap(),
                "{name}"
            );
            assert_eq!(m.provenance.notes, p["notes"].as_str().unwrap(), "{name}");
            assert_eq!(
                m.provenance.validity_range_k.to_vec(),
                pairs(&Value::Array(vec![p["validityRangeK"].clone()]))[0].to_vec(),
                "{name}"
            );
            assert_eq!(
                m.provenance.rrr_assumed.map(f64::from),
                p.get("rrrAssumed").map(num),
                "{name}"
            );
        }
    }

    #[test]
    fn sampled_expression_curves_and_errors_match_the_typescript_sampler() {
        let golden = golden();
        for case in golden["expressions"].as_array().unwrap() {
            let spec = &case["spec"];
            let expression = spec["expression"].as_str().unwrap();
            let t_range = [num(&spec["tRange"][0]), num(&spec["tRange"][1])];
            let got = sample_expression_property(expression, t_range, Cp, "Solid node s1");
            if case["ok"] == true {
                let got = got.unwrap_or_else(|e| panic!("{expression}: {e}"));
                assert_same_knots(got.knots(), &pairs(&case["knots"]), expression);
            } else {
                assert_eq!(
                    got.unwrap_err().to_string(),
                    case["error"].as_str().unwrap(),
                    "{expression}"
                );
            }
        }
    }

    fn spec_of(v: &Value) -> Option<SolidPropertySpec> {
        match v {
            Value::Null => None,
            Value::Number(_) | Value::String(_) => Some(SolidPropertySpec::Constant(num(v))),
            Value::Object(m) => Some(if let Some(t) = m.get("table") {
                SolidPropertySpec::Table { table: pairs(t) }
            } else if let Some(t) = m.get("timeTable") {
                SolidPropertySpec::TimeTable {
                    time_table: pairs(t),
                }
            } else if let Some(name) = m.get("material") {
                SolidPropertySpec::Material {
                    material: name.as_str().unwrap().to_string(),
                }
            } else {
                SolidPropertySpec::Expression {
                    expression: m["expression"].as_str().unwrap().to_string(),
                    t_range: [num(&m["tRange"][0]), num(&m["tRange"][1])],
                }
            }),
            other => panic!("{other}"),
        }
    }

    #[test]
    fn validation_and_resolution_messages_match_the_typescript_module() {
        let golden = golden();
        for case in golden["validation"].as_array().unwrap() {
            let spec = spec_of(&case["spec"]);
            let property = if case["property"] == "cp" { Cp } else { K };
            let label = format!("{} {property}", case["spec"]);
            let messages = validate_solid_property_spec(spec.as_ref(), property, "Solid node s1");
            let want: Vec<&str> = case["messages"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| m.as_str().unwrap())
                .collect();
            assert_eq!(messages, want, "{label}");

            let Some(spec) = spec else { continue };
            let want = &case["resolve"];
            match resolve_solid_property(&spec, property, "Solid node s1") {
                Ok(ResolvedSolidProperty::Constant(v)) => {
                    assert_eq!(want["ok"], true, "{label}");
                    assert_eq!(v.to_bits(), num(&want["constant"]).to_bits(), "{label}");
                }
                Ok(ResolvedSolidProperty::Curve(c)) => {
                    assert_eq!(want["ok"], true, "{label}");
                    assert_same_knots(c.knots(), &pairs(&want["knots"]), &label);
                }
                Err(e) => {
                    assert_eq!(want["ok"], false, "{label}");
                    // The one intended wording difference: the Rust function name.
                    let want_msg = want["error"]
                        .as_str()
                        .unwrap()
                        .replace("resolveSolidTimeProperty", "resolve_solid_time_property");
                    assert_eq!(e.to_string(), want_msg, "{label}");
                }
            }
            match resolve_solid_time_property(&spec, property, "Solid node s1") {
                Ok(None) => assert!(want["time"].is_null(), "{label}"),
                Ok(Some(c)) => assert_same_knots(c.knots(), &pairs(&want["time"]["knots"]), &label),
                Err(e) => assert_eq!(
                    e.to_string(),
                    want["time"]["error"].as_str().unwrap(),
                    "{label}"
                ),
            }
        }
    }
}
