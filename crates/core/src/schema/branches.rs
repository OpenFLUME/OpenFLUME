//! Branches and the component union.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use super::param::{Pair, Param};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BoilingModel {
    Miropolskii,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Extrapolate {
    Clamp,
    Linear,
}

/// Which end of a capillary channel an event refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChannelEnd {
    From,
    To,
}

/// `customResistance.k`: a constant K or a Reynolds-dependent `{ kTable }`
/// (diameter required for the table form).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ResistanceK {
    Constant(f64),
    Table {
        #[serde(rename = "kTable")]
        k_table: Vec<Pair>,
    },
}

/// Capillary stop (burst) valve where a capillary channel opens out into a
/// wider space at node `end` (default "to"): a meniscus arriving there is
/// held until the liquid-side pressure exceeds the burst pressure, or until
/// liquid reaches that node from elsewhere (trigger valve).  The burst
/// pressure follows from the geometry (Cho et al. 2007; sidewalls expand by
/// `expansionAngle` deg, default 90) unless `burstPressure` \[Pa\] is given.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StopValve {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<ChannelEnd>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expansion_angle: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub burst_pressure: Option<f64>,
}

/// The branch component union, tagged on `type`.
///
/// Legacy configs authored as `orificeCompressible` are renamed to `orifice`
/// by the decoder (`config::decode_network_config`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum BranchComponent {
    Pipe {
        length: Param,
        diameter: Param,
        roughness: Param,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        elevation_change: Option<Param>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        inertia: Option<bool>,
        /// Fixed Darcy friction factor.  When set, the Colebrook/Swamee–Jain
        /// correlation is bypassed and this constant f is used at every
        /// Reynolds number (0 gives a frictionless pipe).  Matches the
        /// constant-f convention of textbook Fanno/Rayleigh problems and
        /// GFSSP benchmark cases.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        friction_factor: Option<f64>,
        /// Outlet diameter \[m\] for a linearly tapered pipe (quasi-1-D area
        /// change, e.g. one segment of a converging-diverging nozzle).
        /// Friction uses the mean diameter; with `settings.momentumFlux` and
        /// `settings.kineticEnergy` the endpoint areas feed the acceleration
        /// and kinetic-energy terms.  Omit for a constant-diameter pipe.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        diameter_out: Option<f64>,
    },
    /// Flow restriction with area `area` and discharge coefficient `cd`.
    /// One mass-flow law for every fluid:
    ///
    ///   ṁ = C_d A Y(r, κ) √(2 ρ_up ΔP)
    ///
    /// Y is the ISO/AGA expansibility factor. κ is the fluid's isentropic
    /// exponent (constant γ for ideal gas; a²ρ/P from the EOS for a real
    /// fluid; omitted — Y = 1 — for incompressible liquids). Below the
    /// critical pressure ratio the same formula is evaluated at r* so the
    /// restriction chokes. Legacy configs authored as `orificeCompressible`
    /// load as this type.
    Orifice {
        area: Param,
        cd: Param,
    },
    CavitatingVenturi {
        throat_area: Param,
        cd: Param,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recovery_factor: Option<Param>,
    },
    Resistance {
        k: Param,
        area: Param,
    },
    Valve {
        area: Param,
        cd: Param,
        position: Param,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        position_schedule: Option<Vec<Pair>>,
    },
    CheckValve {
        area: Param,
        cd: Param,
    },
    /// Spring-mass-damper poppet dynamics (see `DynamicCheckValve`): the
    /// position is a genuine ODE state advanced once per accepted transient
    /// step, not an algebraic function of flow direction.  Steady solves hold
    /// the fixed `initialPosition` for the whole solve (no dynamics — there
    /// is no time axis).
    DynamicCheckValve {
        area: Param,
        cd: Param,
        /// Moving mass of the poppet/disc (plus any effective added fluid
        /// mass) \[kg\]. Must be positive — a massless valve has no well-posed
        /// dynamics.
        mass: Param,
        /// Spring stiffness k [N/m].
        spring_rate: Param,
        /// Spring preload force at x=0 \[N\] — the closing force that sets the
        /// cracking pressure ≈ preload / discArea.
        preload: Param,
        /// Viscous damping coefficient c [N·s/m]. 0 = undamped (may
        /// chatter/oscillate indefinitely around equilibrium).
        damping: Param,
        /// Full poppet travel from seated (x=0) to fully open (x=stroke) \[m\].
        stroke: Param,
        /// Disc area the pressure differential acts on \[m²\]. Defaults to
        /// `area` (the orifice/seat area) when omitted.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        disc_area: Option<Param>,
        /// Initial fractional opening in \[0,1\] at t=0. Default 0 (closed).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        initial_position: Option<Param>,
    },
    ReliefValve {
        crack_pressure: Param,
        full_open_pressure: Param,
        area: Param,
        cd: Param,
    },
    Pump {
        curve: Vec<Pair>,
    },
    Bend {
        diameter: Param,
        angle: f64,
        r_over_d: Param,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        roughness: Option<Param>,
    },
    AreaChange {
        area_in: Param,
        area_out: Param,
    },
    FlowSource {
        mass_flow: Param,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mass_flow_schedule: Option<Vec<Pair>>,
    },
    Regulator {
        set_pressure: Param,
        max_cd_a: Param,
    },
    HeatedPipe {
        length: Param,
        diameter: Param,
        roughness: Param,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        elevation_change: Option<Param>,
        ua: Param,
        wall_temperature: Param,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        boiling_model: Option<BoilingModel>,
    },
    /// Tabulated ΔP(ṁ): `[mdot, dP]` pairs, mdot strictly increasing; see
    /// `DpTable`.
    DpTable {
        points: Vec<Pair>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        extrapolate: Option<Extrapolate>,
    },
    /// Constant K or Reynolds-dependent K(Re) table; diameter required for
    /// kTable.
    CustomResistance {
        k: ResistanceK,
        area: Param,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        diameter: Option<Param>,
    },
    /// Straight rectangular channel (microfluidic chips): exact laminar duct
    /// resistance for any aspect ratio, smooth blend to Swamee–Jain on the
    /// hydraulic diameter above Re 2300.  See `RectChannel`.
    RectChannel {
        /// Channel width \[m\] (in-plane).
        width: Param,
        /// Channel height (etch / mould depth) \[m\].
        height: Param,
        length: Param,
        /// Absolute wall roughness \[m\] (turbulent regime only). Default 0.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        roughness: Option<Param>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        elevation_change: Option<Param>,
    },
    /// Rectangular channel that fills with liquid by capillarity or
    /// pressure, with gas displaced ahead of the meniscus through dry nodes.
    /// Requires an incompressible network fluid (the liquid).  Fill state
    /// evolves in transient solves; steady solves use the initial state.  See
    /// `CapillaryChannel` and `capillary`.
    CapillaryChannel {
        width: Param,
        height: Param,
        length: Param,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        elevation_change: Option<Param>,
        /// Advancing contact angle \[deg\], all walls, in [0, 180].
        contact_angle: Param,
        /// Per-wall overrides \[deg\] (e.g. glass floor, PDMS roof).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        contact_angle_top: Option<Param>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        contact_angle_bottom: Option<Param>,
        /// Both sidewalls (the walls `width` apart).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        contact_angle_sides: Option<Param>,
        /// Liquid–gas surface tension [N/m]. Default 0.072 (water).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        surface_tension: Option<Param>,
        /// Capillary pressure override \[Pa\] (positive wicks liquid in) for
        /// non-rectangular wicks such as pillar-array capillary pumps.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        capillary_pressure: Option<Param>,
        /// Gas dynamic viscosity [Pa·s]. Default 1.81e-5 (air).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gas_viscosity: Option<Param>,
        /// Initial liquid fraction of the channel length, [0, 1].
        /// Default 0 (dry).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        initial_fill: Option<Param>,
        /// End the initial liquid column touches. Default "from".
        #[serde(default, skip_serializing_if = "Option::is_none")]
        initial_fill_from: Option<ChannelEnd>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stop_valve: Option<StopValve>,
    },
    /// User-code component referencing `componentLibrary[component]`.
    UserComponent {
        component: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        params: Option<IndexMap<String, f64>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        area: Option<Param>,
    },
}

