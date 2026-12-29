//! Typed view of a [`FluidSpec`]'s untyped `params` bag.
//!
//! The persisted shape is deliberately loose (`params` is a string-keyed map
//! of numbers and strings, shared by every model, and unknown keys survive a
//! round trip).  Everything that *reads* it goes through this module instead
//! of calling `params.get("rho")` with a literal key:
//!
//! * [`FluidConfig`] is the model-kind enum with its parameters as typed
//!   fields and every default applied.  It is what [`create_fluid_model`]
//!   builds from; `TryFrom<&FluidSpec>` fails exactly where building the model
//!   always failed (an unknown `params.backend`, a missing or mistyped
//!   `incompCoolant` name or concentration), with the same [`FluidError`].
//! * [`RealFluidParams`] and [`IncompParams`] read the `realFluid` and
//!   `incompCoolant` parameters *leniently*, keeping the raw values and the
//!   would-be error, for validation and the readiness advisor, which report a
//!   bad value in their own words and keep checking the rest of the spec.
//!
//! Coercions match the TypeScript goldens exactly: a numeric parameter that is
//! missing or given as a string takes its default; a numeric
//! `realFluid.fluidName` is rendered the way JavaScript prints a number when
//! the model is built, but validation requires a string.
//!
//! [`create_fluid_model`]: super::create_fluid_model

use std::sync::Arc;

use indexmap::IndexMap;

use super::real_mixture::{DaltonMixture, MixingRule};
use super::{
    ExpandableLiquid, FluidError, FluidModel, FluidResult, IdealGas, IncompCoolant,
    IncompressibleLiquid, PropertyBackend, RealFluid, TabularRealFluid, ThermallyPerfectGas,
    TpgFuel, unknown_backend,
};
use crate::schema::{FluidModelKind, FluidParamValue, FluidPreset, FluidSpec};

/// `FluidSpec.params`.
pub type FluidParams<'a> = Option<&'a IndexMap<String, FluidParamValue>>;

/// `params` key of a `realFluid` / `incompCoolant` substance name.
pub const FLUID_NAME_PARAM: &str = "fluidName";
/// `params` key of a `thermallyPerfectGas` fuel–air mass ratio.
pub const FUEL_AIR_RATIO_PARAM: &str = "fuelAirRatio";
/// `params` key of a `thermallyPerfectGas` fuel.
pub const FUEL_PARAM: &str = "fuel";
/// `params` key declaring user-supplied transport properties.
pub const TRANSPORT_PARAM: &str = "transport";
/// `params` value of [`TRANSPORT_PARAM`] that declares them.
pub const EXTERNAL_TRANSPORT: &str = "external";

fn number(params: FluidParams<'_>, key: &str, default: f64) -> f64 {
    params
        .and_then(|p| p.get(key))
        .and_then(FluidParamValue::as_number)
        .unwrap_or(default)
}

/// The `params` of a `realFluid` spec, read without judging them.
#[derive(Debug, Clone, PartialEq)]
pub struct RealFluidParams<'a> {
    /// `params.fluidName` as persisted.
    pub fluid_name: Option<&'a FluidParamValue>,
    /// `params.transport` as persisted.
    pub transport: Option<&'a FluidParamValue>,
    /// `params.backend`, or why it names no backend.
    pub backend: FluidResult<PropertyBackend>,
}

impl<'a> RealFluidParams<'a> {
    pub fn read(params: FluidParams<'a>) -> Self {
        RealFluidParams {
            fluid_name: params.and_then(|p| p.get(FLUID_NAME_PARAM)),
            transport: params.and_then(|p| p.get(TRANSPORT_PARAM)),
            backend: PropertyBackend::from_params(params),
        }
    }

