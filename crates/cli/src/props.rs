//! Fluid-property evaluation by name: the EOS models the solver uses, exposed
//! for `openflume fluids props` and the Python `Fluid` class, and Dalton
//! mixtures of real fluids for `fluids props --mixture`.
//!
//! Method names are the camelCase names of the fluid-model interface; each
//! takes SI inputs: pressure `P` \[Pa\], temperature `T` \[K\], enthalpy `h`
//! [J/kg], internal energy `u` [J/kg], vapour quality `q` [-].

use std::sync::Arc;

use openflume_core::fluids::incompressible::incomp_coolant_catalogue;
use openflume_core::fluids::{
    DaltonMixture, FLUID_CATALOGUE, FluidError, FluidModel, FluidModelExt, MixtureState,
    MixtureTransport, PHState, Transport, create_fluid_model, is_curated_real_fluid,
};
use openflume_core::schema::{FluidModelKind, FluidParamValue, FluidPreset, FluidSpec};
use serde_json::{Value, json};

/// The argument a method takes beyond pressure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inputs {
    /// No arguments.
    None,
    /// `(P)`.
    P,
    /// `(P, T)`.
    PT,
    /// `(P, h)`.
    PH,
    /// `(P, u)`.
    PU,
    /// `(P, q)`.
    PQ,
}

impl Inputs {
    #[must_use]
    pub fn arity(self) -> usize {
        match self {
            Inputs::None => 0,
            Inputs::P => 1,
            _ => 2,
        }
    }
}

/// Every method [`evaluate`] accepts, with its inputs.
pub const METHODS: &[(&str, Inputs)] = &[
    ("density", Inputs::PT),
    ("viscosity", Inputs::PT),
    ("cp", Inputs::PT),
    ("cv", Inputs::PT),
    ("enthalpy", Inputs::PT),
    ("internalEnergy", Inputs::PT),
    ("entropy", Inputs::PT),
    ("speedOfSound", Inputs::PT),
    ("thermalConductivity", Inputs::PT),
    ("enthalpyPT", Inputs::PT),
    ("temperatureFromEnthalpy", Inputs::PH),
    ("internalEnergyPH", Inputs::PH),
    ("statePH", Inputs::PH),
    ("temperatureFromInternalEnergy", Inputs::PU),
    ("enthalpyPQ", Inputs::PQ),
    ("saturationTemperature", Inputs::P),
    ("hSatLiquid", Inputs::P),
    ("hSatVapor", Inputs::P),
    ("rhoSatLiquid", Inputs::P),
    ("rhoSatVapor", Inputs::P),
    ("criticalPressure", Inputs::None),
    ("criticalTemperature", Inputs::None),
];

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum PropError {
    #[error("unsupported fluid property \"{0}\"")]
    UnknownMethod(String),
    #[error("{method} takes {expected} argument(s), got {got}")]
    Arity {
        method: String,
        expected: usize,
        got: usize,
    },
    #[error(transparent)]
    Fluid(#[from] FluidError),
}

/// A property value: a number, or the full `(P, h)` state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PropValue {
    Number(f64),
    State(PHState),
}

impl PropValue {
    /// JSON form (non-finite numbers become `null`). The state has keys
    /// `T, rho, quality, mu, k, cp, phase`; absent optionals are `null`.
    #[must_use]
    pub fn to_json(&self) -> Value {
        match self {
            PropValue::Number(x) => json!(x),
            PropValue::State(s) => json!({
                "T": s.t,
                "rho": s.rho,
                "quality": s.quality,
                "mu": s.mu,
                "k": s.k,
                "cp": s.cp,
                "phase": s.phase.as_str(),
            }),
        }
    }
}

#[must_use]
pub fn inputs_of(method: &str) -> Option<Inputs> {
    METHODS.iter().find(|(m, _)| *m == method).map(|(_, i)| *i)
}

