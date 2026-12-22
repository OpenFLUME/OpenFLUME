//! The top-level persisted document: `NetworkConfig` and its settings.

use std::fmt;

use indexmap::IndexMap;
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::branches::Branch;
use super::fluids::{FluidSpec, SpeciesConfig};
use super::interfaces::Interface;
use super::junctions::JunctionConfig;
use super::logic::{ControllerConfig, LogicRule, UserComponentLibraryEntry};
use super::nodes::{FluidNode, GravityVector};
use super::shafts::ShaftConfig;
use super::solids::{Conductor, SolidNode};
use super::tanks::Tank;
use super::variants::VariantSpec;

/// The canonical NetworkConfig schema version.  Decoding accepts exactly this
/// version; anything else is rejected explicitly (`config::decode_network_config`).
pub const SUPPORTED_CONFIG_VERSION: u32 = 2;

/// Zero-sized marker for the schema version: serialises as `2` and refuses to
/// deserialise anything else, so a `Meta` can only ever hold the supported
/// version.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct SchemaVersion;

impl Serialize for SchemaVersion {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u32(SUPPORTED_CONFIG_VERSION)
    }
}

struct VersionVisitor;

impl Visitor<'_> for VersionVisitor {
    type Value = SchemaVersion;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "schema version {SUPPORTED_CONFIG_VERSION}")
    }

    fn visit_u64<E: de::Error>(self, v: u64) -> Result<SchemaVersion, E> {
        if v == u64::from(SUPPORTED_CONFIG_VERSION) {
            Ok(SchemaVersion)
        } else {
            Err(E::custom(format!(
                "unsupported config version {v} — this build supports version {SUPPORTED_CONFIG_VERSION}"
            )))
        }
    }

    fn visit_f64<E: de::Error>(self, v: f64) -> Result<SchemaVersion, E> {
        if v == f64::from(SUPPORTED_CONFIG_VERSION) {
            Ok(SchemaVersion)
        } else {
            Err(E::custom(format!(
                "unsupported config version {v} — this build supports version {SUPPORTED_CONFIG_VERSION}"
            )))
        }
    }
}

impl<'de> Deserialize<'de> for SchemaVersion {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(VersionVisitor)
    }
}

/// Document identity: the file's name and schema version.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Meta {
    pub name: String,
    pub version: SchemaVersion,
}

