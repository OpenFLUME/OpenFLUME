//! CSV encoding, the channel CSV export and export file names.
mod common;

use common::channel_fixture::{config, steady, steady_json, transient, transient_json};
use openflume_app::state::channel_export::*;
use openflume_app::state::channels::*;
use openflume_app::state::csv::*;
use openflume_app::state::provenance::{config_hash, settings_summary};
use openflume_app::state::solve::SolveOutput;
use openflume_app::state::units::{QuantityKind, UnitPreferences, metric_preset};
use serde_json::json;

const NOW: &str = "2026-01-02T03:04:05.000Z";

fn pick<'a>(
    list: &'a [ChannelDescriptor],
    e: ChannelEntity,
    id: &str,
    f: ChannelField,
) -> &'a ChannelDescriptor {
    list.iter()
        .find(|c| c.channel.entity == e && c.channel.id == id && c.channel.field == f)
        .unwrap_or_else(|| panic!("no channel {id}"))
}

fn csv_for(
    cfg: &openflume_core::schema::NetworkConfig,
    result: &SolveOutput,
    channels: &[&ChannelDescriptor],
    units: Option<&UnitPreferences>,
) -> String {
    let owned: Vec<ChannelDescriptor> = channels.iter().map(|c| (*c).clone()).collect();
    build_channels_csv(&ChannelCsvOptions {
        config: cfg,
        result: Some(result),
        channels: &owned,
        config_hash: None,
        generated_at: NOW,
        units,
    })
}

// ── csv ─────────────────────────────────────────────────────────────────

#[test]
fn quotes_separators_quotes_line_breaks_and_outer_whitespace() {
    assert_eq!(csv_text_cell("a,b"), "\"a,b\"");
    assert_eq!(csv_text_cell("a\"b"), "\"a\"\"b\"");
    assert_eq!(csv_text_cell("a\nb"), "\"a\nb\"");
    assert_eq!(csv_text_cell(" padded "), "\" padded \"");
}

#[test]
fn guards_formulas_without_converting_numeric_text() {
    assert_eq!(
        csv_text_cell("=HYPERLINK(\"x\")"),
        "\"'=HYPERLINK(\"\"x\"\")\""
    );
    assert_eq!(csv_text_cell("@SUM(A1)"), "'@SUM(A1)");
    assert_eq!(csv_text_cell("-1.25e-3"), "-1.25e-3");
    assert_eq!(csv_cell(&CsvValue::Number(-1.25e-3)), "-0.00125");
    assert_eq!(csv_cell(&CsvValue::Number(f64::NAN)), "");
}

#[test]
fn rows_and_comment_values() {
    assert_eq!(
        csv_row(&[
            CsvValue::Text("name"),
            CsvValue::Text("a,b"),
            CsvValue::Number(2.0)
        ]),
        "name,\"a,b\",2"
    );
    assert_eq!(csv_comment_value("one\r\ntwo"), "one two");
}

// ── buildChannelsCsv ────────────────────────────────────────────────────

#[test]
fn wide_format_for_same_quantity_transient_channels() {
    let (cfg, r) = (config(), transient());
    let list = list_channels(&cfg, Some(&r));
    let sel = [
        pick(&list, ChannelEntity::Node, "n1", ChannelField::Pressure),
        pick(&list, ChannelEntity::Node, "n2", ChannelField::Pressure),
    ];
    let csv = csv_for(&cfg, &r, &sel, None);
    let expected = [
        "# model=channels-fixture".to_string(),
        format!("# generated={NOW}"),
        "# mode=steady".into(), // the fixture config is a steady config; mode comes from the captured config
        format!("# settings={}", settings_summary(&cfg)),
        format!("# config_hash={}", config_hash(&cfg)),
        "# units=SI (raw solver values, no conversion applied)".into(),
        "# format=wide".into(),
        "# quantity=pressure".into(),
        "# unit=Pa".into(),
        "# time_unit=s".into(),
        "time (s),Feed Tank · Pressure (Pa),n2 · Pressure (Pa)".into(),
        "0,101325,100000".into(),
        "0.5,101300,100100".into(),
        "1,101250,100200".into(),
        String::new(),
    ]
    .join("\n");
    assert_eq!(csv, expected);
}

