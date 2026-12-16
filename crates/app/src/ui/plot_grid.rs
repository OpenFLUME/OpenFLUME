//! Plot chrome on the token roles: the grid recedes so the series and the
//! time cursor carry the plot.
//!
//! egui_plot paints its grid, tick labels and axis titles all in the text
//! colour (faded by spacing), which on the black plot area made the grid
//! as bright as the data.  [`show`] turns egui_plot's grid and background
//! off, shows the plot with the text colour set to
//! [`color::PLOT_AXIS_LABEL`] (`secondaryLabel`), and paints the
//! background and the grid ([`color::PLOT_GRID_MAJOR`]) into a slot
//! reserved before the plot, so they sit under the series and never enter
//! the plot's auto-bounds.
//!
//! **Ticks.** One rule places the tick labels and the grid lines:
//! [`axis_ticks`] picks the smallest 1-2-5 step whose ticks are
//! [`plot::X_TICK_MIN_SPACING`] / [`plot::Y_TICK_MIN_SPACING`] apart and
//! whose x labels never touch.  A line is drawn at every tick and nowhere
//! else (no minor grid: it read as graph paper and competed with the data).
//! [`ticked`] installs the rule as the plot's spacers, so egui_plot labels
//! exactly the ticks [`show`] draws.

use egui::{Pos2, Shape, Ui};
use egui_plot::{GridInput, GridMark, Plot, PlotResponse, PlotUi};

use super::tokens::{color, plot, radius, stroke};
use crate::state::chart_math::{TickSpacing, axis_ticks, log_grid_marks};

/// What grid a plot gets.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Grid {
    None,
    Linear,
    /// Decades (and their 2× and 5× when there is room) on a log10 y axis.
    LogY,
}

/// The tick spacing of the x and y axes for the tick font of `ui`
/// (egui_plot labels ticks in the body style).
pub fn spacing(ui: &Ui) -> (TickSpacing, TickSpacing) {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let digit = ui.fonts_mut(|f| f.glyph_width(&font, '0'));
    (
        TickSpacing {
            min_px: f64::from(plot::X_TICK_MIN_SPACING),
            char_px: f64::from(digit),
            gap_px: f64::from(plot::TICK_LABEL_GAP),
        },
        TickSpacing {
            min_px: f64::from(plot::Y_TICK_MIN_SPACING),
            char_px: 0.0,
            gap_px: 0.0,
        },
    )
}

/// `input`'s ticks as egui_plot marks (every one labelled).  [`ticked`] sets
/// the grid spacing to one point, so `base_step_size` is the data per point.
fn marks(input: &GridInput, sp: TickSpacing) -> Vec<GridMark> {
    let (lo, hi) = input.bounds;
    let px = (hi - lo) / input.base_step_size.max(f64::MIN_POSITIVE);
    let (step, ticks) = axis_ticks(lo, hi, px, sp);
    ticks
        .into_iter()
        .map(|value| GridMark {
            value,
            step_size: step,
        })
        .collect()
}

/// The 2× and 5× marks of a log axis are kept when a decade spans enough
/// points for them.
pub fn log_marks(lo: f64, hi: f64, px: f64) -> Vec<(f64, bool)> {
    // Under a decade the decades and their 2× and 5× leave one tick or
    // none (225–500 kPa had only "500"): 1-2-5 ticks of the values, placed
    // at their logarithms.
    if hi - lo < 1.0 {
        let sp = TickSpacing {
            min_px: f64::from(plot::Y_TICK_MIN_SPACING),
            char_px: 0.0,
            gap_px: 0.0,
        };
        let (a, b) = (10f64.powf(lo), 10f64.powf(hi));
        return axis_ticks(a, b, px, sp)
            .1
            .into_iter()
            .filter(|v| *v > 0.0)
            .map(|v| (v.log10(), true))
            .collect();
    }
    let decade_px = px / (hi - lo).max(f64::MIN_POSITIVE);
    // log10(2) is the tightest gap, between the decade and its 2×.
    let minors = decade_px * 2f64.log10() >= f64::from(plot::LOG_MINOR_MIN_SPACING);
    log_grid_marks(lo, hi)
        .into_iter()
        .filter(|(_, decade)| *decade || minors)
        .collect()
}

