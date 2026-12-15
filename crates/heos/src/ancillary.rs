//! Saturation ancillary equations, surface tension and melting lines
//! (CoolProp `Ancillaries.h` / `Ancillaries.cpp`).

use crate::data::Node;
use crate::error::{HeosError, Result, value_err};
use crate::math::DetMath;
use crate::numerics::{DBL_EPSILON, Fn1, HUGE, brent, extrapolating_secant, is_in_closed_range};

#[derive(Debug, Clone)]
enum AncKind {
    NotSet,
    NotExponential {
        n: Vec<f64>,
        t: Vec<f64>,
        reducing_value: f64,
        t_r: f64,
    },
    Exponential {
        n: Vec<f64>,
        t: Vec<f64>,
        reducing_value: f64,
        t_r: f64,
        using_tau_r: bool,
    },
    Rational {
        num: Vec<f64>,
        den: Vec<f64>,
        max_abs_error: f64,
    },
}

/// `SaturationAncillaryFunction`.
#[derive(Debug, Clone)]
pub(crate) struct SaturationAncillary {
    kind: AncKind,
    pub tmin: f64,
    pub tmax: f64,
}

impl Default for SaturationAncillary {
    fn default() -> Self {
        SaturationAncillary {
            kind: AncKind::NotSet,
            tmin: HUGE,
            tmax: HUGE,
        }
    }
}

/// Eigen's `poly_eval` (stabilized Horner for |x| > 1).
fn poly_eval(poly: &[f64], x: f64) -> f64 {
    if x * x <= 1.0 {
        let mut val = poly[poly.len() - 1];
        for i in (0..poly.len() - 1).rev() {
            val = val * x + poly[i];
        }
        val
    } else {
        let mut val = poly[0];
        let inv_x = 1.0 / x;
        for &p in &poly[1..] {
            val = val * inv_x + p;
        }
        x.dpowf((poly.len() - 1) as f64) * val
    }
}

impl SaturationAncillary {
    pub fn parse(c: Node<'_>) -> Result<Self> {
        let ty = c.str("type")?;
        if ty == "rational_polynomial" {
            let (tmin, tmax) = match (c.f64("Tmin"), c.f64("Tmax")) {
                (Ok(a), Ok(b)) => (a, b),
                _ => (HUGE, HUGE),
            };
            return Ok(SaturationAncillary {
                kind: AncKind::Rational {
                    num: c.vec("A")?,
                    den: c.vec("B")?,
                    max_abs_error: c.f64("max_abs_error")?,
                },
                tmin,
                tmax,
            });
        }
        let n = c.vec("n")?;
        let t = c.vec("t")?;
        let tmin = c.f64("Tmin")?;
        let tmax = c.f64("Tmax")?;
        let reducing_value = c.f64("reducing_value")?;
        let using_tau_r = c.bool("using_tau_r")?;
        let t_r = c.f64("T_r")?;
        let kind = if ty == "rhoLnoexp" {
            AncKind::NotExponential {
                n,
                t,
                reducing_value,
                t_r,
            }
        } else {
            AncKind::Exponential {
                n,
                t,
                reducing_value,
                t_r,
                using_tau_r,
            }
        };
        Ok(SaturationAncillary { kind, tmin, tmax })
    }

    pub fn enabled(&self) -> bool {
        !matches!(self.kind, AncKind::NotSet)
    }

    /// Maximum absolute error of a rational-polynomial fit.
    pub fn max_abs_error(&self) -> f64 {
        match &self.kind {
            AncKind::Rational { max_abs_error, .. } => *max_abs_error,
            _ => HUGE,
        }
    }

    pub fn evaluate(&self, t: f64) -> Result<f64> {
        match &self.kind {
            AncKind::NotSet => Err(value_err!("type not set")),
            AncKind::Rational { num, den, .. } => Ok(poly_eval(num, t) / poly_eval(den, t)),
            AncKind::NotExponential {
                n,
                t: tt,
                reducing_value,
                t_r,
            } => {
                let theta = 1.0 - t / t_r;
                let mut summer = 0.0;
                for i in 0..n.len() {
                    summer += n[i] * theta.dpowf(tt[i]);
                }
                Ok(reducing_value * (1.0 + summer))
            }
            AncKind::Exponential {
                n,
                t: tt,
                reducing_value,
                t_r,
                using_tau_r,
            } => {
                let theta = 1.0 - t / t_r;
                let mut summer = 0.0;
                for i in 0..n.len() {
                    summer += n[i] * theta.dpowf(tt[i]);
                }
                let tau_r_value = if *using_tau_r { t_r / t } else { 1.0 };
                Ok(reducing_value * (tau_r_value * summer).dexp())
            }
        }
    }

    /// Temperature for a given output value (`invert` with default bounds).
    pub fn invert(&self, value: f64) -> Result<f64> {
        let min_bound = self.tmin - 0.01;
        let max_bound = self.tmax;
        let mut resid = Fn1(|t: f64| Ok(self.evaluate(t)? - value));
        match brent(&mut resid, min_bound, max_bound, DBL_EPSILON, 1e-10, 100) {
            Ok(t) => Ok(t),
            Err(_) => extrapolating_secant(&mut resid, max_bound, -0.01, 1e-12, 100),
        }
    }
}

/// Surface tension σ = Σ aᵢ (1 − T/T̃c)^nᵢ [N/m].
#[derive(Debug, Clone, Default)]
pub(crate) struct SurfaceTension {
    a: Vec<f64>,
    n: Vec<f64>,
    tc: f64,
}

