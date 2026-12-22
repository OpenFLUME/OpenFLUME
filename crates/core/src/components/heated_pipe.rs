use crate::math::DetMath;
use std::any::Any;
use std::f64::consts::PI;

use super::pipe::Pipe;
use super::{BranchComponent, ComponentResult, DropContext, SharedFluid};
use crate::closure_params::{DEFAULT_CLOSURE_PARAMS, ResolvedClosureParams};
use crate::dual::Dual;
use crate::fluids::{FluidError, FluidModel, FluidModelExt, FluidPhase, FluidResult};
use crate::schema::BoilingModel;

/// Seam for the Miropolskii film-boiling pipe heat-transfer coefficient
/// (`correlations::miropolskiiPipeH`): `h` [W/m²K] for a pipe of `diameter`
/// carrying `mdot` at the node state `(P, h)`.
///
/// [`HeatedPipe`] takes the function as a value (so component tests can inject
/// a stub); the registry passes [`crate::correlations::miropolskii_pipe_h`].
pub type MiropolskiiPipeH = fn(
    mdot: f64,
    diameter: f64,
    fluid: &dyn FluidModel,
    p: f64,
    h_node: f64,
    closure: &ResolvedClosureParams,
) -> FluidResult<f64>;

/// Test stub for [`MiropolskiiPipeH`]: fails loudly instead of inventing a
/// heat-transfer coefficient.  Production wiring uses
/// [`crate::correlations::miropolskii_pipe_h`].
pub fn miropolskii_pipe_h_stub(
    _mdot: f64,
    _diameter: f64,
    _fluid: &dyn FluidModel,
    _p: f64,
    _h_node: f64,
    _closure: &ResolvedClosureParams,
) -> FluidResult<f64> {
    Err(FluidError::unsupported(
        "Miropolskii boiling correlation is not available (stub)",
    ))
}

/// Heated pipe: identical hydraulics to [`Pipe`] plus heat transfer to the
/// stream.
///
/// `Q = ṁ·cp·(T_out − T_in)` with `T_out = T_wall − (T_wall − T_in)·exp(−UA/(ṁ·cp))`.
/// At ṁ→0, Q→0 smoothly.  Optional `boilingModel: 'miropolskii'` replaces the
/// crude UA·ΔT two-phase fallback with the Miropolskii film-boiling
/// correlation.
///
/// The law is the constant-wall-temperature solution of the stream's energy
/// balance in enthalpy, `ṁ dh/dx = (UA/L)(T_wall − T)`, with `T` linear in
/// `h` at the inlet slope `(∂T/∂h)_P = 1/c_p` (Incropera and DeWitt,
/// _Fundamentals of Heat and Mass Transfer_, §8.3.3):
/// `Q = UA·(T_wall − T_in)·(1 − e^{−N})/N` with `N = UA·(∂T/∂h)_P/ṁ`.  Inside
/// a saturation dome `T` is fixed by `P` while heat changes the quality, so
/// `(∂T/∂h)_P = 0`, c_p has no finite value, and the law takes its `N → 0`
/// value `Q = UA·(T_wall − T_sat)`: the limit of `ṁ c_p ε` as c_p → ∞.  This
/// holds for a real fluid in its dome and for a `realMixture` whose present
/// components all lie inside their domes, which reports a vapor phase but no
/// c_p (`PHState::cp` is `None` only in a dome).
///
/// A `HeatedPipe` wraps a [`Pipe`]; `as_pipe` exposes the inner pipe wherever
/// the solver special-cases pipes.
#[derive(Debug, Clone)]
pub struct HeatedPipe {
    pub pipe: Pipe,
    pub ua: f64,
    pub wall_temperature: f64,
    pub boiling_model: Option<BoilingModel>,
    /// Resolved closure constants for the boiling-correlation branch
    /// (friction comes via the inner pipe; default = published values).
    pub closure_params: ResolvedClosureParams,
    miropolskii_pipe_h: MiropolskiiPipeH,
}