/// `plot` with the tick rule as its spacers: x always, y unless `log_y`
/// (a log axis takes [`log_marks`]).
pub fn ticked<'a>(plot: Plot<'a>, x: TickSpacing, y: TickSpacing, log_y: bool) -> Plot<'a> {
    let plot = plot
        .grid_spacing(1.0..=1.0)
        .x_grid_spacer(move |input| marks(&input, x));
    if log_y {
        plot.y_grid_spacer(|input| {
            let (lo, hi) = input.bounds;
            let px = (hi - lo) / input.base_step_size.max(f64::MIN_POSITIVE);
            log_marks(lo, hi, px)
                .into_iter()
                .map(|(value, decade)| GridMark {
                    value,
                    step_size: if decade { 1.0 } else { 0.3 },
                })
                .collect()
        })
    } else {
        plot.y_grid_spacer(move |input| marks(&input, y))
    }
}

/// `plot.show(ui, add)` in the token roles (see the module docs).
pub fn show<'a, R>(
    ui: &mut Ui,
    plot: Plot<'a>,
    grid: Grid,
    add: impl FnOnce(&mut PlotUi<'a>) -> R + 'a,
) -> PlotResponse<R> {
    show_with_cursor(ui, plot, grid, None, add)
}

/// [`show`] with a time cursor at `cursor = (x, hot)`: an accent line under
/// the series (1 px, 2 while `hot`), kept a whole pixel inside the data area
/// so it shows at either end of the run.
pub fn show_with_cursor<'a, R>(
    ui: &mut Ui,
    plot: Plot<'a>,
    grid: Grid,
    cursor: Option<(f64, bool)>,
    add: impl FnOnce(&mut PlotUi<'a>) -> R + 'a,
) -> PlotResponse<R> {
    let (sx, sy) = spacing(ui);
    let slot = ui.painter().add(Shape::Noop);
    let resp = ui
        .scope(|ui| {
            ui.visuals_mut().override_text_color = Some(color::PLOT_AXIS_LABEL);
            plot.show_grid([false, false])
                .show_background(false)
                .show(ui, add)
        })
        .inner;
    let t = &resp.transform;
    let frame = *t.frame();
    let mut shapes = vec![Shape::rect_filled(frame, radius::NONE, color::BACKGROUND)];
    if grid != Grid::None {
        let b = t.bounds();
        let (x0, x1, y0, y1) = (b.min()[0], b.max()[0], b.min()[1], b.max()[1]);
        let line = stroke::border(color::PLOT_GRID_MAJOR);
        let p = ui.painter();
        for v in axis_ticks(x0, x1, f64::from(frame.width()), sx).1 {
            let x = p.round_to_pixel_center(t.position_from_point_x(v));
            shapes.push(Shape::line_segment(
                [Pos2::new(x, frame.top()), Pos2::new(x, frame.bottom())],
                line,
            ));
        }
        let ys: Vec<f64> = if grid == Grid::LogY {
            log_marks(y0, y1, f64::from(frame.height()))
                .into_iter()
                .map(|(v, _)| v)
                .collect()
        } else {
            axis_ticks(y0, y1, f64::from(frame.height()), sy).1
        };
        for v in ys {
            let y = p.round_to_pixel_center(t.position_from_point_y(v));
            if (frame.top()..=frame.bottom()).contains(&y) {
                shapes.push(Shape::line_segment(
                    [Pos2::new(frame.left(), y), Pos2::new(frame.right(), y)],
                    line,
                ));
            }
        }
    }
    if let Some((x, hot)) = cursor {
        let w = if hot { stroke::FOCUS } else { stroke::BORDER };
        let p = ui.painter();
        let raw = t.position_from_point_x(x);
        // Off a zoomed view the cursor is not drawn (never pinned to an edge).
        if (frame.left() - 1.0..=frame.right() + 1.0).contains(&raw) {
            let x = raw.clamp(frame.left() + w / 2.0, frame.right() - w / 2.0);
            let x = if hot {
                x.round()
            } else {
                p.round_to_pixel_center(x)
            };
            shapes.push(Shape::line_segment(
                [Pos2::new(x, frame.top()), Pos2::new(x, frame.bottom())],
                egui::Stroke::new(w, color::PLOT_CURSOR),
            ));
        }
    }
    ui.painter().set(slot, Shape::Vec(shapes));
    resp
}
