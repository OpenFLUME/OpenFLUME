use std::any::Any;
use std::f64::consts::PI;
use std::sync::{Arc, Mutex};

use super::pipe::Pipe;
use super::{BranchComponent, ComponentResult, DropContext, SharedFluid};
use crate::closure_params::{DEFAULT_CLOSURE_PARAMS, ResolvedClosureParams};
use crate::dual::Dual;
use crate::fluids::{
    FluidError, FluidModel, FluidModelExt, FluidPhase, FluidResult, MixtureAtComposition,
    RealFluid, SatProps,
};
use crate::scalar::Scalar;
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

/// The region of a heated pipe's path at the pipe's pressure: below,
/// inside or above the saturation dome.  A state at or above the critical
/// pressure, and any state of a fluid without a saturation curve, lies in
/// one single-phase region (`Liquid` or `Vapor` as the fluid reports it)
/// with no dome edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PathRegion {
    /// Subcooled liquid, `h < h_f`.
    Liquid,
    /// Inside the dome, `h_f ≤ h ≤ h_g`, at `T = T_sat(P)`.
    Dome,
    /// Superheated vapor or gas, `h > h_g`.
    Vapor,
}

impl PathRegion {
    pub const ALL: &'static [PathRegion] =
        &[PathRegion::Liquid, PathRegion::Dome, PathRegion::Vapor];

    pub fn as_str(self) -> &'static str {
        match self {
            PathRegion::Liquid => "liquid",
            PathRegion::Dome => "dome",
            PathRegion::Vapor => "vapor",
        }
    }
}

/// The saturation states that bound the dome at the pipe's pressure:
/// the temperatures `T_sat` of the saturated-liquid (bubble) edge and
/// `T_dew` of the saturated-vapor (dew) edge \[K\], equal for a pure fluid,
/// the saturated-liquid and saturated-vapor enthalpies `h_f`, `h_g`
/// \[J/kg\] and isobaric specific heats `c_p,f`, `c_p,g` [J/(kg·K)].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DomeEdges<S> {
    pub t_sat: S,
    pub t_dew: S,
    pub h_f: S,
    pub h_g: S,
    pub cp_f: S,
    pub cp_g: S,
}

impl DomeEdges<f64> {
    fn from_saturation(sat: &SatProps) -> Self {
        DomeEdges {
            t_sat: sat.tsat,
            t_dew: sat.tsat,
            h_f: sat.hf,
            h_g: sat.hg,
            cp_f: sat.cpf,
            cp_g: sat.cpg,
        }
    }
}

/// The stream entering a heated pipe: its region, enthalpy `h` \[J/kg\],
/// temperature `t` \[K\] and isobaric specific heat `cp` [J/(kg·K)]
/// (unused in the dome).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PathInlet<S> {
    pub region: PathRegion,
    pub h: S,
    pub t: S,
    pub cp: S,
}