/// The component `type` tag of a [`BranchComponent`], without its fields.
///
/// This is the one place the persisted type names, their order and the
/// formula-bindable field lists live; every `match` on it is exhaustive, so a
/// new [`BranchComponent`] variant cannot be added without deciding its
/// bindable fields.  Serialises as the same camelCase string as the `type`
/// tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ComponentKind {
    Pipe,
    Orifice,
    CavitatingVenturi,
    Resistance,
    Valve,
    CheckValve,
    DynamicCheckValve,
    ReliefValve,
    Pump,
    Bend,
    AreaChange,
    FlowSource,
    Regulator,
    HeatedPipe,
    DpTable,
    CustomResistance,
    RectChannel,
    CapillaryChannel,
    UserComponent,
}

impl ComponentKind {
    /// Every component kind, in schema order.
    pub const ALL: [ComponentKind; 19] = [
        ComponentKind::Pipe,
        ComponentKind::Orifice,
        ComponentKind::CavitatingVenturi,
        ComponentKind::Resistance,
        ComponentKind::Valve,
        ComponentKind::CheckValve,
        ComponentKind::DynamicCheckValve,
        ComponentKind::ReliefValve,
        ComponentKind::Pump,
        ComponentKind::Bend,
        ComponentKind::AreaChange,
        ComponentKind::FlowSource,
        ComponentKind::Regulator,
        ComponentKind::HeatedPipe,
        ComponentKind::DpTable,
        ComponentKind::CustomResistance,
        ComponentKind::RectChannel,
        ComponentKind::CapillaryChannel,
        ComponentKind::UserComponent,
    ];

