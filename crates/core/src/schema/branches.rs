//! Branches and the component union.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use super::ids::{BranchId, NodeId};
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

/// Mass-flow model of an `injector`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InjectorModel {
    /// Dyer non-homogeneous non-equilibrium model (default).
    Dyer,
    /// Single-phase incompressible: C_d A √(2 ρ₁ ΔP).
    Spi,
    /// Homogeneous equilibrium model, critical flow included.
    Hem,
}

impl InjectorModel {
    pub const ALL: [InjectorModel; 3] =
        [InjectorModel::Dyer, InjectorModel::Spi, InjectorModel::Hem];

    /// The persisted name.
    pub fn as_str(self) -> &'static str {
        match self {
            InjectorModel::Dyer => "dyer",
            InjectorModel::Spi => "spi",
            InjectorModel::Hem => "hem",
        }
    }
}

/// Flow arrangement of a [`BranchComponent::HeatExchanger`].  "This" stream
/// is the exchanger branch, "other" the branch named by `otherBranch`.  The
/// arrangement refers to the design flow directions (from → to on both
/// branches); when exactly one stream runs reversed, counterflow and
/// parallel flow swap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HeatExchangerArrangement {
    Counterflow,
    ParallelFlow,
    /// Single-pass crossflow, both streams unmixed.
    CrossflowUnmixed,
    /// Single-pass crossflow, this stream mixed, the other unmixed.
    CrossflowThisMixed,
    /// Single-pass crossflow, the other stream mixed, this one unmixed.
    CrossflowOtherMixed,
}

impl HeatExchangerArrangement {
    pub const ALL: [HeatExchangerArrangement; 5] = [
        HeatExchangerArrangement::Counterflow,
        HeatExchangerArrangement::ParallelFlow,
        HeatExchangerArrangement::CrossflowUnmixed,
        HeatExchangerArrangement::CrossflowThisMixed,
        HeatExchangerArrangement::CrossflowOtherMixed,
    ];

    /// The persisted name.
    pub fn as_str(self) -> &'static str {
        match self {
            HeatExchangerArrangement::Counterflow => "counterflow",
            HeatExchangerArrangement::ParallelFlow => "parallelFlow",
            HeatExchangerArrangement::CrossflowUnmixed => "crossflowUnmixed",
            HeatExchangerArrangement::CrossflowThisMixed => "crossflowThisMixed",
            HeatExchangerArrangement::CrossflowOtherMixed => "crossflowOtherMixed",
        }
    }

    /// The user-facing label.
    pub fn label(self) -> &'static str {
        match self {
            HeatExchangerArrangement::Counterflow => "Counterflow",
            HeatExchangerArrangement::ParallelFlow => "Parallel flow",
            HeatExchangerArrangement::CrossflowUnmixed => "Crossflow, both unmixed",
            HeatExchangerArrangement::CrossflowThisMixed => "Crossflow, this stream mixed",
            HeatExchangerArrangement::CrossflowOtherMixed => "Crossflow, other stream mixed",
        }
    }

    /// True for the arrangements the segmented (real-fluid) mode supports.
    pub fn supports_segments(self) -> bool {
        matches!(
            self,
            HeatExchangerArrangement::Counterflow | HeatExchangerArrangement::ParallelFlow
        )
    }
}

/// Flow characteristic of a `turbine` without a map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TurbineFlowModel {
    /// Stodola ellipse law through a design point (Cooke 1985).
    Ellipse,
    /// Choked-nozzle flow through the stator throat area.
    Nozzle,
}

impl TurbineFlowModel {
    pub const ALL: [TurbineFlowModel; 2] = [TurbineFlowModel::Ellipse, TurbineFlowModel::Nozzle];

    /// The persisted name.
    pub fn as_str(self) -> &'static str {
        match self {
            TurbineFlowModel::Ellipse => "ellipse",
            TurbineFlowModel::Nozzle => "nozzle",
        }
    }
}