/// Evaluate `method` with `args` on `fluid`.
pub fn evaluate(
    fluid: &dyn FluidModel,
    method: &str,
    args: &[f64],
) -> Result<PropValue, PropError> {
    let inputs = inputs_of(method).ok_or_else(|| PropError::UnknownMethod(method.to_string()))?;
    if args.len() != inputs.arity() {
        return Err(PropError::Arity {
            method: method.to_string(),
            expected: inputs.arity(),
            got: args.len(),
        });
    }
    let a = |i: usize| args[i];
    let n = |r: Result<f64, FluidError>| r.map(PropValue::Number).map_err(PropError::from);
    match method {
        "density" => n(fluid.density(a(0), a(1))),
        "viscosity" => n(fluid.viscosity(a(0), a(1))),
        "cp" => n(fluid.cp(a(0), a(1))),
        "cv" => n(fluid.cv(a(0), a(1))),
        "enthalpy" => n(fluid.enthalpy(a(0), a(1))),
        "internalEnergy" => n(fluid.internal_energy(a(0), a(1))),
        "entropy" => n(fluid.entropy(a(0), a(1))),
        "speedOfSound" => n(fluid.speed_of_sound(a(0), a(1))),
        "thermalConductivity" => n(fluid.thermal_conductivity(a(0), a(1))),
        "enthalpyPT" => n(fluid.enthalpy_pt(a(0), a(1))),
        "temperatureFromEnthalpy" => n(fluid.temperature_from_enthalpy(a(0), a(1))),
        "temperatureFromInternalEnergy" => n(fluid.temperature_from_internal_energy(a(0), a(1))),
        "internalEnergyPH" => n(fluid.internal_energy_ph(a(0), a(1))),
        "statePH" => Ok(PropValue::State(fluid.state_ph(a(0), a(1))?)),
        "enthalpyPQ" => n(fluid.enthalpy_pq(a(0), a(1))),
        "saturationTemperature" => n(fluid.saturation_temperature(a(0))),
        "hSatLiquid" => n(fluid.h_sat_liquid(a(0))),
        "hSatVapor" => n(fluid.h_sat_vapor(a(0))),
        "rhoSatLiquid" => n(fluid.rho_sat_liquid(a(0))),
        "rhoSatVapor" => n(fluid.rho_sat_vapor(a(0))),
        "criticalPressure" => Ok(PropValue::Number(fluid.critical_pressure())),
        "criticalTemperature" => Ok(PropValue::Number(fluid.critical_temperature())),
        _ => unreachable!("METHODS and the match agree"),
    }
}

/// Build a fluid from the persisted spec fields (`model`, `preset`, `params`).
pub fn build_fluid(spec: &FluidSpec) -> Result<Arc<dyn FluidModel>, FluidError> {
    create_fluid_model(spec.model, spec.preset, spec.params.as_ref())
}

/// The spec for a real fluid by name.
#[must_use]
pub fn real_fluid_spec(name: &str) -> FluidSpec {
    FluidSpec {
        model: FluidModelKind::RealFluid,
        preset: None,
        params: Some(
            [(
                "fluidName".to_string(),
                FluidParamValue::Text(name.to_string()),
            )]
            .into_iter()
            .collect(),
        ),
    }
}

/// The spec for a CoolProp INCOMP library fluid from its CoolProp string
/// (`"INCOMP::MPG-40%"`, `"MPG[0.4]"`, `"T66"`).
#[must_use]
pub fn incomp_spec(name: &str) -> FluidSpec {
    FluidSpec {
        model: FluidModelKind::IncompCoolant,
        preset: None,
        params: Some(
            [(
                "fluidName".to_string(),
                FluidParamValue::Text(name.to_string()),
            )]
            .into_iter()
            .collect(),
        ),
    }
}

/// The CoolProp INCOMP library without the documentation examples, as JSON
/// objects: `{name, description, reference, basis, tMin, tMax, xMin, xMax,
/// viscosity, conductivity, saturationPressure, freezingCurve}` (x bounds
/// are `null` for pure fluids).
#[must_use]
pub fn incomp_catalogue_json() -> Vec<Value> {
    incomp_coolant_catalogue()
        .map(|e| {
            let pure = e.basis.as_str() == "pure";
            json!({
                "name": e.name,
                "description": e.description,
                "reference": e.reference,
                "basis": e.basis.as_str(),
                "tMin": e.t_min,
                "tMax": e.t_max,
                "xMin": (!pure).then_some(e.x_min),
                "xMax": (!pure).then_some(e.x_max),
                "viscosity": e.has_viscosity,
                "conductivity": e.has_conductivity,
                "saturationPressure": e.has_saturation_pressure,
                "freezingCurve": e.has_freezing_curve,
            })
        })
        .collect()
}