#[test]
fn wide_column_order_follows_input_and_duplicates_are_dropped() {
    let (cfg, r) = (config(), transient());
    let list = list_channels(&cfg, Some(&r));
    let n1 = pick(&list, ChannelEntity::Node, "n1", ChannelField::Pressure);
    let n2 = pick(&list, ChannelEntity::Node, "n2", ChannelField::Pressure);
    let csv = csv_for(&cfg, &r, &[n2, n1, n2], None);
    assert!(csv.contains("time (s),n2 · Pressure (Pa),Feed Tank · Pressure (Pa)\n"));
    assert_eq!(csv, csv_for(&cfg, &r, &[n2, n1, n2], None));
}

#[test]
fn mixed_quantities_share_the_time_column() {
    let (cfg, r) = (config(), transient());
    let list = list_channels(&cfg, Some(&r));
    let sel = [
        pick(&list, ChannelEntity::Node, "n1", ChannelField::Pressure),
        pick(&list, ChannelEntity::Node, "n1", ChannelField::Temperature),
    ];
    let csv = csv_for(&cfg, &r, &sel, None);
    assert!(csv.contains("# format=wide\n"));
    assert!(!csv.contains("# quantity=") && !csv.contains("# unit="));
    assert!(csv.contains("time (s),Feed Tank · Pressure (Pa),Feed Tank · Temperature (K)\n"));
    assert!(csv.contains("0,101325,300\n") && csv.contains("0.5,101300,301\n"));
}

#[test]
fn ragged_grids_leave_blank_cells() {
    let cfg = config();
    let mut r = match transient() {
        SolveOutput::Transient(t) => *t,
        _ => unreachable!(),
    };
    r.nodes.get_mut("n2").unwrap().pressure = vec![100000.0, f64::NAN, 100200.0];
    let r = SolveOutput::Transient(Box::new(r));
    let list = list_channels(&cfg, Some(&r));
    let sel = [
        pick(&list, ChannelEntity::Node, "n1", ChannelField::Pressure),
        pick(&list, ChannelEntity::Node, "n2", ChannelField::Pressure),
    ];
    let csv = csv_for(&cfg, &r, &sel, None);
    assert!(csv.contains("# format=wide\n"));
    assert!(csv.contains("# gaps=blank cell = no finite sample for that channel at that time\n"));
    assert!(!csv.contains("NaN"));
    assert!(
        csv.contains("0,101325,100000\n")
            && csv.contains("0.5,101300,\n")
            && csv.contains("1,101250,100200\n")
    );
}

#[test]
fn steady_scalars_are_long_rows_without_a_time_column() {
    let (cfg, r) = (config(), steady());
    let list = list_channels(&cfg, Some(&r));
    let mdot = pick(&list, ChannelEntity::Branch, "b1", ChannelField::Mdot);
    let q = pick(&list, ChannelEntity::Node, "n2", ChannelField::Quality);
    let csv = csv_for(&cfg, &r, &[mdot, q], None);
    assert!(csv.contains("# format=long\n"));
    assert!(csv.contains("channel_key,entity_kind,entity_id,field,quantity,unit,value\n"));
    assert!(csv.contains(&format!("{},branch,b1,mdot,massFlow,kg/s,0.5\n", mdot.key)));
    // the dimensionless symbol '-' is formula-guarded
    assert!(csv.contains(&format!("{},node,n2,quality,dimensionless,'-,0.5\n", q.key)));
}

#[test]
fn enthalpy_is_specific_energy_in_si() {
    let (cfg, r) = (config(), transient());
    let list = list_channels(&cfg, Some(&r));
    let h = pick(&list, ChannelEntity::Node, "n1", ChannelField::Enthalpy);
    assert_eq!(h.quantity, QuantityKind::SpecificEnergy);
    let csv = csv_for(&cfg, &r, &[h], None);
    assert!(csv.contains("# quantity=specificEnergy\n") && csv.contains("# unit=J/kg\n"));
    assert!(csv.contains("0,100000\n"));
}