impl Meta {
    pub fn new(name: impl Into<String>) -> Self {
        Meta {
            name: name.into(),
            version: SchemaVersion,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SolveMode {
    Steady,
    Transient,
}

/// Spatial scheme for the momentum-flux (longitudinal inertia) term (default
/// `upwind`; no effect unless `momentumFlux` is on).
///
///   `upwind`  — limited-upwind momentum advection (GFSSP-style faces with a
///     MUSCL/van Albada limited reconstruction).  Each COMPRESSIBLE areal
///     branch (ideal gas always; real fluid when `kineticEnergy` is on, since
///     that is when its ρ(P, h) carries the Mach coupling) carries ONE
///     exit-face velocity u_j = |ṁ_j|/(ρ_face·A_exit), with ρ_face the donor
///     (upstream-node) density plus half a van Albada-limited slope, clamped
///     between the endpoint densities; branch j's flux difference is
///     ṁ_j·(u_j − ū_up) with ū_up the mass-flow-weighted exit-face velocity
///     of the branches feeding its donor node.  The limiter clips a large
///     downwind density jump to the upstream slope, so a momentum row's
///     sensitivity to its downwind density stays bounded by grid-smooth
///     increments — the central form's discrete "expansion shock" roots
///     (entropy-violating subsonic→supersonic branch jumps that satisfy the
///     exact integral balance) cease to exist BY CONSTRUCTION, and transonic
///     solves become seed-robust.  Second-order on smooth profiles;
///     first-order at the sonic cell, where the choked mass flow lands a few
///     percent above the isentrope value (GFSSP-class; measured 2–6% on the
///     validation grids, vs <1% for `central` where central converges).
///     Branches whose donor node has no feeding areal branch (chain
///     entrances, plenums, junction nodes, single-branch networks) and all
///     incompressible-path branches (liquids; real fluids without
///     `kineticEnergy` — no Mach coupling, hence no expansion-shock
///     pathology) keep the central form, bit-identical.
///
///   `central` — the legacy exact integral form ΔP_accel =
///     (ṁ/Ā)(u_dwn − u_up) with u at the ENDPOINT states (downwind density
///     included).  Second-order on smooth profiles and the more accurate
///     choice when it converges to the physical root (the second-law audit
///     certifies that; see `transonicAdmissibility`), but it admits the
///     nonphysical roots above, and on some transonic grids they own the
///     basin of attraction: the LOX/RP-1 thruster example converges cleanly
///     under `central` from every seed tried — including an exact isentropic
///     profile and a converged upwind solution — and every time onto an
///     INADMISSIBLE root.  A clean residual is therefore not evidence of a
///     physical answer here; leave the audit on.  Bit-identical to
///     pre-scheme builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MomentumFluxScheme {
    Upwind,
    Central,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TimeStepping {
    Fixed,
    Adaptive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SteadySolverKind {
    Ptc,
    Direct,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Globalization {
    TrustRegion,
    LineSearch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum JacobianKind {
    Hybrid,
    Fd,
}

/// Fluid state at which transient convection-conductor h correlations (named
/// models and `custom` expressions) are evaluated.  Transient solves only;
/// steady solves ignore it.
///
///   `current` (default) — the current outer iterate of the step: h is
///     re-evaluated from the iterate's own fluid and wall state between outer
///     iterations (bit-identical to builds without the setting).
///   `lagged` — the FLUID-node inputs of every correlation (pressure,
///     enthalpy and everything derived from it: T, quality, phase, density,
///     viscosity, transport and saturation properties; branch flows and mass
///     flux G) are taken from the state at the start of the (sub)step, i.e.
///     the last accepted state.  The WALL (solid-node) temperature stays the
///     current iterate, so wall-driven regime switches remain implicit.  Only
///     the h evaluation changes: the conductor heat rate is still
///     h·(T_wall − T_fluid) with both temperatures at the current iterate.
///     Introduces an O(dt) lag in h's response to the fluid state; removes
///     the outer-loop feedback of a correlation that depends steeply on the
///     iterate's own node state (e.g. a dry-out taper in quality).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClosureFluidState {
    Current,
    Lagged,
}

/// A non-negative integer setting.  JSON `1e3` and `1000` are the same number
/// in JavaScript; this accepts an integral float so files written either way
/// load.
#[derive(Debug, Clone, Copy)]
struct Count(u32);

struct CountVisitor;

impl Visitor<'_> for CountVisitor {
    type Value = Count;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a non-negative integer")
    }

    fn visit_u64<E: de::Error>(self, v: u64) -> Result<Count, E> {
        u32::try_from(v)
            .map(Count)
            .map_err(|_| E::custom("integer out of range"))
    }

    fn visit_i64<E: de::Error>(self, v: i64) -> Result<Count, E> {
        u32::try_from(v)
            .map(Count)
            .map_err(|_| E::custom("expected a non-negative integer"))
    }

    fn visit_f64<E: de::Error>(self, v: f64) -> Result<Count, E> {
        if v.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&v) {
            Ok(Count(v as u32))
        } else {
            Err(E::custom("expected a non-negative integer"))
        }
    }
}

impl<'de> Deserialize<'de> for Count {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(CountVisitor)
    }
}

fn de_count<'de, D: Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    Count::deserialize(d).map(|c| c.0)
}

fn de_opt_count<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    Option::<Count>::deserialize(d).map(|c| c.map(|c| c.0))
}

