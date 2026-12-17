//! Solid thermal nodes, solid-property specifications and conductors.

use indexmap::IndexMap;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use super::ids::{ConductorId, NodeId};
use super::nodes::PhysicalPosition;
use super::param::{Pair, Param};

/// Solid-property specification (specific heat cp, thermal conductivity k).
///
/// - `Constant` — constant (legacy behaviour, bit-identical).
/// - `Table` — `{ table: [[T, v], …] }` piecewise-linear in T (K), clamped
///   outside the knot range; T strictly increasing, values > 0.
/// - `Material` — `{ material: '<name>' }` named preset from the
///   `SOLID_MATERIALS` registry (see `solid_properties`; ofhc-copper,
///   grcop-84, aluminum-6061-t6, stainless 304/316, inconel-718, ptfe,
///   g10-cr-normal/warp).
/// - `Expression` — `{ expression, tRange }` custom temperature equation in
///   the SAFE expression language (`usercode::expression`) with `T` (K) in
///   scope; sampled ONCE at solver-context build over `tRange` ([Tmin, Tmax],
///   both positive K, increasing) into the canonical piecewise-linear T curve
///   — the sampled form then uses the exact value/integral/slope logic of
///   `PiecewiseLinearProperty` (no per-step expression evaluation, exact
///   Jacobians as for `Table`).
/// - `TimeTable` — `{ timeTable: [[t, v], …] }` TIME-varying property:
///   piecewise-linear in solve time t (s), clamped outside the knot range;
///   t ≥ 0 strictly increasing, values > 0.  TRANSIENT ONLY (validation
///   rejects it in steady mode — there is no t to evaluate at).  The value is
///   FROZEN per candidate step at the step's endpoint time (backward Euler):
///   cp(t) enters the storage term as m·cp(t_end)·ΔT/dt and k(t) as a
///   constant conductance for the step, so the per-step Jacobian stays exact
///   (no T-derivative from a time table inside a step).  timeTable knots join
///   the adaptive stepper's event grid (like schedules).
///
/// For T-dependent cp the solid energy storage uses the exact enthalpy
/// integral of the represented curve (see `solve_thermal_subsystem` in
/// `solver`).
#[derive(Debug, Clone, PartialEq)]
pub enum SolidPropertySpec {
    Constant(f64),
    Table {
        table: Vec<Pair>,
    },
    Material {
        material: String,
    },
    Expression {
        expression: String,
        t_range: [f64; 2],
    },
    TimeTable {
        time_table: Vec<Pair>,
    },
}

impl SolidPropertySpec {
    fn to_value(&self) -> Value {
        use serde_json::json;
        match self {
            SolidPropertySpec::Constant(v) => json!(v),
            SolidPropertySpec::Table { table } => json!({ "table": table }),
            SolidPropertySpec::Material { material } => json!({ "material": material }),
            SolidPropertySpec::Expression {
                expression,
                t_range,
            } => json!({ "expression": expression, "tRange": t_range }),
            SolidPropertySpec::TimeTable { time_table } => json!({ "timeTable": time_table }),
        }
    }

