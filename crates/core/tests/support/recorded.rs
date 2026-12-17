//! A test-only [`FluidModel`] replaying property calls recorded from the
//! TypeScript `RealFluid` (CoolProp) by `golden/gen_correlation_cases.ts` into
//! `golden/correlation_cases.json`.
//!
//! The correlation layer is deterministic in the property values it consumes,
//! so replaying the recorded calls lets the Rust layer be verified against the
//! TypeScript results before the Rust real-fluid adapter exists.  Lookup is by
//! method + exact argument bits; for arguments that are recomputed inside the
//! layer (e.g. the vapor-temperature clamp of the Darr–Hartwig wrapper) a
//! unique-enough neighbour within 1e-9 relative is accepted (the recorded
//! properties vary smoothly, so the perturbation of the output is far below
//! every test tolerance).  A call with no recorded entry returns
//! `FluidError::Property` (or panics for the infallible clamp) — never an
//! invented value.

use std::any::Any;
use std::collections::HashMap;
use std::sync::OnceLock;

use openflume_core::fluids::{
    FluidCapabilities, FluidError, FluidLimits, FluidMetadata, FluidModel, FluidPhase, FluidResult,
    PHState, PTState, PropertyBackend, REAL_FLUID_CAPABILITIES, SatProperty, SatProps,
    TransportProps,
};
use serde_json::Value;

pub const GOLDEN_PATH: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/golden/correlation_cases.json"
);

/// Parse a JSON number, accepting the golden encoding of non-finite values.
pub fn num(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap(),
        Value::String(s) => match s.as_str() {
            "NaN" => f64::NAN,
            "Infinity" => f64::INFINITY,
            "-Infinity" => f64::NEG_INFINITY,
            "-0" => -0.0,
            other => panic!("not a number: {other}"),
        },
        other => panic!("not a number: {other}"),
    }
}

pub fn nums(v: &Value) -> Vec<f64> {
    v.as_array().unwrap().iter().map(num).collect()
}

fn opt_num(v: &Value) -> Option<f64> {
    if v.is_null() { None } else { Some(num(v)) }
}

pub struct Golden {
    pub root: Value,
}

impl Golden {
    pub fn get() -> &'static Golden {
        static G: OnceLock<Golden> = OnceLock::new();
        G.get_or_init(|| Golden {
            root: serde_json::from_str(&std::fs::read_to_string(GOLDEN_PATH).unwrap()).unwrap(),
        })
    }

    /// `cases.<name>` of the golden file.
    pub fn case(name: &str) -> &'static Value {
        let g = Self::get();
        g.root["cases"]
            .get(name)
            .unwrap_or_else(|| panic!("no golden case {name}"))
    }

    /// A fresh replay fluid for `fluids.<key>` (`water`, `nitrogen`, `paraH2`, `r21`).
    pub fn fluid(key: &str) -> RecordedFluid {
        RecordedFluid::from_json(
            Self::get().root["fluids"]
                .get(key)
                .unwrap_or_else(|| panic!("no golden fluid {key}")),
        )
    }
}

#[derive(Debug)]
struct Call {
    m: String,
    a: Vec<f64>,
    r: Option<Value>,
    e: Option<String>,
}

#[derive(Debug)]
pub struct RecordedFluid {
    name: String,
    tc: f64,
    pc: f64,
    limits: FluidLimits,
    calls: Vec<Call>,
    exact: HashMap<String, usize>,
}

fn key(m: &str, a: &[f64]) -> String {
    let bits: Vec<String> = a.iter().map(|x| format!("{:016x}", x.to_bits())).collect();
    format!("{m}|{}", bits.join(","))
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1e-300)
}