impl SurfaceTension {
    pub fn parse(c: Node<'_>) -> Result<Self> {
        Ok(SurfaceTension {
            a: c.vec("a")?,
            n: c.vec("n")?,
            tc: c.f64("Tc")?,
        })
    }
    pub fn evaluate(&self, t: f64) -> Result<f64> {
        if self.a.is_empty() {
            return Err(HeosError::NoModel(
                "surface tension curve not provided".into(),
            ));
        }
        if t > self.tc {
            return Err(value_err!("Must be saturated state : T <= Tc"));
        }
        let theta = 1.0 - t / self.tc;
        let mut s = 0.0;
        for i in 0..self.n.len() {
            s += self.a[i] * theta.dpowf(self.n[i]);
        }
        Ok(s)
    }
}

#[derive(Debug, Clone)]
struct Segment {
    a: Vec<f64>, // Simon: [a, c]
    t: Vec<f64>,
    t0: f64,
    p0: f64,
    tmin: f64,
    tmax: f64,
    pmin: f64,
    pmax: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum MeltKind {
    Simon,
    PolyTr,
    PolyTheta,
}

impl Segment {
    fn eval(&self, kind: MeltKind, t: f64) -> f64 {
        match kind {
            MeltKind::Simon => self.p0 + self.a[0] * ((t / self.t0).dpowf(self.a[1]) - 1.0),
            MeltKind::PolyTr => {
                let mut s = 0.0;
                for i in 0..self.a.len() {
                    s += self.a[i] * ((t / self.t0).dpowf(self.t[i]) - 1.0);
                }
                self.p0 * (1.0 + s)
            }
            MeltKind::PolyTheta => {
                let mut s = 0.0;
                for i in 0..self.a.len() {
                    s += self.a[i] * (t / self.t0 - 1.0).dpowf(self.t[i]);
                }
                self.p0 * (1.0 + s)
            }
        }
    }
}

/// Melting line (`MeltingLineVariables`).
#[derive(Debug, Clone)]
pub struct MeltingLine {
    kind: MeltKind,
    parts: Vec<Segment>,
    /// Minimum temperature of the curve \[K\].
    pub tmin: f64,
    /// Maximum temperature of the curve \[K\].
    pub tmax: f64,
    /// Minimum pressure of the curve \[Pa\].
    pub pmin: f64,
    /// Maximum pressure of the curve \[Pa\].
    pub pmax: f64,
}

impl MeltingLine {
    pub(crate) fn parse(c: Node<'_>) -> Result<Self> {
        let ty = c.str("type")?;
        let kind = match ty {
            "Simon" => MeltKind::Simon,
            "polynomial_in_Tr" => MeltKind::PolyTr,
            "polynomial_in_Theta" => MeltKind::PolyTheta,
            _ => {
                return Err(HeosError::Data(format!(
                    "melting line type [{ty}] is not understood"
                )));
            }
        };
        let mut parts = Vec::new();
        for p in c.at("parts")?.items() {
            let (a, t) = if kind == MeltKind::Simon {
                (vec![p.f64("a")?, p.f64("c")?], vec![])
            } else {
                (p.vec("a")?, p.vec("t")?)
            };
            parts.push(Segment {
                a,
                t,
                t0: p.f64("T_0")?,
                p0: p.f64("p_0")?,
                tmin: p.f64("T_min")?,
                tmax: p.f64("T_max")?,
                pmin: 0.0,
                pmax: 0.0,
            });
        }
        for part in &mut parts {
            part.pmin = part.eval(kind, part.tmin);
            part.pmax = part.eval(kind, part.tmax);
        }
        let first = &parts[0];
        let last = &parts[parts.len() - 1];
        Ok(MeltingLine {
            kind,
            tmin: first.tmin,
            pmin: first.pmin,
            tmax: last.tmax,
            pmax: last.pmax,
            parts,
        })
    }

    /// Pressures where `T(p)` has a slope discontinuity: the ends of every
    /// segment of the curve \[Pa\].
    pub(crate) fn breakpoints(&self) -> Vec<f64> {
        let mut v: Vec<f64> = self.parts.iter().flat_map(|p| [p.pmin, p.pmax]).collect();
        v.sort_by(f64::total_cmp);
        v.dedup();
        v
    }

    /// Melting pressure at temperature `t` \[Pa\].
    pub fn p_of_t(&self, t: f64) -> Result<f64> {
        for part in &self.parts {
            if is_in_closed_range(part.tmin, part.tmax, t) {
                return Ok(part.eval(self.kind, t));
            }
        }
        Err(value_err!(
            "unable to calculate melting line (p,T) for {} curve",
            match self.kind {
                MeltKind::Simon => "Simon",
                MeltKind::PolyTr => "polynomial_in_Tr",
                MeltKind::PolyTheta => "polynomial_in_Theta",
            }
        ))
    }

    /// Melting temperature at pressure `p` \[K\].
    pub fn t_of_p(&self, p: f64) -> Result<f64> {
        match self.kind {
            MeltKind::Simon => {
                for part in &self.parts {
                    let t = ((p - part.p0) / part.a[0] + 1.0).dpowf(1.0 / part.a[1]) * part.t0;
                    if t >= part.t0 && t <= part.tmax {
                        return Ok(t);
                    }
                }
                Err(value_err!(
                    "unable to calculate melting line T(p) for Simon curve for p={p}; bounds are {},{} Pa",
                    self.pmin,
                    self.pmax
                ))
            }
            _ => {
                for part in &self.parts {
                    if is_in_closed_range(part.pmin, part.pmax, p) {
                        let mut r = Fn1(|t: f64| Ok(p - part.eval(self.kind, t)));
                        return brent(&mut r, part.tmin, part.tmax, DBL_EPSILON, 1e-12, 100);
                    }
                }
                Err(value_err!(
                    "unable to calculate melting line T(p) for polynomial_in_Theta curve for p={p}; bounds are {},{} Pa",
                    self.pmin,
                    self.pmax
                ))
            }
        }
    }
}
