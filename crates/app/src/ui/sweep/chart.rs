//! The summary charts of the Sweep workspace (`egui_plot`): one chosen result
//! metric against the swept value, drawn for a job's completed variants, and the
//! tiny sparkline in a job's header.
//!
//! A numeric sweep plots the metric against the config-native value (unit in the
//! axis title); an option sweep has no meaningful ordering of its x values, so it
//! draws bars per option, labelled with the frozen option names.

use egui::{Color32, Id, RichText, Ui};
use egui_plot::{Bar, BarChart, Line, Plot, PlotPoints, Points};

use crate::state::format::{ScaleChoice, format_sig, resolve_scale};
use crate::state::sweep::{SolveJob, SolveJobStatus, SummaryMode, SweepValue, SweepVariantRecord};
use crate::state::units::{QuantityKind, UnitPreferences};
use crate::ui::theme;

/// What the summary chart plots against the swept value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Metric {
    #[default]
    PeakMassFlow,
    PressureMax,
    PressureMin,
    TemperatureMax,
    TemperatureMin,
    /// Newton iterations (steady) or accepted steps (transient).
    SolverWork,
    DurationMs,
}

pub const METRICS: [Metric; 7] = [
    Metric::PeakMassFlow,
    Metric::PressureMax,
    Metric::PressureMin,
    Metric::TemperatureMax,
    Metric::TemperatureMin,
    Metric::SolverWork,
    Metric::DurationMs,
];

impl Metric {
    pub fn label(self) -> &'static str {
        match self {
            Metric::PeakMassFlow => "Peak |mdot|",
            Metric::PressureMax => "Pressure max",
            Metric::PressureMin => "Pressure min",
            Metric::TemperatureMax => "Temperature max",
            Metric::TemperatureMin => "Temperature min",
            Metric::SolverWork => "Iterations / steps",
            Metric::DurationMs => "Solve duration",
        }
    }

    /// The quantity kind of the metric's SI values; `None` for plain counts.
    pub fn kind(self) -> Option<QuantityKind> {
        match self {
            Metric::PeakMassFlow => Some(QuantityKind::MassFlow),
            Metric::PressureMax | Metric::PressureMin => Some(QuantityKind::Pressure),
            Metric::TemperatureMax | Metric::TemperatureMin => Some(QuantityKind::Temperature),
            Metric::SolverWork | Metric::DurationMs => None,
        }
    }
}

/// The metric's SI value for one variant (`None` unless it completed with a
/// summary that carries it).
pub fn metric_value(metric: Metric, v: &SweepVariantRecord) -> Option<f64> {
    if v.status != SolveJobStatus::Completed {
        return None;
    }
    let s = v.summary.as_ref()?;
    let x = match metric {
        Metric::PeakMassFlow => s.peak_abs_mass_flow,
        Metric::PressureMax => s.pressure.map(|e| e.max),
        Metric::PressureMin => s.pressure.map(|e| e.min),
        Metric::TemperatureMax => s.temperature.map(|e| e.max),
        Metric::TemperatureMin => s.temperature.map(|e| e.min),
        Metric::SolverWork => match s.mode {
            SummaryMode::Steady => s.iterations.map(f64::from),
            SummaryMode::Transient => s.steps.map(f64::from),
        },
        Metric::DurationMs => v.duration_ms,
    };
    x.filter(|x| x.is_finite())
}

/// `(x, y)` points of a metric over a job's completed variants: the swept value
/// for a numeric sweep, the variant index for an option sweep.
pub fn metric_points(job: &SolveJob, metric: Metric) -> Vec<(f64, f64)> {
    job.variants
        .iter()
        .filter_map(|v| {
            let y = metric_value(metric, v)?;
            let x = match &v.value {
                SweepValue::Number(n) => *n,
                SweepValue::Option(_) => v.index as f64,
            };
            Some((x, y))
        })
        .collect()
}

/// The display scale of a metric over a job (one unit for the whole chart).
pub fn metric_scale(
    job: &SolveJob,
    metric: Metric,
    prefs: &UnitPreferences,
) -> Option<ScaleChoice> {
    let kind = metric.kind()?;
    let values: Vec<f64> = job
        .variants
        .iter()
        .filter_map(|v| metric_value(metric, v))
        .collect();
    Some(resolve_scale(&values, kind, Some(prefs.get(kind))))
}

fn y_title(metric: Metric, scale: Option<&ScaleChoice>) -> String {
    match (metric, scale) {
        (m, Some(s)) if s.unit_label() != "-" => format!("{} ({})", m.label(), s.unit_label()),
        (Metric::DurationMs, _) => "Solve duration (ms)".into(),
        (m, _) => m.label().into(),
    }
}

