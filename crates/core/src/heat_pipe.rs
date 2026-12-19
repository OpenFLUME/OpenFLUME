//! Capillary-driven cylindrical heat pipe: thermal-resistance network and
//! transport limits.
//!
//! The conductor joins an evaporator node (`from`) and a condenser node
//! (`to`).  Below its governing transport limit the pipe is a conductance
//! G = N / ΣR from the series resistance network of Reay, Kew & McGlen
//! (Heat Pipes, 6th ed., 2014, ch. 2) and Faghri (Heat Pipe Science
//! and Technology, 2nd ed., 2016, ch. 4):
//!
//! - wall, radial, at each end: R_w = ln(r_o/r_i) / (2π k_w L)
//! - liquid-saturated wick, radial, at each end: R_wk = ln(r_i/r_v) / (2π k_eff L)
//! - vapor, axial, from the Clausius–Clapeyron relation applied to the
//!   laminar vapor pressure drop: R_v = 8 μ_v L_eff T_v / (π r_v⁴ ρ_v² h_fg²)
//!
//! Interface (evaporation and condensation) resistances and axial
//! conduction in the wall are neglected, as in both references.
//!
//! The heat rate is min(G·ΔT, Q_max), with Q_max the smallest of five
//! limits evaluated at the vapor temperature T_v (taken as the mean of the
//! two endpoint temperatures).  A C¹ quadratic blend rounds the corner of
//! the min over |G·ΔT − Q_max| < 0.01·Q_max ([`LIMIT_BLEND`]).  The limits
//! are:
//!
//! - capillary (Chi 1976, Heat Pipe Theory and Practice, ch. 2):
//!   2σ/r_eff ≥ ΔP_l + ΔP_v + ρ_l g L_t sin ψ + ρ_l g d_v cos ψ, with
//!   ΔP_l = μ_l L_eff Q / (ρ_l K A_w h_fg) (Darcy flow in the wick) and
//!   ΔP_v = 8 μ_v L_eff Q / (π r_v⁴ ρ_v h_fg) (laminar, incompressible vapor);
//! - sonic (Busse 1973, Int. J. Heat Mass Transfer 16:169,
//!   doi:10.1016/0017-9310(73)90260-4): Q_s = 0.474 A_v h_fg √(ρ_v P_v);
//! - viscous (Busse 1973): Q_vis = A_v r_v² h_fg ρ_v P_v / (16 μ_v L_eff);
//! - entrainment (Faghri 2016, ch. 4): Q_e = A_v h_fg √(σ ρ_v / (2 r_h,w));
//! - boiling (Chi 1976): Q_b = 2π L_e k_eff T_v / (h_fg ρ_v ln(r_i/r_v)) ·
//!   (2σ/r_n − 2σ/r_eff).
//!
//! Wick closures (Chi 1976, ch. 2, also tabulated in Reay, Kew & McGlen
//! 2014, ch. 2): screen mesh ε = 1 − 1.05π N d / 4, r_eff =
//! 1/(2N), K = d² ε³ / (122 (1 − ε)²), k_eff from the parallel–series
//! expression of Chi, r_h,w = (1/N − d)/2; sintered powder r_eff = 0.21 d,
//! K = d² ε³ / (150 (1 − ε)²) (Blake–Kozeny), k_eff from Maxwell's relation,
//! r_h,w = r_eff.
//!
//! Every closure is generic over [`Scalar`] so the thermal Newton gets an
//! exact Jacobian; the saturation properties are piecewise-linear tables
//! sampled from `openflume-heos` on a 1 K grid, so the derivative is exact
//! for the represented property curve.

use std::sync::{Arc, OnceLock};

use openflume_heos::{HeosError, HeosState, InputPair};

use crate::js_compat::js_min;
use crate::math;
use crate::scalar::Scalar;
use crate::schema::{HeatPipeFluid, HeatPipeSpec, HeatPipeWick, OptParamExt};
use crate::smooth::smooth_min;

