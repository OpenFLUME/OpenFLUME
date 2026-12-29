//! Converging–diverging rocket nozzle: choked mass flow and thrust.
//!
//! The upstream node is the chamber (stagnation state p₀, T₀ or h₀); the
//! downstream node supplies the ambient back pressure p_a.  The relations
//! are those of the ideal rocket (Sutton & Biblarz, *Rocket Propulsion
//! Elements*, 9th ed., Wiley 2017, ch. 3): one-dimensional, adiabatic,
//! reversible flow of a fluid of fixed composition.
//!
//! Ideal gas (constant γ, R):
//!
//! ```text
//! ṁ*     = C_d A_t p₀ Γ / √(R T₀),   Γ = √γ (2/(γ+1))^((γ+1)/(2(γ−1)))
//! A_e/A_t = (1/M_e) [ (2/(γ+1)) (1 + (γ−1)/2 M_e²) ]^((γ+1)/(2(γ−1)))
//! p_e/p₀ = (1 + (γ−1)/2 M_e²)^(−γ/(γ−1))
//! u_e    = √( 2γ/(γ−1) R T₀ [1 − (p_e/p₀)^((γ−1)/γ)] )
//! F      = ζ_F [ ṁ u_e + (p_e − p_a) A_e ],   I_sp = F/(ṁ g₀),
//! c*     = p₀ A_t / ṁ,                         C_F = F/(p₀ A_t).
//! ```
//!
//! Real fluid: the same balance along the HEOS isentrope through the
//! chamber state ([`super::isentrope`]); the throat is the maximum of the
//! mass flux and the exit pressure the supersonic root of
//! `A_e G(p_e) = A_t G*`.
//!
//! Back-pressure regimes (Sutton & Biblarz, ch. 3; Anderson, *Modern
//! Compressible Flow*, 3rd ed., McGraw-Hill 2003, ch. 5): above the first
//! critical pressure p_c1 (the subsonic isentropic solution with M = 1 at
//! the throat) the nozzle is a subsonic venturi and ṁ follows from p_e = p_a.
//! Between p_c1 and p_c2 (a normal shock standing at the exit plane) a
//! normal shock sits inside the divergent section; the model has no shock
//! capture and reports no performance there.  Below p_c2 the exit is
//! supersonic: over-expanded for p_a > p_e, under-expanded for p_a < p_e.

use std::any::Any;

use super::isentrope::Isentrope;
use super::{BranchComponent, ComponentResult, DropContext};
use crate::fluids::{FluidError, FluidModel, FluidResult};
use crate::js_compat::js_min;
use crate::math::DetMath;
use crate::scalar::Scalar;
use crate::schema::NozzleRegime;

/// Standard gravity g₀ \[m/s²\] in I_sp = F/(ṁ g₀) (CGPM 1901 conventional
/// value).
pub const STANDARD_GRAVITY: f64 = 9.806_65;

/// Bisection steps for the exit-Mach and exit-pressure roots (2⁻¹⁰⁰ of the
/// bracket: converged to the last bit well before the cap).
const ROOT_MAX_ITER: usize = 200;

/// Width in ln p at which the isentrope's lowest valid pressure is resolved
/// ([`Nozzle::isentrope_floor`]): 1e-12 relative in p.
const FLOOR_LN_P_TOL: f64 = 1e-12;

/// Lowest exit pressure, as a fraction of p₀, the real-fluid exit search
/// brackets (an area ratio of several thousand for a diatomic gas).
const REAL_EXIT_P_FLOOR: f64 = 1e-6;

#[derive(Debug, Clone, PartialEq)]
pub struct Nozzle {
    /// Throat area A_t \[m²\].
    pub throat_area: f64,
    /// Exit-to-throat area ratio ε = A_e/A_t (≥ 1).
    pub area_ratio: f64,
    /// Discharge coefficient ζ_d on the mass flow.
    pub discharge_coefficient: f64,
    /// Thrust efficiency ζ_F on the ideal thrust.
    pub thrust_efficiency: f64,
}

/// Chamber (stagnation) state of a constant-γ ideal gas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IdealChamber {
    /// Stagnation temperature T₀ \[K\].
    pub t0: f64,
    /// Heat-capacity ratio γ.
    pub gamma: f64,
    /// Specific gas constant R [J/(kg·K)].
    pub r: f64,
}

