//! Single source of truth for every branch component type, conductor kind and
//! interface type the UI offers.
//!
//! Connection choices, the inspector's type dropdown, canvas glyphs and
//! new-element defaults ALL read from here, so a component that exists in the
//! schema can never silently go missing from the UI.

use openflume_core::schema::{
    BranchComponent, ConductorType, Extrapolate, Interface, InterfaceKind, Param,
};
use serde_json::{Map, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComponentCategory {
    Common,
    Advanced,
    Custom,
}

impl ComponentCategory {
    pub fn label(self) -> &'static str {
        match self {
            ComponentCategory::Common => "Common",
            ComponentCategory::Advanced => "Advanced",
            ComponentCategory::Custom => "Custom",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct BranchComponentDef {
    /// Persisted `type` name.
    pub id: &'static str,
    pub label: &'static str,
    pub category: ComponentCategory,
}

use ComponentCategory::*;

const fn def(
    id: &'static str,
    label: &'static str,
    category: ComponentCategory,
) -> BranchComponentDef {
    BranchComponentDef {
        id,
        label,
        category,
    }
}

/// In chooser order (common, then advanced, then custom, within the array's own
/// order).
pub const BRANCH_COMPONENTS: [BranchComponentDef; 24] = [
    def("pipe", "Pipe", Common),
    def("valve", "Valve", Common),
    def("orifice", "Orifice", Common),
    def("pump", "Pump", Common),
    def("checkValve", "Check valve", Common),
    def("reliefValve", "Relief valve", Common),
    def("dynamicCheckValve", "Dynamic check valve", Advanced),
    def("flowSource", "Flow source", Common),
    def("cavitatingVenturi", "Cavitating venturi", Advanced),
    def("resistance", "Resistance", Advanced),
    def("bend", "Bend", Advanced),
    def("areaChange", "Area change", Advanced),
    def("regulator", "Regulator", Advanced),
    def("heatedPipe", "Heated pipe", Advanced),
    def("dpTable", "Pressure drop table", Custom),
    def("rectChannel", "Rectangular channel", Common),
    def("capillaryChannel", "Capillary channel", Advanced),
    def("heatExchanger", "Heat exchanger", Advanced),
    def("injector", "Injector (two-phase)", Advanced),
    def("nozzle", "Nozzle", Advanced),
    def("turbine", "Turbine", Advanced),
    def("compressor", "Compressor", Advanced),
    def("customResistance", "Custom resistance", Custom),
    def("userComponent", "Local component", Custom),
];

#[derive(Debug, Clone, Copy)]
pub struct ConductorDef {
    pub id: &'static str,
    pub label: &'static str,
}

pub const CONDUCTORS: [ConductorDef; 5] = [
    ConductorDef {
        id: "conduction",
        label: "Conduction",
    },
    ConductorDef {
        id: "convection",
        label: "Convection",
    },
    ConductorDef {
        id: "radiation",
        label: "Radiation",
    },
    ConductorDef {
        id: "heatPipe",
        label: "Heat pipe",
    },
    ConductorDef {
        id: "thermoelectric",
        label: "Thermoelectric module",
    },
];

/// The display name of an interface type ("Piston").
pub fn interface_label(kind: InterfaceKind) -> &'static str {
    match kind {
        InterfaceKind::Piston => "Piston",
        InterfaceKind::Bellows => "Bellows",
        InterfaceKind::Diaphragm => "Diaphragm",
    }
}

/// A fresh interface of `kind` between `from` and `to`: 0.01 m² of area and
/// a ±50 mm stroke, which sweeps 0.5 L, well inside the 0.1 m³ of a new
/// volume node.  A bellows gets the positive spring rate it requires, a
/// piston a 1 kg mass.
pub fn default_interface(kind: InterfaceKind, id: &str, from: &str, to: &str) -> Interface {
    Interface {
        id: id.into(),
        label: None,
        kind,
        from: from.into(),
        to: to.into(),
        area: 0.01,
        mass: (kind == InterfaceKind::Piston).then_some(1.0),
        spring_rate: (kind == InterfaceKind::Bellows).then_some(1.0e4),
        preload: None,
        pressure_difference: None,
        damping: None,
        friction_force: None,
        friction_velocity: None,
        initial_position: None,
        initial_velocity: None,
        min_position: -0.05,
        max_position: 0.05,
        x: None,
        y: None,
    }
}

/// `itf` retyped to `kind`: id, label, endpoints, area, stroke and every
/// field the new type accepts carry over; the rest are dropped.  A bellows
/// without a positive spring rate gets the default one it requires, and a
/// piston without a mass the default mass.
pub fn migrate_interface(itf: &Interface, kind: InterfaceKind) -> Interface {
    let keep = |field: &str, v: Option<f64>| v.filter(|_| kind.accepts(field));
    let fresh = default_interface(kind, itf.id.as_str(), itf.from.as_str(), itf.to.as_str());
    let mut next = Interface {
        kind,
        mass: keep("mass", itf.mass),
        spring_rate: keep("springRate", itf.spring_rate),
        preload: keep("preload", itf.preload),
        pressure_difference: keep("pressureDifference", itf.pressure_difference),
        damping: keep("damping", itf.damping),
        friction_force: keep("frictionForce", itf.friction_force),
        friction_velocity: keep("frictionVelocity", itf.friction_velocity),
        initial_position: keep("initialPosition", itf.initial_position),
        initial_velocity: keep("initialVelocity", itf.initial_velocity),
        ..itf.clone()
    };
    if kind == InterfaceKind::Bellows && !next.spring_rate.is_some_and(|k| k > 0.0) {
        next.spring_rate = fresh.spring_rate;
    }
    if kind == InterfaceKind::Piston && next.mass.is_none() {
        next.mass = fresh.mass;
    }
    next
}

pub fn component_def(type_name: &str) -> Option<&'static BranchComponentDef> {
    BRANCH_COMPONENTS.iter().find(|d| d.id == type_name)
}

pub fn component_label(type_name: &str) -> &str {
    component_def(type_name).map_or(type_name, |d| d.label)
}

pub fn conductor_label(kind: &str) -> &str {
    CONDUCTORS
        .iter()
        .find(|d| d.id == kind)
        .map_or(kind, |d| d.label)
}

fn p(v: f64) -> Param {
    Param::Value(v)
}

/// A three-line placeholder map for a new compressor (corrected speed in rpm,
/// corrected flow in kg/s).  It is parametric, shaped by the affinity laws,
/// and describes no real machine; replace it with a published map.
fn parametric_compressor_map() -> openflume_core::schema::CompressorMap {
    let speeds = vec![30000.0, 40000.0, 50000.0];
    let line = |n: f64, a: [f64; 3]| a.map(|v| v * n).to_vec();
    openflume_core::schema::CompressorMap {
        speeds: speeds.clone(),
        betas: vec![0.0, 0.5, 1.0],
        flow: speeds
            .iter()
            .map(|n| line(n / 50000.0, [0.08, 0.10, 0.11]))
            .collect(),
        pressure_ratio: speeds
            .iter()
            .map(|n| {
                let k = (n / 50000.0) * (n / 50000.0);
                [1.2, 1.0, 0.6].map(|r| 1.0 + r * k).to_vec()
            })
            .collect(),
        efficiency: vec![vec![0.72, 0.78, 0.70]; 3],
        speed_scale: None,
        flow_scale: None,
        pressure_ratio_scale: None,
        efficiency_scale: None,
        reference_temperature: None,
        reference_pressure: None,
        source: Some(
            "Parametric placeholder shaped by the affinity laws; not a published machine".into(),
        ),
    }
}

/// A fresh component of a known type with sane defaults.
pub fn default_component(type_name: &str) -> Option<BranchComponent> {
    use BranchComponent as B;
    Some(match type_name {
        "pipe" => B::Pipe {
            length: p(1.0),
            diameter: p(0.02),
            roughness: p(1e-5),
            elevation_change: None,
            inertia: None,
            friction_factor: None,
            diameter_out: None,
        },
        "valve" => B::Valve {
            area: p(0.001),
            cd: p(0.6),
            position: p(1.0),
            position_schedule: None,
            leakage: None,
        },
        "orifice" => B::Orifice {
            area: p(0.001),
            cd: p(0.6),
        },
        "pump" => B::Pump {
            curve: vec![[0.0, 0.0], [0.001, 100000.0]],
            rated_speed: None,
            speed: None,
            efficiency: None,
            locked_rotor_k: None,
            locked_rotor_area: None,
        },
        "checkValve" => B::CheckValve {
            area: p(0.001),
            cd: p(0.6),
        },
        "reliefValve" => B::ReliefValve {
            crack_pressure: p(150000.0),
            full_open_pressure: p(200000.0),
            area: p(0.001),
            cd: p(0.6),
        },
        "dynamicCheckValve" => B::DynamicCheckValve {
            area: p(0.001),
            cd: p(0.6),
            mass: p(0.05),
            spring_rate: p(5000.0),
            preload: p(50.0),
            damping: p(5.0),
            stroke: p(0.005),
            disc_area: None,
            initial_position: Some(p(0.0)),
            leakage: None,
        },
        "flowSource" => B::FlowSource {
            mass_flow: p(0.1),
            mass_flow_schedule: None,
        },
        "cavitatingVenturi" => B::CavitatingVenturi {
            throat_area: p(5e-6),
            cd: p(0.84),
            recovery_factor: Some(p(0.5)),
        },
        "injector" => B::Injector {
            area: p(2e-6),
            cd: p(0.7),
            model: None,
        },
        "nozzle" => B::Nozzle {
            throat_area: p(1e-5),
            area_ratio: p(10.0),
            discharge_coefficient: None,
            thrust_efficiency: None,
        },
        // A small air turbine on the Stodola ellipse at 50 g/s, 3 bar, 400 K,
        // pressure ratio 2.
        "turbine" => B::Turbine {
            speed: p(30000.0),
            map: None,
            flow_model: Some(openflume_core::schema::TurbineFlowModel::Ellipse),
            design_mass_flow: Some(p(0.05)),
            design_inlet_pressure: Some(p(300000.0)),
            design_inlet_temperature: Some(p(400.0)),
            design_pressure_ratio: Some(p(2.0)),
            nozzle_area: None,
            discharge_coefficient: None,
            efficiency: Some(p(0.7)),
            mean_diameter: None,
            design_velocity_ratio: None,
        },
        "compressor" => B::Compressor {
            speed: p(45000.0),
            map: parametric_compressor_map(),
        },
        "resistance" => B::Resistance {
            k: p(1.0),
            area: p(0.001),
        },
        "bend" => B::Bend {
            diameter: p(0.02),
            angle: 90.0,
            r_over_d: p(1.5),
            roughness: Some(p(1e-5)),
        },
        "areaChange" => B::AreaChange {
            area_in: p(0.001),
            area_out: p(0.002),
        },
        "regulator" => B::Regulator {
            set_pressure: p(150000.0),
            max_cd_a: p(0.001),
        },
        "heatedPipe" => B::HeatedPipe {
            length: p(1.0),
            diameter: p(0.02),
            roughness: p(1e-5),
            elevation_change: Some(p(0.0)),
            ua: p(10.0),
            wall_temperature: p(350.0),
            boiling_model: None,
        },
        "dpTable" => B::DpTable {
            points: vec![[0.0, 0.0], [1.0, 1000.0]],
            extrapolate: Some(Extrapolate::Clamp),
        },
        "rectChannel" => B::RectChannel {
            width: p(100e-6),
            height: p(50e-6),
            length: p(0.01),
            roughness: None,
            elevation_change: None,
        },
        "capillaryChannel" => B::CapillaryChannel {
            width: p(100e-6),
            height: p(50e-6),
            length: p(0.01),
            elevation_change: None,
            contact_angle: p(30.0),
            contact_angle_top: None,
            contact_angle_bottom: None,
            contact_angle_sides: None,
            surface_tension: None,
            capillary_pressure: None,
            gas_viscosity: None,
            initial_fill: None,
            initial_fill_from: None,
            stop_valve: None,
        },
        "heatExchanger" => B::HeatExchanger {
            other_branch: openflume_core::schema::BranchId::from(""),
            arrangement: openflume_core::schema::HeatExchangerArrangement::Counterflow,
            ua: p(1000.0),
            k: p(1.0),
            area: p(0.001),
            segments: None,
        },
        "customResistance" => B::CustomResistance {
            k: openflume_core::schema::ResistanceK::Constant(1.0),
            area: p(0.001),
            diameter: None,
        },
        "userComponent" => B::UserComponent {
            component: String::new(),
            params: Some(Default::default()),
            area: Some(p(0.001)),
        },
        _ => return None,
    })
}

pub fn default_conductor(kind: &str) -> Option<ConductorType> {
    use openflume_core::schema::ConductionK;
    Some(match kind {
        "conduction" => ConductorType::Conduction {
            k: ConductionK::from(1.0),
            area: p(0.01),
            length: p(0.1),
        },
        "convection" => ConductorType::Convection {
            h: Some(p(100.0)),
            area: p(0.01),
            correlation: None,
        },
        "radiation" => ConductorType::Radiation {
            emissivity: p(0.8),
            area: p(0.01),
            view_factor: p(1.0),
        },
        // A 6 mm copper-water heat pipe with a sintered copper wick.
        "heatPipe" => ConductorType::HeatPipe(openflume_core::schema::HeatPipeSpec {
            fluid: openflume_core::schema::HeatPipeFluid::Water,
            wick_type: openflume_core::schema::HeatPipeWick::SinteredPowder,
            evaporator_length: p(0.04),
            adiabatic_length: p(0.08),
            condenser_length: p(0.06),
            outer_diameter: p(0.006),
            wall_thickness: p(0.0003),
            wall_conductivity: p(390.0),
            wick_thickness: p(0.0005),
            mesh_number: None,
            wire_diameter: None,
            particle_diameter: Some(p(0.0001)),
            porosity: Some(p(0.5)),
            permeability: None,
            pore_radius: None,
            wick_solid_conductivity: Some(p(390.0)),
            wick_effective_conductivity: None,
            tilt_angle: None,
            nucleation_radius: None,
            count: None,
        }),
        // A 127-couple, 40 mm module rated at a 27 °C hot side.
        "thermoelectric" => {
            ConductorType::Thermoelectric(openflume_core::schema::ThermoelectricSpec {
                seebeck: None,
                resistance: None,
                conductance: None,
                imax: Some(p(6.1)),
                vmax: Some(p(16.0)),
                delta_tmax: Some(p(70.0)),
                rated_hot_temperature: Some(p(300.15)),
                current: p(3.0),
                current_schedule: None,
                count: None,
            })
        }
        _ => return None,
    })
}

fn json_kind(v: &Value) -> u8 {
    match v {
        Value::Null => 0,
        Value::Bool(_) => 1,
        Value::Number(_) => 2,
        Value::String(_) => 3,
        Value::Array(_) => 4,
        Value::Object(_) => 5,
    }
}

/// Defaults for `type_name` with compatible fields carried over from `current`:
/// a key present in both with a matching JSON type keeps the current value, so
/// pipe → heatedPipe keeps length / diameter / roughness and orifice → valve
/// keeps area / cd.
pub fn migrate_component(type_name: &str, current: &BranchComponent) -> Option<BranchComponent> {
    let fresh = default_component(type_name)?;
    let Value::Object(mut next) = serde_json::to_value(&fresh).ok()? else {
        return Some(fresh);
    };
    let Value::Object(cur) = serde_json::to_value(current).ok()? else {
        return Some(fresh);
    };
    let keys: Vec<String> = next.keys().cloned().collect();
    for key in keys {
        if key == "type" {
            continue;
        }
        if let Some(cur_val) = cur.get(&key)
            && json_kind(cur_val) == json_kind(&next[&key])
        {
            next.insert(key, cur_val.clone());
        }
    }
    Some(
        serde_json::from_value::<BranchComponent>(Value::Object(Map::from_iter(next)))
            .unwrap_or(fresh),
    )
}