    /// The persisted `type` string.
    pub fn as_str(self) -> &'static str {
        match self {
            ComponentKind::Pipe => "pipe",
            ComponentKind::Orifice => "orifice",
            ComponentKind::CavitatingVenturi => "cavitatingVenturi",
            ComponentKind::Resistance => "resistance",
            ComponentKind::Valve => "valve",
            ComponentKind::CheckValve => "checkValve",
            ComponentKind::DynamicCheckValve => "dynamicCheckValve",
            ComponentKind::ReliefValve => "reliefValve",
            ComponentKind::Pump => "pump",
            ComponentKind::Bend => "bend",
            ComponentKind::AreaChange => "areaChange",
            ComponentKind::FlowSource => "flowSource",
            ComponentKind::Regulator => "regulator",
            ComponentKind::HeatedPipe => "heatedPipe",
            ComponentKind::DpTable => "dpTable",
            ComponentKind::CustomResistance => "customResistance",
            ComponentKind::RectChannel => "rectChannel",
            ComponentKind::CapillaryChannel => "capillaryChannel",
            ComponentKind::UserComponent => "userComponent",
        }
    }

    /// The kind with persisted name `name`; `None` for an unknown type.
    pub fn from_name(name: &str) -> Option<ComponentKind> {
        ComponentKind::ALL.into_iter().find(|k| k.as_str() == name)
    }

    /// The component's formula-bindable (`{ expr }`) scalar fields, by
    /// persisted name.  The typed schema expresses the same set as
    /// [`Param`] fields; the tests in `config` check the two agree.  The list
    /// also drives the `branch('id')` accessor, the repeat/split rewriting of
    /// formula links and the editor's field discovery.
    pub fn bindable_fields(self) -> &'static [&'static str] {
        match self {
            ComponentKind::Pipe => &["length", "diameter", "roughness", "elevationChange"],
            ComponentKind::HeatedPipe => &[
                "length",
                "diameter",
                "roughness",
                "elevationChange",
                "ua",
                "wallTemperature",
            ],
            ComponentKind::Bend => &["diameter", "rOverD", "roughness"],
            ComponentKind::Orifice => &["area", "cd"],
            ComponentKind::CavitatingVenturi => &["throatArea", "cd", "recoveryFactor"],
            ComponentKind::Resistance => &["k", "area"],
            ComponentKind::Valve => &["area", "cd", "position"],
            ComponentKind::CheckValve => &["area", "cd"],
            ComponentKind::DynamicCheckValve => &[
                "area",
                "cd",
                "discArea",
                "mass",
                "springRate",
                "preload",
                "damping",
                "stroke",
                "initialPosition",
            ],
            ComponentKind::ReliefValve => &["crackPressure", "fullOpenPressure", "area", "cd"],
            ComponentKind::Pump => &[],
            ComponentKind::AreaChange => &["areaIn", "areaOut"],
            ComponentKind::FlowSource => &["massFlow"],
            ComponentKind::Regulator => &["setPressure", "maxCdA"],
            ComponentKind::DpTable => &[],
            ComponentKind::CustomResistance => &["area", "diameter"],
            ComponentKind::UserComponent => &["area"],
            ComponentKind::RectChannel => {
                &["width", "height", "length", "roughness", "elevationChange"]
            }
            ComponentKind::CapillaryChannel => &[
                "width",
                "height",
                "length",
                "elevationChange",
                "contactAngle",
                "contactAngleTop",
                "contactAngleBottom",
                "contactAngleSides",
                "surfaceTension",
                "capillaryPressure",
                "gasViscosity",
                "initialFill",
            ],
        }
    }
}

