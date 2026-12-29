//! Natural convection between a fluid zone and a horizontal isothermal
//! surface: the liquid surface of a two-zone tank seen from the liquid
//! below it and from the ullage above it.
//!
//! The correlations are those of Lienhard & Lienhard, *A Heat Transfer
//! Textbook*, 6th ed., Phlogiston Press, 2024 (version 6.00), §8.4,
//! "Laminar heat transfer from inclined and horizontal plates":
//!
//! * **Unstable** (the lower side of a cold plate, the upper side of a hot
//!   plate: the fluid next to the surface is lighter than the zone below
//!   it, or heavier than the zone above it).  The laminar form, eq. 8.37a
//!   of Raithby & Hollands with the length scale L* = A/P of Lloyd & Moran,
//!
//!   ```text
//!   Nu_l = 0.560 Ra_L*^(1/4) / [1 + (0.492/Pr)^(9/16)]^(4/9)
//!   ```
//!
//!   with the thick-layer correction of eq. 8.37b,
//!   Nu_c = 1.4/ln(1 + 1.4/Nu_l), and the turbulent form, eq. 8.35 of
//!   Raithby & Hollands,
//!
//!   ```text
//!   Nu_t = 0.14 Ra_L*^(1/3) (1 + 0.0107 Pr)/(1 + 0.01 Pr)
//!   ```
//!
//!   whose h does not depend on the length scale.
//! * **Stable** (the upper side of a cold plate, the lower side of a hot
//!   plate).  For a circular plate of diameter D, eq. 8.39 from the data of
//!   Kadambi & Drake,
//!
//!   ```text
//!   Nu_D = 0.82 Ra_D^(1/5) Pr^0.034
//!   ```
//!
//!   Lienhard states no Rayleigh range for it; the two-dimensional form of
//!   Fujii & Imura (eq. 8.38) holds for 10⁶ ≤ Ra < 10¹¹.  Both assume flow
//!   unobstructed at the plate's edges; a wall that blocks the edge
//!   circulation lowers h (Lienhard §8.4).
//!
//! Ra = a β |ΔT| L³/(ν α) with the acceleration a along the tank axis in
//! place of g.  The branch follows the sign of β·ΔT, which for a fluid with
//! β > 0 is the sign of ΔT.  Outside the stated Rayleigh ranges the same
//! forms extend: below Ra = 1 the unstable law is the thick-layer form,
//! above 2·10¹¹ the turbulent form, and the stable law holds its
//! Ra^(1/5).  Neither has a conduction limit, which
//! does not exist for a plane in an infinite medium (Lienhard §8.4,
//! footnote 6).  So h → 0 with ΔT: as |ΔT|^(1/5) on the stable side and as
//! 1/ln(1/|ΔT|) in the thick-layer form on the unstable side.  The heat
//! flux q″ = h ΔT is continuous through ΔT = 0 with a zero slope there,
//! and needs no floor or smoothing width.
//!
//! # Departure from Lienhard
//!
//! Lienhard states the ranges as: eq. 8.35 "for horizontal plates with
//! Ra_L ⩾ 10⁷ … consistent with available data up to Ra_L = 2 × 10¹¹",
//! for 0.024 ⩽ Pr ⩽ 2000; eqs. 8.37 "recommended for 1 < Ra_L* < 10⁷",
//! with 8.37b for the thick boundary layers below Nu_L* = 10.  Taken
//! literally the switches are steps in h: at Ra = 10⁷ it rises by 12 % at
//! Pr = 2.2, 22 % at Pr = 0.88 and 120 % at Pr = 0.024.  OpenFLUME departs from the text in two ways, so that h is
//! continuous in Ra:
//!
//! * The thick-layer correction 8.37b applies at every Nu on the laminar
//!   branch.  Nu_c − Nu_l rises to 0.7 as Nu_l grows (from
//!   ln(1 + u) ⩾ 2u/(2 + u)), 7 % of Nu_l at Nu_l = 10.
//! * The unstable surface takes the larger of Nu_c and Nu_t, which is a
//!   switch at their crossing Ra_x(Pr) ([`unstable_crossing_rayleigh`])
//!   instead of at 10⁷.  The crossing is unique: d ln Nu_c/d ln Ra =
//!   (1/4)·u/((1 + u) ln(1 + u)) with u = 1.4/Nu_l, at most 1/4, while
//!   d ln Nu_t/d ln Ra = 1/3, so Nu_c/Nu_t falls strictly with Ra.  Below
//!   Ra_x the laminar form is larger, above it the turbulent one.
//!
//! The switch then lies outside one of the stated ranges for every Pr but
//! two: Pr = 17.6 and Pr = 447, where Ra_x = 10⁷.
//!
//! | Pr | Ra_x | where |
//! |---|---|---|
//! | 0.024 | 1.2·10⁴ | 8.35 used 830× below its 10⁷ |
//! | 0.2 | 2.4·10⁵ | 8.35 used 41× below |
//! | 0.88 | 1.6·10⁶ | 8.35 used 6.4× below |
//! | 2.2 | 3.6·10⁶ | 8.35 used 2.8× below |
//! | 10 | 8.5·10⁶ | 8.35 used 1.2× below |
//! | 17.6 < Pr < 447 | up to 1.13·10⁷ at Pr ≈ 50 | 8.37 used up to 13 % above its 10⁷ |
//! | 2000 | 9.6·10⁶ | 8.35 used 1.04× below |
//!
//! The unstable law refuses Pr outside 0.024–2000, the range of 8.35
//! ([`HorizontalSurfaceError::PrandtlOutOfRange`]); Lienhard states no Pr
//! range for 8.37 or 8.39.  The stable law has no Pr limit: its source
//! states none, and it takes any Pr.