/// Heat \[W\] a constant-temperature wall delivers to a stream along a pipe
/// of conductance `ua` \[W/K\]: the exact solution of
/// `ṁ dh/dx = (UA/L)(T_wall − T(h))` at constant pressure with a piecewise
/// `T(h)` (see [`HeatedPipe`]).  `mdot` is the flow magnitude \[kg/s\] and
/// must be positive; `ua_dome` is the conductance of a dome piece the
/// stream starts in, `ua` that of every other piece.  `edges` are the
/// dome's bounds at the pipe's pressure, `None` for a path with no known
/// edge: a single-phase inlet then keeps its region along the whole pipe,
/// and a dome inlet stays in the dome.
///
/// Generic over [`Scalar`]: every input may carry a derivative, and the
/// result's is exact inside each region and along each region boundary that
/// the path crosses.  The derivative is one-sided where the outlet lies on a
/// dome edge.
pub fn path_heat<S: Scalar>(
    mdot: S,
    ua: S,
    ua_dome: S,
    t_wall: S,
    inlet: PathInlet<S>,
    edges: Option<&DomeEdges<S>>,
) -> S {
    let Some(e) = edges else {
        return match inlet.region {
            PathRegion::Dome => ua_dome * (t_wall - inlet.t),
            PathRegion::Liquid | PathRegion::Vapor => {
                linear_piece(mdot, ua, t_wall, inlet.t, inlet.cp, S::constant(1.0))
            }
        };
    };
    // q: heat picked up so far; r: the fraction of the length left.  A
    // single-phase region is anchored at the state it starts from (h0, t0)
    // with that state's slope 1/cp0; `from` is the region the stream left
    // to enter the current one.
    let mut q = S::constant(0.0);
    let mut r = S::constant(1.0);
    let (mut region, mut h0, mut t0, mut cp0) = (inlet.region, inlet.h, inlet.t, inlet.cp);
    let mut from: Option<PathRegion> = None;
    loop {
        match region {
            PathRegion::Liquid | PathRegion::Vapor => {
                let dt0 = t_wall - t0;
                // Heat moves the state toward the dome from the liquid
                // side, cooling from the vapor side.
                let toward_dome = match region {
                    PathRegion::Liquid => dt0.value() > 0.0,
                    _ => dt0.value() < 0.0,
                };
                if toward_dome {
                    let h_edge = if region == PathRegion::Liquid {
                        e.h_f
                    } else {
                        e.h_g
                    };
                    let dh = h_edge - h0;
                    if dh.value() * dt0.value() <= 0.0 {
                        // Already at the edge (or past it by rounding).
                        from = Some(region);
                        region = PathRegion::Dome;
                        h0 = h_edge;
                        continue;
                    }
                    // T − T_wall decays as e^{−N x/L} with T linear in h,
                    // N = UA/(ṁ c_p): the edge, where that line gives
                    // T_wall − T_e = dt0 − Δh/c_p, is reached at
                    // x/L = ln(dt0/(T_wall − T_e))/N when the ratio is
                    // positive, never when the line meets T_wall first.
                    let ratio = (dt0 - dh / cp0) / dt0;
                    if ratio.value() > 0.0 {
                        let ntu = ua / (mdot * cp0);
                        let r_edge = -ratio.ln() / ntu;
                        if r_edge.value() < r.value() {
                            q += mdot * dh;
                            r -= r_edge;
                            from = Some(region);
                            region = PathRegion::Dome;
                            h0 = h_edge;
                            continue;
                        }
                    }
                }
                return q + linear_piece(mdot, ua, t_wall, t0, cp0, r);
            }
            PathRegion::Dome if e.t_dew.value() != e.t_sat.value() => {
                // A mixture's dome: T rises from the bubble to the dew
                // temperature as the condensable boils, linear in h along
                // the chord of the two edges, c_p,d = (h_g − h_f)/(T_dew −
                // T_sat): the single-phase law of the pieces above, at the
                // slope that joins the edges.  It is the pure fluid's
                // isothermal piece in the limit T_dew → T_sat.
                let ua_d = if from.is_none() { ua_dome } else { ua };
                let cp_d = (e.h_g - e.h_f) / (e.t_dew - e.t_sat);
                let t_d = match from {
                    None => t0,
                    Some(PathRegion::Liquid) => e.t_sat,
                    Some(_) => e.t_dew,
                };
                let dt0 = t_wall - t_d;
                if dt0.value() == 0.0 {
                    return q;
                }
                let (h_edge, next, t_next, cp_next) = if dt0.value() > 0.0 {
                    (e.h_g, PathRegion::Vapor, e.t_dew, e.cp_g)
                } else {
                    (e.h_f, PathRegion::Liquid, e.t_sat, e.cp_f)
                };
                let dh = h_edge - h0;
                if dh.value() * dt0.value() > 0.0 {
                    let ratio = (dt0 - dh / cp_d) / dt0;
                    if ratio.value() > 0.0 {
                        let ntu = ua_d / (mdot * cp_d);
                        let r_edge = -ratio.ln() / ntu;
                        if r_edge.value() < r.value() {
                            q += mdot * dh;
                            r -= r_edge;
                            from = Some(PathRegion::Dome);
                            region = next;
                            h0 = h_edge;
                            t0 = t_next;
                            cp0 = cp_next;
                            continue;
                        }
                    }
                    return q + linear_piece(mdot, ua_d, t_wall, t_d, cp_d, r);
                }
                // On the edge it heads for already (or past it by rounding).
                from = Some(PathRegion::Dome);
                region = next;
                h0 = h_edge;
                t0 = t_next;
                cp0 = cp_next;
            }
            PathRegion::Dome => {
                let ua_d = if from.is_none() { ua_dome } else { ua };
                let dts = t_wall - e.t_sat;
                let s = dts.value();
                // At T_wall = T_sat, or where the dome would push the
                // stream back across the edge it entered by, the state
                // stays on that edge for the rest of the pipe.
                let stays = s == 0.0
                    || (from == Some(PathRegion::Liquid) && s < 0.0)
                    || (from == Some(PathRegion::Vapor) && s > 0.0);
                if stays {
                    return q;
                }
                let (h_edge, next, cp_next) = if s > 0.0 {
                    (e.h_g, PathRegion::Vapor, e.cp_g)
                } else {
                    (e.h_f, PathRegion::Liquid, e.cp_f)
                };
                let mut dh = h_edge - h0;
                if dh.value() * s < 0.0 {
                    dh = S::constant(0.0);
                }
                // T = T_sat: dh/dx is constant, ṁ Δh = UA (T_wall − T_sat) Δx/L.
                let g = ua_d * dts;
                if (g * r).value().abs() <= (mdot * dh).value().abs() {
                    return q + g * r;
                }
                q += mdot * dh;
                r -= mdot * dh / g;
                from = Some(PathRegion::Dome);
                region = next;
                h0 = h_edge;
                t0 = e.t_sat;
                cp0 = cp_next;
            }
        }
    }
}

