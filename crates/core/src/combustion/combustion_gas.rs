//! Runtime combustion-gas model: bilinear interpolation of the committed CEA
//! chamber-equilibrium tables ([`super::cea_tables`]) in (ln Pc, O/F).
//!
//! This module is the ONLY place that reads the generated tables at runtime;
//! everything else (the schema, validation, and the reacting-junction model in
//! [`super::model`]) goes through [`lookup_combustion_gas`] /
//! [`lookup_chamber_t0_dual`]. See `tools/build-cea-tables.py` and
//! `docs/combustion.md` for how the tables were produced and why `gamma` here
//! is CEA's isentropic exponent gamma_s rather than cp_eq/cv_eq.
//!
//! Self-consistency: `R` and `cp` are DERIVED from the interpolated `mw` and
//! `gamma` (R = R_universal/mw, cp = gamma/(gamma-1)*R) rather than
//! interpolating a separately-tabulated cp. This guarantees the returned
//! state is always usable as a constant-property ideal-gas fluid model
//! (`IdealGas`) with cp, R, gamma satisfying the ideal-gas relation exactly —
//! interpolating cp_eq independently would not.
//!
//! Range handling: requests outside the tabulated (Pc, O/F) box are CLAMPED
//! to the nearest edge (never extrapolated) and flagged via `clamped_pc` /
//! `clamped_of` so callers (the junction summaries in the steady solver) can
//! surface a warning.

// NaN-aware guards: `!(x > 0.0)` is deliberately not `x <= 0.0` (NaN must be rejected).
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use std::sync::OnceLock;

use super::cea_tables::{self, CeaChamberTable, N_OF, N_PC};
use crate::dual::Dual;
use crate::js_compat::{js_log, js_number_to_string};
use crate::scalar::Scalar;

pub use crate::constants::R_UNIVERSAL;
pub use crate::schema::{CombustionGasState, CombustionPropellants};

/// Provenance of the committed tables (`CEA_PROVENANCE` in TS).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CeaProvenance {
    pub cea_version: &'static str,
    pub generated_by: &'static str,
}

pub const CEA_PROVENANCE: CeaProvenance = CeaProvenance {
    cea_version: cea_tables::CEA_VERSION,
    generated_by: cea_tables::CEA_GENERATED_BY,
};