    pub(crate) fn from_value(value: Value) -> Result<Self, String> {
        match value {
            Value::Number(n) => n
                .as_f64()
                .map(SolidPropertySpec::Constant)
                .ok_or_else(|| "expected a finite number".to_string()),
            Value::Object(map) => {
                let keys: Vec<&str> = map.keys().map(String::as_str).collect();
                let pairs = |v: &Value, what: &str| -> Result<Vec<Pair>, String> {
                    serde_json::from_value::<Vec<Pair>>(v.clone())
                        .map_err(|e| format!("invalid {what}: {e}"))
                };
                match keys.as_slice() {
                    ["table"] => Ok(SolidPropertySpec::Table {
                        table: pairs(&map["table"], "table")?,
                    }),
                    ["timeTable"] => Ok(SolidPropertySpec::TimeTable {
                        time_table: pairs(&map["timeTable"], "timeTable")?,
                    }),
                    ["material"] => match &map["material"] {
                        Value::String(s) => Ok(SolidPropertySpec::Material {
                            material: s.clone(),
                        }),
                        _ => Err("\"material\" must be a string".into()),
                    },
                    ["expression", "tRange"] | ["tRange", "expression"] => {
                        let expression = match &map["expression"] {
                            Value::String(s) => s.clone(),
                            _ => return Err("\"expression\" must be a string".into()),
                        };
                        let t_range: [f64; 2] = serde_json::from_value(map["tRange"].clone())
                            .map_err(|_| "expected a [Tmin, Tmax] pair for \"tRange\"".to_string())?;
                        Ok(SolidPropertySpec::Expression {
                            expression,
                            t_range,
                        })
                    }
                    _ => Err(
                        "expected a number, { table }, { material }, { expression, tRange } or { timeTable }"
                            .into(),
                    ),
                }
            }
            _ => Err(
                "expected a number, { table }, { material }, { expression, tRange } or { timeTable }"
                    .into(),
            ),
        }
    }
}

impl Serialize for SolidPropertySpec {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.to_value().serialize(s)
    }
}

impl<'de> Deserialize<'de> for SolidPropertySpec {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        SolidPropertySpec::from_value(value).map_err(D::Error::custom)
    }
}

/// Conduction conductivity: any [`SolidPropertySpec`], or a formula
/// `{ expr }`.  Thermal conductivity [W/mK], or a stand-in used as
/// conductance when length is 1 m (G = k·A/L).  A `{ expr }` formula is
/// resolved once at validation/solve entry (same static scope as
/// area/length) into `Property(Constant(_))`;
/// table/material/T-equation/timeTable shapes are the temperature- or
/// time-dependent `SolidPropertySpec` forms.
#[derive(Debug, Clone, PartialEq)]
pub enum ConductionK {
    Formula { expr: String },
    Property(SolidPropertySpec),
}

impl Serialize for ConductionK {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            ConductionK::Formula { expr } => serde_json::json!({ "expr": expr }).serialize(s),
            ConductionK::Property(p) => p.serialize(s),
        }
    }
}

impl<'de> Deserialize<'de> for ConductionK {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        if let Value::Object(map) = &value
            && map.len() == 1
            && let Some(Value::String(expr)) = map.get("expr")
        {
            return Ok(ConductionK::Formula { expr: expr.clone() });
        }
        SolidPropertySpec::from_value(value)
            .map(ConductionK::Property)
            .map_err(D::Error::custom)
    }
}

