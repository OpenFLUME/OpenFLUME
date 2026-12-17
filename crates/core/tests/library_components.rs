//! The shipped `library/components/*.component.rhai` examples compile and
//! reproduce the physics of their JavaScript originals
//! (`library/components/*.component.js`).

use indexmap::IndexMap;
use openflume_core::components::{BranchComponent, DropContext, UserDefinedComponent};
use openflume_core::math::DetMath;
use openflume_core::usercode::sandbox::{UserComponentDefinition, compile_user_component};

fn load(name: &str) -> UserComponentDefinition {
    let path = format!(
        "{}/../../library/components/{name}.component.rhai",
        env!("CARGO_MANIFEST_DIR")
    );
    let src = std::fs::read_to_string(&path).unwrap();
    compile_user_component(&src, &format!("library/{name}")).unwrap()
}

fn comp(
    name: &str,
    params: Option<&IndexMap<String, f64>>,
    area: Option<f64>,
) -> UserDefinedComponent {
    UserDefinedComponent::new(load(name), params, area, None)
}

fn dp(c: &UserDefinedComponent, mdot: f64, rho: f64, mu: f64, ctx: &DropContext<'_>) -> f64 {
    c.pressure_drop(mdot, rho, mu, ctx).unwrap()
}

fn rel(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-12 * b.abs().max(1e-300), "{a} vs {b}");
}

#[test]
fn metadata_matches_the_javascript_originals() {
    let d = load("example-resistance");
    assert_eq!(d.metadata.name, "example-resistance");
    assert_eq!(d.metadata.params.as_ref().unwrap()[0].default, 2.0);
    let d = load("dome-regulator");
    let p = d.metadata.params.unwrap();
    assert_eq!(
        p.iter()
            .map(|s| (s.name.as_str(), s.default))
            .collect::<Vec<_>>(),
        [
            ("P_dome", 200000.0),
            ("CdA_max", 1e-4),
            ("band", 50000.0),
            ("eps", 1000.0)
        ]
    );
    assert_eq!(load("re-k-factor").metadata.params.unwrap().len(), 2);
    let h = load("heated-resistance");
    assert!(h.has_heat());
    assert_eq!(h.metadata.params.unwrap().len(), 4);
}

#[test]
fn example_resistance_uses_the_branch_area_or_the_default() {
    let (mdot, rho) = (0.7, 998.0);
    let c = comp("example-resistance", None, Some(0.01));
    rel(
        dp(&c, mdot, rho, 1e-3, &DropContext::default()),
        2.0 * mdot * mdot / (2.0 * rho * 0.01 * 0.01),
    );
    let c = comp("example-resistance", None, None);
    rel(
        dp(&c, -mdot, rho, 1e-3, &DropContext::default()),
        -2.0 * mdot * mdot / (2.0 * rho * 1e-4 * 1e-4),
    );
}

#[test]
fn dome_regulator_modulates_on_downstream_pressure() {
    let c = comp("dome-regulator", None, None);
    let (mdot, rho) = (0.05, 998.0);
    for p_to in [50e3, 200e3, 300e3, 1e6] {
        let ctx = DropContext {
            p_to: Some(p_to),
            ..DropContext::default()
        };
        let opening = 0.5 * (1.0 + ((200000.0 - p_to) / 50000.0_f64).dtanh());
        let cda = (1e-4 * opening).max(1e-12);
        rel(
            dp(&c, mdot, rho, 1e-3, &ctx),
            (1000.0 * mdot + mdot * mdot.abs()) / (2.0 * rho * cda * cda),
        );
    }
    // pTo unavailable → fully open
    let cda = 1e-4_f64;
    rel(
        dp(&c, mdot, rho, 1e-3, &DropContext::default()),
        (1000.0 * mdot + mdot * mdot.abs()) / (2.0 * rho * cda * cda),
    );
}

#[test]
fn re_k_factor_interpolates_the_embedded_table() {
    let table = [
        [0.0, 50.0],
        [100.0, 50.0],
        [1000.0, 5.0],
        [4000.0, 3.0],
        [10000.0, 1.5],
        [100000.0, 1.2],
        [1e6, 1.0],
    ];
    let k_of = |re: f64| {
        if re <= table[0][0] {
            return table[0][1];
        }
        if re >= table[6][0] {
            return table[6][1];
        }
        for i in 1..table.len() {
            if re <= table[i][0] {
                let t = (re - table[i - 1][0]) / (table[i][0] - table[i - 1][0]);
                return table[i - 1][1] + t * (table[i][1] - table[i - 1][1]);
            }
        }
        unreachable!()
    };
    let c = comp("re-k-factor", None, None);
    let (rho, mu, d, a) = (998.0, 1e-3, 0.02, 3.14e-4);
    for mdot in [1e-4, 5e-3, 0.05, 0.3, 3.0, -0.3, 0.0] {
        let v: f64 = mdot / (rho * a);
        let re = rho * v.abs() * d / mu;
        let want = k_of(re) * mdot * mdot.abs() / (2.0 * rho * a * a);
        rel(dp(&c, mdot, rho, mu, &DropContext::default()), want);
    }
}

#[test]
fn heated_resistance_epsilon_ntu() {
    let c = comp("heated-resistance", None, Some(1e-4));
    let (mdot, tup, cp): (f64, f64, f64) = (0.02, 300.0, 4180.0);
    let mcp = (mdot * cp).max(1e-9);
    let want = (1.0 - (-10.0 / mcp).dexp()) * mcp * (350.0 - tup);
    rel(
        c.branch_heat(mdot, tup, cp, None, None, None).unwrap(),
        want,
    );
    // mdot → 0 gracefully
    let q0 = c.branch_heat(0.0, tup, cp, None, None, None).unwrap();
    assert!(q0.is_finite() && q0.abs() < 1e-3 * 50.0 * 10.0);
    rel(
        dp(&c, mdot, 998.0, 1e-3, &DropContext::default()),
        2.0 * mdot * mdot / (2.0 * 998.0 * 1e-4 * 1e-4),
    );
}