/// Failure of a table lookup (invalid request, not an out-of-range one — those
/// clamp).
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CombustionError {
    #[error("lookupCombustionGas: pcPa must be a positive finite number, got {}", js_number_to_string(*.0))]
    InvalidPressure(f64),
    #[error("lookupCombustionGas: O/F must be a positive finite number, got {}", js_number_to_string(*.0))]
    InvalidMixtureRatio(f64),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CombustionGasBounds {
    pub pc_min_pa: f64,
    pub pc_max_pa: f64,
    pub of_min: f64,
    pub of_max: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CombustionGasResult {
    pub state: CombustionGasState,
    /// True if the requested Pc fell outside the table and was clamped.
    pub clamped_pc: bool,
    /// True if the requested O/F fell outside the table and was clamped.
    pub clamped_of: bool,
}

/// Propellant pairs with a committed table, in table order.
pub fn list_combustion_propellants() -> Vec<CombustionPropellants> {
    vec![CombustionPropellants::LoxRp1, CombustionPropellants::LoxCh4]
}

pub fn combustion_gas_bounds(propellants: CombustionPropellants) -> CombustionGasBounds {
    let table = require_table(propellants);
    CombustionGasBounds {
        pc_min_pa: table.pc_grid_pa[0],
        pc_max_pa: table.pc_grid_pa[N_PC - 1],
        of_min: table.of_grid[0],
        of_max: table.of_grid[N_OF - 1],
    }
}

/// Interpolate the equilibrium chamber gas state at (`pc_pa`, `of`).
///
/// `pc_pa`: chamber stagnation pressure \[Pa\], must be > 0.
/// `of`: oxidizer/fuel mass ratio, must be > 0.
pub fn lookup_combustion_gas(
    propellants: CombustionPropellants,
    pc_pa: f64,
    of: f64,
) -> Result<CombustionGasResult, CombustionError> {
    let table = require_table(propellants);
    if !(pc_pa > 0.0) || !pc_pa.is_finite() {
        return Err(CombustionError::InvalidPressure(pc_pa));
    }
    if !(of > 0.0) || !of.is_finite() {
        return Err(CombustionError::InvalidMixtureRatio(of));
    }

    let pc_b = bracket(ln_pc_grid_of(propellants), js_log(pc_pa));
    let of_b = bracket(&table.of_grid, of);

    let mw = bilerp(&table.mw, &pc_b, &of_b);
    let gamma = bilerp(&table.gamma_s, &pc_b, &of_b);
    let r = R_UNIVERSAL / mw;

    let state = CombustionGasState {
        t0: bilerp(&table.t0, &pc_b, &of_b),
        mw,
        r,
        gamma,
        cp: (gamma / (gamma - 1.0)) * r,
        mu: bilerp(&table.mu_pa_s, &pc_b, &of_b),
        cstar: bilerp(&table.cstar, &pc_b, &of_b),
    };

    Ok(CombustionGasResult {
        state,
        clamped_pc: pc_b.clamped,
        clamped_of: of_b.clamped,
    })
}

/// Adiabatic chamber temperature T0 \[K\] at (`pc_pa`, `of`) with derivative
/// propagation — the dual-number mirror of
/// `lookup_combustion_gas(...).state.t0` for the reacting-junction Newton
/// residual (`solver::kernel`).
///
/// The primal value is bit-identical to the scalar lookup (same bracket, same
/// bilinear arithmetic; instantiating this with `f64` returns exactly that
/// value). The derivative chains through the interpolation fractions: dT0/dPc
/// via the ln-Pc axis (d lnPc/dPc = 1/Pc), dT0/dOF directly. Where the lookup
/// point is CLAMPED to a table edge the interpolation fraction is constant, so
/// the propagated derivative is 0 in the clamped direction — the derivative of
/// the clamped function.
///
/// Unlike [`lookup_combustion_gas`] this does not validate its arguments (the
/// solver floors them first); a non-positive or NaN input propagates through
/// the `Dual`/`f64` domain-edge rules of [`Scalar`].
pub fn lookup_chamber_t0<S: Scalar>(propellants: CombustionPropellants, pc_pa: S, of: S) -> S {
    let table = require_table(propellants);
    let ln_pc_grid = ln_pc_grid_of(propellants);
    let pc_b = bracket(ln_pc_grid, js_log(pc_pa.value()));
    let of_b = bracket(&table.of_grid, of.value());

    let pc_t: S = if pc_b.clamped {
        S::constant(pc_b.t)
    } else {
        div_by_span(js_ln(pc_pa), ln_pc_grid[pc_b.i0], ln_pc_grid[pc_b.i1])
    };
    let of_t: S = if of_b.clamped {
        S::constant(of_b.t)
    } else {
        div_by_span(of, table.of_grid[of_b.i0], table.of_grid[of_b.i1])
    };

    let t0 = &table.t0;
    let v00 = t0[pc_b.i0][of_b.i0];
    let v01 = t0[pc_b.i0][of_b.i1];
    let v10 = t0[pc_b.i1][of_b.i0];
    let v11 = t0[pc_b.i1][of_b.i1];
    let v0 = S::constant(v00) + of_t * (v01 - v00);
    let v1 = S::constant(v10) + of_t * (v11 - v10);
    v0 + (v1 - v0) * pc_t
}

/// [`lookup_chamber_t0`] on [`Dual`] numbers (`lookupChamberT0Dual`).
pub fn lookup_chamber_t0_dual(propellants: CombustionPropellants, pc_pa: Dual, of: Dual) -> Dual {
    lookup_chamber_t0(propellants, pc_pa, of)
}

/// `log(x)` (`dual.ts: log`) with the primal on [`js_log`], so the dual
/// fraction's value stays bit-identical to the scalar lookup's bracket; the
/// derivative 1/x is unchanged (the shift is a constant of at most 1 ulp,
/// added exactly).
fn js_ln<S: Scalar>(x: S) -> S {
    let ln = x.ln();
    if !(x.value() > 0.0) {
        return ln;
    }
    ln + (js_log(x.value()) - ln.value())
}

/// Interpolation fraction t = (x − lo)/(hi − lo) as a scalar in x.
fn div_by_span<S: Scalar>(x: S, lo: f64, hi: f64) -> S {
    let span = hi - lo;
    if span == 0.0 {
        return S::constant(0.0);
    }
    (x - lo) / span
}

fn require_table(propellants: CombustionPropellants) -> &'static CeaChamberTable {
    match propellants {
        CombustionPropellants::LoxRp1 => &cea_tables::LOX_RP1,
        CombustionPropellants::LoxCh4 => &cea_tables::LOX_CH4,
    }
}

// ln(pc_grid_pa) is used (not pc_grid_pa directly) so interpolation is linear in
// ln(Pc), matching the log-spaced grid and the mildly-nonlinear Pc
// dependence of the equilibrium properties. Cached per table since it never
// changes across calls.
fn ln_pc_grid_of(propellants: CombustionPropellants) -> &'static [f64; N_PC] {
    static LOX_RP1: OnceLock<[f64; N_PC]> = OnceLock::new();
    static LOX_CH4: OnceLock<[f64; N_PC]> = OnceLock::new();
    let cell = match propellants {
        CombustionPropellants::LoxRp1 => &LOX_RP1,
        CombustionPropellants::LoxCh4 => &LOX_CH4,
    };
    cell.get_or_init(|| require_table(propellants).pc_grid_pa.map(js_log))
}