impl HeatedPipe {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        length: f64,
        diameter: f64,
        roughness: f64,
        elevation_change: f64,
        ua: f64,
        wall_temperature: f64,
        boiling_model: Option<BoilingModel>,
        closure_params: Option<&ResolvedClosureParams>,
        miropolskii_pipe_h: MiropolskiiPipeH,
    ) -> Self {
        let mut pipe =
            Pipe::new(length, diameter, roughness).with_elevation_change(elevation_change);
        if let Some(c) = closure_params {
            pipe = pipe.with_friction_params(c.swamee_jain);
        }
        Self {
            pipe,
            ua,
            wall_temperature,
            boiling_model,
            closure_params: closure_params.copied().unwrap_or(DEFAULT_CLOSURE_PARAMS),
            miropolskii_pipe_h,
        }
    }
}

impl BranchComponent for HeatedPipe {
    fn type_name(&self) -> &'static str {
        "heatedPipe"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn as_pipe(&self) -> Option<&Pipe> {
        Some(&self.pipe)
    }

    fn pressure_drop(
        &self,
        mdot: f64,
        rho: f64,
        mu: f64,
        ctx: &DropContext<'_>,
    ) -> ComponentResult<f64> {
        self.pipe.pressure_drop(mdot, rho, mu, ctx)
    }

    fn supports_dual(&self) -> bool {
        true
    }

    fn pressure_drop_dual(
        &self,
        mdot: Dual,
        rho: Dual,
        mu: Dual,
        ctx: &DropContext<'_>,
    ) -> ComponentResult<Dual> {
        self.pipe.pressure_drop_dual(mdot, rho, mu, ctx)
    }

    fn area(&self) -> Option<f64> {
        self.pipe.area()
    }

    fn area_out(&self) -> Option<f64> {
        self.pipe.area_out()
    }

    fn elevation_change(&self) -> f64 {
        self.pipe.elevation_change
    }

    fn has_branch_heat(&self) -> bool {
        true
    }

    fn branch_heat(
        &self,
        mdot: f64,
        t_up: f64,
        cp: f64,
        fluid: Option<&SharedFluid>,
        p: Option<f64>,
        h: Option<f64>,
    ) -> ComponentResult<f64> {
        let mdot_abs = mdot.abs();
        if let (Some(fluid), Some(p), Some(h)) = (fluid, p, h) {
            let ph = match fluid.state_ph(p, h) {
                Ok(ph) => ph,
                Err(_) => return Ok(0.0),
            };
            let dome = ph.phase == FluidPhase::TwoPhase;
            if dome || ph.cp.is_none() {
                if dome
                    && self.boiling_model == Some(BoilingModel::Miropolskii)
                    && fluid.capabilities().saturation
                {
                    let h_miro = (self.miropolskii_pipe_h)(
                        mdot,
                        self.pipe.diameter,
                        &**fluid,
                        p,
                        h,
                        &self.closure_params,
                    )?;
                    let a_inner = PI * self.pipe.diameter * self.pipe.length;
                    let t_sat = fluid.saturation_temperature(p)?;
                    return Ok(h_miro * a_inner * (self.wall_temperature - t_sat));
                }
                // N = 0: the stream stays at T_sat while the heat changes
                // its quality.
                return Ok(self.ua * (self.wall_temperature - t_up));
            }
        }
        // ε-NTU heat pickup vanishes with the flow: at mdot = 0 the
        // transferred heat is 0 for ANY ua (lim ṁ·cp·ε → 0), and computing NTU
        // there would be 0/0 = NaN when ua = 0 as well.
        if !(mdot_abs > 0.0) || !(cp > 0.0) {
            return Ok(0.0);
        }
        let ntu = self.ua / (mdot_abs * cp);
        let epsilon = 1.0 - (-ntu).dexp();
        Ok(mdot_abs * cp * epsilon * (self.wall_temperature - t_up))
    }
}
