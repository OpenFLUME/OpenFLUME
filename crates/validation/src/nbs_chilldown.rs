//! NBS cryogenic transfer-line chilldown — versioned validation dataset.
//!
//! ============================================================================
//! PROVENANCE
//! ============================================================================
//! Primary source (summary table):
//!   Majumdar, A., LeClair, A., Moore, J. & Schallhorn, P.,
//!   "Generalized Fluid System Simulation Program (GFSSP), Version 6,"
//!   AIAA 2015-3850, 51st AIAA/SAE/ASEE Joint Propulsion Conference,
//!   Orlando FL, July 2015.  Table 6 — "Measured and Predicted Chilldown
//!   Time for NBS Test Setup" (p. 23).
//!   NTRS: <https://ntrs.nasa.gov/citations/20150016531>
//!
//! Underlying experiment:
//!   Brennan, J.A., Brentari, E.G., Smith, R.V., Steward, W.G.,
//!   "Cooldown of Cryogenic Transfer Lines — An Experimental Report,"
//!   NBS Report 9264 (NASA Contract R-45), National Bureau of Standards,
//!   Boulder CO, Nov 7 1966.  Also cataloged as NASA-CR-81338.
//!   NTRS: <https://ntrs.nasa.gov/citations/19670007291>
//!
//! VERIFICATION STATUS (2026-08-04):
//!   All 18 rows below were verified digit-for-digit against the rendered
//!   Table 6 image in the NTRS PDF of AIAA 2015-3850 (p. 23), and the 10
//!   LH2 rows were additionally cross-checked against Tables 4–5 of the
//!   earlier GFSSP paper (Majumdar, "No Vent Tank Fill and Transfer Line
//!   Chilldown Analysis by GFSSP," NASA M13-2805 / TFAWS 2013, p. 17 —
//!   identical values).  No discrepancies found.
//!   Station locations (20/80/141/198 ft) verified against BOTH
//!   AIAA 2015-3850 §4.3 ("thermocouple stations at distances of 20, 80,
//!   141, and 198 feet from the inlet") and the original NBS-9264 text
//!   ("station 3, 43.0 m away"; knee definition references the curve
//!   "60.4 m from the supply dewar" = station 4 at 198 ft = 60.3504 m).
//!   NOTE: the raw-data catalog at validation/data/raw/chilldown/CATALOG.md
//!   (external data-collection effort) lists the stations as
//!   "~20/60/100/140 ft" — that is WRONG; both primary sources agree on
//!   20/80/141/198 ft.  Flagged for correction.
//!
//! Related raw/digitized artifacts collected by the external data effort
//! (untracked in git at time of writing): validation/data/raw/chilldown/
//! (PDFs incl. NBS-9264 scan + AIAA-consistent companion papers) and
//! validation/data/digitized/chilldown/ (CSV extracts).  The NBS-9264
//! oscillograph FIGURES 2–51 (wall T / P / flow histories at the 4
//! stations) are their #1 digitization priority; when digitized they drop
//! into `NBS_CHILLDOWN_TRACES` below WITHOUT a schema change.
//!
//! ============================================================================
//! CHILLDOWN-TIME DEFINITION — READ THIS BEFORE USING THE DATA
//! ============================================================================
//! The NBS report is explicit that the quantity is not unique:
//!
//!   "The question of cooldown time is usually an important one, but,
//!    unfortunately, this quantity is not uniquely defined.  Several
//!    definitions have been used in the past with no specific one having
//!    a distinct advantage over others.  For the purposes of this report,
//!    cooldown time was defined as the time associated with the LOW
//!    TEMPERATURE KNEE in the temperature vs. time curve 60.4 m FROM THE
//!    SUPPLY DEWAR.  This definition of cooldown time is within a few
//!    seconds of the time taken to achieve steady flow and steady
//!    pressures, either of which could have been used as indicators."
//!    — NBS-9264 (Brennan et al. 1966)
//!
//! GFSSP adopts the same definition: "the chilldown time is defined as the
//! time corresponding to the low-temperature knee for a given transfer
//! line wall temperature curve" (Majumdar, TFAWS 2013, p. 17).
//!
//! So the measured numbers in this module are:
//!   (1) taken at STATION 4 — the most downstream instrument station,
//!       198 ft = 60.3504 m from the inlet (NBS rounds to "60.4 m").
//!       Station 4 is the last point on the line to chill, so this is
//!       effectively the FULL-LINE chilldown time.  Comparing against any
//!       upstream station systematically UNDERSTATES the measured value
//!       (this exact mistake — comparing our s2 node at ≈40.6 m against
//!       Table 6 — produced the confounded −27 %…−32 % "error" in the
//!       pre-baseline test comment).
//!   (2) read at the LOW-TEMPERATURE KNEE of the wall-temperature trace —
//!       the abrupt bend where the steep quench-front drop flattens toward
//!       the local liquid temperature.  It is a visual/graphical quantity,
//!       not a hard threshold.
//!
//! Our operationalization (see `ChilldownTimeDefinition` below): the knee is
//! approximated as the first time the wall temperature — linearly interpolated
//! in space to station 4 — crosses `Tsat_local(station 4) + marginK` from
//! above, where Tsat_local uses the late-time local pressure at the station
//! (the wall's physical asymptote is the LOCAL saturation temperature, not the
//! inlet one — pressure falls along the line).  This ONE definition is used for
//! the Table-6 times and, with the same threshold temperature taken from the
//! model solve of the run at its driving pressure, for the knees of the
//! digitized traces (src/validation/`trace_baseline`), so the model's and the
//! data's knees are compared like for like.  The digitized record carries no
//! pressure, which is why the model supplies it; a data trace that never
//! reaches the threshold has no knee under the definition.  The knee region is
//! STEEP (the wall drops of order 100 K within seconds of front passage), so
//! any threshold inside the knee band recovers nearly the same time; the
//! residual sensitivity to `margin_k` is QUANTIFIED in the chilldown report
//! rather than hidden.  Because the paper's definition is graphical, the
//! definition is kept CONFIGURABLE.
//!
//! Alternatives considered and rejected:
//!   - "First sample with T < threshold" (the repo's old convention):
//!     piecewise-constant in every model parameter ⇒ gradient identically
//!     zero a.e. — fatal for gradient-based calibration (measured trap;
//!     see `station_interp`).
//!   - Nearest-node sampling instead of spatial interpolation: at N=3–4
//!     three of the four experimental stations collapse onto the same
//!     solid node (measured completion-time gaps [30, 0, 0] s), so the
//!     "station" being compared changes with discretization — an
//!     ill-posed objective.
//!   - Threshold relative to INLET liquid temperature: walls legitimately
//!     chill BELOW the inlet saturation temperature because local pressure
//!     (hence local Tsat) falls along the line; an inlet-referenced
//!     threshold does not track the local knee.
//!
//! ============================================================================
//! UNCERTAINTY / NUISANCE NOTES (for a later Bayesian calibration)
//! ============================================================================
//! Documented in `NBS_CHILLDOWN_UNCERTAINTY_NOTES` and per-point
//! `uncertainty.notes`:
//!   [NBS-self-flagged] Temperature accuracy was "sacrificed in order to
//!     cover the entire range from ambient to liquid temperatures"
//!     (copper–constantan thermocouples referenced to LN2).  "The crossing
//!     of temperature curves in the low temperature region in some tests
//!     is undoubtedly the result of inaccuracies in the measurement" —
//!     e.g. station 3 reading WARMER than station 4, physically
//!     inconsistent for a downstream-propagating front.
//!   [NBS-self-flagged] Chilldown time itself is read off oscillograph
//!     charts at a visual knee ⇒ reading error of order seconds.
//!   [Later re-analysis, passed-down context — CRTech digitization study]
//!     Dominant modeling unknowns: initial liquid temperature not
//!     recorded (the initial WALL temperature is: the digitized traces start
//!     at 269–307 K, see `nbs_initial_temperature`); ortho/para hydrogen fraction unknown (LH2 cases);
//!     copper-alloy heat capacity unknown; ±1 % tube-ID tolerance
//!     identified as a dominant sensitivity.
//!   [This module] GFSSP's "predicted" times are MODEL OUTPUT (a 33-node
//!     network: 31 fluid nodes plus the two boundary nodes; Miropolskii
//!     film-boiling correlation), kept alongside the measurements as the
//!     published baseline to beat — never treat them as data.

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use openflume_core::js_compat::js_max;