/// Compressor performance map on β lines (R-lines): per corrected speed and β
/// the corrected flow, the total-pressure ratio and the isentropic
/// efficiency, in map units.  The map scalers follow the NPSS / NASA T-MATS
/// convention: `N_c = speedScale·N_map`, `W_c = flowScale·W_map`,
/// `PR = 1 + pressureRatioScale·(PR_map − 1)`, `η = efficiencyScale·η_map`.
/// Corrected quantities refer to `referenceTemperature` and
/// `referencePressure` (default the ISA sea-level 288.15 K and 101325 Pa):
/// `W_c = ṁ √θ/δ`, `N_c = N/√θ`, θ = T_in/T_ref, δ = p_in/p_ref.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CompressorMap {
    /// Map corrected speed of each speed line, strictly increasing.
    pub speeds: Vec<f64>,
    /// β of each map column, strictly increasing from the surge end.
    pub betas: Vec<f64>,
    /// Map corrected flow `[speed][β]`.
    pub flow: Vec<Vec<f64>>,
    /// Map pressure ratio `[speed][β]`, decreasing along β.
    pub pressure_ratio: Vec<Vec<f64>>,
    /// Map isentropic efficiency `[speed][β]`.
    pub efficiency: Vec<Vec<f64>>,
    /// Corrected speed \[rpm\] per map speed unit. Default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed_scale: Option<f64>,
    /// Corrected flow \[kg/s\] per map flow unit. Default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_scale: Option<f64>,
    /// Scale on `PR − 1`. Default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pressure_ratio_scale: Option<f64>,
    /// Scale on the efficiency. Default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub efficiency_scale: Option<f64>,
    /// Reference temperature of θ \[K\]. Default 288.15.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_temperature: Option<f64>,
    /// Reference pressure of δ \[Pa\]. Default 101325.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_pressure: Option<f64>,
    /// Citation of the published map.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// Turbine performance map: per corrected speed and map pressure ratio the
