//! Port of `idealGasMixture.test.ts`.

use indexmap::IndexMap;
use openflume_core::fluids::{IdealGasMixture, MassFractions, MixtureFluidModel};
use openflume_core::math::DetMath;

fn y(pairs: &[(&str, f64)]) -> MassFractions {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), *v))
        .collect::<IndexMap<_, _>>()
}

/// `toBeCloseTo(x, digits)`: |a − x| < 10^-digits / 2.
fn close(a: f64, b: f64, digits: i32) {
    assert!(
        (a - b).abs() < 10f64.dpowi(-digits) / 2.0,
        "{a} vs {b} (digits {digits})"
    );
}

fn air() -> IdealGasMixture {
    // Air-like mixture: 0.767 N2 / 0.233 O2 by mass
    IdealGasMixture::new(
        &["N2", "O2"],
        &[0.0280134, 0.0319988],
        Some(&[1040.0, 920.0]),
        None,
        None,
    )
    .unwrap()
}

#[test]
fn mixture_molecular_weight_of_air_is_about_28_85_g_per_mol() {
    let w = air().w_mix(&y(&[("N2", 0.767), ("O2", 0.233)]));
    close(w, 0.02885, 4);
}

#[test]
fn mixture_r_of_air_is_about_288_j_per_kg_k() {
    let r = air().r_mix(&y(&[("N2", 0.767), ("O2", 0.233)]));
    close(r, 8.314462618 / 0.02885, 1);
}

#[test]
fn density_mix_matches_ideal_gas_law() {
    let yy = y(&[("N2", 0.767), ("O2", 0.233)]);
    let (p, t) = (101325.0, 300.0);
    let rho = air().density_mix(p, t, &yy);
    let r = air().r_mix(&yy);
    close(rho, p / (r * t), 6);
}

#[test]
fn cp_mix_is_mass_weighted_average() {
    let cp = air().cp_mix(1e5, 300.0, &y(&[("N2", 0.767), ("O2", 0.233)]));
    close(cp, 0.767 * 1040.0 + 0.233 * 920.0, 6);
}

#[test]
fn enthalpy_mix_is_cp_weighted_with_formation_enthalpy() {
    let gas = IdealGasMixture::new(
        &["N2", "O2"],
        &[0.0280134, 0.0319988],
        Some(&[1040.0, 920.0]),
        Some(&[0.0, 2e6]), // O2 has formation enthalpy
        None,
    )
    .unwrap();
    let t = 300.0;
    let h = gas.enthalpy_mix(1e5, t, &y(&[("N2", 0.5), ("O2", 0.5)]));
    let expected = 0.5 * (1040.0 * 300.0 + 0.0) + 0.5 * (920.0 * 300.0 + 2e6);
    close(h, expected, 6);
}

#[test]
fn pure_species_limit_reduces_to_single_species_value() {
    let pure_n2 = y(&[("N2", 1.0), ("O2", 0.0)]);
    close(air().cp_mix(1e5, 300.0, &pure_n2), 1040.0, 6);
    close(
        air().density_mix(1e5, 300.0, &pure_n2),
        1e5 / ((8.314462618 / 0.0280134) * 300.0),
        6,
    );

    let pure_o2 = y(&[("N2", 0.0), ("O2", 1.0)]);
    close(air().cp_mix(1e5, 300.0, &pure_o2), 920.0, 6);
    close(
        air().density_mix(1e5, 300.0, &pure_o2),
        1e5 / ((8.314462618 / 0.0319988) * 300.0),
        6,
    );
}

#[test]
fn switching_node_from_n2_to_he_at_fixed_p_t_changes_density_by_mw_ratio() {
    let heavy = IdealGasMixture::new(&["N2"], &[0.028], Some(&[1040.0]), None, None).unwrap();
    let light = IdealGasMixture::new(&["He"], &[0.004], Some(&[5193.0]), None, None).unwrap();
    let (p, t) = (1e5, 300.0);
    let rho_heavy = heavy.density_mix(p, t, &y(&[("N2", 1.0)]));
    let rho_light = light.density_mix(p, t, &y(&[("He", 1.0)]));
    close(rho_heavy / rho_light, 0.028 / 0.004, 3);
}

#[test]
fn rejects_mismatched_names_and_molecular_weights() {
    assert!(IdealGasMixture::new(&["N2", "O2"], &[0.028], None, None, None).is_err());
}