// ---------------------------------------------------------------------------
// Unit conversions (single conversion path — every SI value below derives
// from the published original-unit values through these functions).
// ---------------------------------------------------------------------------

/// Exact: 1 psi = 6894.757293168 Pa (NIST).
pub const PA_PER_PSI: f64 = 6894.757293168;

pub const fn psia_to_pa(psia: f64) -> f64 {
    psia * PA_PER_PSI
}

/// `T[K] = (T[°F] − 32) × 5/9 + 273.15`.
pub const fn deg_f_to_k(deg_f: f64) -> f64 {
    ((deg_f - 32.0) * 5.0) / 9.0 + 273.15
}

pub const fn ft_to_m(ft: f64) -> f64 {
    ft * 0.3048
}

pub const fn inch_to_m(inch: f64) -> f64 {
    inch * 0.0254
}

// ---------------------------------------------------------------------------
// Test-rig geometry — SINGLE SOURCE OF TRUTH.
// Examples and tests must import this instead of hardcoding.
// ---------------------------------------------------------------------------

/// Instrument-station index as numbered in NBS-9264 / the GFSSP papers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Station {
    S1 = 1,
    S2 = 2,
    S3 = 3,
    S4 = 4,
}

impl Station {
    pub const ALL: [Station; 4] = [Station::S1, Station::S2, Station::S3, Station::S4];