/// corrected flow and the isentropic efficiency, in map units.  Scalers and
/// corrected quantities as for [`CompressorMap`]; the pressure-ratio scaler
/// maps the turbine's total-to-total ratio onto the map axis by
/// `PR_map = 1 + (PR − 1)/pressureRatioScale`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TurbineMap {
    /// Map corrected speed of each speed line, strictly increasing.
    pub speeds: Vec<f64>,
    /// Map pressure ratio of each column, strictly increasing, above 1.
    pub pressure_ratios: Vec<f64>,
    /// Map corrected flow `[speed][PR]`.
    pub flow: Vec<Vec<f64>>,
    /// Map isentropic efficiency `[speed][PR]`.
    pub efficiency: Vec<Vec<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed_scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pressure_ratio_scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub efficiency_scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_temperature: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_pressure: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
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
        /// Closed-valve leakage as a fraction of the open `C_d A`, in (0, 1).
        /// The effective area never falls below `leakage · C_d A`. Omitted:
        /// at position 0 the valve is shut and passes no flow.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        leakage: Option<Param>,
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
        /// Seated-poppet leakage as a fraction of the open `C_d A`, in
        /// (0, 1); as for `Valve::leakage`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        leakage: Option<Param>,
    },
    ReliefValve {
        crack_pressure: Param,
        full_open_pressure: Param,
        area: Param,
        cd: Param,
    },
    /// Pressure rise vs volumetric flow at the rated speed.  With
    /// `ratedSpeed` the curve scales by the pump affinity laws to the
    /// operating `speed` (default: the rated speed); see `Pump`.
    Pump {
        curve: Vec<Pair>,
        /// Shaft speed the curve was measured at \[rpm\].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rated_speed: Option<Param>,
        /// Operating shaft speed \[rpm\]. Requires `ratedSpeed`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        speed: Option<Param>,
        /// Pump efficiency, hydraulic over shaft power, for the shaft torque
        /// and the shaft power the fluid takes.
        /// Default 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        efficiency: Option<Param>,
        /// Locked-rotor loss coefficient K_lr: a stopped pump drops
        /// `K_lr ṁ|ṁ|/(2ρA²)` on `lockedRotorArea`, blended into the
        /// affinity-scaled curve below 10 % of `ratedSpeed`.  Required when
        /// the speed can reach zero (a shaft member, or `speed` 0).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        locked_rotor_k: Option<Param>,
        /// Reference flow area A of `lockedRotorK` \[m²\].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        locked_rotor_area: Option<Param>,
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
    /// Two-phase injector orifice for self-pressurizing propellants: Dyer
    /// non-homogeneous non-equilibrium mass flow (SPI and HEM as options) on
    /// the real-fluid isentrope.  Requires `realFluid`.  See `Injector`.
    Injector {
        /// Orifice area \[m²\] (all holes).
        area: Param,
        cd: Param,
        /// Default `dyer`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<InjectorModel>,
    },
    /// Converging–diverging nozzle from a chamber (upstream node) into the
    /// ambient (downstream node): choked mass flow, thrust and specific
    /// impulse of the ideal rocket.  Ideal-gas or real-fluid expansion.
    /// See `Nozzle`.
    Nozzle {
        /// Throat area A_t \[m²\].
        throat_area: Param,
        /// Exit-to-throat area ratio A_e/A_t (≥ 1).
        area_ratio: Param,
        /// Discharge coefficient on the mass flow. Default 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        discharge_coefficient: Option<Param>,
        /// Thrust efficiency on the ideal thrust (C_F/C_F,ideal). Default 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thrust_efficiency: Option<Param>,
    },
    /// Two-stream heat exchanger.  This branch is one stream; `otherBranch`
    /// names the branch that carries the other stream.  The duty
    /// `Q = ε·C_min·(T_other,in − T_this,in)` enters the energy rows of both
    /// streams' outlet nodes in one Newton system.  This side's pressure drop
    /// is the K-factor resistance `K·ṁ|ṁ|/(2ρA²)`; the other side keeps its
    /// own component.  `segments` (counterflow and parallel flow only)
    /// replaces the lumped ε-NTU relation by an equal-duty zone analysis with
    /// local real-fluid properties.  See `HeatExchanger`.
    HeatExchanger {
        other_branch: BranchId,
        arrangement: HeatExchangerArrangement,
        /// Overall conductance UA \[W/K\].
        ua: Param,
        /// Loss coefficient of this side.
        k: Param,
        /// Flow area of this side \[m²\].
        area: Param,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        segments: Option<u32>,
    },
    /// Gas or vapor turbine from the inlet (from) node to the exhaust (to)
    /// node: mass flow from a map or from the Stodola ellipse / choked-nozzle
    /// characteristic, isentropic expansion through the ideal-gas or HEOS
    /// isentrope, shaft power and torque.  See `Turbine`.
    Turbine {
        /// Shaft speed \[rpm\]; the initial speed when a shaft drives it.
        speed: Param,
        /// Performance map.  Without one `flowModel` applies.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        map: Option<TurbineMap>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        flow_model: Option<TurbineFlowModel>,
        /// Ellipse design point: mass flow \[kg/s\].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design_mass_flow: Option<Param>,
        /// Ellipse design point: inlet total pressure \[Pa\].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design_inlet_pressure: Option<Param>,
        /// Ellipse design point: inlet total temperature \[K\].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design_inlet_temperature: Option<Param>,
        /// Ellipse design point: pressure ratio p_in/p_out.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design_pressure_ratio: Option<Param>,
        /// Nozzle model: stator throat area \[m²\].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        nozzle_area: Option<Param>,
        /// Nozzle model: discharge coefficient. Default 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        discharge_coefficient: Option<Param>,
        /// Isentropic efficiency without a map (the peak value with the
        /// velocity-ratio law).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        efficiency: Option<Param>,
        /// Mean blade diameter \[m\] of the velocity-ratio law.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mean_diameter: Option<Param>,
        /// Blade-to-spouting velocity ratio U/c₀ of peak efficiency.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design_velocity_ratio: Option<Param>,
    },
    /// Gas compressor from the inlet (from) node to the delivery (to) node
    /// on a β-line map: mass flow from the pressure ratio at the corrected
    /// speed, surge and choke flags, shaft power and torque.  See
    /// `Compressor`.
    Compressor {
        /// Shaft speed \[rpm\]; the initial speed when a shaft drives it.
        speed: Param,
        map: CompressorMap,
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
    Injector,
    Nozzle,
    HeatExchanger,
    Turbine,
    Compressor,
    UserComponent,
}

impl ComponentKind {
    /// Every component kind, in schema order.
    pub const ALL: [ComponentKind; 24] = [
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
        ComponentKind::Injector,
        ComponentKind::Nozzle,
        ComponentKind::HeatExchanger,
        ComponentKind::Turbine,
        ComponentKind::Compressor,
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
            ComponentKind::Injector => "injector",
            ComponentKind::Nozzle => "nozzle",
            ComponentKind::HeatExchanger => "heatExchanger",
            ComponentKind::Turbine => "turbine",
            ComponentKind::Compressor => "compressor",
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
            ComponentKind::Valve => &["area", "cd", "position", "leakage"],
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
                "leakage",
            ],
            ComponentKind::ReliefValve => &["crackPressure", "fullOpenPressure", "area", "cd"],
            ComponentKind::Pump => &[
                "ratedSpeed",
                "speed",
                "efficiency",
                "lockedRotorK",
                "lockedRotorArea",
            ],
            ComponentKind::AreaChange => &["areaIn", "areaOut"],
            ComponentKind::FlowSource => &["massFlow"],
            ComponentKind::Regulator => &["setPressure", "maxCdA"],
            ComponentKind::DpTable => &[],
            ComponentKind::CustomResistance => &["area", "diameter"],
            ComponentKind::UserComponent => &["area"],
            ComponentKind::Injector => &["area", "cd"],
            ComponentKind::Nozzle => &[
                "throatArea",
                "areaRatio",
                "dischargeCoefficient",
                "thrustEfficiency",
            ],
            ComponentKind::HeatExchanger => &["ua", "k", "area"],
            ComponentKind::Turbine => &[
                "speed",
                "designMassFlow",
                "designInletPressure",
                "designInletTemperature",
                "designPressureRatio",
                "nozzleArea",
                "dischargeCoefficient",
                "efficiency",
                "meanDiameter",
                "designVelocityRatio",
            ],
            ComponentKind::Compressor => &["speed"],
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
            BranchComponent::Injector { .. } => ComponentKind::Injector,
            BranchComponent::Nozzle { .. } => ComponentKind::Nozzle,
            BranchComponent::HeatExchanger { .. } => ComponentKind::HeatExchanger,
            BranchComponent::Turbine { .. } => ComponentKind::Turbine,
            BranchComponent::Compressor { .. } => ComponentKind::Compressor,
            BranchComponent::UserComponent { .. } => ComponentKind::UserComponent,
        }
    }

    /// The persisted `type` string.
    pub fn type_name(&self) -> &'static str {
        self.kind().as_str()
    }
}