#[derive(Debug, Clone, Copy)]
struct Bracket {
    i0: usize,
    i1: usize,
    /// Interpolation fraction in \[0, 1\] between grid\[i0\] and grid\[i1\].
    t: f64,
    clamped: bool,
}

/// Locate the bracketing interval for `x` in a strictly increasing grid,
/// clamping to the end intervals when `x` is out of range.
fn bracket(grid: &[f64], x: f64) -> Bracket {
    let n = grid.len();
    if n == 1 {
        return Bracket {
            i0: 0,
            i1: 0,
            t: 0.0,
            clamped: x != grid[0],
        };
    }
    if x <= grid[0] {
        return Bracket {
            i0: 0,
            i1: 1,
            t: 0.0,
            clamped: x < grid[0],
        };
    }
    if x >= grid[n - 1] {
        return Bracket {
            i0: n - 2,
            i1: n - 1,
            t: 1.0,
            clamped: x > grid[n - 1],
        };
    }
    let mut lo = 0;
    let mut hi = n - 1;
    while hi - lo > 1 {
        let mid = (lo + hi) >> 1;
        if grid[mid] <= x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let span = grid[hi] - grid[lo];
    let t = if span == 0.0 {
        0.0
    } else {
        (x - grid[lo]) / span
    };
    Bracket {
        i0: lo,
        i1: hi,
        t,
        clamped: false,
    }
}

fn bilerp(table: &[[f64; N_OF]; N_PC], pc_b: &Bracket, of_b: &Bracket) -> f64 {
    let v00 = table[pc_b.i0][of_b.i0];
    let v01 = table[pc_b.i0][of_b.i1];
    let v10 = table[pc_b.i1][of_b.i0];
    let v11 = table[pc_b.i1][of_b.i1];
    let v0 = v00 + (v01 - v00) * of_b.t;
    let v1 = v10 + (v11 - v10) * of_b.t;
    v0 + (v1 - v0) * pc_b.t
}