    /// The 1–4 id.
    pub const fn id(self) -> u8 {
        self as u8
    }

    /// 0-based index (`id − 1`).
    pub const fn index(self) -> usize {
        self as usize - 1
    }

    pub const fn from_id(id: u8) -> Option<Station> {
        match id {
            1 => Some(Station::S1),
            2 => Some(Station::S2),
            3 => Some(Station::S3),
            4 => Some(Station::S4),
            _ => None,
        }
    }
}

impl Serialize for Station {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_u8(self.id())
    }
}

impl<'de> Deserialize<'de> for Station {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let id = u8::deserialize(d)?;
        Station::from_id(id)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown station id {id}")))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RigStation {
    pub id: Station,
    /// Axial distance from the line inlet (supply-dewar side), metres.
    pub x_m: f64,
    /// Same, in feet (as published: 20/80/141/198 ft).
    pub x_ft: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RigProvenance {
    pub source_doc: &'static str,
    pub underlying_experiment: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChilldownRig {
    /// Vacuum-jacketed horizontal copper transfer line.
    pub length_m: f64,
    pub length_ft: f64,
    pub inner_diameter_m: f64,
    pub inner_diameter_in: f64,
    pub outer_diameter_m: f64,
    pub outer_diameter_in: f64,
    pub material: &'static str,
    pub vacuum_jacketed: bool,
    /// Thermocouple/pressure stations, measured from the line inlet.
    /// Sources: AIAA 2015-3850 §4.3; NBS-9264 (station 3 "43.0 m", knee
    /// curve "60.4 m" from dewar).  Station 4 is 2 ft short of the outlet.
    pub stations: [RigStation; 4],
    /// Pressurized supply dewar capacity, US gallons (AIAA 2015-3850 §4.3).
    pub supply_dewar_gal: f64,
    /// Line discharge condition: vapor vents to atmosphere at the outlet.
    pub discharge: &'static str,
    pub provenance: RigProvenance,
}

pub const NBS_CHILLDOWN_RIG: ChilldownRig = ChilldownRig {
    length_m: ft_to_m(200.0), // 60.96 m (200 ft)
    length_ft: 200.0,
    inner_diameter_m: inch_to_m(0.625), // 0.015875 m (5/8 in ID)
    inner_diameter_in: 0.625,
    outer_diameter_m: inch_to_m(0.75), // 0.01905 m (3/4 in OD)
    outer_diameter_in: 0.75,
    material: "copper",
    vacuum_jacketed: true,
    stations: [
        RigStation {
            id: Station::S1,
            x_m: ft_to_m(20.0),
            x_ft: 20.0,
        }, // 6.096 m
        RigStation {
            id: Station::S2,
            x_m: ft_to_m(80.0),
            x_ft: 80.0,
        }, // 24.384 m
        RigStation {
            id: Station::S3,
            x_m: ft_to_m(141.0),
            x_ft: 141.0,
        }, // 42.9768 m ≈ 42.98 m
        RigStation {
            id: Station::S4,
            x_m: ft_to_m(198.0),
            x_ft: 198.0,
        }, // 60.3504 m ≈ 60.35 m
    ],
    supply_dewar_gal: 80.0,
    discharge: "atmospheric",
    provenance: RigProvenance {
        source_doc: "AIAA 2015-3850 (NTRS 20150016531) §4.3",
        underlying_experiment: "NBS-9264 / NASA-CR-81338 (NTRS 19670007291)",
    },
};

/// Wall discretization of every NBS 9264 validation solve (options of
/// [`build_chilldown_two_phase`](crate::chilldown_two_phase::build_chilldown_two_phase))
/// — single source of truth for the report, the CI gate and the manual N sweep.
///
/// GFSSP's layout of this line (AIAA 2015-3850 §4.3): 30 pipe segments of
/// 80 in between 31 INTERNAL fluid nodes, each with its own solid node
/// ("the total mass is distributed to 31 solid nodes"), and the dewar and the
/// ambient outlet as boundary nodes 1 and 33.  OpenFLUME reproduces it with
/// `endNodeLayout: 'internal'`: N segments between N + 1 internal fluid
/// nodes at x = 0 … L, a wall node on each (so every wall node convects to a
/// solved fluid node at its own position and none to a boundary node), and
/// the boundary nodes on short, negligible-friction end branches; N = 30
/// is GFSSP's resolution.
///
/// The earlier layout ('boundary': N segments between the boundary nodes, the
/// end wall nodes borrowing a neighbour) tied the outlet wall — the wall that
/// defines the station-4 chilldown time — to the fluid a segment length
/// L/N upstream of it.  That offset is 20 m at N = 3, and it chilled the
/// outlet wall early by roughly the front's transit time over it, so the
/// knee time depended on N through the layout alone (docs/validation/
/// chilldown-report.md, "Layout").
///
///   - The end wall nodes carry half a segment of copper and wetted area
///     ('halfSegment') and the end fluid nodes half a segment of volume, so
///     the total wall mass, wetted area and fluid volume equal the line's, as
///     GFSSP distributes the total line mass over its solid nodes.
///   - Temperature-dependent NIST OFHC-copper cp(T) and k(T).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineWallModel {
    pub end_node_layout: &'static str,
    pub end_wall_lumping: &'static str,
    pub wall_material: &'static str,
}

pub const NBS_LINE_WALL_MODEL: LineWallModel = LineWallModel {
    end_node_layout: "internal",
    end_wall_lumping: "halfSegment",
    wall_material: "ofhc-copper",
};

/// Loss coefficient K of the inlet restriction (dewar → line) of the NBS 9264
/// validation solves, on the line's flow area.  GFSSP's model of this line
/// has a restriction branch at the inlet (AIAA 2015-3850 Fig. 14) whose
/// coefficient is not published, so the value is set from a physical
/// argument and never fitted to the data or to GFSSP: a sharp-edged entrance
/// from the dewar (K ≈ 0.5) plus a fully open valve (K of order 1 for a
/// full-port valve), i.e. K = 2.  The report quotes K = 1 and K = 5 as the
/// sensitivity (docs/validation/chilldown-report.md, "Inlet restriction").
pub const NBS_INLET_RESTRICTION_K: f64 = 2.0;
/// The two K values of the inlet-restriction sensitivity study.
pub const NBS_INLET_RESTRICTION_K_SENSITIVITY: [f64; 2] = [1.0, 5.0];

/// Flow model of every NBS 9264 validation solve (options of
/// `buildChilldownTwoPhase`), applied together with [`NBS_LINE_WALL_MODEL`].
///
///   - Longitudinal inertia (momentum flux and kinetic energy) on: GFSSP's
///     chilldown formulation includes it (Cross, Majumdar, Bennett and Malla,
///     J. Spacecraft Rockets 39(2), 2002, Eq. 17); without it the outlet flow
///     of the vapor-filled line is supersonic (peak outlet-node Mach number
///     1.27–1.93 in the four representative cases at N = 30, at most 0.72
///     with it; docs/validation/chilldown-report.md, "Longitudinal inertia").
///   - An inlet restriction of K = [`NBS_INLET_RESTRICTION_K`] in place of the
///     negligible-friction inlet branch, standing for GFSSP's inlet valve
///     branch; without it the first fluid node sits at the dewar pressure
///     and a subcooled inlet flips it between liquid and two-phase, which
///     stalls the Newton iteration.
///
/// The outlet stays at 101325 Pa.  NBS and GFSSP give 12.05 psia (83.08 kPa)
/// at the outlet, but GFSSP's model also has an exit restriction whose
/// coefficient is not published; at 83.08 kPa without it the subcooled-LN2
/// outlet node stays two-phase and station 4 never reaches the knee
/// (report, "Outlet pressure and the exit restriction").
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineFlowModel {
    pub longitudinal_inertia: bool,
    pub inlet_restriction_k: f64,
}

pub const NBS_LINE_FLOW_MODEL: LineFlowModel = LineFlowModel {
    longitudinal_inertia: true,
    inlet_restriction_k: NBS_INLET_RESTRICTION_K,
};

/// Outlet (ambient) pressure of the NBS 9264 validation solves \[Pa\].
pub const NBS_OUTLET_PRESSURE_PA: f64 = 101325.0;
/// Outlet pressure documented by NBS 9264 / GFSSP (12.05 psia) \[Pa\]; used
/// only for the outlet-pressure sensitivity.
pub const NBS_DOCUMENTED_OUTLET_PRESSURE_PA: f64 = 83082.0;

/// The pre-GFSSP-layout wall model (end walls borrowing a neighbour), kept
/// to quantify the layout effect and as a reference for older results.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LegacyLineWallModel {
    pub end_node_layout: &'static str,
    pub inlet_wall_coupling: &'static str,
    pub outlet_wall_coupling: &'static str,
    pub end_wall_lumping: &'static str,
    pub wall_material: &'static str,
}