/// Exit-plane state and performance at one operating point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NozzleOperatingPoint {
    pub regime: NozzleRegime,
    /// Mass flow \[kg/s\].
    pub mdot: f64,
    /// Exit pressure \[Pa\].
    pub exit_pressure: f64,
    /// Exit velocity \[m/s\].
    pub exit_velocity: f64,
    /// Exit Mach number (`None` for a two-phase exit state).
    pub exit_mach: Option<f64>,
    /// Thrust \[N\].
    pub thrust: f64,
    /// First and second critical back pressures \[Pa\] (see the module doc).
    pub p_c1: f64,
    pub p_c2: Option<f64>,
    /// Exit vapor quality when the isentrope ends in the dome.
    pub exit_quality: Option<f64>,
}

impl NozzleOperatingPoint {
    /// Specific impulse \[s\].
    pub fn specific_impulse(&self) -> f64 {
        self.thrust / (self.mdot * STANDARD_GRAVITY)
    }
}

/// 1 + (γ−1)/2 M².
fn stagnation_ratio(gamma: f64, m: f64) -> f64 {
    1.0 + 0.5 * (gamma - 1.0) * m * m
}

/// Isentropic area ratio A/A* at Mach `m`.
pub fn area_ratio_at_mach(gamma: f64, m: f64) -> f64 {
    let e = (gamma + 1.0) / (2.0 * (gamma - 1.0));
    ((2.0 / (gamma + 1.0)) * stagnation_ratio(gamma, m)).dpowf(e) / m
}