/// `ṁ c_p ε (T_wall − T_0)` over the fraction `r` of the length,
/// `ε = 1 − e^{−N r}`, `N = UA/(ṁ c_p)`: the single-phase law.  At `r = 1`
/// the arithmetic is the whole-pipe ε-NTU law's, operation for operation.
fn linear_piece<S: Scalar>(mdot: S, ua: S, t_wall: S, t0: S, cp0: S, r: S) -> S {
    let ntu = ua / (mdot * cp0) * r;
    let epsilon = (-ntu).exp().rsub(1.0);
    mdot * cp0 * epsilon * (t_wall - t0)
}

/// Heated pipe: identical hydraulics to [`Pipe`] plus heat transfer to the
/// stream.
///
/// The law is the constant-wall-temperature solution of the stream's energy
/// balance in enthalpy at the inlet pressure, `ṁ dh/dx = (UA/L)(T_wall − T)`
/// (Incropera and DeWitt, _Fundamentals of Heat and Mass Transfer_, §8.3.3),
/// integrated exactly along the pipe with a piecewise `T(h)`:
///
/// * In a single-phase region `T` is linear in `h` at the slope
///   `(∂T/∂h)_P = 1/c_p` of the state the region starts from (the inlet, or
///   the saturated state where the stream leaves the dome), and
///   `Q = ṁ c_p ε (T_wall − T_0)` with `ε = 1 − e^{−N}`, `N = UA/(ṁ c_p)`.
///   A path that stays in its inlet region takes exactly this law.
/// * Inside the dome `T = T_sat(P)` while heat changes the quality:
///   `dh/dx` is constant until the stream reaches `h_g` (or `h_f` when the
///   wall cools it) or the pipe ends.
/// * A region ends where `h` reaches the dome edge, and the next region
///   continues from that saturated state over the rest of the length.  A
///   stream that the dome would push back across the edge it entered by
///   stays on that edge.
///
/// `Q` is continuous across the dome edges, and `Q → 0` with ṁ from any
/// inlet: the stream approaches `T_wall` within a vanishing length.  The
/// inlet region of a `realMixture` stream with one present component is
/// that component's; with several present components the mixture has no
/// dome edges, and a stream whose components all lie inside their domes
/// (no finite c_p) takes `UA·(T_wall − T_in)`.
///
/// Optional `boilingModel: 'miropolskii'` replaces `UA` by the
/// film-boiling coefficient `h·πDL` of the Miropolskii correlation for a
/// stream that enters the pipe inside the dome, evaluated at the inlet
/// state, over the dome piece of its path; the single-phase pieces and a
/// dome piece entered from the liquid or the vapor keep `UA`.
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
    /// The HEOS fluid of a `realMixture` stream's single present component,
    /// built on first use: its saturation curve bounds the stream's dome.
    component: Arc<Mutex<Option<(&'static str, SharedFluid)>>>,
    /// The last mixture dome edges, by the exact pressure and composition.
    mixture_edges: Arc<Mutex<Option<MixtureEdgesMemo>>>,
}