pub const NBS_LINE_WALL_MODEL_LEGACY: LegacyLineWallModel = LegacyLineWallModel {
    end_node_layout: "boundary",
    inlet_wall_coupling: "downwind",
    outlet_wall_coupling: "upwind",
    end_wall_lumping: "halfSegment",
    wall_material: "ofhc-copper",
};

/// Fixed backward-Euler step of the NBS 9264 validation solves, per fluid \[s\].
/// Chosen from the time-step study of the report (docs/validation/
/// chilldown-report.md, "Time step"), which solves a saturated and a subcooled
/// case of each fluid at N = 3 and N = 30 with the step doubled and halved.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimeStepsS {
    pub ln2: f64,
    pub lh2: f64,
}

pub const NBS_TIME_STEP_S: TimeStepsS = TimeStepsS {
    ln2: 5.0,
    lh2: 1.25,
};

/// Solve horizon \[s\] of a Table-6 row: three times the measured chilldown
/// time (at least 300 s), so a model that is late by a factor of two still
/// crosses its knee inside the record and the late-time pressure that sets
/// the local saturation temperature is a settled value.
pub fn chilldown_horizon_s(experimental_chilldown_time_s: f64) -> f64 {
    js_max(
        300.0,
        ((3.0 * experimental_chilldown_time_s) / 10.0).ceil() * 10.0,
    )
}