impl RecordedFluid {
    fn from_json(v: &Value) -> Self {
        let l = &v["limits"];
        let limits = FluidLimits {
            pmin: num(&l["pmin"]),
            pmax: num(&l["pmax"]),
            hmin: num(&l["hmin"]),
            hmax: num(&l["hmax"]),
            tmin: num(&l["tmin"]),
            tmax: num(&l["tmax"]),
        };
        let calls: Vec<Call> = v["calls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| Call {
                m: c["m"].as_str().unwrap().to_string(),
                a: nums(&c["a"]),
                r: c.get("r").cloned(),
                e: c.get("e").map(|e| e.as_str().unwrap().to_string()),
            })
            .collect();
        let exact = calls
            .iter()
            .enumerate()
            .map(|(i, c)| (key(&c.m, &c.a), i))
            .collect();
        RecordedFluid {
            name: v["name"].as_str().unwrap().to_string(),
            tc: num(&v["criticalTemperature"]),
            pc: num(&v["criticalPressure"]),
            limits,
            calls,
            exact,
        }
    }

    fn find(&self, m: &str, a: &[f64]) -> Option<&Call> {
        if let Some(&i) = self.exact.get(&key(m, a)) {
            return Some(&self.calls[i]);
        }
        self.calls.iter().find(|c| {
            c.m == m && c.a.len() == a.len() && c.a.iter().zip(a).all(|(x, y)| close(*x, *y))
        })
    }

    fn result(&self, m: &str, a: &[f64]) -> FluidResult<&Value> {
        match self.find(m, a) {
            None => Err(FluidError::property(format!(
                "recorded fluid {}: no recorded {m}({a:?})",
                self.name
            ))),
            Some(Call { e: Some(e), .. }) => Err(FluidError::property(e.clone())),
            Some(Call { r: Some(r), .. }) => Ok(r),
            Some(_) => Err(FluidError::property("recorded call has no result")),
        }
    }

    fn scalar(&self, m: &str, a: &[f64]) -> FluidResult<f64> {
        self.result(m, a).map(num)
    }

    /// Whether a call was recorded (for tests that assert coverage).
    pub fn has(&self, m: &str, a: &[f64]) -> bool {
        self.find(m, a).is_some()
    }
}

fn unsupported<T>(what: &str) -> FluidResult<T> {
    Err(FluidError::unsupported(format!(
        "recorded fluid does not record {what}"
    )))
}

impl RecordedFluid {
    /// One member of the `(P, T)` state from its own recorded scalar call
    /// (the TypeScript records `density`, `viscosity`, … separately); `None`
    /// when that member was never recorded at this point.
    fn pt_member(&self, m: &str, p: f64, t: f64) -> FluidResult<Option<f64>> {
        match self.find(m, &[p, t]) {
            None => Ok(None),
            Some(_) => self.scalar(m, &[p, t]).map(Some),
        }
    }
}