/// [`HeatedPipe::mixture_edges`]: the key (pressure and mass fractions,
/// as bits) and the edges.
type MixtureEdgesMemo = (Vec<u64>, Option<DomeEdges<f64>>);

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
            component: Arc::new(Mutex::new(None)),
            mixture_edges: Arc::new(Mutex::new(None)),
        }
    }

    /// The fluid whose saturation curve bounds the stream's dome: the
    /// stream's own fluid when it has one, the single present component of
    /// a `realMixture` stream, else `None`.
    fn saturation_fluid(&self, fluid: &SharedFluid) -> FluidResult<Option<SharedFluid>> {
        if fluid.capabilities().saturation {
            return Ok(Some(fluid.clone()));
        }
        let Some(mix) = fluid.as_any().downcast_ref::<MixtureAtComposition>() else {
            return Ok(None);
        };
        let names = mix.mixture().component_names();
        let mut present = names
            .iter()
            .zip(mix.mass_fractions())
            .filter(|(_, y)| **y > 0.0)
            .map(|(n, _)| *n);
        let (Some(name), None) = (present.next(), present.next()) else {
            return Ok(None);
        };
        let mut slot = self
            .component
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((n, f)) = slot.as_ref()
            && *n == name
        {
            return Ok(Some(f.clone()));
        }
        let f: SharedFluid = Arc::new(RealFluid::new(name)?);
        *slot = Some((name, f.clone()));
        Ok(Some(f))
    }

    /// The dome's bounds at `p`: `None` at or above the critical pressure,
    /// where no dome exists, and for a fluid without a saturation curve.
    /// Below the critical pressure a failed saturation state is an error.
    fn dome_edges(&self, fluid: &SharedFluid, p: f64) -> FluidResult<Option<DomeEdges<f64>>> {
        let Some(sat_fluid) = self.saturation_fluid(fluid)? else {
            return Ok(None);
        };
        if !(p < sat_fluid.critical_pressure()) {
            return Ok(None);
        }
        Ok(Some(DomeEdges::from_saturation(&sat_fluid.saturation(p)?)))
    }

    /// The composition adapter of a `realMixture` stream with more than one
    /// present component, whose dome edges move with its composition.
    fn several_present(fluid: &SharedFluid) -> Option<&MixtureAtComposition> {
        let mix = fluid.as_any().downcast_ref::<MixtureAtComposition>()?;
        (mix.mass_fractions().iter().filter(|y| **y > 0.0).count() > 1).then_some(mix)
    }

    /// The bubble and dew edges of mixture stream `mix` at `p`
    /// (`DaltonMixture::saturation_edges`), memoized by the exact inputs.
    fn mixture_edges(
        &self,
        mix: &MixtureAtComposition,
        p: f64,
    ) -> FluidResult<Option<DomeEdges<f64>>> {
        let mut key = vec![p.to_bits()];
        key.extend(mix.mass_fractions().iter().map(|v| v.to_bits()));
        let mut slot = self
            .mixture_edges
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((k, e)) = slot.as_ref()
            && *k == key
        {
            return Ok(*e);
        }
        let edges = mix
            .mixture()
            .saturation_edges(p, mix.mass_fractions())?
            .map(|e| DomeEdges {
                t_sat: e.bubble.t,
                t_dew: e.dew.t,
                h_f: e.bubble.h,
                h_g: e.dew.h,
                cp_f: e.bubble.cp,
                cp_g: e.dew.cp,
            });
        *slot = Some((key, edges));
        Ok(edges)
    }

    /// Branch heat of a mixture stream with several present components.
    /// Its region is the side of its enthalpy relative to the edges at `p`:
    /// a liquid carrying a gas lies below the bubble edge, where heat raises
    /// T at the components' sensible c_p.  Without edges (no single
    /// condensable, or none that can be saturated at `p`) the stream keeps
    /// one region at its own c_p; a stream with no c_p there (components
    /// inside their domes with no single saturation curve) takes
    /// `UA·(T_wall − T_in)`.
    #[allow(clippy::too_many_arguments)]
    fn mixture_heat(
        &self,
        mix: &MixtureAtComposition,
        mdot: f64,
        t_up: f64,
        cp: Option<f64>,
        p: f64,
        h: f64,
    ) -> FluidResult<f64> {
        let t_wall = self.wall_temperature;
        let Some(e) = self.mixture_edges(mix, p)? else {
            return Ok(match cp {
                Some(cp) if cp > 0.0 => linear_piece(mdot, self.ua, t_wall, t_up, cp, 1.0),
                _ => self.ua * (t_wall - t_up),
            });
        };
        let region = if h < e.h_f {
            PathRegion::Liquid
        } else if h > e.h_g {
            PathRegion::Vapor
        } else {
            PathRegion::Dome
        };
        let cp = match (region, cp) {
            (PathRegion::Dome, _) => 0.0,
            (_, Some(cp)) if cp > 0.0 => cp,
            (PathRegion::Liquid, _) => e.cp_f,
            _ => e.cp_g,
        };
        let inlet = PathInlet {
            region,
            h,
            t: t_up,
            cp,
        };
        Ok(path_heat(mdot, self.ua, self.ua, t_wall, inlet, Some(&e)))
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
        // The heat pickup vanishes with the flow: at mdot = 0 the transferred
        // heat is 0 for ANY ua (the stream reaches T_wall within a vanishing
        // length), and computing NTU there would be 0/0 = NaN when ua = 0 as
        // well.
        if !(mdot_abs > 0.0) {
            return Ok(0.0);
        }
        let t_wall = self.wall_temperature;
        if let (Some(fluid), Some(p), Some(h)) = (fluid, p, h) {
            let ph = match fluid.state_ph(p, h) {
                Ok(ph) => ph,
                Err(_) => return Ok(0.0),
            };
            if let Some(mix) = Self::several_present(fluid) {
                return Ok(self.mixture_heat(mix, mdot_abs, t_up, ph.cp, p, h)?);
            }
            let region = if ph.phase == FluidPhase::TwoPhase || ph.cp.is_none() {
                PathRegion::Dome
            } else if ph.phase == FluidPhase::Liquid {
                PathRegion::Liquid
            } else {
                PathRegion::Vapor
            };
            if region == PathRegion::Dome {
                let miropolskii = ph.phase == FluidPhase::TwoPhase
                    && self.boiling_model == Some(BoilingModel::Miropolskii)
                    && fluid.capabilities().saturation;
                let (ua_dome, edges) = if miropolskii {
                    let h_miro = (self.miropolskii_pipe_h)(
                        mdot,
                        self.pipe.diameter,
                        &**fluid,
                        p,
                        h,
                        &self.closure_params,
                    )?;
                    let a_inner = PI * self.pipe.diameter * self.pipe.length;
                    let sat = fluid.saturation(p)?;
                    (h_miro * a_inner, Some(DomeEdges::from_saturation(&sat)))
                } else {
                    (self.ua, self.dome_edges(fluid, p)?)
                };
                let inlet = PathInlet {
                    region,
                    h,
                    t: t_up,
                    cp: 0.0,
                };
                return Ok(path_heat(
                    mdot_abs,
                    self.ua,
                    ua_dome,
                    t_wall,
                    inlet,
                    edges.as_ref(),
                ));
            }
            // Only a liquid that the wall heats, or a vapor that it cools,
            // can reach the dome.
            let toward_dome = match region {
                PathRegion::Liquid => t_wall > t_up,
                _ => t_wall < t_up,
            };
            if toward_dome
                && cp > 0.0
                && let Some(edges) = self.dome_edges(fluid, p)?
            {
                let inlet = PathInlet {
                    region,
                    h,
                    t: t_up,
                    cp,
                };
                return Ok(path_heat(
                    mdot_abs,
                    self.ua,
                    self.ua,
                    t_wall,
                    inlet,
                    Some(&edges),
                ));
            }
        }
        if !(cp > 0.0) {
            return Ok(0.0);
        }
        Ok(linear_piece(mdot_abs, self.ua, t_wall, t_up, cp, 1.0))
    }
}
