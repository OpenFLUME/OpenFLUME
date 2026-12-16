//! Plot chrome on the token roles: the grid recedes so the series and the
//! time cursor carry the plot.
//!
//! egui_plot paints its grid, tick labels and axis titles all in the text
//! colour (faded by spacing), which on the black plot area made the grid
//! as bright as the data.  [`show`] turns egui_plot's grid and background
//! off, shows the plot with the text colour set to
//! [`color::PLOT_AXIS_LABEL`] (`secondaryLabel`), and paints the
//! background and the grid ([`color::PLOT_GRID_MAJOR`],
//! [`color::PLOT_GRID_MINOR`]) into a slot reserved before the plot, so
//! they sit under the series and never enter the plot's auto-bounds.

use egui::{Pos2, Shape, Ui};
use egui_plot::{Plot, PlotResponse, PlotUi};

use super::tokens::{color, radius, stroke};
use crate::state::chart_math::{log_grid_marks, nice_grid_marks};

/// The smallest gap between grid lines, in points (the results plots'
/// `grid_spacing` minimum).
const GRID_MIN_SPACING: f32 = 30.0;
/// Major lines are the labelled ones: 1.3 × the minimum label spacing.
const LABEL_RATIO: f64 = 1.3;

/// What grid a plot gets.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Grid {
    None,
    Linear,
    /// Decades major, their 2…9 minor, on a log10 y axis.
    LogY,
}

/// `plot.show(ui, add)` in the token roles (see the module docs).
pub fn show<'a, R>(
    ui: &mut Ui,
    plot: Plot<'a>,
    grid: Grid,
    add: impl FnOnce(&mut PlotUi<'a>) -> R + 'a,
) -> PlotResponse<R> {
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
        let base = |span: f64, px: f32| span / f64::from(px.max(1.0)) * f64::from(GRID_MIN_SPACING);
        let line = |major: bool| {
            stroke::border(if major {
                color::PLOT_GRID_MAJOR
            } else {
                color::PLOT_GRID_MINOR
            })
        };
        for (v, m) in marks(x0, x1, base(x1 - x0, frame.width())) {
            let x = t.position_from_point_x(v);
            shapes.push(Shape::line_segment(
                [Pos2::new(x, frame.top()), Pos2::new(x, frame.bottom())],
                line(m),
            ));
        }
        let ys = if grid == Grid::LogY {
            log_grid_marks(y0, y1)
        } else {
            marks(y0, y1, base(y1 - y0, frame.height()))
        };
        for (v, m) in ys {
            let y = t.position_from_point_y(v);
            if (frame.top()..=frame.bottom()).contains(&y) {
                shapes.push(Shape::line_segment(
                    [Pos2::new(frame.left(), y), Pos2::new(frame.right(), y)],
                    line(m),
                ));
            }
        }
    }
    ui.painter().set(slot, Shape::Vec(shapes));
    resp
}

/// 1-2-5 marks, `true` for the major (labelled) ones.
fn marks(lo: f64, hi: f64, base: f64) -> Vec<(f64, bool)> {
    let all = nice_grid_marks(lo, hi, base, LABEL_RATIO);
    let top = all.iter().map(|(_, s)| *s).fold(0.0, f64::max);
    all.into_iter().map(|(v, s)| (v, s >= top)).collect()
}
