//! Result tables (the `SteadyTables` / `TransientFinalState` / `ResultTable`
//! logic of `ResultsPanel.tsx`): columns, scales, deltas, sorting and CSV.
mod common;

use common::channel_fixture::{config, steady, steady_json, transient};
use openflume_app::state::result_tables::*;
use openflume_app::state::solve::SolveOutput;
use openflume_app::state::units::{QuantityKind, UnitPreferences, si_preset};

fn units() -> UnitPreferences {
    let mut u = si_preset();
    u.set(QuantityKind::Pressure, "kPa");
    u.set(QuantityKind::Temperature, "K");
    u
}
fn headers(t: &ResultTableData) -> Vec<&str> {
    t.columns.iter().map(|c| c.header.as_str()).collect()
}

#[test]
fn steady_tables_have_the_documented_columns() {
    let cfg = config();
    let u = units();
    let r = steady();
    let tables = result_tables(
        &r,
        &TableContext {
            config: &cfg,
            units: &u,
            sig_figs: 4,
            baseline: None,
        },
    );
    let names: Vec<&str> = tables.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "steady-nodes",
            "steady-branches",
            "steady-solid-nodes",
            "steady-conductors"
        ]
    );
    let nodes = &tables[0];
    assert_eq!(
        &headers(nodes)[..5],
        [
            "Name",
            "ID",
            "Pressure (kPa)",
            "Temperature (K)",
            "Density (g/cm³)"
        ]
    );
    // optional properties only where some row carries them
    assert!(headers(nodes).iter().any(|h| h.starts_with("Quality")));
    assert!(headers(nodes).iter().any(|h| h.starts_with("Enthalpy")));
    assert!(!headers(nodes).iter().any(|h| h.starts_with("Gas volume")));
    let n1 = &nodes.rows[0];
    assert_eq!(n1[0].text, "Feed Tank");
    assert_eq!(n1[0].title.as_deref(), Some("n1"));
    assert_eq!(n1[2].text, "101.3");
    assert_eq!(n1[2].csv, "101.325");
    // n1 has no enthalpy: a dash in the cell, blank in the CSV
    let h = nodes
        .columns
        .iter()
        .position(|c| c.key == "enthalpy")
        .unwrap();
    assert_eq!(
        (
            nodes.rows[0][h].text.as_str(),
            nodes.rows[0][h].csv.as_str()
        ),
        ("—", "")
    );
    let branches = &tables[1];
    assert_eq!(
        &headers(branches)[..6],
        [
            "Name",
            "ID",
            "Mass flow (g/s)",
            "Velocity (m/s)",
            "ΔP (kPa)",
            "Re"
        ]
    );
    assert_eq!(branches.rows[0][2].text, "500"); // auto-scaled to g/s: the SI-prefix family keeps the largest value in [1, 1000)
    assert_eq!(
        tables[3]
            .columns
            .iter()
            .map(|c| c.key.as_str())
            .collect::<Vec<_>>(),
        ["name", "id", "q", "heatFlux", "heatTransferCoeff"]
    );
}