#[test]
fn explicit_unit_preferences_convert_and_say_so() {
    let (cfg, r) = (config(), transient());
    let list = list_channels(&cfg, Some(&r));
    let t = pick(&list, ChannelEntity::Node, "n1", ChannelField::Temperature);
    let units = metric_preset();
    let csv = csv_for(&cfg, &r, &[t], Some(&units));
    assert!(csv.contains("# units=converted from SI per supplied unit preferences\n"));
    assert!(csv.contains("(°C)"), "{csv}");
    assert!(csv.contains("0,26.85\n"), "{csv}");
}

#[test]
fn skips_unresolvable_channels_and_reports_them() {
    let (cfg, r) = (config(), transient());
    let list = list_channels(&cfg, Some(&r));
    let steady_only = ChannelDescriptor {
        channel: ChannelId::new(ChannelEntity::Branch, "ghost", ChannelField::Mdot),
        key: channel_key(&ChannelId::new(
            ChannelEntity::Branch,
            "ghost",
            ChannelField::Mdot,
        )),
        label: "Ghost · Mass flow".into(),
        element_label: "Ghost".into(),
        quantity: QuantityKind::MassFlow,
        availability: ChannelAvailability::Both,
        signed: true,
    };
    let mdot = pick(&list, ChannelEntity::Branch, "b1", ChannelField::Mdot).clone();
    let owned = [steady_only.clone(), mdot];
    let csv = build_channels_csv(&ChannelCsvOptions {
        config: &cfg,
        result: Some(&r),
        channels: &owned,
        config_hash: None,
        generated_at: NOW,
        units: None,
    });
    assert!(csv.contains(&format!("# skipped={}\n", steady_only.key)));
    assert!(csv.contains("time (s),Main Pipe · Mass flow (kg/s)\n") && csv.contains("0,0.1\n"));
    // a non-finite steady scalar is skipped and never printed
    let mut s = match steady() {
        SolveOutput::Steady(s) => *s,
        _ => unreachable!(),
    };
    s.branches.get_mut("b1").unwrap().mdot = f64::NAN;
    let s = SolveOutput::Steady(Box::new(s));
    let all = list_channels(&cfg, Some(&s));
    let refs: Vec<&ChannelDescriptor> = all.iter().collect();
    assert!(!csv_for(&cfg, &s, &refs, None).contains("NaN"));
}

#[test]
fn hostile_ids_and_labels_are_guarded() {
    let mut cfg_json = serde_json::to_value(config()).unwrap();
    cfg_json["nodes"].as_array_mut().unwrap().push(json!({
        "id": "n,evil", "label": "=HYPERLINK(\"http://evil\")", "type": "internal", "x": 300, "y": 0, "volume": 0.01
    }));
    let cfg = common::decode(cfg_json);
    let mut t = transient_json();
    t["nodes"]["n,evil"] =
        json!({ "pressure": [1, 2, 3], "temperature": [1, 2, 3], "density": [1, 2, 3] });
    let r = SolveOutput::Transient(Box::new(serde_json::from_value(t).unwrap()));
    let list = list_channels(&cfg, Some(&r));
    let evil = pick(&list, ChannelEntity::Node, "n,evil", ChannelField::Pressure);
    let csv = csv_for(
        &cfg,
        &r,
        &[
            evil,
            pick(&list, ChannelEntity::Node, "n1", ChannelField::Temperature),
        ],
        None,
    );
    assert!(
        csv.contains("time (s),\"'=HYPERLINK(\"\"http://evil\"\") · Pressure (Pa)\","),
        "{csv}"
    );
    let mut s = steady_json();
    s["nodes"]["n,evil"] = json!({ "pressure": 1, "temperature": 1, "density": 1 });
    let sr = SolveOutput::Steady(Box::new(serde_json::from_value(s).unwrap()));
    let sl = list_channels(&cfg, Some(&sr));
    let e = pick(&sl, ChannelEntity::Node, "n,evil", ChannelField::Pressure);
    let long = csv_for(&cfg, &sr, &[e], None);
    assert!(
        long.contains(&format!(
            "{},node,\"n,evil\",pressure,pressure,Pa,1\n",
            e.key
        )),
        "{long}"
    );
}