/// Mach number with A/A* = `eps` on the subsonic or supersonic branch, by
/// bisection (A/A* is monotone on each branch).
pub fn mach_at_area_ratio(gamma: f64, eps: f64, supersonic: bool) -> f64 {
    if !(eps > 1.0) {
        return 1.0;
    }
    let (mut lo, mut hi) = if supersonic { (1.0, 2.0) } else { (0.0, 1.0) };
    if supersonic {
        while area_ratio_at_mach(gamma, hi) < eps {
            lo = hi;
            hi *= 2.0;
        }
    }
    for _ in 0..ROOT_MAX_ITER {
        let mid = 0.5 * (lo + hi);
        if mid <= lo || mid >= hi {
            break;
        }
        let above = area_ratio_at_mach(gamma, mid) > eps;
        // Subsonic: A/A* falls with M; supersonic: it rises.
        if above != supersonic {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

/// p/p₀ at Mach `m`.
pub fn pressure_ratio_at_mach(gamma: f64, m: f64) -> f64 {
    stagnation_ratio(gamma, m).dpowf(-gamma / (gamma - 1.0))
}

/// Static-to-upstream pressure ratio behind a normal shock at Mach `m`.
pub fn normal_shock_pressure_ratio(gamma: f64, m: f64) -> f64 {
    1.0 + 2.0 * gamma / (gamma + 1.0) * (m * m - 1.0)
}

impl Nozzle {
    pub fn new(
        throat_area: f64,
        area_ratio: f64,
        discharge_coefficient: f64,
        thrust_efficiency: f64,
    ) -> Self {
        Self {
            throat_area,
            area_ratio,
            discharge_coefficient,
            thrust_efficiency,
        }
    }

    /// Exit area A_e \[m²\].
    pub fn exit_area(&self) -> f64 {
        self.throat_area * self.area_ratio
    }

    /// Ideal-gas isentropic mass flux \[kg/(m²·s)\] from p₀ to `p`:
    /// `p₀ √(2γ/((γ−1) R T₀)) √(r^(2/γ) − r^((γ+1)/γ))`, r = p/p₀; 0 for
    /// p ≥ p₀.
    pub fn ideal_mass_flux<S: Scalar>(c: &IdealChamber, p0: S, p: S) -> S {
        let ratio = p / p0;
        if !(ratio.value() < 1.0) {
            return S::constant(0.0);
        }
        let g = c.gamma;
        let k = (2.0 * g / ((g - 1.0) * c.r * c.t0)).sqrt();
        let arg = ratio.powc(2.0 / g) - ratio.powc((g + 1.0) / g);
        p0 * k * arg.sqrt()
    }

    /// Critical pressure ratio p*/p₀ = (2/(γ+1))^(γ/(γ−1)).
    pub fn critical_pressure_ratio(gamma: f64) -> f64 {
        (2.0 / (gamma + 1.0)).dpowf(gamma / (gamma - 1.0))
    }

    /// Ideal-gas mass flow \[kg/s\] from chamber pressure `p0` into back
    /// pressure `pb`: choked, `ζ_d A_t G(p*)`, unless the exit-limited
    /// subsonic flow `ζ_d A_e G(p_b)` is smaller (p_b above p_c1).
    pub fn ideal_mass_flow<S: Scalar>(&self, c: &IdealChamber, p0: S, pb: S) -> S {
        let r_star = Self::critical_pressure_ratio(c.gamma);
        let choked = Self::ideal_mass_flux(c, p0, p0 * r_star) * self.throat_area;
        let m = if pb.value() > r_star * p0.value() {
            let exit_limited = Self::ideal_mass_flux(c, p0, pb) * self.exit_area();
            exit_limited.js_min(choked)
        } else {
            choked
        };
        m * self.discharge_coefficient
    }

    /// Ideal-gas operating point at chamber pressure `p0` and back pressure
    /// `pb` (both \[Pa\]).
    pub fn ideal_operating_point(
        &self,
        c: &IdealChamber,
        p0: f64,
        pb: f64,
    ) -> NozzleOperatingPoint {
        let g = c.gamma;
        let mdot = self.ideal_mass_flow(c, p0, pb);
        let m_sub = mach_at_area_ratio(g, self.area_ratio, false);
        let p_c1 = p0 * pressure_ratio_at_mach(g, m_sub);
        let m_sup = mach_at_area_ratio(g, self.area_ratio, true);
        let p_e_sup = p0 * pressure_ratio_at_mach(g, m_sup);
        let p_c2 = p_e_sup * normal_shock_pressure_ratio(g, m_sup);
        let (regime, p_e, m_e) = if pb >= p_c1 {
            let pr = js_min(pb / p0, 1.0);
            let m_e = (2.0 / (g - 1.0) * (pr.dpowf(-(g - 1.0) / g) - 1.0)).sqrt();
            (NozzleRegime::Subsonic, pb, m_e)
        } else if pb > p_c2 {
            (NozzleRegime::ShockInNozzle, p_e_sup, m_sup)
        } else if pb > p_e_sup {
            (NozzleRegime::OverExpanded, p_e_sup, m_sup)
        } else {
            (NozzleRegime::UnderExpanded, p_e_sup, m_sup)
        };
        let pr = js_min(p_e / p0, 1.0);
        let u_e = (2.0 * g / (g - 1.0) * c.r * c.t0 * (1.0 - pr.dpowf((g - 1.0) / g))).sqrt();
        let thrust = self.thrust(mdot, u_e, p_e, pb);
        NozzleOperatingPoint {
            regime,
            mdot,
            exit_pressure: p_e,
            exit_velocity: u_e,
            exit_mach: Some(m_e),
            thrust,
            p_c1,
            p_c2: Some(p_c2),
            exit_quality: None,
        }
    }

    /// `ζ_F [ṁ u_e + (p_e − p_a) A_e]`.
    fn thrust(&self, mdot: f64, u_e: f64, p_e: f64, pb: f64) -> f64 {
        self.thrust_efficiency * (mdot * u_e + (p_e - pb) * self.exit_area())
    }

    /// Real-fluid mass flow \[kg/s\] from the chamber state `(p0, h0)` into
    /// back pressure `pb`.
    pub fn real_mass_flow(
        &self,
        fluid: &dyn FluidModel,
        p0: f64,
        h0: f64,
        pb: f64,
    ) -> FluidResult<f64> {
        if !(pb < p0) {
            return Ok(0.0);
        }
        let ise = Isentrope::new(fluid, p0, h0)?;
        let (p_star, g_star) = ise.sonic_critical(Self::isentrope_floor(&ise, fluid)?)?;
        let choked = g_star * self.throat_area;
        let m = if pb > p_star {
            js_min(ise.mass_flux(pb)? * self.exit_area(), choked)
        } else {
            choked
        };
        Ok(m * self.discharge_coefficient)
    }

    /// [`real_mass_flow`](Self::real_mass_flow) (the same value, bit for
    /// bit) with its partials `(∂ṁ/∂p₀, ∂ṁ/∂h₀, ∂ṁ/∂p_b)`.  Choked, the flow
    /// is `G*` at the maximum of G(p), where ∂G/∂p = 0, so its partials are
    /// those of G at fixed p* (envelope theorem); the bound p* of a maximum at
    /// the search floor moves with p₀.  Unchoked, `G(p_b)` carries the
    /// back-pressure partial.
    pub fn real_mass_flow_with_partials(
        &self,
        fluid: &dyn FluidModel,
        p0: f64,
        h0: f64,
        pb: f64,
    ) -> FluidResult<(f64, [f64; 3])> {
        if !(pb < p0) {
            return Ok((0.0, [0.0; 3]));
        }
        let ise = Isentrope::new(fluid, p0, h0)?;
        let floor = Self::isentrope_floor(&ise, fluid)?;
        let (p_star, g_star) = ise.sonic_critical(floor)?;
        let choked = g_star * self.throat_area;
        let (m, dm) = if pb > p_star {
            let st = ise.state(pb)?;
            let sub = st.rho * ise.velocity(&st) * self.exit_area();
            let m = js_min(sub, choked);
            if m == choked && sub != choked {
                (m, self.choked_partials(&ise, p_star, floor)?)
            } else {
                let [a, b, c] = ise.mass_flux_partials(pb, &st)?;
                let ae = self.exit_area();
                (m, [a * ae, b * ae, c * ae])
            }
        } else {
            (choked, self.choked_partials(&ise, p_star, floor)?)
        };
        let cd = self.discharge_coefficient;
        Ok((m * cd, [dm[0] * cd, dm[1] * cd, dm[2] * cd]))
    }

    /// Partials of the choked flow `G* A_t` (no back-pressure dependence).
    fn choked_partials(
        &self,
        ise: &Isentrope<'_>,
        p_star: f64,
        floor: f64,
    ) -> FluidResult<[f64; 3]> {
        let st = ise.state(p_star)?;
        let [mut dp0, dh0, dp] = ise.mass_flux_partials(p_star, &st)?;
        if p_star == floor && floor == REAL_EXIT_P_FLOOR * ise.p0 {
            dp0 += dp * REAL_EXIT_P_FLOOR;
        }
        let at = self.throat_area;
        Ok([dp0 * at, dh0 * at, 0.0])
    }

    /// Real-fluid operating point (see [`real_mass_flow`](Self::real_mass_flow)).
    pub fn real_operating_point(
        &self,
        fluid: &dyn FluidModel,
        p0: f64,
        h0: f64,
        pb: f64,
    ) -> FluidResult<NozzleOperatingPoint> {
        let ise = Isentrope::new(fluid, p0, h0)?;
        let floor = Self::isentrope_floor(&ise, fluid)?;
        let (p_star, g_star) = ise.sonic_critical(floor)?;
        let mdot = self.real_mass_flow(fluid, p0, h0, pb)?;
        let target = g_star / self.area_ratio;
        // A convergent nozzle exits at the throat state.  The flux roots on
        // either side of the flat maximum of G would resolve p* only to the
        // square root of G*'s rounding.
        let (p_c1, p_e_sup) = if self.area_ratio == 1.0 {
            (p_star, p_star)
        } else {
            (
                Self::flux_root(&ise, target, p_star, p0)?,
                Self::flux_root(&ise, target, floor, p_star)?,
            )
        };
        let exit_sup = ise.state(p_e_sup)?;
        // Normal-shock pressure ratio from the ideal-gas relation with the
        // local isentropic exponent κ = a²ρ/p at the exit; undefined for a
        // two-phase exit (a quality), which also publishes no sound speed.
        let p_c2 = exit_sup
            .speed_of_sound
            .filter(|_| exit_sup.quality.is_none())
            .map(|a| {
                let u = ise.velocity(&exit_sup);
                let kappa = a * a * exit_sup.rho / p_e_sup;
                p_e_sup * normal_shock_pressure_ratio(kappa, u / a)
            });
        let (regime, p_e) = if pb >= p_c1 {
            (NozzleRegime::Subsonic, pb)
        } else if p_c2.is_some_and(|p| pb > p) {
            (NozzleRegime::ShockInNozzle, p_e_sup)
        } else if pb > p_e_sup {
            (NozzleRegime::OverExpanded, p_e_sup)
        } else {
            (NozzleRegime::UnderExpanded, p_e_sup)
        };
        let exit = if p_e == p_e_sup {
            exit_sup
        } else {
            ise.state(p_e)?
        };
        let u_e = ise.velocity(&exit);
        Ok(NozzleOperatingPoint {
            regime,
            mdot,
            exit_pressure: p_e,
            exit_velocity: u_e,
            exit_mach: exit
                .speed_of_sound
                .filter(|_| exit.quality.is_none())
                .map(|a| u_e / a),
            thrust: self.thrust(mdot, u_e, p_e, pb),
            p_c1,
            p_c2,
            exit_quality: exit.quality,
        })
    }

    /// Lower end of the real-fluid searches: a fixed fraction of p₀, raised
    /// to the fluid's lowest valid pressure.
    fn real_search_floor(fluid: &dyn FluidModel, p0: f64) -> f64 {
        let floor = REAL_EXIT_P_FLOOR * p0;
        match fluid.limits() {
            Some(l) if floor < l.pmin => l.pmin,
            _ => floor,
        }
    }

    /// The search floor of the isentrope `ise` ([`Self::real_search_floor`]),
    /// raised to the lowest pressure at which the isentrope stays inside the
    /// fluid's range when its state there cannot be evaluated: a
    /// `realMixture` reaches its condensable's triple point above that
    /// component's own lowest pressure, by the other components' partial
    /// pressures.  Found by bisection on ln p to [`FLOOR_LN_P_TOL`] from the
    /// valid side.  A fluid whose isentrope is valid at the floor keeps it.
    fn isentrope_floor(ise: &Isentrope<'_>, fluid: &dyn FluidModel) -> FluidResult<f64> {
        let floor = Self::real_search_floor(fluid, ise.p0);
        let Err(e) = ise.state(floor) else {
            return Ok(floor);
        };
        if ise.state(ise.p0).is_err() {
            return Err(e);
        }
        let (mut a, mut b) = (floor.dln(), ise.p0.dln());
        for _ in 0..ROOT_MAX_ITER {
            let mid = 0.5 * (a + b);
            if mid <= a || mid >= b || b - a < FLOOR_LN_P_TOL {
                break;
            }
            if ise.state(mid.dexp()).is_ok() {
                b = mid;
            } else {
                a = mid;
            }
        }
        Ok(b.dexp())
    }

    /// The pressure in `[lo, hi]` where the mass flux equals `target`, by
    /// bisection on ln p (G is monotone on each side of the throat).
    fn flux_root(ise: &Isentrope<'_>, target: f64, lo: f64, hi: f64) -> FluidResult<f64> {
        let (mut a, mut b) = (lo.dln(), hi.dln());
        let g_a = ise.mass_flux(lo)? - target;
        let g_b = ise.mass_flux(hi)? - target;
        if g_a * g_b > 0.0 {
            return Err(FluidError::property(format!(
                "nozzle: no pressure between {lo} Pa and {hi} Pa gives the exit mass flux; the area ratio is out of the fluid's range"
            )));
        }
        for _ in 0..ROOT_MAX_ITER {
            let mid = 0.5 * (a + b);
            if mid <= a || mid >= b {
                break;
            }
            let g_mid = ise.mass_flux(mid.dexp())? - target;
            if (g_mid > 0.0) == (g_a > 0.0) {
                a = mid;
            } else {
                b = mid;
            }
            if (b - a).abs() < 1e-13 {
                break;
            }
        }
        Ok((0.5 * (a + b)).dexp())
    }
}

impl BranchComponent for Nozzle {
    fn type_name(&self) -> &'static str {
        "nozzle"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    /// The momentum row is the mass-flow closure in the solver kernel; this
    /// value is never used.
    fn pressure_drop(
        &self,
        _mdot: f64,
        _rho: f64,
        _mu: f64,
        _ctx: &DropContext<'_>,
    ) -> ComponentResult<f64> {
        Ok(0.0)
    }

    fn area(&self) -> Option<f64> {
        Some(self.throat_area)
    }
}