/// Half-width of the blend between the conductance and the limit, as a
/// fraction of Q_max.  The corner of min(G·ΔT, Q_max) is replaced by the
/// C¹ quadratic [`smooth_min`] over |G·ΔT − Q_max| < w, w = 0.01·Q_max.
/// The thermal Newton then sees a continuous Jacobian at the switch and
/// does not cycle between the two branches.  The heat rate equals
/// min(G·ΔT, Q_max) outside the band and is at most w/4 = 0.25 % of Q_max
/// below it inside.  The width scales with Q_max and has no floor: when
/// Q_max = 0 (a reversed pipe against gravity has no capillary head) the
/// band is empty, so G·ΔT = 0 at ΔT = 0 is never inside it and the pipe
/// carries no heat at zero temperature difference.
pub const LIMIT_BLEND: f64 = 0.01;

/// Standard gravity \[m/s²\] for the hydrostatic heads of the capillary limit.
pub const STANDARD_GRAVITY: f64 = 9.80665;

/// Default nucleation-site radius r_n \[m\] of the boiling limit.  Chi (1976)
/// gives 2.54e-5 to 2.54e-7 m for conventional heat pipes; the smaller value
/// is the one Reay, Kew & McGlen (2014) recommend for design.
pub const DEFAULT_NUCLEATION_RADIUS: f64 = 2.54e-7;

/// Grid spacing of the sampled saturation tables \[K\].  Linear interpolation
/// of ln-like curves such as P_sat on 1 K steps stays within 0.05 % of HEOS
/// for water near 300 K.
const TABLE_STEP: f64 = 1.0;

/// One transport limit of a heat pipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HeatPipeLimit {
    Capillary,
    Sonic,
    Entrainment,
    Boiling,
    Viscous,
}

impl HeatPipeLimit {
    /// Every limit, in report order.
    pub const ALL: [HeatPipeLimit; 5] = [
        HeatPipeLimit::Capillary,
        HeatPipeLimit::Sonic,
        HeatPipeLimit::Entrainment,
        HeatPipeLimit::Boiling,
        HeatPipeLimit::Viscous,
    ];

    /// The reported name.
    pub fn as_str(self) -> &'static str {
        match self {
            HeatPipeLimit::Capillary => "capillary",
            HeatPipeLimit::Sonic => "sonic",
            HeatPipeLimit::Entrainment => "entrainment",
            HeatPipeLimit::Boiling => "boiling",
            HeatPipeLimit::Viscous => "viscous",
        }
    }

    /// The limit with reported name `name`.
    pub fn from_name(name: &str) -> Option<HeatPipeLimit> {
        HeatPipeLimit::ALL.into_iter().find(|l| l.as_str() == name)
    }
}

/// The saturated-state properties a heat pipe needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SatProp {
    Pressure,
    RhoLiquid,
    RhoVapor,
    MuLiquid,
    MuVapor,
    Hfg,
    SurfaceTension,
    KLiquid,
}

const N_PROPS: usize = 8;

/// Saturation properties of one working fluid on a uniform T grid.
#[derive(Debug, Clone, PartialEq)]
pub struct SaturationTable {
    t0: f64,
    n: usize,
    /// Row-major `[i][prop]`.
    values: Vec<[f64; N_PROPS]>,
}

/// Saturated properties at one temperature.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SaturationState<S> {
    /// Vapor pressure \[Pa\].
    pub pressure: S,
    pub rho_liquid: S,
    pub rho_vapor: S,
    pub mu_liquid: S,
    pub mu_vapor: S,
    /// Latent heat of vaporization \[J/kg\].
    pub h_fg: S,
    /// Surface tension \[N/m\].
    pub sigma: S,
    pub k_liquid: S,
}

impl SaturationTable {
    /// Sample `fluid` from HEOS between 1 K above its triple point and 95 %
    /// of its critical temperature.
    pub fn sample(fluid: HeatPipeFluid) -> Result<SaturationTable, HeosError> {
        let mut s = HeosState::by_name(fluid.heos_name())?;
        let f = s.fluid().clone();
        let t0 = (f.t_triple() + 1.0).ceil();
        let t1 = (0.95 * f.t_critical()).floor();
        let n = ((t1 - t0) / TABLE_STEP) as usize + 1;
        let mut values = Vec::with_capacity(n);
        for i in 0..n {
            let t = t0 + TABLE_STEP * i as f64;
            s.update(InputPair::QT, 0.0, t)?;
            let p = s.p();
            let rho_l = s.rhomass();
            let h_l = s.hmass()?;
            let mu_l = s.viscosity()?;
            let k_l = s.conductivity()?;
            let sigma = s.surface_tension()?;
            s.update(InputPair::QT, 1.0, t)?;
            let rho_v = s.rhomass();
            let h_v = s.hmass()?;
            let mu_v = s.viscosity()?;
            values.push([p, rho_l, rho_v, mu_l, mu_v, h_v - h_l, sigma, k_l]);
        }
        Ok(SaturationTable { t0, n, values })
    }

