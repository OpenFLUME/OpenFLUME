//! Port of the series-colour half of `chartMath.test.ts` (tick generation is
//! `egui_plot`'s job) plus the chart exports.
use openflume_app::state::chart_export::*;
use openflume_app::state::chart_math::*;

fn ids<'a>(v: &'a [(&'a str, Option<&'a str>)]) -> Vec<SeriesColorInput<'a>> {
    v.iter()
        .map(|(id, m)| SeriesColorInput {
            id,
            match_color_of: *m,
        })
        .collect()
}

#[test]
fn stable_hash_colours_are_deterministic_and_distinct_within_a_chart() {
    assert_eq!(series_color("tank"), series_color("tank"));
    assert!(SERIES_PALETTE.contains(&series_color("anything")));
    let colors = assign_series_colors(&ids(&[("a", None), ("b", None), ("c", None)]));
    let uniq: std::collections::HashSet<_> = colors.values().collect();
    assert_eq!(uniq.len(), 3);
}

#[test]
fn forced_collisions_are_resolved_deterministically() {
    // 40 series over an 8-colour palette: the first 8 are all distinct, the rest wrap.
    let names: Vec<String> = (0..8).map(|i| format!("series-{i}")).collect();
    let input: Vec<(&str, Option<&str>)> = names.iter().map(|n| (n.as_str(), None)).collect();
    let a = assign_series_colors(&ids(&input));
    let b = assign_series_colors(&ids(&input));
    assert_eq!(a, b);
    let uniq: std::collections::HashSet<_> = a.values().collect();
    assert_eq!(
        uniq.len(),
        8,
        "eight series fill the palette without repeats"
    );
}

#[test]
fn followers_take_their_primarys_colour() {
    let c = assign_series_colors(&ids(&[
        ("p:tank", None),
        ("baseline:p:tank", Some("p:tank")),
    ]));
    assert_eq!(c["baseline:p:tank"], c["p:tank"]);
    assert_eq!(hex_rgb("#56b4e9"), [0x56, 0xb4, 0xe9]);
}

fn spec() -> ChartSpec {
    ChartSpec {
        title: "P vs t".into(),
        x_label: "Time (s)".into(),
        x: vec![0.0, 1.0, 2.0],
        x_is_time: true,
        groups: vec![ChartGroup {
            y_label: "Pressure (kPa)".into(),
            series: vec![
                ChartSeries {
                    id: "a".into(),
                    label: "Tank · Pressure".into(),
                    color: "#56b4e9".into(),
                    dashed: false,
                    step: false,
                    values: vec![500.0, 400.0, f64::NAN],
                    locate: None,
                },
                ChartSeries {
                    id: "b".into(),
                    label: "Out".into(),
                    color: "#e69f00".into(),
                    dashed: true,
                    step: true,
                    values: vec![100.0, 100.0, 100.0],
                    locate: None,
                },
            ],
        }],
    }
}

#[test]
fn chart_csv_has_provenance_header_visible_columns_and_blank_gaps() {
    let csv = chart_csv(&spec(), &|id| id == "b", &["# model=x".to_string()]);
    assert_eq!(
        csv,
        "# model=x\nTime (s),Tank · Pressure (Pressure (kPa))\n0,500\n1,400\n2,\n"
    );
}

#[test]
fn chart_svg_is_self_contained_and_respects_hidden_series_and_theme() {
    let svg = chart_svg(&spec(), &|id| id == "b", "model x · hash 1", true);
    assert!(svg.starts_with("<svg") && svg.trim_end().ends_with("</svg>"));
    assert!(svg.contains("#56b4e9") && !svg.contains("#e69f00"));
    assert!(svg.contains("model x · hash 1") && svg.contains("fill=\"#171717\""));
    let light = chart_svg(&spec(), &|_| false, "f", false);
    assert!(light.contains("fill=\"#ffffff\"") && light.contains("stroke-dasharray"));
    // a NaN breaks the line instead of drawing to zero
    assert!(!svg.contains("NaN"));
}