use crate::scalar::Scalar;

/// The Prandtl numbers of eq. 8.35, 0.024 ⩽ Pr ⩽ 2000 (Lienhard §8.4), the
/// range of the unstable law.
pub const UNSTABLE_PRANDTL_RANGE: [f64; 2] = [0.024, 2000.0];

/// A state the horizontal-surface law does not cover.
#[derive(Debug, Clone, Copy, PartialEq, thiserror::Error)]
pub enum HorizontalSurfaceError {
    /// The unstable surface at a Prandtl number outside
    /// [`UNSTABLE_PRANDTL_RANGE`].
    #[error(
        "Prandtl number {pr} is outside 0.024–2000, the range of the unstable law (Lienhard eq. 8.35)"
    )]
    PrandtlOutOfRange { pr: f64 },
}

/// Eq. 8.37a with the thick-layer correction 8.37b, Nu_c on L*.
fn laminar_nu<S: Scalar>(ra: S, pr: S) -> S {
    let shape = ((pr.recip() * 0.492).powc(9.0 / 16.0) + 1.0).powc(4.0 / 9.0);
    let nu = ra.powc(0.25) * 0.560 / shape;
    ((nu.recip() * 1.4 + 1.0).ln()).recip() * 1.4
}

/// Eq. 8.35, Nu_t on L*.
fn turbulent_nu<S: Scalar>(ra: S, pr: S) -> S {
    ra.powc(1.0 / 3.0) * 0.14 * ((pr * 0.0107 + 1.0) / (pr * 0.01 + 1.0))
}

/// The Rayleigh number on L* where the laminar form with its thick-layer
/// correction meets the turbulent form at the Prandtl number `pr` > 0, the
/// switch of the unstable law (module docs).  Bisection to rounding on a
/// bracket from the equations themselves: without the correction the forms
/// meet at Ra₀ = (c_l/c_t)¹² with c_l = 0.560/[1 + (0.492/Pr)^(9/16)]^(4/9)
/// and c_t = 0.14 (1 + 0.0107 Pr)/(1 + 0.01 Pr); the correction raises
/// the laminar form, so Ra_x ⩾ Ra₀.  At Ra₀·(1 + 0.7/Nu₀)¹², with Nu₀ the
/// value at Ra₀, Nu_t exceeds Nu_l by at least 0.7, the most the correction
/// adds, so Ra_x lies below it.
#[must_use]
pub fn unstable_crossing_rayleigh(pr: f64) -> f64 {
    let c_l = laminar_coefficient(pr);
    let c_t = turbulent_nu(1.0, pr);
    let mut lo = (c_l / c_t).powc(12.0);
    let nu0 = turbulent_nu(lo, pr);
    let mut hi = lo * (0.7 / nu0 + 1.0).powc(12.0);
    loop {
        let mid = (lo * hi).sqrt();
        if mid <= lo || mid >= hi {
            return if laminar_nu(hi, pr) >= turbulent_nu(hi, pr) {
                hi
            } else {
                lo
            };
        }
        if laminar_nu(mid, pr) > turbulent_nu(mid, pr) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
}

/// c_l of eq. 8.37a, Nu_l = c_l·Ra^(1/4).
fn laminar_coefficient(pr: f64) -> f64 {
    0.560 / ((pr.recip() * 0.492).powc(9.0 / 16.0) + 1.0).powc(4.0 / 9.0)
}

/// The branch of the horizontal-surface law at one state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HorizontalSurfaceBranch {
    /// No buoyancy: ΔT = 0, β = 0 or no acceleration; q″ = 0.
    Still,
    /// Unstable, eq. 8.37a with the thick-layer correction 8.37b, below
    /// the crossing.
    UnstableLaminar,
    /// Unstable, eq. 8.35, at and above the crossing.
    UnstableTurbulent,
    /// Stable, eq. 8.39.
    Stable,
}