    /// The process-wide table of `fluid`, sampled once.
    pub fn shared(fluid: HeatPipeFluid) -> Result<Arc<SaturationTable>, String> {
        static TABLES: [OnceLock<Result<Arc<SaturationTable>, String>>; 5] =
            [const { OnceLock::new() }; 5];
        let slot = HeatPipeFluid::ALL
            .iter()
            .position(|f| *f == fluid)
            .expect("fluid is in HeatPipeFluid::ALL");
        TABLES[slot]
            .get_or_init(|| {
                SaturationTable::sample(fluid)
                    .map(Arc::new)
                    .map_err(|e| e.to_string())
            })
            .clone()
    }

    /// Lowest tabulated temperature \[K\].
    pub fn min_t(&self) -> f64 {
        self.t0
    }

    /// Highest tabulated temperature \[K\].
    pub fn max_t(&self) -> f64 {
        self.t0 + TABLE_STEP * (self.n - 1) as f64
    }

    /// Properties at `t`, linear between knots and clamped (zero slope)
    /// outside the table.
    pub fn at<S: Scalar>(&self, t: S) -> SaturationState<S> {
        let tv = t.value();
        let x = (tv - self.t0) / TABLE_STEP;
        let get = |p: SatProp| -> S {
            let k = p as usize;
            if x.is_nan() || x <= 0.0 {
                return S::constant(self.values[0][k]);
            }
            if x >= (self.n - 1) as f64 {
                return S::constant(self.values[self.n - 1][k]);
            }
            let i = x.floor() as usize;
            let v0 = self.values[i][k];
            let v1 = self.values[i + 1][k];
            let slope = (v1 - v0) / TABLE_STEP;
            let t_i = self.t0 + TABLE_STEP * i as f64;
            (t - t_i) * slope + v0
        };
        SaturationState {
            pressure: get(SatProp::Pressure),
            rho_liquid: get(SatProp::RhoLiquid),
            rho_vapor: get(SatProp::RhoVapor),
            mu_liquid: get(SatProp::MuLiquid),
            mu_vapor: get(SatProp::MuVapor),
            h_fg: get(SatProp::Hfg),
            sigma: get(SatProp::SurfaceTension),
            k_liquid: get(SatProp::KLiquid),
        }
    }
}

/// The wick with its resolved geometry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WickModel {
    /// Wrapped screen mesh: mesh number N \[1/m\], wire diameter d \[m\],
    /// solid conductivity k_s.
    Screen { mesh: f64, wire: f64, k_solid: f64 },
    /// Sintered powder: particle diameter d \[m\], porosity ε, solid k_s.
    Sintered {
        particle: f64,
        porosity: f64,
        k_solid: f64,
    },
    /// Measured permeability, pore radius and effective conductivity.
    Custom {
        permeability: f64,
        pore_radius: f64,
        k_eff: f64,
    },
}

/// Hydraulic and thermal properties of a liquid-saturated wick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WickProperties<S> {
    pub porosity: Option<f64>,
    /// Permeability K \[m²\].
    pub permeability: f64,
    /// Effective capillary radius r_eff \[m\].
    pub pore_radius: f64,
    /// Hydraulic radius of the wick surface pores r_h,w \[m\] (entrainment).
    pub surface_radius: f64,
    /// Liquid-saturated conductivity k_eff \[W/(m·K)\].
    pub k_eff: S,
}

impl WickModel {
    /// Porosity of a screen wick, ε = 1 − 1.05π N d / 4 (Chi 1976); the 1.05
    /// is the crimping factor of a wrapped screen.
    pub fn screen_porosity(mesh: f64, wire: f64) -> f64 {
        1.0 - 1.05 * std::f64::consts::PI * mesh * wire / 4.0
    }

