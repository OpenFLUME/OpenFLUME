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
//!   it, or heavier than the zone above it).  For 1 < Ra_L* < 10⁷, eq. 8.37a
//!   of Raithby & Hollands with the length scale L* = A/P of Lloyd & Moran,
//!
//!   ```text
//!   Nu_L* = 0.560 Ra_L*^(1/4) / [1 + (0.492/Pr)^(9/16)]^(4/9)
//!   ```
//!
//!   corrected for thick boundary layers where Nu_L* < 10 by eq. 8.37b,
//!   Nu = 1.4/ln(1 + 1.4/Nu_L*).  For Ra_L* ≥ 10⁷, eq. 8.35 of Raithby &
//!   Hollands, consistent with data to Ra = 2·10¹¹, for
//!   0.024 ≤ Pr ≤ 2000,
//!
//!   ```text
//!   Nu_L* = 0.14 Ra_L*^(1/3) (1 + 0.0107 Pr)/(1 + 0.01 Pr)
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
//! β > 0 is the sign of ΔT.  Outside the stated ranges the same forms
//! extend: below Ra = 1 the unstable law is the thick-layer form, and the
//! stable law holds its Ra^(1/5).  Neither has a conduction limit, which
//! does not exist for a plane in an infinite medium (Lienhard §8.4,
//! footnote 6).  So h → 0 with ΔT: as |ΔT|^(1/5) on the stable side and as
//! 1/ln(1/|ΔT|) in the thick-layer form on the unstable side.  The heat
//! flux q″ = h ΔT is continuous through ΔT = 0 with a zero slope there,
//! and needs no floor or smoothing width.
//!
//! Lienhard switches between the unstable forms at Ra_L* = 10⁷ and at
//! Nu_L* = 10, and the forms do not meet there: the switch is a step in h.

use crate::scalar::Scalar;

/// Rayleigh number on L* above which the unstable surface takes the
/// turbulent form, eq. 8.35 (Lienhard §8.4).
pub const UNSTABLE_TURBULENT_RA: f64 = 1e7;

/// Nusselt number on L* below which eq. 8.37a takes the thick-layer
/// correction of eq. 8.37b (Lienhard §8.4).
pub const THICK_LAYER_NU: f64 = 10.0;

/// The branch of the horizontal-surface law at one state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HorizontalSurfaceBranch {
    /// No buoyancy: ΔT = 0, β = 0 or no acceleration; q″ = 0.
    Still,
    /// Unstable, eq. 8.37a with the thick-layer correction 8.37b.
    UnstableThickLayer,
    /// Unstable, eq. 8.37a.
    UnstableLaminar,
    /// Unstable, eq. 8.35.
    UnstableTurbulent,
    /// Stable, eq. 8.39.
    Stable,
}

impl HorizontalSurfaceBranch {
    /// Every branch.
    pub const ALL: [HorizontalSurfaceBranch; 5] = [
        HorizontalSurfaceBranch::Still,
        HorizontalSurfaceBranch::UnstableThickLayer,
        HorizontalSurfaceBranch::UnstableLaminar,
        HorizontalSurfaceBranch::UnstableTurbulent,
        HorizontalSurfaceBranch::Stable,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            HorizontalSurfaceBranch::Still => "still",
            HorizontalSurfaceBranch::UnstableThickLayer => "unstableThickLayer",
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
    pub fn flux<S: Scalar>(&self, side: ZoneSide, dt: S, film: &FilmProps<S>) -> SurfaceFlux<S> {
        let still = SurfaceFlux {
            flux: S::constant(0.0),
            branch: HorizontalSurfaceBranch::Still,
        };
        let buoyancy = film.beta.value() * dt.value();
        if buoyancy == 0.0 || !(self.acceleration > 0.0) || !(self.area > 0.0) {
            return still;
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
            let (nu, branch) = if ra.value() >= UNSTABLE_TURBULENT_RA {
                let nu = ra.powc(1.0 / 3.0) * 0.14 * ((pr * 0.0107 + 1.0) / (pr * 0.01 + 1.0));
                (nu, HorizontalSurfaceBranch::UnstableTurbulent)
            } else {
                let shape = ((pr.recip() * 0.492).powc(9.0 / 16.0) + 1.0).powc(4.0 / 9.0);
                let nu = ra.powc(0.25) * 0.560 / shape;
                if nu.value() < THICK_LAYER_NU {
                    let thick = ((nu.recip() * 1.4 + 1.0).ln()).recip() * 1.4;
                    (thick, HorizontalSurfaceBranch::UnstableThickLayer)
                } else {
                    (nu, HorizontalSurfaceBranch::UnstableLaminar)
                }
            };
            (nu * film.k / l, branch)
        } else {
            let d = self.diameter();
            let ra = group * (d * d * d);
            let nu = ra.powc(0.2) * 0.82 * pr.powc(0.034);
            (nu * film.k / d, HorizontalSurfaceBranch::Stable)
        };
        SurfaceFlux {
            flux: h * dt,
            branch,
        }
    }
}