impl HorizontalSurfaceBranch {
    /// Every branch.
    pub const ALL: [HorizontalSurfaceBranch; 4] = [
        HorizontalSurfaceBranch::Still,
        HorizontalSurfaceBranch::UnstableLaminar,
        HorizontalSurfaceBranch::UnstableTurbulent,
        HorizontalSurfaceBranch::Stable,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            HorizontalSurfaceBranch::Still => "still",
            HorizontalSurfaceBranch::UnstableLaminar => "unstableLaminar",
            HorizontalSurfaceBranch::UnstableTurbulent => "unstableTurbulent",
            HorizontalSurfaceBranch::Stable => "stable",
        }
    }
}

/// The properties of a zone at its film temperature: thermal
/// conductivity k \[W/(m·K)\], kinematic viscosity ν \[m²/s\], thermal
/// diffusivity α \[m²/s\] and volumetric expansion coefficient
/// β = −(1/ρ)(∂ρ/∂T)_P \[1/K\].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FilmProps<S> {
    pub k: S,
    pub nu: S,
    pub alpha: S,
    pub beta: S,
}

/// Which side of the surface the zone is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ZoneSide {
    /// The zone lies below the surface (the liquid).
    Below,
    /// The zone lies above the surface (the ullage).
    Above,
}

impl ZoneSide {
    /// Both sides.
    pub const ALL: [ZoneSide; 2] = [ZoneSide::Below, ZoneSide::Above];

    pub const fn as_str(self) -> &'static str {
        match self {
            ZoneSide::Below => "below",
            ZoneSide::Above => "above",
        }
    }
}

/// A circular horizontal surface of area `area` \[m²\] under the
/// acceleration `acceleration` \[m/s²\], normal to it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HorizontalSurface {
    pub area: f64,
    pub acceleration: f64,
}

/// The heat flux of one zone into the surface and its branch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfaceFlux<S> {
    /// q″ = h·(T_zone − T_s) \[W/m²\].
    pub flux: S,
    pub branch: HorizontalSurfaceBranch,
}

impl HorizontalSurface {
    /// Diameter of the circle, D = 2√(A/π) \[m\].
    #[must_use]
    pub fn diameter(&self) -> f64 {
        2.0 * (self.area / std::f64::consts::PI).sqrt()
    }

    /// The length scale L* = A/P of Lloyd & Moran, D/4 for a circle \[m\].
    #[must_use]
    pub fn length_scale(&self) -> f64 {
        self.diameter() / 4.0
    }

    /// The heat flux from a zone on `side` of the surface, at the
    /// temperature difference `dt` = T_zone − T_s \[K\] and the film
    /// properties `film` (module docs).
    pub fn flux<S: Scalar>(
        &self,
        side: ZoneSide,
        dt: S,
        film: &FilmProps<S>,
    ) -> Result<SurfaceFlux<S>, HorizontalSurfaceError> {
        let still = SurfaceFlux {
            flux: S::constant(0.0),
            branch: HorizontalSurfaceBranch::Still,
        };
        let buoyancy = film.beta.value() * dt.value();
        if buoyancy == 0.0 || !(self.acceleration > 0.0 && self.area > 0.0) {
            return Ok(still);
        }
        // The fluid at the surface is lighter than the zone (β·ΔT < 0)
        // under a zone below it, heavier than the zone above it.
        let unstable = match side {
            ZoneSide::Below => buoyancy > 0.0,
            ZoneSide::Above => buoyancy < 0.0,
        };
        let group = (film.beta * dt).abs() * self.acceleration / (film.nu * film.alpha);
        let pr = film.nu / film.alpha;
        let (h, branch) = if unstable {
            let l = self.length_scale();
            let ra = group * (l * l * l);
            let [pr_lo, pr_hi] = UNSTABLE_PRANDTL_RANGE;
            if !(pr.value() >= pr_lo && pr.value() <= pr_hi) {
                return Err(HorizontalSurfaceError::PrandtlOutOfRange { pr: pr.value() });
            }
            // The larger form is the one on this side of the crossing
            // (module docs, "Departure from Lienhard").
            let laminar = laminar_nu(ra, pr);
            let turbulent = turbulent_nu(ra, pr);
            let (nu, branch) = if turbulent.value() >= laminar.value() {
                (turbulent, HorizontalSurfaceBranch::UnstableTurbulent)
            } else {
                (laminar, HorizontalSurfaceBranch::UnstableLaminar)
            };
            (nu * film.k / l, branch)
        } else {
            let d = self.diameter();
            let ra = group * (d * d * d);
            let nu = ra.powc(0.2) * 0.82 * pr.powc(0.034);
            (nu * film.k / d, HorizontalSurfaceBranch::Stable)
        };
        Ok(SurfaceFlux {
            flux: h * dt,
            branch,
        })
    }
}