/// Adaptive-stepping controls (`settings.adaptive`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdaptiveSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dt_initial: Option<f64>,
    pub dt_min: f64,
    pub dt_max: f64,
    pub rel_tol: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abs_tol_p: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abs_tol_t: Option<f64>,
    /// Absolute mass-flow tolerance [kg/s] for the error norm's ṁ channel.
    /// Only branches whose ṁ is a genuine dynamic state (fluid inertia) enter
    /// the norm; algebraic branches follow the node states and are already
    /// controlled through them. Default 1e-4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abs_tol_mdot: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub safety: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Settings {
    pub mode: SolveMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dt: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_time: Option<f64>,
    pub tolerance: f64,
    #[serde(deserialize_with = "de_count")]
    pub max_iterations: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relaxation: Option<f64>,
    /// Gravity vector [m/s²].  Optional (defaults to `DEFAULT_GRAVITY`, −z).
    /// Hydrostatics still use pipe/heatedPipe `elevationChange` × 9.80665.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gravity: Option<GravityVector>,
    /// Include the momentum-flux (convective acceleration) term in the branch
    /// momentum equation: ΔP_accel = (ṁ/A)²·(1/ρ_downstream − 1/ρ_upstream),
    /// with endpoint densities and the branch flow area.  Captures the
    /// pressure drop from flow acceleration when the fluid expands along a
    /// branch (heating, compressibility).  Off by default: the term is
    /// identically zero for constant-density flow, and leaving it off
    /// preserves the published-benchmark baselines that were validated
    /// without it.  Branches whose component carries no flow area contribute
    /// no acceleration term.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub momentum_flux: Option<bool>,
    /// Include the kinetic-energy (stagnation-enthalpy) term in the nodal
    /// energy balance: each branch transports ṁ·(h + V²/2) with V = ṁ/(ρA) at
    /// the respective endpoint state and the branch flow area.  Together with
    /// `momentumFlux` this upgrades the network to a quasi-1-D compressible
    /// formulation: a duct discretised into pipe segments then reproduces
    /// Fanno flow (friction choking, static-T drop at constant T₀), Rayleigh
    /// flow, and nozzle flow (validated against the analytical solutions in
    /// NASA TFAWS-2007 / GFSSP, NTRS 20070036728).  Off by default — the term
    /// is negligible at low Mach and leaving it off preserves
    /// published-benchmark baselines.  Supported for every fluid model:
    /// steady solves use the coupled [P, ṁ, h] enthalpy-primary system, so
    /// real fluids (CoolProp) ride the same formulation as the analytic
    /// models.  Species networks keep the segregated stagnation-enthalpy
    /// update (composition is not a coupled unknown).  Branches whose
    /// component carries no flow area contribute no kinetic energy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kinetic_energy: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub momentum_flux_scheme: Option<MomentumFluxScheme>,
    /// Second-law admissibility audit for transonic solutions (default ON).
    /// The central momentum-flux discretization is an exact integral balance,
    /// so it also admits discrete "expansion shock" roots: a branch jumping
    /// from a subsonic donor endpoint to a supersonic downwind endpoint away
    /// from an area minimum — forbidden by the second law but algebraically
    /// valid (the same Rankine–Hugoniot ambiguity that upwind CFD schemes
    /// resolve with numerical dissipation).  Newton can land on such roots in
    /// throat-clustered quasi-1-D nozzles.  When on, steady solves audit every
    /// converged ideal-gas branch post-hoc: the flow entropy change
    /// Δs = cp·ln(T_dwn/T_don) − R·ln(P_dwn/P_don) must not fall below the
    /// heat-extraction allowance (Q̇_in<0 at the downwind node permits
    /// Δs ≥ Q̇/(ṁ·T)); adiabatic frictional flow can only generate entropy.
    /// In constant-area ducts the jump's entropy defect can be smaller than
    /// the tolerance (or, with the branch's own friction, positive), so a
    /// branch whose donor endpoint is subsonic and downwind endpoint
    /// supersonic is also flagged unless it touches a strict area minimum,
    /// the downwind node is cooled, or the passage widens there.
    /// A violating branch marks an inadmissible root: the solver re-seeds the
    /// downwind node onto the donor's (subsonic) state and re-solves,
    /// selecting the physical root of the SAME unmodified equations — the
    /// residuals are never altered, so an admissible solve is bit-identical
    /// with the flag on or off.  If re-solving fails to produce an admissible
    /// root, the original converged result is returned with a `warnings`
    /// entry naming the violating branches.  No effect unless `momentumFlux`
    /// is on with momentumFluxScheme `central` and an ideal-gas
    /// (γ-carrying) branch exists (the default `upwind` scheme has no
    /// expansion-shock roots to select between, and its limited-upwind
    /// truncation legitimately drifts a few J/(kg·K) per supersonic cell —
    /// auditing it would flag ordinary discretization error); steady mode
    /// only.  Set false to skip the audit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transonic_admissibility: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_stepping: Option<TimeStepping>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steady_solver: Option<SteadySolverKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub globalization: Option<Globalization>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jacobian: Option<JacobianKind>,
    /// EXPERIMENTAL, opt-in (default off): after each outer Picard iteration,
    /// re-measure the scaled residual at the post-wall-solve / post-h-map
    /// state and use that value to certify a transient real-fluid step.
    /// Investigation flag only — do NOT enable by default until the
    /// dome-edge stall question is resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub certify_after_coupling: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closure_fluid_state: Option<ClosureFluidState>,
    /// Cap on the outer (Picard) coupling iterations of one transient step
    /// attempt (default 1000).  A safety net: a step that reaches it returns
    /// its lowest-residual outer iterate; the count of steps that did is
    /// reported in `TransientResult.outerCapSteps`.  Positive integer.
    /// Transient solves only.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_opt_count"
    )]
    pub max_outer_iterations: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adaptive: Option<AdaptiveSettings>,
}