/// Why [`analytic_spec`] refused its names.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum AnalyticSpecError {
    #[error(
        "unknown fluid model \"{0}\" (incompressible, idealGas, expandableLiquid, realFluid, incompCoolant)"
    )]
    UnknownModel(String),
    #[error("unknown preset \"{0}\" (water, air, waterExpandable)")]
    UnknownPreset(String),
}

/// The spec for an analytic model from CLI-style names.
pub fn analytic_spec(
    model: &str,
    preset: Option<&str>,
    params: &[(String, f64)],
) -> Result<FluidSpec, AnalyticSpecError> {
    let model: FluidModelKind = serde_json::from_value(json!(model))
        .map_err(|_| AnalyticSpecError::UnknownModel(model.to_string()))?;
    let preset: Option<FluidPreset> = match preset {
        None => None,
        Some(p) => Some(
            serde_json::from_value(json!(p))
                .map_err(|_| AnalyticSpecError::UnknownPreset(p.to_string()))?,
        ),
    };
    let params = (!params.is_empty()).then(|| {
        params
            .iter()
            .map(|(k, v)| (k.clone(), FluidParamValue::Number(*v)))
            .collect()
    });
    Ok(FluidSpec {
        model,
        preset,
        params,
    })
}

/// What the numbers of `--mixture NAME:VALUE,...` are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MixtureBasis {
    /// Mass fractions \[-\], summing to 1.
    MassFractions,
    /// Mole fractions \[-\], summing to 1.
    MoleFractions,
    /// Partial pressures \[Pa\]; the pressure is their sum.
    PartialPressures,
}

impl MixtureBasis {
    pub const ALL: &'static [MixtureBasis] = &[
        MixtureBasis::MassFractions,
        MixtureBasis::MoleFractions,
        MixtureBasis::PartialPressures,
    ];

    /// The quantity as it appears in messages.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            MixtureBasis::MassFractions => "mass fractions",
            MixtureBasis::MoleFractions => "mole fractions",
            MixtureBasis::PartialPressures => "partial pressures",
        }
    }
}

/// The state a mixture is evaluated at, besides its composition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MixtureInput {
    /// Pressure \[Pa\] and temperature \[K\].
    PT { p: f64, t: f64 },
    /// Pressure \[Pa\] and specific enthalpy \[J/kg\].
    PH { p: f64, h: f64 },
    /// Temperature \[K\]; the pressure is the sum of the partial pressures.
    T { t: f64 },
}

/// Fractions that sum to 1 within this are accepted (and normalized); the
/// same tolerance as the `species` mass-fraction check of model validation.
pub const MIXTURE_FRACTION_SUM_TOLERANCE: f64 = 1e-6;

/// Why a `--mixture` evaluation was refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum MixtureArgError {
    #[error("--mixture: expected NAME:VALUE[,NAME:VALUE...], got \"{0}\"")]
    Syntax(String),
    #[error("--mixture {component}: \"{value}\" is not a number")]
    NotANumber { component: String, value: String },
    #[error("--mixture {component}: {value} must be finite and not negative")]
    Negative { component: String, value: f64 },
    #[error(
        "--mixture: the {} sum to {sum}; they must sum to 1",
        basis.as_str()
    )]
    Sum { basis: MixtureBasis, sum: f64 },
    #[error("--mixture with {} takes -T and no -P or -H", basis.as_str())]
    PartialPressureInput { basis: MixtureBasis },
    #[error("--mixture with {} needs -P and -T or -H", basis.as_str())]
    FractionInput { basis: MixtureBasis },
    #[error(
        "a mixture is evaluated on HEOS (Dalton's law at partial density); --backend tabular does not apply"
    )]
    TabularBackend,
    #[error(transparent)]
    Fluid(#[from] FluidError),
}

/// A `--mixture` state: the components in the order given, the state and
/// its viscosity and conductivity.
#[derive(Debug)]
pub struct MixtureEvaluation {
    pub mixture: DaltonMixture,
    pub state: MixtureState,
    pub transport: MixtureTransport,
}