impl From<f64> for ConductionK {
    fn from(v: f64) -> Self {
        ConductionK::Property(SolidPropertySpec::Constant(v))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SolidKind {
    #[default]
    Solid,
    Ambient,
}

impl SolidKind {
    /// Every solid-node kind, in schema order.
    pub const ALL: [SolidKind; 2] = [SolidKind::Solid, SolidKind::Ambient];

    /// The persisted `type` string.
    pub fn as_str(self) -> &'static str {
        match self {
            SolidKind::Solid => "solid",
            SolidKind::Ambient => "ambient",
        }
    }

    /// The kind with persisted name `name`.
    pub fn from_name(name: &str) -> Option<SolidKind> {
        SolidKind::ALL.into_iter().find(|k| k.as_str() == name)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SolidNode {
    pub id: NodeId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub x: f64,
    pub y: f64,
    /// Physical coordinates \[m\]; canvas `x`/`y` remain schematic pixels.
    /// (A legacy top-level `z` is folded into `position.z` by the decoder.)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<PhysicalPosition>,
    #[serde(rename = "type")]
    pub solid_type: SolidKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    pub temperature: Param,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mass: Option<Param>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cp: Option<SolidPropertySpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heat_input: Option<Param>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature_schedule: Option<Vec<Pair>>,
}

/// Heat-transfer correlation model of a convection conductor.
///
/// `dittusBoelter` | `miropolskii`: single-phase / film-boiling h.
///
/// `darrHartwig`: Darr–Hartwig 2020 LH2 flow-boiling set (NTRS 20190029114 /
/// Cryogenics 105:102999) — full chilldown regime map (NB / TB / FB with
/// non-equilibrium x_a, T_v closure).  Opt-in; fit is LH2 vertical-upflow
/// only — selecting another fluid is outside the published validity envelope
/// (see `dar_hartwig`).  Requires `axialPosition` per conductor.
///
/// `ttWf`: PROPOSED two-temperature / wetted-fraction chilldown closure —
/// D-H algebraic T_v plus an accepted-step subcell wetted-fraction/front
/// state.  Phase 2 status: wired into the conductor heat-transfer evaluation
/// with the accepted-step lifecycle (fWet/latch frozen mid-step, committed
/// once per accepted transient step); per-conductor fWet/latch/regime
/// histories are recorded in `TransientResult.ttWf`.  Requires
/// `axialPosition` and `segmentLength` per conductor, transient mode, and a
/// solid wall endpoint with thermal mass.
///
/// `custom`: user h expression in the SAFE expression language
/// (`usercode::expression` — no eval), evaluated by `correlations` on the
/// same cadence as the named models (h-map refresh at attempt start + each
/// outer iteration, frozen inside the inner Newton, floor-clamped and
/// under-relaxed identically).  Scope: t, Tf, Tw, P, G, D, area, flowArea,
/// rho, mu, k, cp, Pr, Re, quality (fluid-dependent identifiers are exposed
/// only when the fluid model carries them — legacy models have no k, so Pr
/// is absent there), `param('name')` / `params.name`, plus the expression
/// builtins.  `custom` does NOT require a realFluid model when the
/// expression uses only generic quantities.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CorrelationModel {
    DittusBoelter,
    Miropolskii,
    DarrHartwig,
    TtWf,
    Custom,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Correlation {
    pub model: CorrelationModel,
    /// Characteristic diameter \[m\].  REQUIRED (positive) for the named
    /// models — validation enforces; OPTIONAL for `custom` (the scope
    /// exposes D / a derived flowArea only when it is set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diameter: Option<Param>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_area: Option<Param>,
    /// `custom` only: the h expression [W/m²K], e.g.
    /// `"0.023 * (G * D / mu)^0.8 * (cp * mu / k)^0.4 * k / D"`.
    /// Required by validation for model `custom`; rejected for other
    /// models.  Compiled ONCE per solve (`build_solver_context`) — never
    /// re-parsed inside an iteration loop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expression: Option<String>,
    /// `custom` only: named numeric constants readable from the expression as
    /// `param('name')` or `params.name`.  All values must be finite numbers
    /// (validation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<IndexMap<String, f64>>,
    /// darrHartwig/ttWf: axial coordinate from pipe inlet \[m\] (quench-front L).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axial_position: Option<Param>,
    /// darrHartwig/ttWf: inlet liquid Reynolds Re_l,in (one value per pipe);
    /// default local-G estimate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inlet_liquid_reynolds: Option<Param>,
    /// ttWf only: axial length Δz of the segment this conductor represents
    /// \[m\].  The wetted fraction f_w is a SUBCELL state: the rewet front sits
    /// at z_left + f_w·Δz.  No defensible default exists — required by
    /// validation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segment_length: Option<Param>,
    /// ttWf only: ratio of actual to energy-limited rewet-front speed C_q,
    /// dimensionless (from the closure's design candidate-parameter list).
    /// Globally-fixed PHYSICAL parameter — prior median 1, hard bounds
    /// [0.25, 4]; default 1.  NOT a solver control.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub front_energy_factor: Option<Param>,
    /// ttWf only: rewet-to-dry hysteresis temperature separation ΔT_h \[K\].
    /// Globally-fixed PHYSICAL parameter — prior scale ~1 K, hard bounds
    /// [0, 5] K; default 2 K (consistent with the D-H latch offset
    /// `DH_HYSTERESIS`).  NOT a solver control.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rewet_hysteresis_offset_k: Option<Param>,
    /// ttWf only, OPT-IN (default off ⇒ bit-identical TT-WF): gate the
    /// dry-side (film/SP) heat exchange by the transported cryogenic front
    /// fraction a of the conductor's fluid node, q_dry' = g(a)·q_dry with
    /// g = smoothstep on \[0,1\] (docs/fluid-front-transport.md).  Setting this
    /// on ANY ttWf conductor enables the network-wide front-transport state
    /// (one a_i per internal fluid node, advanced once per accepted transient
    /// step from the accepted branch mdots and node masses — no
    /// transport-speed parameter exists); the gate itself applies only to
    /// conductors carrying this flag.  Cryogenic inlet boundaries are marked
    /// with the node-level `fluidFrontInlet` field.  Per-node a histories are
    /// recorded in `TransientResult.fluidFront`.  NOT a fitted model:
    /// Phase-1 implementation, unvalidated against data.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fluid_front: Option<bool>,
}

/// The thermal link between two thermal nodes, tagged on `kind`.
///
/// Configs are built once and read many times, so the size difference between
/// the convection variant (which carries the optional correlation) and the
/// others is not worth a `Box` in every consumer.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum ConductorType {
    #[serde(rename_all = "camelCase")]
    Conduction {
        k: ConductionK,
        area: Param,
        length: Param,
    },
    #[serde(rename_all = "camelCase")]
    Convection {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        h: Option<Param>,
        area: Param,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        correlation: Option<Correlation>,
    },
    #[serde(rename_all = "camelCase")]
    Radiation {
        emissivity: Param,
        area: Param,
        view_factor: Param,
    },
}

/// The `kind` tag of a [`ConductorType`], without its fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConductorKind {
    Conduction,
    Convection,
    Radiation,
}

impl ConductorKind {
    /// Every conductor kind, in schema order.
    pub const ALL: [ConductorKind; 3] = [
        ConductorKind::Conduction,
        ConductorKind::Convection,
        ConductorKind::Radiation,
    ];