/// Dittus–Boelter overrides (`closureParams.dittusBoelter`); an absent field
/// keeps its published default.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DittusBoelterOverrides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leading_coefficient: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reynolds_exponent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prandtl_exponent: Option<f64>,
}

/// Miropolskii overrides (`closureParams.miropolskii`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MiropolskiiOverrides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leading_coefficient: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reynolds_exponent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prandtl_exponent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_coefficient: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_density_exponent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_quality_exponent: Option<f64>,
}

/// Swamee–Jain overrides (`closureParams.swameeJain`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SwameeJainOverrides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leading_coefficient: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness_divisor: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reynolds_coefficient: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reynolds_exponent: Option<f64>,
}

/// Physically-meaningful closure-correlation constants (wall heat transfer,
/// wall friction) plus the clearly-labeled `solidCpScale` MATERIAL-PROPERTY
/// nuisance parameter.  Optional; unspecified groups take the published
/// constants (`DEFAULT_CLOSURE_PARAMS`), and the arithmetic is then
/// bit-identical to a config without this field.  Solver NUMERICS (relaxation,
/// trust-region, floors, blend sharpness, thresholds, iteration caps, FD steps)
/// are structurally NOT reachable through this object — see `closure_params` —
/// and the decoder rejects unknown keys.
///
/// This is the persisted (config-facing) form; the `closure_params` module
/// owns the resolved form and the defaults.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClosureParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dittus_boelter: Option<DittusBoelterOverrides>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub miropolskii: Option<MiropolskiiOverrides>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swamee_jain: Option<SwameeJainOverrides>,
    /// MATERIAL-PROPERTY nuisance parameter (NOT a closure): uniform
    /// multiplier on every solid node's specific heat (constant cp values and
    /// T-dependent cp curves alike; k is untouched).  Default 1.
    /// Represents the unrecorded copper-alloy heat capacity of the NBS line
    /// relative to the NIST OFHC reference curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solid_cp_scale: Option<f64>,
}

/// A visual subnetwork container.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub id: String,
    pub label: String,
    pub x: f64,
    pub y: f64,
}

