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
        x_names: Vec::new(),
        groups: vec![ChartGroup {
            y_label: "Pressure (kPa)".into(),
            references: Vec::new(),
            series: vec![
                ChartSeries {
                    id: "a".into(),
                    label: "Tank · Pressure".into(),
                    color: "#56b4e9".into(),
                    dashed: false,
                    pattern: 0,
                    step: false,
                    values: vec![500.0, 400.0, f64::NAN],
                    locate: None,
                },
                ChartSeries {
                    id: "b".into(),
                    label: "Out".into(),
                    color: "#e69f00".into(),
                    dashed: true,
                    pattern: 1,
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

#[test]
fn axis_label_units_split_off_the_trailing_parenthesis() {
    assert_eq!(split_unit("Pressure (kPa)"), ("Pressure", Some("kPa")));
    assert_eq!(
        split_unit("Distance along path (m)"),
        ("Distance along path", Some("m"))
    );
    assert_eq!(split_unit("Element order"), ("Element order", None));
    assert_eq!(split_unit("Heat (rate) (W)"), ("Heat (rate)", Some("W")));
}

#[test]
fn log_axes_need_positive_data_and_gaps_replace_non_positive_samples() {
    let ok: [&[f64]; 2] = [&[1.0, 10.0, 100.0], &[2.0, f64::NAN]];
    assert!(log_scale_allowed(ok));
    let signed: [&[f64]; 1] = [&[1.0, -1.0]];
    assert!(!log_scale_allowed(signed));
    let zeros: [&[f64]; 1] = [&[0.0, 0.0]];
    assert!(!log_scale_allowed(zeros));
    let l = log10_values(&[1.0, 100.0, 0.0, -5.0, f64::NAN]);
    assert_eq!(l[0], 0.0);
    assert!((l[1] - 2.0).abs() < 1e-12);
    assert!(l[2].is_nan() && l[3].is_nan() && l[4].is_nan());
}

#[test]
fn log_grid_has_decades_and_sub_decade_steps_only_on_a_short_span() {
    let short = log_grid_marks(0.0, 2.0);
    assert!(
        short.contains(&(0.0, true))
            && short.contains(&(1.0, true))
            && short.contains(&(2.0, true))
    );
    assert!(
        short
            .iter()
            .any(|(v, d)| !*d && (v - 2f64.log10()).abs() < 1e-12)
    );
    let long = log_grid_marks(-1.0, 6.0);
    assert!(
        long.iter().all(|(_, d)| *d),
        "more than three decades: decades only"
    );
    assert_eq!(long.len(), 8);
    assert!(log_grid_marks(3.0, 1.0).is_empty());
}

#[test]
fn nice_steps_are_one_two_five_and_ticks_carry_enough_decimals() {
    assert_eq!(nice_step_at_least(0.9), 1.0);
    assert_eq!(nice_step_at_least(1.0), 1.0);
    assert_eq!(nice_step_at_least(1.1), 2.0);
    assert_eq!(nice_step_at_least(2.1), 5.0);
    assert_eq!(nice_step_at_least(5.1), 10.0);
    assert!((nice_step_at_least(0.03) - 0.05).abs() < 1e-15);
    assert_eq!(tick_decimals(5.0), 0);
    assert_eq!(tick_decimals(0.5), 1);
    assert_eq!(tick_decimals(0.2), 1);
    assert_eq!(tick_decimals(0.05), 2);
}

#[test]
fn axis_ticks_are_nice_numbers_whose_labels_never_touch() {
    let x = TickSpacing {
        min_px: 64.0,
        char_px: 7.5,
        gap_px: 12.0,
    };
    // the chilldown's 0–80 s on a wide plot: every 10 s, not every 5
    let (step, ticks) = axis_ticks(0.0, 80.0, 1000.0, x);
    assert_eq!(step, 10.0);
    assert_eq!(ticks.first(), Some(&0.0));
    assert_eq!(ticks.last(), Some(&80.0));
    // 14–27 K on a short y axis still gets several labels (the old
    // power-of-ten spacer labelled only 20)
    let y = TickSpacing {
        min_px: 40.0,
        char_px: 0.0,
        gap_px: 0.0,
    };
    assert_eq!(axis_ticks(14.0, 27.0, 200.0, y).1, vec![15.0, 20.0, 25.0]);
    // at every width, neighbouring x labels keep the gap
    for px in [120.0, 240.0, 333.0, 480.0, 760.0, 1400.0] {
        for (lo, hi) in [
            (0.0, 5.0),
            (0.0, 900.0),
            (101_325.0, 500_000.0),
            (-0.37, 0.42),
        ] {
            let (step, ticks) = axis_ticks(lo, hi, px, x);
            let gap = step / (hi - lo) * px;
            let widest = ticks
                .iter()
                .map(|v| tick_text(*v, step).chars().count())
                .max()
                .unwrap_or(0) as f64
                * x.char_px;
            assert!(
                gap >= 64.0 && gap >= widest + 12.0,
                "{lo}..{hi} over {px} px: step {step} is {gap:.0} px for {widest:.0} px labels"
            );
        }
    }
    assert!(axis_ticks(1.0, 1.0, 300.0, y).1.is_empty());
    assert_eq!(tick_text(0.30000000000000004, 0.1), "0.3");
}

#[test]
fn plot_height_fills_about_sixty_percent_of_the_window_within_bounds() {
    assert_eq!(default_plot_height(900.0, 2), 270.0);
    assert_eq!(default_plot_height(400.0, 3), 150.0);
    assert_eq!(default_plot_height(2000.0, 2), 280.0);
    assert_eq!(default_plot_height(900.0, 1), 380.0f32.min(540.0));
    assert_eq!(default_plot_height(900.0, 0), 380.0f32.min(540.0));
}

#[test]
fn the_series_palette_is_the_categorical_tokens_in_order() {
    let tokens: Vec<String> = openflume_app::state::colormap::CATEGORICAL
        .iter()
        .map(|(_, rgb)| format!("#{rgb:06x}"))
        .collect();
    assert_eq!(SERIES_PALETTE.to_vec(), tokens);
}

#[test]
fn an_element_keeps_its_colour_across_views_and_quantities() {
    use openflume_app::state::channels::{ChannelEntity, channel_key, make_channel_id};
    let key = |id: &str, field: &str| {
        channel_key(&make_channel_id(ChannelEntity::Node, id, field).unwrap())
    };
    let mut slots = SeriesSlots::default();
    // the pressure view: tank then ambient take the first two colours
    let (tp, ap) = (key("tank", "pressure"), key("ambient", "pressure"));
    let p = assign_series_colors_in(&ids(&[(&tp, None), (&ap, None)]), &mut slots);
    assert_eq!(p[&tp], SERIES_PALETTE[0]);
    assert_eq!(p[&ap], SERIES_PALETTE[1]);
    // the temperature view, the other way round: each element keeps its colour
    let (at, tt) = (key("ambient", "temperature"), key("tank", "temperature"));
    let t = assign_series_colors_in(&ids(&[(&at, None), (&tt, None)]), &mut slots);
    assert_eq!(t[&tt], p[&tp]);
    assert_eq!(t[&at], p[&ap]);
    // one element's two quantities in one chart share its colour
    let both = assign_series_colors_in(&ids(&[(&tp, None), (&tt, None)]), &mut slots);
    assert_eq!(both[&tp], both[&tt]);
}