/// Parse `NAME:VALUE[,NAME:VALUE...]` into `(name, value)` pairs, refusing
/// negative and non-finite values.
pub fn parse_mixture(spec: &str) -> Result<Vec<(String, f64)>, MixtureArgError> {
    let mut out = Vec::new();
    for entry in spec.split(',') {
        let (name, value) = entry
            .rsplit_once(':')
            .map(|(n, v)| (n.trim(), v.trim()))
            .filter(|(n, v)| !n.is_empty() && !v.is_empty())
            .ok_or_else(|| MixtureArgError::Syntax(spec.to_string()))?;
        let v: f64 = value.parse().map_err(|_| MixtureArgError::NotANumber {
            component: name.to_string(),
            value: value.to_string(),
        })?;
        if !v.is_finite() || v < 0.0 {
            return Err(MixtureArgError::Negative {
                component: name.to_string(),
                value: v,
            });
        }
        out.push((name.to_string(), v));
    }
    Ok(out)
}

/// Evaluate a Dalton mixture of HEOS components (with transport) from the
/// components and values of `--mixture` in `basis`.  Fractions must sum to 1
/// within [`MIXTURE_FRACTION_SUM_TOLERANCE`]; mole fractions convert to mass
/// fractions by `Y_k = x_k M_k / Σ x_j M_j`.
pub fn evaluate_mixture(
    components: &[(String, f64)],
    basis: MixtureBasis,
    input: MixtureInput,
) -> Result<MixtureEvaluation, MixtureArgError> {
    let names: Vec<&str> = components.iter().map(|(n, _)| n.as_str()).collect();
    let values: Vec<f64> = components.iter().map(|(_, v)| *v).collect();
    let mixture = DaltonMixture::new(&names)?;
    let fractions = |values: &[f64]| -> Result<Vec<f64>, MixtureArgError> {
        let sum: f64 = values.iter().sum();
        if (sum - 1.0).abs() > MIXTURE_FRACTION_SUM_TOLERANCE {
            return Err(MixtureArgError::Sum { basis, sum });
        }
        Ok(values.iter().map(|v| v / sum).collect())
    };
    let y = match basis {
        MixtureBasis::MassFractions => fractions(&values)?,
        MixtureBasis::MoleFractions => {
            let x = fractions(&values)?;
            let m: Vec<f64> = x
                .iter()
                .zip(mixture.molar_masses())
                .map(|(x, m)| x * m)
                .collect();
            let total: f64 = m.iter().sum();
            m.iter().map(|v| v / total).collect()
        }
        MixtureBasis::PartialPressures => Vec::new(),
    };
    let state = match (basis, input) {
        (MixtureBasis::PartialPressures, MixtureInput::T { t }) => {
            let (rho, y) = mixture.from_partial_pressures(&values, t)?;
            mixture.state_rho_t(rho, t, &y, true)?
        }
        (MixtureBasis::PartialPressures, _) => {
            return Err(MixtureArgError::PartialPressureInput { basis });
        }
        (_, MixtureInput::PT { p, t }) => mixture.state_pt(p, t, &y, true)?,
        (_, MixtureInput::PH { p, h }) => mixture.state_ph(p, h, &y, None, true)?,
        (_, MixtureInput::T { .. }) => return Err(MixtureArgError::FractionInput { basis }),
    };
    let transport = mixture.transport(&state);
    Ok(MixtureEvaluation {
        mixture,
        state,
        transport,
    })
}

fn transport_name(t: Transport) -> &'static str {
    match t {
        Transport::Yes => "yes",
        Transport::No => "no",
        Transport::Unknown => "unknown",
    }
}

/// The CoolProp HEOS catalogue as JSON objects:
/// `{name, cas, pure, aliases, transport: {viscosity, conductivity}, curated}`.
#[must_use]
pub fn catalogue_json() -> Vec<Value> {
    FLUID_CATALOGUE
        .iter()
        .map(|e| {
            json!({
                "name": e.name,
                "cas": e.cas,
                "pure": e.pure,
                "aliases": e.aliases,
                "transport": {
                    "viscosity": transport_name(e.viscosity),
                    "conductivity": transport_name(e.conductivity),
                },
                "curated": is_curated_real_fluid(e.name),
            })
        })
        .collect()
}