    /// The name when it is a string.
    pub fn name_text(&self) -> Option<&'a str> {
        self.fluid_name.and_then(FluidParamValue::as_text)
    }

    /// The name the model builder looks up: a string as is, a number printed
    /// like JavaScript, and empty when absent (which the catalogue rejects).
    pub fn name_for_model(&self) -> String {
        match self.fluid_name {
            Some(FluidParamValue::Text(s)) => s.clone(),
            Some(v) => v.label(),
            None => String::new(),
        }
    }

    /// The name as a label: a string or a printed number, `None` when absent.
    pub fn label(&self) -> Option<String> {
        self.fluid_name.map(FluidParamValue::label)
    }

    /// True when the spec declares `transport: "external"`.
    pub fn declares_external_transport(&self) -> bool {
        matches!(self.transport, Some(FluidParamValue::Text(t)) if t == EXTERNAL_TRANSPORT)
    }
}

/// How an `incompCoolant` spec gives its concentration.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum IncompConcentration<'a> {
    Absent,
    Fraction(f64),
    /// A string where a number is required.
    Text(&'a str),
    /// A list where a number is required.
    NotANumber,
}

/// The `params` of an `incompCoolant` spec, read without judging them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IncompParams<'a> {
    /// `params.fluidName` when it is a string (possibly empty).
    pub name: Option<&'a str>,
    pub concentration: IncompConcentration<'a>,
}

impl<'a> IncompParams<'a> {
    pub fn read(params: FluidParams<'a>) -> Self {
        IncompParams {
            name: params
                .and_then(|p| p.get(super::incompressible::INCOMP_NAME_PARAM))
                .and_then(FluidParamValue::as_text),
            concentration: match params
                .and_then(|p| p.get(super::incompressible::INCOMP_CONCENTRATION_PARAM))
            {
                None => IncompConcentration::Absent,
                Some(FluidParamValue::Number(x)) => IncompConcentration::Fraction(*x),
                Some(FluidParamValue::Text(s)) => IncompConcentration::Text(s),
                Some(FluidParamValue::Names(_)) => IncompConcentration::NotANumber,
            },
        }
    }

    /// The library name and numeric concentration the model is built from;
    /// a missing name or a string concentration is an error.
    pub fn require(&self) -> FluidResult<(&'a str, Option<f64>)> {
        use openflume_heos::IncompError;
        let Some(name) = self.name else {
            return Err(FluidError::Incomp(IncompError::InvalidName {
                name: String::new(),
                reason: "incompCoolant requires params.fluidName".to_owned(),
            }));
        };
        let x = match self.concentration {
            IncompConcentration::Absent => None,
            IncompConcentration::Fraction(x) => Some(x),
            IncompConcentration::Text(_) | IncompConcentration::NotANumber => {
                return Err(FluidError::Incomp(IncompError::InvalidName {
                    name: name.to_owned(),
                    reason: "params.concentration must be a number (a fraction, 0.4 for 40 %)"
                        .to_owned(),
                }));
            }
        };
        Ok((name, x))
    }
}

/// `incompressible`: the water preset, or constant properties.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum IncompressibleConfig {
    Water,
    Constants { rho: f64, mu: f64, cp: f64 },
}

/// `expandableLiquid`: the water preset, or a linear thermal-expansion law.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ExpandableLiquidConfig {
    Water,
    Constants {
        rho0: f64,
        beta: f64,
        t0: f64,
        mu: f64,
        cp: f64,
    },
}

/// `idealGas`: the air preset, or a gas with constant `R`, `γ`, `μ`, `cp`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum IdealGasConfig {
    Air,
    Constants {
        r: f64,
        gamma: f64,
        mu: f64,
        cp: f64,
    },
}

/// The `params` of a `thermallyPerfectGas` spec, read without judging them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TpgParams<'a> {
    /// `params.fuelAirRatio` as persisted.
    pub fuel_air_ratio: Option<&'a FluidParamValue>,
    /// `params.fuel` as persisted.
    pub fuel: Option<&'a FluidParamValue>,
}