/// How one stored component field looks to a `branch('id')` formula.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ComponentFieldValue<'a> {
    /// A finite literal number.
    Number(f64),
    /// A `{ expr }` formula parameter.
    Expression(&'a str),
    /// Anything else (tables, schedules, flags, names, a non-finite literal):
    /// the field exists but is not a numeric static property.
    Other,
}

impl<'a> ComponentFieldValue<'a> {
    fn param(p: &'a Param) -> Self {
        match p {
            Param::Value(v) => Self::plain(*v),
            Param::Expr { expr } => ComponentFieldValue::Expression(expr),
        }
    }

    fn optional_param(p: &'a Option<Param>) -> Option<Self> {
        p.as_ref().map(Self::param)
    }

    fn plain(v: f64) -> Self {
        if v.is_finite() {
            ComponentFieldValue::Number(v)
        } else {
            ComponentFieldValue::Other
        }
    }
}

impl BranchComponent {
    /// The stored fields of this component by persisted name, in the order the
    /// component serialises them (`type` excluded; absent optional fields
    /// omitted).  `branch('id')` formulas read numeric properties through
    /// this view; a test checks it against the serialised form of every
    /// variant.
    pub fn stored_fields(&self) -> Vec<(&'static str, ComponentFieldValue<'_>)> {
        use ComponentFieldValue as V;
        let mut out: Vec<(&'static str, V<'_>)> = Vec::new();
        macro_rules! put {
            ($name:expr, $value:expr) => {
                out.push(($name, $value))
            };
        }
        let param = V::param;
        // Optional fields are present only when set.
        macro_rules! put_param {
            ($name:expr, $p:expr) => {
                if let Some(v) = V::optional_param($p) {
                    put!($name, v);
                }
            };
        }
        macro_rules! put_plain {
            ($name:expr, $v:expr) => {
                if let Some(v) = $v {
                    put!($name, V::plain(*v));
                }
            };
        }
        macro_rules! put_other {
            ($name:expr, $v:expr) => {
                if $v.is_some() {
                    put!($name, V::Other);
                }
            };
        }
        match self {
            BranchComponent::Pipe {
                length,
                diameter,
                roughness,
                elevation_change,
                inertia,
                friction_factor,
                diameter_out,
            } => {
                put!("length", param(length));
                put!("diameter", param(diameter));
                put!("roughness", param(roughness));
                put_param!("elevationChange", elevation_change);
                put_other!("inertia", inertia);
                put_plain!("frictionFactor", friction_factor);
                put_plain!("diameterOut", diameter_out);
            }
            BranchComponent::Orifice { area, cd } => {
                put!("area", param(area));
                put!("cd", param(cd));
            }
            BranchComponent::CavitatingVenturi {
                throat_area,
                cd,
                recovery_factor,
            } => {
                put!("throatArea", param(throat_area));
                put!("cd", param(cd));
                put_param!("recoveryFactor", recovery_factor);
            }
            BranchComponent::Resistance { k, area } => {
                put!("k", param(k));
                put!("area", param(area));
            }
            BranchComponent::Valve {
                area,
                cd,
                position,
                position_schedule,
                leakage,
            } => {
                put!("area", param(area));
                put!("cd", param(cd));
                put!("position", param(position));
                put_other!("positionSchedule", position_schedule);
                put_param!("leakage", leakage);
            }
            BranchComponent::CheckValve { area, cd } => {
                put!("area", param(area));
                put!("cd", param(cd));
            }
            BranchComponent::DynamicCheckValve {
                area,
                cd,
                mass,
                spring_rate,
                preload,
                damping,
                stroke,
                disc_area,
                initial_position,
                leakage,
            } => {
                put!("area", param(area));
                put!("cd", param(cd));
                put!("mass", param(mass));
                put!("springRate", param(spring_rate));
                put!("preload", param(preload));
                put!("damping", param(damping));
                put!("stroke", param(stroke));
                put_param!("discArea", disc_area);
                put_param!("initialPosition", initial_position);
                put_param!("leakage", leakage);
            }
            BranchComponent::ReliefValve {
                crack_pressure,
                full_open_pressure,
                area,
                cd,
            } => {
                put!("crackPressure", param(crack_pressure));
                put!("fullOpenPressure", param(full_open_pressure));
                put!("area", param(area));
                put!("cd", param(cd));
            }
            BranchComponent::Pump {
                rated_speed,
                speed,
                efficiency,
                locked_rotor_k,
                locked_rotor_area,
                ..
            } => {
                put!("curve", V::Other);
                put_param!("ratedSpeed", rated_speed);
                put_param!("speed", speed);
                put_param!("efficiency", efficiency);
                put_param!("lockedRotorK", locked_rotor_k);
                put_param!("lockedRotorArea", locked_rotor_area);
            }
            BranchComponent::Bend {
                diameter,
                angle,
                r_over_d,
                roughness,
            } => {
                put!("diameter", param(diameter));
                put!("angle", V::plain(*angle));
                put!("rOverD", param(r_over_d));
                put_param!("roughness", roughness);
            }
            BranchComponent::AreaChange { area_in, area_out } => {
                put!("areaIn", param(area_in));
                put!("areaOut", param(area_out));
            }
            BranchComponent::FlowSource {
                mass_flow,
                mass_flow_schedule,
            } => {
                put!("massFlow", param(mass_flow));
                put_other!("massFlowSchedule", mass_flow_schedule);
            }
            BranchComponent::Regulator {
                set_pressure,
                max_cd_a,
            } => {
                put!("setPressure", param(set_pressure));
                put!("maxCdA", param(max_cd_a));
            }
            BranchComponent::HeatedPipe {
                length,
                diameter,
                roughness,
                elevation_change,
                ua,
                wall_temperature,
                boiling_model,
            } => {
                put!("length", param(length));
                put!("diameter", param(diameter));
                put!("roughness", param(roughness));
                put_param!("elevationChange", elevation_change);
                put!("ua", param(ua));
                put!("wallTemperature", param(wall_temperature));
                put_other!("boilingModel", boiling_model);
            }
            BranchComponent::DpTable { extrapolate, .. } => {
                put!("points", V::Other);
                put_other!("extrapolate", extrapolate);
            }
            BranchComponent::CustomResistance { k, area, diameter } => {
                let k = match k {
                    ResistanceK::Constant(k) => V::plain(*k),
                    ResistanceK::Table { .. } => V::Other,
                };
                put!("k", k);
                put!("area", param(area));
                put_param!("diameter", diameter);
            }
            BranchComponent::RectChannel {
                width,
                height,
                length,
                roughness,
                elevation_change,
            } => {
                put!("width", param(width));
                put!("height", param(height));
                put!("length", param(length));
                put_param!("roughness", roughness);
                put_param!("elevationChange", elevation_change);
            }
            BranchComponent::CapillaryChannel {
                width,
                height,
                length,
                elevation_change,
                contact_angle,
                contact_angle_top,
                contact_angle_bottom,
                contact_angle_sides,
                surface_tension,
                capillary_pressure,
                gas_viscosity,
                initial_fill,
                initial_fill_from,
                stop_valve,
            } => {
                put!("width", param(width));
                put!("height", param(height));
                put!("length", param(length));
                put_param!("elevationChange", elevation_change);
                put!("contactAngle", param(contact_angle));
                put_param!("contactAngleTop", contact_angle_top);
                put_param!("contactAngleBottom", contact_angle_bottom);
                put_param!("contactAngleSides", contact_angle_sides);
                put_param!("surfaceTension", surface_tension);
                put_param!("capillaryPressure", capillary_pressure);
                put_param!("gasViscosity", gas_viscosity);
                put_param!("initialFill", initial_fill);
                put_other!("initialFillFrom", initial_fill_from);
                put_other!("stopValve", stop_valve);
            }
            BranchComponent::Injector { area, cd, model } => {
                put!("area", param(area));
                put!("cd", param(cd));
                put_other!("model", model);
            }
            BranchComponent::Nozzle {
                throat_area,
                area_ratio,
                discharge_coefficient,
                thrust_efficiency,
            } => {
                put!("throatArea", param(throat_area));
                put!("areaRatio", param(area_ratio));
                put_param!("dischargeCoefficient", discharge_coefficient);
                put_param!("thrustEfficiency", thrust_efficiency);
            }
            BranchComponent::HeatExchanger {
                ua,
                k,
                area,
                segments,
                ..
            } => {
                put!("otherBranch", V::Other);
                put!("arrangement", V::Other);
                put!("ua", param(ua));
                put!("k", param(k));
                put!("area", param(area));
                put_plain!("segments", segments.map(f64::from).as_ref());
            }
            BranchComponent::Turbine {
                speed,
                map,
                flow_model,
                design_mass_flow,
                design_inlet_pressure,
                design_inlet_temperature,
                design_pressure_ratio,
                nozzle_area,
                discharge_coefficient,
                efficiency,
                mean_diameter,
                design_velocity_ratio,
            } => {
                put!("speed", param(speed));
                put_other!("map", map);
                put_other!("flowModel", flow_model);
                put_param!("designMassFlow", design_mass_flow);
                put_param!("designInletPressure", design_inlet_pressure);
                put_param!("designInletTemperature", design_inlet_temperature);
                put_param!("designPressureRatio", design_pressure_ratio);
                put_param!("nozzleArea", nozzle_area);
                put_param!("dischargeCoefficient", discharge_coefficient);
                put_param!("efficiency", efficiency);
                put_param!("meanDiameter", mean_diameter);
                put_param!("designVelocityRatio", design_velocity_ratio);
            }
            BranchComponent::Compressor { speed, .. } => {
                put!("speed", param(speed));
                put!("map", V::Other);
            }
            BranchComponent::UserComponent { params, area, .. } => {
                put!("component", V::Other);
                put_other!("params", params);
                put_param!("area", area);
            }
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Branch {
    pub id: BranchId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub from: NodeId,
    pub to: NodeId,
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
    /// Phase-selective outflow at either end (see [`BranchDraw`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draw: Option<BranchDraw>,
    pub component: BranchComponent,
}

/// The phase a branch end takes from a two-phase node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DrawPhase {
    /// Saturated liquid, x = 0: a bottom outlet below the liquid level.
    Liquid,
    /// Saturated vapor, x = 1: a vent above the liquid level.
    Vapor,
}

impl DrawPhase {
    pub const ALL: [DrawPhase; 2] = [DrawPhase::Liquid, DrawPhase::Vapor];

    /// The persisted name.
    pub const fn as_str(self) -> &'static str {
        match self {
            DrawPhase::Liquid => "liquid",
            DrawPhase::Vapor => "vapor",
        }
    }

    /// The phase with persisted name `name`.
    pub fn from_name(name: &str) -> Option<DrawPhase> {
        DrawPhase::ALL.into_iter().find(|p| p.as_str() == name)
    }
}

/// Phase-selective outflow of a branch, per end.  Fluid that leaves a lumped
/// two-phase node through a drawing end is the saturated phase named here at
/// the node pressure, not the node's homogeneous mixture: the phase-suction
/// option of SINDA/FLUINT (User's Manual §4.7.8.1, path `STAT` LS/VS/RLS/RVS).
/// Fluid entering the node through the end carries the state of the node it
/// comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BranchDraw {
    /// Phase drawn from the `from` node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<DrawPhase>,
    /// Phase drawn from the `to` node (flow running to → from).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<DrawPhase>,
}