    /// The persisted `kind` string.
    pub fn as_str(self) -> &'static str {
        match self {
            ConductorKind::Conduction => "conduction",
            ConductorKind::Convection => "convection",
            ConductorKind::Radiation => "radiation",
        }
    }

    /// The kind with persisted name `name`; `None` for an unknown kind.
    pub fn from_name(name: &str) -> Option<ConductorKind> {
        ConductorKind::ALL.into_iter().find(|k| k.as_str() == name)
    }

    /// The conductor's formula-bindable (`{ expr }`) scalar fields, by
    /// persisted name.  Conduction's `k` is not listed: it is a
    /// `SolidPropertySpec` or a constant formula and is handled separately.
    pub fn bindable_fields(self) -> &'static [&'static str] {
        match self {
            ConductorKind::Conduction => &["area", "length"],
            ConductorKind::Convection => &["h", "area"],
            ConductorKind::Radiation => &["emissivity", "area", "viewFactor"],
        }
    }
}

impl ConductorType {
    /// The conductor's kind (its `kind` tag).
    pub fn conductor_kind(&self) -> ConductorKind {
        match self {
            ConductorType::Conduction { .. } => ConductorKind::Conduction,
            ConductorType::Convection { .. } => ConductorKind::Convection,
            ConductorType::Radiation { .. } => ConductorKind::Radiation,
        }
    }

    /// The persisted `kind` string.
    pub fn kind(&self) -> &'static str {
        self.conductor_kind().as_str()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Conductor {
    pub id: ConductorId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub from: NodeId,
    pub to: NodeId,
    /// Serialised as `type` (the conductor kind and its fields).
    #[serde(rename = "type")]
    pub spec: ConductorType,
}