/// The summary chart of one job.  Returns false when there is nothing to draw
/// (fewer than one completed variant carrying the metric).
pub fn summary_chart(
    ui: &mut Ui,
    job: &SolveJob,
    metric: Metric,
    prefs: &UnitPreferences,
    x_title: &str,
) -> bool {
    let scale = metric_scale(job, metric, prefs);
    let convert = |y: f64| scale.as_ref().map_or(y, |s| s.convert(y));
    let points: Vec<(f64, f64)> = metric_points(job, metric)
        .into_iter()
        .map(|(x, y)| (x, convert(y)))
        .collect();
    if points.is_empty() {
        return false;
    }
    let id = Id::unique(("sweep-chart", &job.id, metric.label()));
    let color = theme::INFO;
    let title = y_title(metric, scale.as_ref());
    if job.sweep.is_options() {
        let names: Vec<(f64, String)> = job
            .variants
            .iter()
            .map(|v| {
                (
                    v.index as f64,
                    v.value_label
                        .clone()
                        .unwrap_or_else(|| format!("{}", v.index + 1)),
                )
            })
            .collect();
        let bars: Vec<Bar> = points
            .iter()
            .map(|(x, y)| {
                let name = names
                    .iter()
                    .find(|(i, _)| i == x)
                    .map_or(String::new(), |(_, n)| n.clone());
                Bar::new(*x, *y).width(0.6).name(name).fill(color)
            })
            .collect();
        let names2 = names.clone();
        let plot = Plot::new(id)
            .height(190.0)
            .allow_scroll(false)
            .y_axis_label(title)
            .y_axis_formatter(|mark, _| format_sig(mark.value, 4))
            .x_axis_formatter(move |mark, _| {
                names2
                    .iter()
                    .find(|(i, _)| (*i - mark.value).abs() < 1e-9)
                    .map_or(String::new(), |(_, n)| n.clone())
            });
        crate::ui::plot_grid::show(ui, plot, crate::ui::plot_grid::Grid::Linear, |plot_ui| {
            plot_ui.bar_chart(BarChart::new(metric.label(), bars));
        });
    } else {
        let pts: Vec<[f64; 2]> = points.iter().map(|(x, y)| [*x, *y]).collect();
        let plot = Plot::new(id)
            .height(190.0)
            .allow_scroll(false)
            .allow_double_click_reset(true)
            .x_axis_label(x_title)
            .y_axis_label(title)
            .x_axis_formatter(|mark, _| format_sig(mark.value, 4))
            .y_axis_formatter(|mark, _| format_sig(mark.value, 4))
            .show_axes([true, true]);
        crate::ui::plot_grid::show(ui, plot, crate::ui::plot_grid::Grid::Linear, |plot_ui| {
            plot_ui.line(
                Line::new(metric.label(), PlotPoints::from(pts.clone()))
                    .color(color)
                    .width(1.6_f32),
            );
            plot_ui.points(
                Points::new(metric.label(), PlotPoints::from(pts))
                    .color(color)
                    .radius(3.5_f32),
            );
        });
    }
    true
}

/// A header-sized trend of the peak |ṁ| across a job's completed variants.
pub fn sparkline(ui: &mut Ui, job: &SolveJob) {
    let pts: Vec<[f64; 2]> = metric_points(job, Metric::PeakMassFlow)
        .into_iter()
        .map(|(x, y)| [x, y])
        .collect();
    if pts.len() < 2 {
        return;
    }
    let color: Color32 = theme::TEXT_2;
    Plot::new(Id::unique(("sweep-spark", &job.id)))
        .width(110.0)
        .height(26.0)
        .show_axes([false, false])
        .show_grid([false, false])
        .allow_zoom(false)
        .allow_drag(false)
        .allow_scroll(false)
        .allow_boxed_zoom(false)
        .allow_double_click_reset(false)
        .show_x(false)
        .show_y(false)
        .show_background(false)
        .set_margin_fraction(egui::vec2(0.05, 0.2))
        .show(ui, |plot_ui| {
            plot_ui.line(
                Line::new("peak |mdot|", PlotPoints::from(pts))
                    .color(color)
                    .width(1.4_f32),
            );
        });
}

/// The metric selector row of the chart.
pub fn metric_picker(ui: &mut Ui, metric: &mut Metric) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Chart").small().color(theme::TEXT_3));
        for m in METRICS {
            if ui.selectable_label(*metric == m, m.label()).clicked() {
                *metric = m;
            }
        }
    });
}