    /// Properties with liquid conductivity `k_l`.
    pub fn properties<S: Scalar>(&self, k_l: S) -> WickProperties<S> {
        match *self {
            WickModel::Screen {
                mesh,
                wire,
                k_solid,
            } => {
                let eps = WickModel::screen_porosity(mesh, wire);
                let ks = S::constant(k_solid);
                // Chi (1976), wrapped screen: k_eff = k_l[(k_l + k_s) −
                // (1 − ε)(k_l − k_s)] / [(k_l + k_s) + (1 − ε)(k_l − k_s)].
                let sum = k_l + ks;
                let diff = (k_l - ks) * (1.0 - eps);
                WickProperties {
                    porosity: Some(eps),
                    permeability: wire * wire * eps * eps * eps
                        / (122.0 * (1.0 - eps) * (1.0 - eps)),
                    pore_radius: 1.0 / (2.0 * mesh),
                    surface_radius: (1.0 / mesh - wire) / 2.0,
                    k_eff: k_l * (sum - diff) / (sum + diff),
                }
            }
            WickModel::Sintered {
                particle,
                porosity: eps,
                k_solid,
            } => {
                // Maxwell: k_eff = k_s [2 + k_l/k_s − 2ε(1 − k_l/k_s)] /
                // [2 + k_l/k_s + ε(1 − k_l/k_s)] (Chi 1976).
                let ratio = k_l / k_solid;
                let one_minus = ratio.rsub(1.0);
                let num = (ratio + 2.0) - one_minus * (2.0 * eps);
                let den = (ratio + 2.0) + one_minus * eps;
                let r_eff = 0.21 * particle;
                WickProperties {
                    porosity: Some(eps),
                    permeability: particle * particle * eps * eps * eps
                        / (150.0 * (1.0 - eps) * (1.0 - eps)),
                    pore_radius: r_eff,
                    surface_radius: r_eff,
                    k_eff: num / den * k_solid,
                }
            }
            WickModel::Custom {
                permeability,
                pore_radius,
                k_eff,
            } => WickProperties {
                porosity: None,
                permeability,
                pore_radius,
                surface_radius: pore_radius,
                k_eff: S::constant(k_eff),
            },
        }
    }
}

/// A heat pipe with its resolved numbers.
#[derive(Debug, Clone)]
pub struct HeatPipeModel {
    pub evaporator_length: f64,
    pub adiabatic_length: f64,
    pub condenser_length: f64,
    /// Outer, inner wall and vapor-core radii \[m\].
    pub r_outer: f64,
    pub r_inner: f64,
    pub r_vapor: f64,
    pub k_wall: f64,
    pub wick: WickModel,
    /// sin and cos of the tilt angle ψ (evaporator above condenser > 0).
    pub sin_tilt: f64,
    pub cos_tilt: f64,
    pub nucleation_radius: f64,
    pub count: f64,
    pub table: Arc<SaturationTable>,
}

/// The five limits of one evaluation \[W\], for all `count` pipes together.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeatPipeLimits<S> {
    pub capillary: S,
    pub sonic: S,
    pub entrainment: S,
    pub boiling: S,
    pub viscous: S,
}

impl<S: Copy> HeatPipeLimits<S> {
    /// The value of `limit`.
    pub fn get(&self, limit: HeatPipeLimit) -> S {
        match limit {
            HeatPipeLimit::Capillary => self.capillary,
            HeatPipeLimit::Sonic => self.sonic,
            HeatPipeLimit::Entrainment => self.entrainment,
            HeatPipeLimit::Boiling => self.boiling,
            HeatPipeLimit::Viscous => self.viscous,
        }
    }
}

/// One evaluation of a heat pipe.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeatPipeEval<S> {
    /// Heat rate from → to \[W\]: ± the [`smooth_min`] of the demand and
    /// the governing limit (see [`LIMIT_BLEND`]).
    pub q: S,
    /// Conductance of the resistance network \[W/K\].
    pub conductance: S,
    /// Heat rate the resistance network alone would carry, G·|ΔT| \[W\].
    pub demand: S,
    pub limits: HeatPipeLimits<S>,
    pub governing: HeatPipeLimit,
    /// The governing (smallest) limit \[W\].
    pub q_limit: S,
    /// Vapor (operating) temperature \[K\].
    pub vapor_temperature: S,
}