impl BranchComponent {
    /// The component's kind (its `type` tag).
    pub fn kind(&self) -> ComponentKind {
        match self {
            BranchComponent::Pipe { .. } => ComponentKind::Pipe,
            BranchComponent::Orifice { .. } => ComponentKind::Orifice,
            BranchComponent::CavitatingVenturi { .. } => ComponentKind::CavitatingVenturi,
            BranchComponent::Resistance { .. } => ComponentKind::Resistance,
            BranchComponent::Valve { .. } => ComponentKind::Valve,
            BranchComponent::CheckValve { .. } => ComponentKind::CheckValve,
            BranchComponent::DynamicCheckValve { .. } => ComponentKind::DynamicCheckValve,
            BranchComponent::ReliefValve { .. } => ComponentKind::ReliefValve,
            BranchComponent::Pump { .. } => ComponentKind::Pump,
            BranchComponent::Bend { .. } => ComponentKind::Bend,
            BranchComponent::AreaChange { .. } => ComponentKind::AreaChange,
            BranchComponent::FlowSource { .. } => ComponentKind::FlowSource,
            BranchComponent::Regulator { .. } => ComponentKind::Regulator,
            BranchComponent::HeatedPipe { .. } => ComponentKind::HeatedPipe,
            BranchComponent::DpTable { .. } => ComponentKind::DpTable,
            BranchComponent::CustomResistance { .. } => ComponentKind::CustomResistance,
            BranchComponent::RectChannel { .. } => ComponentKind::RectChannel,
            BranchComponent::CapillaryChannel { .. } => ComponentKind::CapillaryChannel,
            BranchComponent::UserComponent { .. } => ComponentKind::UserComponent,
        }
    }

    /// The persisted `type` string.
    pub fn type_name(&self) -> &'static str {
        self.kind().as_str()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Branch {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub from: String,
    pub to: String,
    /// Initial mass-flow guess [kg/s] for the Newton solver (steady solves
    /// and the first transient step).  Purely a warm start — it does not
    /// constrain the converged solution.  Strongly-compressible networks
    /// (near-choked ducts) may need a guess near the expected flow to keep
    /// Newton on the subsonic solution branch, exactly as GFSSP requires
    /// initial flow-rate guesses.  Default 0.1 kg/s.
    ///
    /// One exception to "purely a warm start": a transient pipe with
    /// `inertia: true` uses this value as ṁ(t = 0) in its (L/A)·dṁ/dt term,
    /// so there it is a genuine initial condition. Set it to the real
    /// initial flow (0 for fluid at rest behind a closed valve); otherwise
    /// the first step must decelerate the default 0.1 kg/s to the true
    /// value within one dt, which can be unsolvable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_mdot: Option<f64>,
    pub component: BranchComponent,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn component_kind_names_are_the_serde_type_tags() {
        for kind in ComponentKind::ALL {
            let json = serde_json::to_value(kind).unwrap();
            assert_eq!(json, serde_json::json!(kind.as_str()));
            assert_eq!(ComponentKind::from_name(kind.as_str()), Some(kind));
        }
        let mut names: Vec<&str> = ComponentKind::ALL.iter().map(|k| k.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), ComponentKind::ALL.len(), "duplicate kind");
        assert_eq!(ComponentKind::from_name("orificeCompressible"), None);
    }

    #[test]
    fn branch_component_kind_matches_its_type_tag() {
        let pump = BranchComponent::Pump { curve: vec![] };
        assert_eq!(pump.kind(), ComponentKind::Pump);
        let json = serde_json::to_value(&pump).unwrap();
        assert_eq!(json["type"], "pump");
        assert_eq!(pump.type_name(), "pump");
    }
}