#[test]
fn provenance_uses_the_captured_hash_when_given() {
    let (cfg, r) = (config(), transient());
    let list = list_channels(&cfg, Some(&r));
    let owned = [pick(&list, ChannelEntity::Node, "n1", ChannelField::Pressure).clone()];
    let csv = build_channels_csv(&ChannelCsvOptions {
        config: &cfg,
        result: Some(&r),
        channels: &owned,
        config_hash: Some("deadbeefdeadbeef"),
        generated_at: NOW,
        units: None,
    });
    assert!(
        csv.contains("# config_hash=deadbeefdeadbeef\n")
            && csv.contains("# model=channels-fixture\n")
    );
}

#[test]
fn an_empty_selection_yields_comments_and_the_long_header() {
    let (cfg, r) = (config(), steady());
    let csv = csv_for(&cfg, &r, &[], None);
    assert!(csv.contains("# format=long\n"));
    assert!(csv.ends_with("channel_key,entity_kind,entity_id,field,quantity,unit,time,value\n"));
}

// ── filenames ───────────────────────────────────────────────────────────

#[test]
fn export_filenames_are_safe_and_deterministic() {
    let mut c = config();
    c.meta.name = "ctx-fixture".into();
    let f =
        |c: Option<&openflume_core::schema::NetworkConfig>, n, k| channels_export_filename(c, n, k);
    assert_eq!(
        f(Some(&c), 3, ChannelsExportKind::View),
        "ctx-fixture-channels-3.csv"
    );
    assert_eq!(
        f(Some(&c), 0, ChannelsExportKind::View),
        "ctx-fixture-channels-0.csv"
    );
    assert_eq!(
        f(Some(&c), 12, ChannelsExportKind::All),
        "ctx-fixture-all-channels-12.csv"
    );
    c.meta.name = "My Model! / cryo ① v2".into();
    assert_eq!(
        f(Some(&c), 12, ChannelsExportKind::View),
        "My-Model-cryo-v2-channels-12.csv"
    );
    c.meta.name = "🚀🚀".into();
    assert_eq!(
        f(Some(&c), 1, ChannelsExportKind::View),
        "network-channels-1.csv"
    );
    c.meta.name = String::new();
    assert_eq!(
        f(Some(&c), 1, ChannelsExportKind::View),
        "network-channels-1.csv"
    );
    assert_eq!(
        f(None, 2, ChannelsExportKind::View),
        "network-channels-2.csv"
    );
    c.meta.name = "a".repeat(80);
    assert_eq!(
        f(Some(&c), 1, ChannelsExportKind::View),
        format!("{}-channels-1.csv", "a".repeat(48))
    );
}

/// A composition channel names its component in the field cell, and a
/// partial pressure converts like every other pressure.
#[test]
fn composition_channels_export_with_their_component_in_display_units() {
    let cfg = config();
    let mut v = steady_json();
    v["nodes"]["n2"]["partialPressures"] = json!({ "he": 7.0e5 });
    v["nodes"]["n2"]["massFractions"] = json!({ "he": 0.25 });
    let r = SolveOutput::Steady(Box::new(serde_json::from_value(v).unwrap()));
    let list = list_channels(&cfg, Some(&r));
    let pp = pick(
        &list,
        ChannelEntity::Node,
        "n2",
        ChannelField::PartialPressure,
    );
    let y = pick(&list, ChannelEntity::Node, "n2", ChannelField::MassFraction);
    let units = metric_preset();
    let csv = csv_for(&cfg, &r, &[pp, y], Some(&units));
    assert!(
        csv.contains(&format!(
            "{},node,n2,partialPressure[he],pressure,bar,7\n",
            pp.key
        )),
        "{csv}"
    );
    assert!(
        csv.contains(&format!(
            "{},node,n2,massFraction[he],dimensionless,'-,0.25\n",
            y.key
        )),
        "{csv}"
    );
}