impl<S: Scalar> HeatPipeEval<S> {
    /// 1 − min(G·|ΔT|, Q_max) / Q_max: the unused fraction of the governing
    /// limit, 0 when the limit caps the heat rate, NaN when the limit is 0.
    /// It uses the unblended minimum, so it reads 0 exactly on the limit.
    pub fn margin(&self) -> f64 {
        let lim = self.q_limit.value();
        if lim > 0.0 {
            1.0 - js_min(self.demand.value(), lim) / lim
        } else {
            f64::NAN
        }
    }

    /// True when the demand reaches the governing limit, G·|ΔT| ≥ Q_max.
    pub fn at_limit(&self) -> bool {
        self.demand.value() >= self.q_limit.value()
    }
}

/// Why a heat-pipe specification cannot be resolved.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum HeatPipeError {
    #[error("heat pipe working fluid {fluid}: {message}")]
    Properties {
        fluid: &'static str,
        message: String,
    },
    #[error("heat pipe field {field} is required for wick type {wick}")]
    MissingWickField {
        field: &'static str,
        wick: &'static str,
    },
}

impl HeatPipeModel {
    /// Resolve a validated specification.
    pub fn from_spec(spec: &HeatPipeSpec) -> Result<HeatPipeModel, HeatPipeError> {
        let table =
            SaturationTable::shared(spec.fluid).map_err(|message| HeatPipeError::Properties {
                fluid: spec.fluid.as_str(),
                message,
            })?;
        let need = |p: &Option<crate::schema::Param>, field: &'static str| {
            p.resolved().ok_or(HeatPipeError::MissingWickField {
                field,
                wick: spec.wick_type.as_str(),
            })
        };
        let wick = match spec.wick_type {
            HeatPipeWick::Screen => WickModel::Screen {
                mesh: need(&spec.mesh_number, "meshNumber")?,
                wire: need(&spec.wire_diameter, "wireDiameter")?,
                k_solid: need(&spec.wick_solid_conductivity, "wickSolidConductivity")?,
            },
            HeatPipeWick::SinteredPowder => WickModel::Sintered {
                particle: need(&spec.particle_diameter, "particleDiameter")?,
                porosity: need(&spec.porosity, "porosity")?,
                k_solid: need(&spec.wick_solid_conductivity, "wickSolidConductivity")?,
            },
            HeatPipeWick::Custom => WickModel::Custom {
                permeability: need(&spec.permeability, "permeability")?,
                pore_radius: need(&spec.pore_radius, "poreRadius")?,
                k_eff: need(
                    &spec.wick_effective_conductivity,
                    "wickEffectiveConductivity",
                )?,
            },
        };
        let r_outer = 0.5 * spec.outer_diameter.resolved();
        let r_inner = r_outer - spec.wall_thickness.resolved();
        let r_vapor = r_inner - spec.wick_thickness.resolved();
        let tilt = spec.tilt_angle.resolved().unwrap_or(0.0) * std::f64::consts::PI / 180.0;
        Ok(HeatPipeModel {
            evaporator_length: spec.evaporator_length.resolved(),
            adiabatic_length: spec.adiabatic_length.resolved(),
            condenser_length: spec.condenser_length.resolved(),
            r_outer,
            r_inner,
            r_vapor,
            k_wall: spec.wall_conductivity.resolved(),
            wick,
            sin_tilt: math::sin(tilt),
            cos_tilt: math::cos(tilt),
            nucleation_radius: spec
                .nucleation_radius
                .resolved()
                .unwrap_or(DEFAULT_NUCLEATION_RADIUS),
            count: spec.count.resolved().unwrap_or(1.0),
            table,
        })
    }

    /// Outer surface area of the evaporators of all pipes \[m²\].
    pub fn evaporator_area(&self) -> f64 {
        2.0 * std::f64::consts::PI * self.r_outer * self.evaporator_length * self.count
    }

    /// Heat rate and limits with endpoint temperatures `t_from`, `t_to`.
    ///
    /// When `to` is the hotter end the pipe runs in reverse: the condenser
    /// section evaporates, the lengths swap and gravity acts the other way.
    pub fn evaluate<S: Scalar>(&self, t_from: S, t_to: S) -> HeatPipeEval<S> {
        use std::f64::consts::PI;
        let forward = t_from.value() >= t_to.value();
        let (t_hot, t_cold, le, lc, sin_tilt) = if forward {
            (
                t_from,
                t_to,
                self.evaporator_length,
                self.condenser_length,
                self.sin_tilt,
            )
        } else {
            (
                t_to,
                t_from,
                self.condenser_length,
                self.evaporator_length,
                -self.sin_tilt,
            )
        };
        let la = self.adiabatic_length;
        let tv = (t_hot + t_cold) * 0.5;
        let sat = self.table.at(tv);
        let wick = self.wick.properties(sat.k_liquid);
        let (ro, ri, rv) = (self.r_outer, self.r_inner, self.r_vapor);
        let l_eff = 0.5 * le + la + 0.5 * lc;
        let l_total = le + la + lc;
        let a_vapor = PI * rv * rv;
        let a_wick = PI * (ri * ri - rv * rv);
        let ln_wall = math::ln(ro / ri);
        let ln_wick = math::ln(ri / rv);

        // Resistance network [K/W] of one pipe.
        let r_wall = ln_wall / (2.0 * PI * self.k_wall) * (1.0 / le + 1.0 / lc);
        let r_wick = (wick.k_eff * (2.0 * PI)).rdiv(ln_wick * (1.0 / le + 1.0 / lc));
        let rv4 = rv * rv * rv * rv;
        let r_vap = (tv * sat.mu_vapor * (8.0 * l_eff))
            / (sat.rho_vapor * sat.rho_vapor * sat.h_fg * sat.h_fg * (PI * rv4));
        let conductance = (r_wick + r_vap + r_wall).rdiv(self.count);
        let demand = conductance * (t_hot - t_cold);

        // Capillary limit: available pumping head over the flow resistance
        // per watt of the liquid (Darcy) and vapor (laminar) paths.
        let head = sat.sigma * (2.0 / wick.pore_radius)
            - sat.rho_liquid * (STANDARD_GRAVITY * (l_total * sin_tilt + 2.0 * rv * self.cos_tilt));
        let per_watt_liquid =
            sat.mu_liquid / (sat.rho_liquid * sat.h_fg * (wick.permeability * a_wick));
        let per_watt_vapor = sat.mu_vapor * 8.0 / (sat.rho_vapor * sat.h_fg * (PI * rv4));
        let capillary =
            (head / ((per_watt_liquid + per_watt_vapor) * l_eff)).js_max(S::constant(0.0));
        let rho_p = sat.rho_vapor * sat.pressure;
        let sonic = rho_p.sqrt() * sat.h_fg * (0.474 * a_vapor);
        let viscous = rho_p * sat.h_fg * (a_vapor * rv * rv) / (sat.mu_vapor * (16.0 * l_eff));
        let entrainment =
            (sat.sigma * sat.rho_vapor / (2.0 * wick.surface_radius)).sqrt() * sat.h_fg * a_vapor;
        let superheat_head = sat.sigma * (2.0 / self.nucleation_radius - 2.0 / wick.pore_radius);
        let boiling = (wick.k_eff * tv * superheat_head * (2.0 * PI * le))
            / (sat.h_fg * sat.rho_vapor * ln_wick);
        let limits = HeatPipeLimits {
            capillary: capillary * self.count,
            sonic: sonic * self.count,
            entrainment: entrainment * self.count,
            boiling: boiling.js_max(S::constant(0.0)) * self.count,
            viscous: viscous * self.count,
        };
        let mut governing = HeatPipeLimit::Capillary;
        for l in HeatPipeLimit::ALL {
            if limits.get(l).value() < limits.get(governing).value() {
                governing = l;
            }
        }
        let q_limit = limits.get(governing);
        // Both are ≥ 0, so the band needs Q_max > 0 and G·ΔT > 0.99·Q_max:
        // at ΔT = 0 the heat rate is exactly 0 from either side, and the
        // sign flip keeps q odd through the reversal.
        let q_mag = smooth_min(demand, q_limit, q_limit * LIMIT_BLEND);
        HeatPipeEval {
            q: if forward { q_mag } else { -q_mag },
            conductance,
            demand,
            limits,
            governing,
            q_limit,
            vapor_temperature: tv,
        }
    }
}