impl BranchDraw {
    /// The phase drawn at `end`.
    pub fn at(&self, end: DrawEnd) -> Option<DrawPhase> {
        match end {
            DrawEnd::From => self.from,
            DrawEnd::To => self.to,
        }
    }
}

/// An end of a branch, as `draw` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DrawEnd {
    From,
    To,
}

impl DrawEnd {
    pub const ALL: [DrawEnd; 2] = [DrawEnd::From, DrawEnd::To];

    /// The persisted key.
    pub const fn as_str(self) -> &'static str {
        match self {
            DrawEnd::From => "from",
            DrawEnd::To => "to",
        }
    }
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
        let pump = BranchComponent::Pump {
            curve: vec![],
            rated_speed: None,
            speed: None,
            efficiency: None,
            locked_rotor_k: None,
            locked_rotor_area: None,
        };
        assert_eq!(pump.kind(), ComponentKind::Pump);
        let json = serde_json::to_value(&pump).unwrap();
        assert_eq!(json["type"], "pump");
        assert_eq!(pump.type_name(), "pump");
    }

    /// Every variant with every optional field set.
    fn full_components() -> Vec<serde_json::Value> {
        use serde_json::json;
        vec![
            json!({"type": "pipe", "length": 1.0, "diameter": 0.05, "roughness": 1e-5,
                "elevationChange": 0.5, "inertia": true, "frictionFactor": 0.02, "diameterOut": 0.04}),
            json!({"type": "orifice", "area": 1e-4, "cd": 0.6}),
            json!({"type": "cavitatingVenturi", "throatArea": 1e-5, "cd": 0.9, "recoveryFactor": 0.8}),
            json!({"type": "resistance", "k": 2.0, "area": 1e-3}),
            json!({"type": "valve", "area": 1e-4, "cd": 0.7, "position": 0.5,
                "positionSchedule": [[0, 0], [1, 1]]}),
            json!({"type": "checkValve", "area": 1e-4, "cd": 0.7}),
            json!({"type": "dynamicCheckValve", "area": 1e-4, "cd": 0.7, "mass": 0.1,
                "springRate": 1000.0, "preload": 5.0, "damping": 2.0, "stroke": 0.01,
                "discArea": 2e-4, "initialPosition": 0.1}),
            json!({"type": "reliefValve", "crackPressure": 1e5, "fullOpenPressure": 2e5,
                "area": 1e-4, "cd": 0.6}),
            json!({"type": "pump", "curve": [[0, 100], [1, 50]], "ratedSpeed": 3000.0, "speed": 2400.0,
                "efficiency": 0.7, "lockedRotorK": 5.0, "lockedRotorArea": 1e-3}),
            json!({"type": "bend", "diameter": 0.05, "angle": 90.0, "rOverD": 1.5, "roughness": 1e-5}),
            json!({"type": "areaChange", "areaIn": 1e-3, "areaOut": 2e-3}),
            json!({"type": "flowSource", "massFlow": 0.1, "massFlowSchedule": [[0, 0.1], [1, 0.2]]}),
            json!({"type": "regulator", "setPressure": 3e5, "maxCdA": 1e-5}),
            json!({"type": "heatedPipe", "length": 1.0, "diameter": 0.05, "roughness": 1e-5,
                "elevationChange": 0.5, "ua": 10.0, "wallTemperature": 400.0,
                "boilingModel": "miropolskii"}),
            json!({"type": "dpTable", "points": [[0, 0], [1, 10]], "extrapolate": "linear"}),
            json!({"type": "customResistance", "k": 3.0, "area": 1e-3, "diameter": 0.04}),
            json!({"type": "customResistance", "k": {"kTable": [[1000, 2.0], [5000, 1.0]]},
                "area": 1e-3, "diameter": 0.04}),
            json!({"type": "rectChannel", "width": 1e-4, "height": 5e-5, "length": 0.01,
                "roughness": 1e-7, "elevationChange": 0.0}),
            json!({"type": "capillaryChannel", "width": 1e-4, "height": 5e-5, "length": 0.01,
                "elevationChange": 0.0, "contactAngle": 30.0, "contactAngleTop": 20.0,
                "contactAngleBottom": 40.0, "contactAngleSides": 35.0, "surfaceTension": 0.07,
                "capillaryPressure": 100.0, "gasViscosity": 1.8e-5, "initialFill": 0.5,
                "initialFillFrom": "to",
                "stopValve": {"end": "to", "expansionAngle": 90.0, "burstPressure": 500.0}}),
            json!({"type": "injector", "area": 1e-5, "cd": 0.7, "model": "dyer"}),
            json!({"type": "nozzle", "throatArea": 1e-4, "areaRatio": 10.0,
                "dischargeCoefficient": 0.98, "thrustEfficiency": 0.95}),
            json!({"type": "heatExchanger", "otherBranch": "b2", "arrangement": "counterflow",
                "ua": 500.0, "k": 2.0, "area": 1e-3, "segments": 10}),
            json!({"type": "turbine", "speed": 30000.0,
                "map": {"speeds": [1.0, 2.0], "pressureRatios": [1.5, 2.0],
                    "flow": [[1.0, 1.1], [1.0, 1.1]], "efficiency": [[0.8, 0.8], [0.8, 0.8]],
                    "speedScale": 1.0, "flowScale": 1.0, "pressureRatioScale": 1.0,
                    "efficiencyScale": 1.0, "referenceTemperature": 288.15,
                    "referencePressure": 101325.0, "source": "s"},
                "flowModel": "ellipse", "designMassFlow": 1.0, "designInletPressure": 2e6,
                "designInletTemperature": 900.0, "designPressureRatio": 10.0,
                "nozzleArea": 1e-4, "dischargeCoefficient": 0.95, "efficiency": 0.6,
                "meanDiameter": 0.1, "designVelocityRatio": 0.3}),
            json!({"type": "compressor", "speed": 30000.0,
                "map": {"speeds": [1.0, 2.0], "betas": [1.0, 2.0],
                    "flow": [[1.0, 1.1], [2.0, 2.1]], "pressureRatio": [[1.5, 1.4], [2.0, 1.8]],
                    "efficiency": [[0.8, 0.8], [0.8, 0.8]]}}),
            json!({"type": "userComponent", "component": "lib", "params": {"a": 1.0}, "area": 1e-4}),
        ]
    }

    /// The old `branch('id')` reader serialised the component to JSON and
    /// classified each value; [`BranchComponent::stored_fields`] must expose
    /// exactly the same keys, in the same order, with the same classification.
    fn assert_stored_fields_match_serialised_form(component: &BranchComponent) {
        let value = serde_json::to_value(component).unwrap();
        let old: Vec<(String, String)> = value
            .as_object()
            .unwrap()
            .iter()
            .filter(|(k, _)| *k != "type")
            .map(|(k, v)| {
                let class = if let Some(n) = v.as_f64() {
                    format!("number {n}")
                } else if let Some(e) = v.get("expr").and_then(|e| e.as_str()) {
                    format!("expression {e}")
                } else {
                    "other".to_string()
                };
                (k.clone(), class)
            })
            .collect();
        let new: Vec<(String, String)> = component
            .stored_fields()
            .into_iter()
            .map(|(k, v)| {
                let class = match v {
                    ComponentFieldValue::Number(n) => format!("number {n}"),
                    ComponentFieldValue::Expression(e) => format!("expression {e}"),
                    ComponentFieldValue::Other => "other".to_string(),
                };
                (k.to_string(), class)
            })
            .collect();
        assert_eq!(new, old, "{}", component.type_name());
    }

    #[test]
    fn stored_fields_match_the_serialised_component_for_every_variant() {
        let full = full_components();
        let kinds: std::collections::HashSet<_> = full
            .iter()
            .map(|c| c["type"].as_str().unwrap().to_string())
            .collect();
        for kind in ComponentKind::ALL {
            assert!(kinds.contains(kind.as_str()), "no sample for {kind:?}");
        }
        for json in full {
            let component: BranchComponent = serde_json::from_value(json.clone()).unwrap();
            assert_stored_fields_match_serialised_form(&component);

            // The same component with every bindable field a formula, and
            // with only the required fields.
            let kind = component.kind();
            let mut formulas = json.clone();
            let mut required_only = json.clone();
            for field in kind.bindable_fields() {
                if json.get(*field).is_some_and(|v| v.is_number()) && *field != "k" {
                    formulas[*field] = serde_json::json!({"expr": "1 + 1"});
                }
            }
            if let Some(map) = required_only.as_object_mut() {
                let optional: Vec<String> = map
                    .keys()
                    .filter(|k| {
                        let probe: serde_json::Value = {
                            let mut m = json.clone();
                            m.as_object_mut().unwrap().remove(k.as_str());
                            m
                        };
                        serde_json::from_value::<BranchComponent>(probe).is_ok()
                    })
                    .cloned()
                    .collect();
                for k in optional {
                    map.remove(&k);
                }
            }
            for variant in [formulas, required_only] {
                let component: BranchComponent = serde_json::from_value(variant).unwrap();
                assert_stored_fields_match_serialised_form(&component);
            }
        }
    }

    #[test]
    fn non_finite_literals_are_not_numeric_properties() {
        let component = BranchComponent::Orifice {
            area: Param::Value(f64::NAN),
            cd: Param::Value(0.6),
        };
        assert_stored_fields_match_serialised_form(&component);
        assert_eq!(component.stored_fields()[0].1, ComponentFieldValue::Other);
    }

    #[test]
    fn stored_fields_match_the_serialised_component_in_every_shipped_example() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        let mut seen = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "fn") {
                let text = std::fs::read_to_string(&path).unwrap();
                let parsed = crate::text::parse_text_with_validator(&text, &|_| Vec::new());
                let config = parsed.document.unwrap_or_else(|| panic!("{path:?}"));
                for branch in &config.branches {
                    assert_stored_fields_match_serialised_form(&branch.component);
                    seen += 1;
                }
            }
        }
        assert!(seen > 20, "only {seen} example branches");
    }
}