#[test]
fn baseline_adds_delta_columns_with_raw_csv_deltas() {
    let cfg = config();
    let u = units();
    let r = steady();
    let mut b = steady_json();
    b["nodes"]["n1"]["pressure"] = serde_json::json!(100325);
    let base = SolveOutput::Steady(Box::new(serde_json::from_value(b).unwrap()));
    let tables = result_tables(
        &r,
        &TableContext {
            config: &cfg,
            units: &u,
            sig_figs: 4,
            baseline: Some(&base),
        },
    );
    let nodes = &tables[0];
    assert!(headers(nodes).contains(&"ΔP (kPa)"));
    let dp = nodes.columns.iter().position(|c| c.key == "dp").unwrap();
    assert_eq!(nodes.columns[dp].csv_header, "ΔP (kPa, raw)");
    assert_eq!(nodes.rows[0][dp].text, "+1");
    assert_eq!(nodes.rows[0][dp].csv, "1");
    assert_eq!(nodes.rows[1][dp].text, "+0"); // identical runs: clamped noise
    assert!(
        nodes.rows[0][dp]
            .title
            .as_deref()
            .unwrap()
            .starts_with("Baseline: 100.3")
    );
    // a missing element in the baseline
    let mut b = steady_json();
    b["nodes"].as_object_mut().unwrap().remove("n2");
    b["conductors"] = serde_json::json!({});
    let partial = SolveOutput::Steady(Box::new(serde_json::from_value(b).unwrap()));
    let tables = result_tables(
        &r,
        &TableContext {
            config: &cfg,
            units: &u,
            sig_figs: 4,
            baseline: Some(&partial),
        },
    );
    let dp = tables[0]
        .columns
        .iter()
        .position(|c| c.key == "dp")
        .unwrap();
    assert_eq!(tables[0].rows[1][dp].text, "—");
    assert_eq!(
        tables[0].rows[1][dp].title.as_deref(),
        Some("Not present in the baseline run")
    );
    // a transient baseline never produces deltas
    let t = transient();
    let none = result_tables(
        &r,
        &TableContext {
            config: &cfg,
            units: &u,
            sig_figs: 4,
            baseline: Some(&t),
        },
    );
    assert!(!none[0].columns.iter().any(|c| c.key == "dp"));
}

#[test]
fn transient_final_state_uses_the_last_sample() {
    let cfg = config();
    let u = units();
    let t = transient();
    let tables = result_tables(
        &t,
        &TableContext {
            config: &cfg,
            units: &u,
            sig_figs: 4,
            baseline: None,
        },
    );
    assert_eq!(tables[0].name, "final-nodes");
    assert_eq!(tables[0].rows[0][2].csv, "101.25"); // last pressure sample, kPa
    let branches = &tables[1];
    assert_eq!(branches.rows[0][2].csv, "300");
    // velocity / dP / Reynolds appear as extras for transient branches
    for h in ["Velocity (m/s)", "Pressure drop (kPa)", "Reynolds"] {
        assert!(
            headers(branches).contains(&h),
            "{h}: {:?}",
            headers(branches)
        );
    }
}

#[test]
fn sorting_and_csv() {
    let cfg = config();
    let u = units();
    let r = steady();
    let t = &result_tables(
        &r,
        &TableContext {
            config: &cfg,
            units: &u,
            sig_figs: 4,
            baseline: None,
        },
    )[0];
    assert_eq!(t.sorted_order(None), [0, 1]);
    assert_eq!(t.sorted_order(Some((2, true))), [1, 0]); // pressure ascending
    assert_eq!(t.sorted_order(Some((2, false))), [0, 1]);
    assert_eq!(t.sorted_order(Some((0, true))), [0, 1]); // name: "feed tank" < "n2"
    let csv = t.csv_body(&[0, 1]);
    assert!(csv.starts_with("Name,ID,Pressure (kPa),Temperature (K)"));
    assert_eq!(
        csv.lines()
            .nth(1)
            .unwrap()
            .split(',')
            .take(3)
            .collect::<Vec<_>>(),
        ["Feed Tank", "n1", "101.325"]
    );
    let with = t.csv_with_provenance(&[0, 1], &cfg, "2026-01-01T00:00:00.000Z");
    assert!(with.starts_with("# "));
    assert!(with.contains("Name,ID,Pressure (kPa)"));
}

#[test]
fn the_time_series_csv_has_t_p_t_and_mdot_columns() {
    let cfg = config();
    let u = units();
    assert!(time_series_csv(&cfg, &steady(), &u, "x").is_none());
    let csv = time_series_csv(&cfg, &transient(), &u, "2026-01-01T00:00:00.000Z").unwrap();
    let header = csv.lines().find(|l| l.starts_with("t (")).unwrap();
    assert_eq!(
        header,
        "t (s),Feed Tank P (kPa),n2 P (kPa),Feed Tank T (K),n2 T (K),Main Pipe mdot (g/s)"
    );
    let rows: Vec<&str> = csv
        .lines()
        .skip_while(|l| !l.starts_with("t ("))
        .skip(1)
        .collect();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0], "0,101.325,100,300,299,100");
}