impl<'a> TpgParams<'a> {
    /// Every `params` key the model takes.  Validation rejects any other
    /// key, so a misspelt one cannot leave the fuel–air ratio at its default.
    pub const KEYS: [&'static str; 2] = [FUEL_AIR_RATIO_PARAM, FUEL_PARAM];

    pub fn read(params: FluidParams<'a>) -> Self {
        TpgParams {
            fuel_air_ratio: params.and_then(|p| p.get(FUEL_AIR_RATIO_PARAM)),
            fuel: params.and_then(|p| p.get(FUEL_PARAM)),
        }
    }

    /// The fuel–air ratio (0 when absent; a string is an error).
    pub fn far(&self) -> FluidResult<f64> {
        match self.fuel_air_ratio {
            None => Ok(0.0),
            Some(FluidParamValue::Number(x)) => Ok(*x),
            Some(FluidParamValue::Text(_) | FluidParamValue::Names(_)) => {
                Err(FluidError::unsupported(
                    "thermallyPerfectGas: params.fuelAirRatio must be a number",
                ))
            }
        }
    }

    /// The fuel (Jet-A when absent).
    pub fn fuel(&self) -> FluidResult<TpgFuel> {
        match self.fuel {
            None => Ok(TpgFuel::JetA),
            Some(FluidParamValue::Text(name)) => {
                TpgFuel::from_name(name).ok_or_else(|| unknown_fuel(name))
            }
            Some(v) => Err(unknown_fuel(&v.label())),
        }
    }
}

fn unknown_fuel(name: &str) -> FluidError {
    FluidError::unsupported(format!(
        "thermallyPerfectGas: unknown fuel \"{name}\"; expected one of {}",
        TpgFuel::ALL
            .iter()
            .map(|f| format!("\"{}\"", f.as_str()))
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

/// `params` key of a `realMixture`'s component list.
pub const COMPONENTS_PARAM: &str = "components";
/// `params` key of a `realMixture`'s mixing rule.
pub const MIXING_RULE_PARAM: &str = "mixingRule";

/// The `params` of a `realMixture` spec, read without judging them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RealMixtureParams<'a> {
    pub components: Option<&'a FluidParamValue>,
    pub mixing_rule: Option<&'a FluidParamValue>,
}

impl<'a> RealMixtureParams<'a> {
    /// Every parameter key a `realMixture` takes.
    pub const KEYS: [&'static str; 2] = [COMPONENTS_PARAM, MIXING_RULE_PARAM];

    pub fn read(params: FluidParams<'a>) -> Self {
        RealMixtureParams {
            components: params.and_then(|p| p.get(COMPONENTS_PARAM)),
            mixing_rule: params.and_then(|p| p.get(MIXING_RULE_PARAM)),
        }
    }

    /// The component names, in order; an error when absent or not a list.
    pub fn components(&self) -> FluidResult<&'a [String]> {
        self.components
            .and_then(FluidParamValue::as_names)
            .ok_or_else(|| {
                FluidError::unsupported(
                    "realMixture: params.components must be a list of named realFluid fluids",
                )
            })
    }

    /// The mixing rule: Dalton when absent, the only rule there is.
    pub fn mixing_rule(&self) -> FluidResult<MixingRule> {
        match self.mixing_rule {
            None => Ok(MixingRule::Dalton),
            Some(v) => v.as_text().and_then(MixingRule::parse).ok_or_else(|| {
                FluidError::unsupported(format!(
                    "realMixture: unknown params.mixingRule {}; expected one of {}",
                    serde_json::to_string(&v.label()).unwrap_or_default(),
                    MixingRule::ALL
                        .iter()
                        .map(|r| format!("\"{}\"", r.as_str()))
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            }),
        }
    }
}

/// Build the [`DaltonMixture`] of a `realMixture` spec from the named fluids
/// of its network: each component is a `realFluid` entry of `fluids`, whose
/// `fluidName` names the HEOS fluid.  The components are evaluated on HEOS
/// whatever their `params.backend` (`fluids::real_mixture`).
pub fn build_real_mixture(
    spec: &FluidSpec,
    fluids: &IndexMap<String, FluidSpec>,
) -> FluidResult<Arc<DaltonMixture>> {
    let read = RealMixtureParams::read(spec.params.as_ref());
    read.mixing_rule()?;
    let mut names = Vec::new();
    for c in read.components()? {
        let component = fluids
            .get(c)
            .filter(|s| s.model == FluidModelKind::RealFluid)
            .ok_or_else(|| {
                FluidError::unsupported(format!(
                    "realMixture: component \"{c}\" is not a named realFluid fluid"
                ))
            })?;
        names.push(RealFluidParams::read(component.params.as_ref()).name_for_model());
    }
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    Ok(Arc::new(DaltonMixture::new(&refs)?))
}

/// A fluid spec with its parameters parsed and defaulted: everything
/// [`FluidConfig::build`] needs to construct the model.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum FluidConfig {
    Incompressible(IncompressibleConfig),
    ExpandableLiquid(ExpandableLiquidConfig),
    IdealGas(IdealGasConfig),
    RealFluid {
        /// Catalogue name (aliases accepted; checked when the model is built).
        fluid_name: String,
        backend: PropertyBackend,
    },
    IncompCoolant {
        name: String,
        concentration: Option<f64>,
    },
    /// Dry air (`far = 0`) or the lean products of `fuel` at `far`.
    ThermallyPerfectGas {
        fuel: TpgFuel,
        far: f64,
    },
    /// A mixture of the named `realFluid` entries `components`.  It has no
    /// model of its own: [`build_real_mixture`] builds it from the network's
    /// named fluids, and a node of it carries its composition.
    RealMixture {
        components: Vec<String>,
        mixing_rule: MixingRule,
    },
}

impl FluidConfig {
    /// Parse the pieces of a [`FluidSpec`].
    pub fn from_parts(
        model: FluidModelKind,
        preset: Option<FluidPreset>,
        params: FluidParams<'_>,
    ) -> FluidResult<Self> {
        Ok(match model {
            FluidModelKind::Incompressible => {
                FluidConfig::Incompressible(if preset == Some(FluidPreset::Water) {
                    IncompressibleConfig::Water
                } else {
                    IncompressibleConfig::Constants {
                        rho: number(params, "rho", 1000.0),
                        mu: number(params, "mu", 1e-3),
                        cp: number(params, "cp", 4182.0),
                    }
                })
            }
            FluidModelKind::ExpandableLiquid => {
                FluidConfig::ExpandableLiquid(if preset == Some(FluidPreset::WaterExpandable) {
                    ExpandableLiquidConfig::Water
                } else {
                    ExpandableLiquidConfig::Constants {
                        rho0: number(params, "rho0", 998.0),
                        beta: number(params, "beta", 2.07e-4),
                        t0: number(params, "T0", 293.0),
                        mu: number(params, "mu", 1e-3),
                        cp: number(params, "cp", 4182.0),
                    }
                })
            }
            FluidModelKind::IdealGas => {
                FluidConfig::IdealGas(if preset == Some(FluidPreset::Air) {
                    IdealGasConfig::Air
                } else {
                    IdealGasConfig::Constants {
                        r: number(params, "R", 287.0),
                        gamma: number(params, "gamma", 1.4),
                        mu: number(params, "mu", 1.8e-5),
                        cp: number(params, "cp", 1005.0),
                    }
                })
            }
            FluidModelKind::RealFluid => {
                let real = RealFluidParams::read(params);
                FluidConfig::RealFluid {
                    fluid_name: real.name_for_model(),
                    backend: real.backend?,
                }
            }
            FluidModelKind::IncompCoolant => {
                let (name, concentration) = IncompParams::read(params).require()?;
                FluidConfig::IncompCoolant {
                    name: name.to_owned(),
                    concentration,
                }
            }
            FluidModelKind::ThermallyPerfectGas => {
                let tpg = TpgParams::read(params);
                FluidConfig::ThermallyPerfectGas {
                    fuel: tpg.fuel()?,
                    far: tpg.far()?,
                }
            }
            FluidModelKind::RealMixture => {
                let mix = RealMixtureParams::read(params);
                FluidConfig::RealMixture {
                    components: mix.components()?.to_vec(),
                    mixing_rule: mix.mixing_rule()?,
                }
            }
        })
    }

    /// Construct the fluid model.  Fails for a `fluidName` or `incompCoolant`
    /// name that the catalogue or library does not know.
    pub fn build(&self) -> FluidResult<Arc<dyn FluidModel>> {
        match self {
            FluidConfig::Incompressible(IncompressibleConfig::Water) => {
                Ok(Arc::new(IncompressibleLiquid::water()))
            }
            FluidConfig::Incompressible(IncompressibleConfig::Constants { rho, mu, cp }) => {
                Ok(Arc::new(IncompressibleLiquid::new(*rho, *mu, *cp)))
            }
            FluidConfig::ExpandableLiquid(ExpandableLiquidConfig::Water) => {
                Ok(Arc::new(ExpandableLiquid::water_expandable()))
            }
            FluidConfig::ExpandableLiquid(ExpandableLiquidConfig::Constants {
                rho0,
                beta,
                t0,
                mu,
                cp,
            }) => Ok(Arc::new(ExpandableLiquid::new(*rho0, *beta, *t0, *mu, *cp))),
            FluidConfig::IdealGas(IdealGasConfig::Air) => Ok(Arc::new(IdealGas::air())),
            FluidConfig::IdealGas(IdealGasConfig::Constants { r, gamma, mu, cp }) => {
                Ok(Arc::new(IdealGas::new(*r, *gamma, *mu, *cp)))
            }
            FluidConfig::RealFluid {
                fluid_name,
                backend,
            } => create_real_fluid(fluid_name, *backend),
            FluidConfig::IncompCoolant {
                name,
                concentration,
            } => Ok(Arc::new(IncompCoolant::new(name, *concentration)?)),
            FluidConfig::ThermallyPerfectGas { fuel, far } => Ok(Arc::new(
                ThermallyPerfectGas::combustion_products(*fuel, *far),
            )),
            FluidConfig::RealMixture { .. } => Err(FluidError::unsupported(
                "a realMixture is built from the named fluids of its network, not on its own",
            )),
        }
    }
}

impl TryFrom<&FluidSpec> for FluidConfig {
    type Error = FluidError;

    fn try_from(spec: &FluidSpec) -> FluidResult<Self> {
        FluidConfig::from_parts(spec.model, spec.preset, spec.params.as_ref())
    }
}

/// The single dispatch point from a real-fluid spec to its backend adapter.
/// A new backend adds its arm here (see `docs/dev/fluid-model-api.md` §4).
fn create_real_fluid(name: &str, backend: PropertyBackend) -> FluidResult<Arc<dyn FluidModel>> {
    match backend {
        PropertyBackend::Heos => Ok(Arc::new(RealFluid::new(name)?)),
        PropertyBackend::Tabular => Ok(Arc::new(TabularRealFluid::new(name)?)),
        PropertyBackend::Analytic | PropertyBackend::Incomp => {
            Err(unknown_backend(super::json_quote(backend.as_str())))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(
        model: FluidModelKind,
        preset: Option<FluidPreset>,
        params: &[(&str, FluidParamValue)],
    ) -> FluidSpec {
        FluidSpec {
            model,
            preset,
            params: (!params.is_empty()).then(|| {
                params
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.clone()))
                    .collect()
            }),
        }
    }

    fn text(s: &str) -> FluidParamValue {
        FluidParamValue::Text(s.to_string())
    }

    #[test]
    fn missing_numeric_params_take_the_typescript_defaults() {
        let parse = |model| FluidConfig::try_from(&spec(model, None, &[])).unwrap();
        assert_eq!(
            parse(FluidModelKind::Incompressible),
            FluidConfig::Incompressible(IncompressibleConfig::Constants {
                rho: 1000.0,
                mu: 1e-3,
                cp: 4182.0
            })
        );
        assert_eq!(
            parse(FluidModelKind::ExpandableLiquid),
            FluidConfig::ExpandableLiquid(ExpandableLiquidConfig::Constants {
                rho0: 998.0,
                beta: 2.07e-4,
                t0: 293.0,
                mu: 1e-3,
                cp: 4182.0
            })
        );
        assert_eq!(
            parse(FluidModelKind::IdealGas),
            FluidConfig::IdealGas(IdealGasConfig::Constants {
                r: 287.0,
                gamma: 1.4,
                mu: 1.8e-5,
                cp: 1005.0
            })
        );
    }

    #[test]
    fn a_string_where_a_number_is_expected_falls_back_to_the_default() {
        let s = spec(
            FluidModelKind::Incompressible,
            None,
            &[
                ("rho", text("heavy")),
                ("mu", FluidParamValue::Number(2e-3)),
            ],
        );
        assert_eq!(
            FluidConfig::try_from(&s).unwrap(),
            FluidConfig::Incompressible(IncompressibleConfig::Constants {
                rho: 1000.0,
                mu: 2e-3,
                cp: 4182.0
            })
        );
    }

    #[test]
    fn a_preset_replaces_the_constants_of_its_own_model_only() {
        let given = [("rho", FluidParamValue::Number(900.0))];
        assert_eq!(
            FluidConfig::try_from(&spec(
                FluidModelKind::Incompressible,
                Some(FluidPreset::Water),
                &given
            ))
            .unwrap(),
            FluidConfig::Incompressible(IncompressibleConfig::Water)
        );
        // `air` on an incompressible spec is ignored, as before.
        assert!(matches!(
            FluidConfig::try_from(&spec(
                FluidModelKind::Incompressible,
                Some(FluidPreset::Air),
                &given
            ))
            .unwrap(),
            FluidConfig::Incompressible(IncompressibleConfig::Constants { rho, .. }) if rho == 900.0
        ));
    }

    #[test]
    fn a_numeric_real_fluid_name_is_printed_like_javascript_and_a_missing_one_is_empty() {
        let numeric = spec(
            FluidModelKind::RealFluid,
            None,
            &[("fluidName", FluidParamValue::Number(7.0))],
        );
        assert_eq!(
            FluidConfig::try_from(&numeric).unwrap(),
            FluidConfig::RealFluid {
                fluid_name: "7".into(),
                backend: PropertyBackend::Tabular
            }
        );
        let missing = spec(FluidModelKind::RealFluid, None, &[]);
        assert!(matches!(
            FluidConfig::try_from(&missing).unwrap(),
            FluidConfig::RealFluid { fluid_name, .. } if fluid_name.is_empty()
        ));
    }

    #[test]
    fn an_unknown_backend_and_a_bad_incomp_spec_fail_the_parse_with_the_model_error() {
        let bad_backend = spec(
            FluidModelKind::RealFluid,
            None,
            &[("fluidName", text("Water")), ("backend", text("coolprop"))],
        );
        assert!(matches!(
            FluidConfig::try_from(&bad_backend),
            Err(FluidError::UnknownBackend { .. })
        ));
        let no_name = spec(FluidModelKind::IncompCoolant, None, &[]);
        assert!(matches!(
            FluidConfig::try_from(&no_name),
            Err(FluidError::Incomp(_))
        ));
        let text_x = spec(
            FluidModelKind::IncompCoolant,
            None,
            &[("fluidName", text("MEG")), ("concentration", text("0.3"))],
        );
        assert!(FluidConfig::try_from(&text_x).is_err());
    }

    #[test]
    fn the_lenient_readers_keep_the_raw_values_for_validation() {
        let s = spec(
            FluidModelKind::RealFluid,
            None,
            &[
                ("fluidName", FluidParamValue::Number(7.0)),
                ("transport", text("external")),
                ("backend", text("nope")),
            ],
        );
        let real = RealFluidParams::read(s.params.as_ref());
        assert_eq!(real.name_text(), None);
        assert_eq!(real.label().as_deref(), Some("7"));
        assert!(real.declares_external_transport());
        assert!(real.backend.is_err());
    }
}