/// Free-floating canvas annotation.  Documentation for the human reader:
/// assumptions, references, review remarks.  The solver never sees them —
/// they carry no numerics, participate in no connectivity, and are excluded
/// from the provenance hash, so adding or editing a note leaves results and
/// run-history comparisons untouched.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Note {
    pub id: String,
    /// Note body.  May contain newlines.
    pub text: String,
    pub x: f64,
    pub y: f64,
    /// Card size in canvas px, written only once the user drags the resize
    /// handle.  While absent the card takes the default width and grows
    /// downward with its text; an explicit size is honoured verbatim and the
    /// text scrolls inside it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// Subnetwork this note is pinned inside; absent = the main canvas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

/// The persisted network document (schema version 2).
///
/// Optional collections distinguish ABSENT (`None`) from PRESENT-BUT-EMPTY
/// (`Some(vec![])`): the text projection round-trips the difference.
///
/// Unknown fields anywhere in the document are a decode error (see `config`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NetworkConfig {
    /// Schema version marker.  Version 2 is the canonical (and only)
    /// supported version; the decode boundary
    /// (`config::decode_network_config`) rejects anything else explicitly.
    pub meta: Meta,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closure_params: Option<ClosureParams>,
    pub settings: Settings,
    /// Default fluid. Nodes with no `fluid` name use this specification.
    pub fluid: FluidSpec,
    /// Named extra fluids (isolated continua). A node may set `fluid` to a key
    /// in this map; omitted `fluid` means the default. Branches may only join
    /// nodes that resolve to the same named fluid. Unlike fluids couple only
    /// thermally, through solids. EOS classes may differ between entries (e.g.
    /// an idealGas hot side with a realFluid coolant) — since unlike fluids
    /// never share an equation, the solver dispatches property access per
    /// node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fluids: Option<IndexMap<String, FluidSpec>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub species: Option<SpeciesConfig>,
    /// Named numeric registers readable/writable by user expressions
    /// (expression scope `reg('name')` or a bare identifier).  Initial
    /// values; logic rules may create additional registers by assignment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registers: Option<IndexMap<String, f64>>,
    /// Declarative logic rules over registers/schedules (`logic_runtime`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logic: Option<Vec<LogicRule>>,
    /// Declarative PID controllers (`controller_runtime`).  Transient solves
    /// only — validation rejects controllers in steady mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controllers: Option<Vec<ControllerConfig>>,
    /// Reacting junctions (`solver::kernel` energy-closure rows).  Requires
    /// `settings.kineticEnergy` (steady or transient); forbidden with species
    /// transport — `validate::junctions` enforces both.  See `JunctionConfig`
    /// for the physics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub junctions: Option<Vec<JunctionConfig>>,
    /// Shafts linking pump, turbine and compressor branches (`ShaftConfig`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shafts: Option<Vec<ShaftConfig>>,
    /// User-code component library, keyed by component name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component_library: Option<IndexMap<String, UserComponentLibraryEntry>>,
    pub nodes: Vec<FluidNode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solid_nodes: Option<Vec<SolidNode>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conductors: Option<Vec<Conductor>>,
    /// Moving-boundary interfaces (pistons, bellows, diaphragms) between
    /// pairs of fluid nodes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interfaces: Option<Vec<Interface>>,
    /// Two-zone tanks, each over a liquid node and an ullage node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tanks: Option<Vec<Tank>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groups: Option<Vec<Group>>,
    /// Named simulation variants: sparse patches over THIS network.
    ///
    /// The file body is the implicit "Base" variant; each entry describes what
    /// one alternative changes (settings, per-entity fields, or added/removed
    /// elements).  Variants are authorship, not numerics: the solver never
    /// sees them (`apply_variant` strips the field when resolving), and they
    /// are excluded from the provenance hash, so adding one cannot stale
    /// another's results.  See `variants`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variants: Option<Vec<VariantSpec>>,
    /// Free-floating canvas annotations (see [`Note`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Vec<Note>>,
    pub branches: Vec<Branch>,
}