// ---------------------------------------------------------------------------
// Chilldown-time definition (see the long comment at the top of this file).
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "camelCase")]
pub enum ChilldownThreshold {
    /// `T_thresh = Tsat(P_local,late at the station) + marginK`.
    /// DEFAULT — tracks the local knee asymptote (see top-of-file comment).
    /// `P_local,late` = mean of the spatially-interpolated pressure trace at
    /// the station over the final 10 % of samples.
    #[serde(rename_all = "camelCase")]
    AboveLocalTsat { margin_k: f64 },
    /// `T_thresh = T_inlet_liquid + marginK` (inlet Tsat for saturated cases,
    /// the subcooling reference temperature for subcooled cases).
    #[serde(rename_all = "camelCase")]
    AboveInletLiquid { margin_k: f64 },
    /// `T_thresh = valueK` outright (e.g. the repo's historical 100 K).
    #[serde(rename_all = "camelCase")]
    Fixed { value_k: f64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChilldownTimeDefinition {
    /// Which instrument station defines the chilldown time.  Per NBS-9264
    /// this MUST be station 4 (198 ft / 60.3504 m) for Table-6 comparability;
    /// it is configurable only so the sensitivity to the choice can be
    /// measured, not because other choices are defensible against Table 6.
    pub station: Station,
    pub threshold: ChilldownThreshold,
}

pub const DEFAULT_CHILLDOWN_TIME_DEFINITION: ChilldownTimeDefinition = ChilldownTimeDefinition {
    station: Station::S4,
    threshold: ChilldownThreshold::AboveLocalTsat { margin_k: 15.0 },
};

// ---------------------------------------------------------------------------
// The 18 Table-6 data points.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChilldownFluid {
    #[serde(rename = "LH2")]
    Lh2,
    #[serde(rename = "LN2")]
    Ln2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InletCondition {
    Saturated,
    Subcooled,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DrivingPressure {
    pub psia: f64,
    pub pa: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TemperatureDegFK {
    pub deg_f: f64,
    #[serde(rename = "K")]
    pub k: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Table6Provenance {
    pub source_doc: String,
    pub source_table: String,
    pub underlying_experiment: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChilldownUncertainty {
    /// Estimated 1σ reading uncertainty on the chilldown time (s).
    /// NOT from the source — NBS gives no error bars; this is a
    /// conservative engineering estimate for chart-read times at a visual
    /// knee (oscillograph trace width + knee placement), to be refined (or
    /// replaced by a calibrated likelihood) by the Bayesian stage.
    pub time_s: f64,
    pub basis: String,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChilldownDataPoint {
    /// Stable identifier, e.g. `satLN2-P74.97`.
    pub id: String,
    pub fluid: ChilldownFluid,
    pub inlet_condition: InletCondition,
    /// Tank/dewar driving pressure.
    pub driving_pressure: DrivingPressure,
    /// Saturated cases only: fluid in the dewar is saturated at the driving
    /// pressure; this is the published saturation temperature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saturation_temperature: Option<TemperatureDegFK>,
    /// Subcooled cases only: fluid in the dewar is held at this fixed
    /// subcooled temperature (LH2: −424.57 °F = 19.50 K;
    /// LN2: −322.87 °F = 76.00 K).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subcooled_at_temperature: Option<TemperatureDegFK>,
    /// Measured chilldown time (s) — NBS experiment, station-4 knee.
    pub experimental_chilldown_time_s: f64,
    /// GFSSP's own published prediction (s) from the same table.  This is
    /// the published model baseline we compare against — NOT data.
    pub gfssp_predicted_chilldown_time_s: f64,
    pub provenance: Table6Provenance,
    pub uncertainty: ChilldownUncertainty,
}

const TABLE6_SOURCE_DOC: &str = "AIAA 2015-3850 (GFSSP Version 6), NTRS 20150016531";
const TABLE6_SOURCE_TABLE: &str =
    "Table 6 \"Measured and Predicted Chilldown Time for NBS Test Setup\", p. 23";
const TABLE6_UNDERLYING_EXPERIMENT: &str =
    "NBS-9264 / NASA-CR-81338 (Brennan et al. 1966), NTRS 19670007291";

const CHART_READING_BASIS: &str = "Estimate (not from source): oscillograph chart reading at a visual \
low-temperature knee; ±5 s is conservative against the 30–250 s \
measured times.  NBS-9264 flags low-temperature TC inaccuracies and \
physically-inconsistent curve crossings (see module header).";

/// NBS-9264's own low-temperature measurement caveat, attached to every
/// point (the report does not identify WHICH tests were affected).
const NBS_LOW_T_CAVEAT: &str = "NBS-9264: \"The crossing of temperature curves in the low temperature \
region in some tests is undoubtedly the result of inaccuracies in the \
measurement\" — e.g. station 3 observed warmer than station 4; \
temperature accuracy sacrificed to span ambient→liquid range \
(copper-constantan TCs referenced to LN2).";

fn point(
    id: &str,
    fluid: ChilldownFluid,
    inlet_condition: InletCondition,
    psia: f64,
    temp_deg_f: f64,
    experimental_s: f64,
    gfssp_s: f64,
) -> ChilldownDataPoint {
    let temp = TemperatureDegFK {
        deg_f: temp_deg_f,
        k: deg_f_to_k(temp_deg_f),
    };
    let (saturation_temperature, subcooled_at_temperature) = match inlet_condition {
        InletCondition::Saturated => (Some(temp), None),
        InletCondition::Subcooled => (None, Some(temp)),
    };
    ChilldownDataPoint {
        id: id.to_string(),
        fluid,
        inlet_condition,
        driving_pressure: DrivingPressure {
            psia,
            pa: psia_to_pa(psia),
        },
        saturation_temperature,
        subcooled_at_temperature,
        experimental_chilldown_time_s: experimental_s,
        gfssp_predicted_chilldown_time_s: gfssp_s,
        provenance: Table6Provenance {
            source_doc: TABLE6_SOURCE_DOC.to_string(),
            source_table: TABLE6_SOURCE_TABLE.to_string(),
            underlying_experiment: TABLE6_UNDERLYING_EXPERIMENT.to_string(),
        },
        // Every point carries NBS-9264's own low-temperature caveat.
        uncertainty: ChilldownUncertainty {
            time_s: 5.0,
            basis: CHART_READING_BASIS.to_string(),
            notes: vec![NBS_LOW_T_CAVEAT.to_string()],
        },
    }
}

fn build_data() -> Vec<ChilldownDataPoint> {
    use ChilldownFluid::{Lh2, Ln2};
    use InletCondition::{Saturated, Subcooled};
    vec![
        // Saturated LH2 — Table 6 upper-left.
        point("satLH2-P74.97", Lh2, Saturated, 74.97, -411.06, 68.0, 70.0),
        point("satLH2-P86.73", Lh2, Saturated, 86.73, -409.08, 62.0, 69.0),
        point("satLH2-P111.72", Lh2, Saturated, 111.72, -406.4, 42.0, 50.0),
        point(
            "satLH2-P161.72",
            Lh2,
            Saturated,
            161.72,
            -402.13,
            30.0,
            33.0,
        ),
        // Subcooled LH2 (subcooled at −424.57 °F) — Table 6 upper-right.
        point(
            "subLH2-P36.75",
            Lh2,
            Subcooled,
            36.75,
            -424.57,
            148.0,
            150.0,
        ),
        point("subLH2-P61.74", Lh2, Subcooled, 61.74, -424.57, 75.0, 80.0),
        point("subLH2-P86.73", Lh2, Subcooled, 86.73, -424.57, 62.0, 60.0),
        point(
            "subLH2-P111.72",
            Lh2,
            Subcooled,
            111.72,
            -424.57,
            41.0,
            45.0,
        ),
        point(
            "subLH2-P136.72",
            Lh2,
            Subcooled,
            136.72,
            -424.57,
            32.0,
            35.0,
        ),
        point("subLH2-P161.7", Lh2, Subcooled, 161.7, -424.57, 28.0, 30.0),
        // Saturated LN2 — Table 6 lower-left.
        point(
            "satLN2-P61.74",
            Ln2,
            Saturated,
            61.74,
            -294.09,
            165.0,
            185.0,
        ),
        point(
            "satLN2-P74.97",
            Ln2,
            Saturated,
            74.97,
            -289.71,
            150.0,
            160.0,
        ),
        point(
            "satLN2-P86.73",
            Ln2,
            Saturated,
            86.73,
            -286.24,
            130.0,
            140.0,
        ),
        // Subcooled LN2 (subcooled at −322.87 °F) — Table 6 lower-right.
        point(
            "subLN2-P36.75",
            Ln2,
            Subcooled,
            36.75,
            -322.87,
            222.0,
            250.0,
        ),
        point(
            "subLN2-P49.97",
            Ln2,
            Subcooled,
            49.97,
            -322.87,
            170.0,
            175.0,
        ),
        point(
            "subLN2-P61.74",
            Ln2,
            Subcooled,
            61.74,
            -322.87,
            129.0,
            140.0,
        ),
        point(
            "subLN2-P74.97",
            Ln2,
            Subcooled,
            74.97,
            -322.87,
            100.0,
            100.0,
        ),
        point("subLN2-P86.73", Ln2, Subcooled, 86.73, -322.87, 85.0, 90.0),
    ]
}

/// All 18 Table-6 rows: 4 sat LH2 + 6 subcooled LH2 + 3 sat LN2 + 5 subcooled LN2.
pub fn nbs_chilldown_data() -> &'static [ChilldownDataPoint] {
    static D: OnceLock<Vec<ChilldownDataPoint>> = OnceLock::new();
    D.get_or_init(build_data)
}

// ---------------------------------------------------------------------------
// Documented nuisance/uncertainty notes (module level) — see header.
// ---------------------------------------------------------------------------

pub const NBS_CHILLDOWN_UNCERTAINTY_NOTES: [&str; 6] = [
    "NBS-9264 (self-flagged): temperature accuracy \"sacrificed in order to \
cover the entire range from ambient to liquid temperatures\"; \
copper-constantan thermocouples referenced to liquid nitrogen.",
    "NBS-9264 (self-flagged): low-temperature curve crossings (e.g. station 3 \
warmer than station 4) \"undoubtedly the result of inaccuracies in the \
measurement\" — treat per-station low-T readings as suspect.",
    "NBS-9264 (self-flagged): chilldown time is a visual knee read off \
oscillograph charts; \"within a few seconds of the time taken to \
achieve steady flow and steady pressures\".",
    "Later re-analysis (CRTech digitization study, passed-down context): \
dominant modeling unknowns are the unrecorded initial liquid \
temperature, unknown ortho/para hydrogen fraction (LH2), unknown \
copper-alloy cp, and ±1% tube-ID tolerance sensitivity.",
    "This module: GFSSP \"predicted\" times are a 33-node-network model \
output (31 fluid nodes plus the two boundary nodes; Miropolskii film-boiling correlation) — the published \
baseline to compare against, NOT experimental data.",
    "This module: chilldown-time operationalization (station-4 knee as a \
configurable threshold crossing) contributes a definitional \
sensitivity that is QUANTIFIED in the chilldown baseline and \
must be carried into any calibration likelihood.",
];

// ---------------------------------------------------------------------------
// Future digitized transient traces — EXPLICIT SHAPE, EMPTY FOR NOW.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TraceProvenance {
    #[serde(rename = "sourceDoc")]
    pub source_doc: String,
    pub figure: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EstimatedUncertainty {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_s: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temp_k: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Vec<String>>,
}

/// A digitized wall-temperature history at one instrument station for one
/// experimental run (the external data effort's deliverable: NBS-9264
/// oscillograph Figures 2–51).
///
/// Drop-in contract (so digitized data lands here WITHOUT a schema rewrite):
///   - `run_id`    : free-form identifier from the digitization effort
///                   (e.g. 'nbs9264-fig12'); if the run corresponds to a
///                   Table-6 condition, ALSO set `condition_id` to that
///                   point's `id` (e.g. 'satLN2-P61.74') so traces and
///                   summary points cross-reference.
///   - `station`   : 1–4, indexing `NBS_CHILLDOWN_RIG.stations`.
///   - `times_s` / `wall_temps_k` : SI, equal length, ascending times.
///   - `provenance` : which document/figure/page the trace came from.
///   - `digitization_method` : e.g. 'manual-point-read', 'WebPlotDigitizer',
///                   'image-processing pipeline' — free text, required.
///   - `estimated_uncertainty` : digitizer's own error estimate
///                   (timeS/tempK + notes); distinct from the instrument
///                   uncertainty already recorded on the summary points.
///
/// Pressure and flow-rate histories (also in the NBS figures) can reuse
/// this envelope later by adding a `quantity` discriminant — a
/// backwards-compatible extension, not a rewrite.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DigitizedWallTempTrace {
    pub run_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition_id: Option<String>,
    pub station: Station,
    pub times_s: Vec<f64>,
    pub wall_temps_k: Vec<f64>,
    pub provenance: TraceProvenance,
    pub digitization_method: String,
    pub estimated_uncertainty: EstimatedUncertainty,
}

/// Digitized transient wall-temperature traces.  EMPTY today — the corpus of
/// digitized NBS-9264 runs lives in `nbs_trace_corpus` (which extends this
/// shape) and this list is left untouched for backward compatibility.
pub fn nbs_chilldown_traces() -> &'static [DigitizedWallTempTrace] {
    &[]
}

// ---------------------------------------------------------------------------
// Small accessors
// ---------------------------------------------------------------------------

pub fn get_chilldown_points(
    fluid: ChilldownFluid,
    inlet_condition: InletCondition,
) -> Vec<&'static ChilldownDataPoint> {
    nbs_chilldown_data()
        .iter()
        .filter(|p| p.fluid == fluid && p.inlet_condition == inlet_condition)
        .collect()
}

/// Station position (m) for a 1–4 station id.
pub fn station_x_m(id: Station) -> f64 {
    NBS_CHILLDOWN_RIG.stations[id.index()].x_m
}

/// Station position (m) for a numeric id; unknown ids are errors
/// (`stationXM`'s "Unknown station id").
pub fn station_x_m_by_id(id: u8) -> Result<f64> {
    Station::from_id(id)
        .map(station_x_m)
        .ok_or_else(|| Error::Invalid(format!("Unknown station id {id}")))
}