impl FluidModel for RecordedFluid {
    fn metadata(&self) -> FluidMetadata<'_> {
        FluidMetadata {
            name: Some(&self.name),
            backend: PropertyBackend::Heos,
            critical_pressure: self.pc,
            critical_temperature: self.tc,
            ideal_gas: None,
        }
    }
    /// No analytic partials are recorded.
    fn capabilities(&self) -> FluidCapabilities {
        FluidCapabilities {
            derivatives_ph: false,
            ..REAL_FLUID_CAPABILITIES
        }
    }
    fn limits(&self) -> Option<FluidLimits> {
        Some(self.limits)
    }
    fn clamp_to_valid_ph(&self, p: f64, h: f64) -> (f64, f64) {
        match self.find("clampPH", &[p, h]) {
            Some(Call { r: Some(r), .. }) => (num(&r[0]), num(&r[1])),
            _ => panic!(
                "recorded fluid {}: no recorded clampToValidPH({p}, {h}) — extend the generator",
                self.name
            ),
        }
    }
    /// The `(P, T)` state assembled from the separately recorded scalar
    /// calls.  A recorded error is returned as such (the TypeScript scalars
    /// share one `getProps` bundle, so they fail together); members never
    /// recorded at this point (and `u`, `cv`, which are not recorded) are
    /// NaN; a point with no recorded member at all is an error.
    fn state_pt(&self, p: f64, t: f64) -> FluidResult<PTState> {
        let rho = self.pt_member("density", p, t)?;
        let mu = self.pt_member("viscosity", p, t)?;
        let cp = self.pt_member("cp", p, t)?;
        let h = self.pt_member("enthalpyPT", p, t)?;
        if rho.is_none() && mu.is_none() && cp.is_none() && h.is_none() {
            return Err(FluidError::property(format!(
                "recorded fluid {}: no recorded (P,T) property at {:?}",
                self.name,
                [p, t]
            )));
        }
        Ok(PTState {
            rho: rho.unwrap_or(f64::NAN),
            h: h.unwrap_or(f64::NAN),
            u: f64::NAN,
            cp: cp.unwrap_or(f64::NAN),
            cv: f64::NAN,
            mu: mu.unwrap_or(f64::NAN),
        })
    }
    fn transport_pt(&self, p: f64, t: f64) -> FluidResult<TransportProps> {
        let r = self.result("transportPropsPT", &[p, t])?;
        Ok(TransportProps {
            rho: num(&r["rho"]),
            mu: num(&r["mu"]),
            cp: num(&r["cp"]),
            k: num(&r["k"]),
        })
    }
    fn temperature_from_enthalpy(&self, _p: f64, _h: f64) -> FluidResult<f64> {
        unsupported("temperature_from_enthalpy")
    }
    fn temperature_from_internal_energy(&self, _p: f64, _u: f64) -> FluidResult<f64> {
        unsupported("temperature_from_internal_energy")
    }
    fn saturation(&self, p: f64) -> FluidResult<SatProps> {
        let r = self.result("saturationProperties", &[p])?;
        let g = |k: &str| num(&r[k]);
        Ok(SatProps {
            tsat: g("Tsat"),
            hf: g("hf"),
            hg: g("hg"),
            rhof: g("rhof"),
            rhog: g("rhog"),
            muf: g("muf"),
            mug: g("mug"),
            uf: g("uf"),
            ug: g("ug"),
            cpf: g("cpf"),
            cpg: g("cpg"),
            kf: g("kf"),
            kg: g("kg"),
        })
    }
    /// `saturationTemperature` is recorded on its own; the other scalars
    /// were never recorded.
    fn saturation_property(&self, p: f64, prop: SatProperty) -> FluidResult<f64> {
        match prop {
            SatProperty::Tsat => self.scalar("saturationTemperature", &[p]),
            other => unsupported(&format!("{other:?}")),
        }
    }
    fn saturation_pressure(&self, _t: f64) -> FluidResult<f64> {
        unsupported("saturation_pressure")
    }
    fn surface_tension(&self, p: f64) -> FluidResult<f64> {
        self.scalar("surfaceTension", &[p])
    }
    fn state_ph(&self, p: f64, h: f64) -> FluidResult<PHState> {
        let r = self.result("statePH", &[p, h])?;
        let phase = match r["phase"].as_str().unwrap() {
            "liquid" => FluidPhase::Liquid,
            "twoPhase" => FluidPhase::TwoPhase,
            "vapor" => FluidPhase::Vapor,
            "supercritical" => FluidPhase::Supercritical,
            other => panic!("unknown phase {other}"),
        };
        Ok(PHState {
            t: num(&r["T"]),
            rho: num(&r["rho"]),
            quality: r.get("quality").and_then(opt_num),
            mu: num(&r["mu"]),
            k: r.get("k").and_then(opt_num),
            cp: r.get("cp").and_then(opt_num),
            phase,
        })
    }
    fn enthalpy_pq(&self, _p: f64, _q: f64) -> FluidResult<f64> {
        unsupported("enthalpy_pq")
    }
    fn internal_energy_ph(&self, _p: f64, _h: f64) -> FluidResult<f64> {
        unsupported("internal_energy_ph")
    }
    fn enthalpy_from_internal_energy(&self, _p: f64, _u: f64) -> FluidResult<f64> {
        unsupported("enthalpy_from_internal_energy")
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}
