//! Decoder for `data/incomp.bin` (written by `tools/heos-incomp-pack.py`, see
//! `data/README.md`) and the immutable fluid records
//! (CoolProp `IncompressibleFluid` as filled by
//! `JSONIncompressibleLibrary::add_one`).

use super::poly::Mat;
use std::sync::OnceLock;

static BLOB: &[u8] = include_bytes!("../../data/incomp.bin");

/// Composition basis of a fluid (CoolProp `xid`).  The concentration of a
/// solution is a fraction in this basis; CoolProp never converts between
/// bases (`inputFromMass` & co. throw `NotImplementedError`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FractionBasis {
    /// Pure fluid (`"pure"`): no concentration.
    Pure,
    /// Mass fraction of the solute (`"mass"`).
    Mass,
    /// Volume fraction of the solute (`"volume"`).
    Volume,
}

impl FractionBasis {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            FractionBasis::Pure => "pure",
            FractionBasis::Mass => "mass",
            FractionBasis::Volume => "volume",
        }
    }
}

/// A property correlation (CoolProp `IncompressibleData`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Func {
    /// `notdefined` in the JSON: evaluating it is an error.
    NotSet,
    Polynomial(Mat),
    ExpPolynomial(Mat),
    /// `exp(c0 / (y + c1) − c2)`.
    Exponential([f64; 3]),
    /// `exp(ln(1/(y + c0) + 1/(y + c0)²) · c1 + c2)`.
    LogExponential([f64; 3]),
    /// Column vector `[offset, a0, a1, …]` (function of the first variable)
    /// or row vector (function of the second variable).
    PolyOffset(Mat),
}

impl Func {
    pub fn is_set(&self) -> bool {
        !matches!(self, Func::NotSet)
    }
}

/// One fluid of the library, with the derived coefficient matrices the
/// backend evaluates (formed once here instead of per call; see `poly.rs`).
#[derive(Debug)]
pub(crate) struct IncompData {
    pub name: String,
    pub description: String,
    pub reference: String,
    pub basis: FractionBasis,
    pub t_min: f64,
    pub t_max: f64,
    pub x_min: f64,
    pub x_max: f64,
    pub t_min_psat: f64,
    pub t_base: f64,
    pub x_base: f64,
    /// Density and specific heat are polynomials for every fluid; CoolProp
    /// cannot evaluate enthalpy or entropy otherwise (`drhodTatPx`,
    /// `dhdTatPxdT` throw for other types), so the decoder requires it.
    pub density: Mat,
    pub specific_heat: Mat,
    pub viscosity: Func,
    pub conductivity: Func,
    pub saturation_pressure: Func,
    pub t_freeze: Func,
    /// `deriveCoeffs(density, 0, 1, 0)`, evaluated with exponent −1.
    pub d_density: Mat,
    /// Exact `∂²ρ/∂T²` coefficients (port addition, see `Mat::second_derivative_t`).
    pub d2_density: Mat,
    /// `integrateCoeffs(specific_heat, 0, 1)`: `∫ c dT`.
    pub int_cp: Mat,
    /// `integrateCoeffs(specific_heat rows 1.., 0, 1)`: the polynomial part
    /// of `∫ c/T dT` when `Tbase = 0`.
    pub int_cp_over_t_rest: Mat,
}

impl IncompData {
    /// CoolProp `is_pure`: a density fit without a concentration dimension.
    pub fn is_pure(&self) -> bool {
        self.density.cols == 1
    }
}

/// All fluids, sorted by name.
pub(crate) fn fluids() -> &'static [IncompData] {
    static FLUIDS: OnceLock<Vec<IncompData>> = OnceLock::new();
    FLUIDS.get_or_init(|| {
        // The blob is generated and checked in with the crate; a decoding
        // failure is a build defect, not a user error.
        decode(BLOB).unwrap_or_else(|e| panic!("corrupt incomp.bin: {e}"))
    })
}

struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], String> {
        let end = self.pos.checked_add(n).filter(|&e| e <= self.b.len());
        let end = end.ok_or_else(|| format!("truncated at byte {}", self.pos))?;
        let s = &self.b[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, String> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn f64(&mut self) -> Result<f64, String> {
        let s = self.take(8)?;
        let mut a = [0u8; 8];
        a.copy_from_slice(s);
        Ok(f64::from_le_bytes(a))
    }
    fn varint(&mut self) -> Result<usize, String> {
        let mut out = 0usize;
        let mut shift = 0;
        loop {
            let b = self.u8()?;
            out |= ((b & 0x7f) as usize) << shift;
            if b & 0x80 == 0 {
                return Ok(out);
            }
            shift += 7;
            if shift > 28 {
                return Err("varint too long".into());
            }
        }
    }
    fn string(&mut self) -> Result<String, String> {
        let n = self.varint()?;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|e| e.to_string())
    }
    fn mat(&mut self) -> Result<Mat, String> {
        let r = self.u8()? as usize;
        let c = self.u8()? as usize;
        let v = (0..r * c)
            .map(|_| self.f64())
            .collect::<Result<Vec<_>, _>>()?;
        if r == 0 || c == 0 {
            return Err("empty coefficient matrix".into());
        }
        Ok(Mat::new(r, c, v))
    }
    fn func(&mut self) -> Result<Func, String> {
        let kind = self.u8()?;
        if kind == 0 {
            return Ok(Func::NotSet);
        }
        let m = self.mat()?;
        let three = |m: &Mat| -> Result<[f64; 3], String> {
            // CoolProp (strict mode) requires a 3×1 coefficient vector.
            if m.rows == 3 && m.cols == 1 {
                Ok([m.v[0], m.v[1], m.v[2]])
            } else {
                Err(format!(
                    "exponential needs 3x1 coefficients, not {}x{}",
                    m.rows, m.cols
                ))
            }
        };
        Ok(match kind {
            1 => Func::Polynomial(m),
            2 => Func::ExpPolynomial(m),
            3 => Func::Exponential(three(&m)?),
            4 => Func::LogExponential(three(&m)?),
            5 => {
                // `basePolyOffset` accepts a row or a column vector with an
                // offset and at least one coefficient.
                if !((m.rows == 1 && m.cols > 1) || (m.rows > 1 && m.cols == 1)) {
                    return Err(format!(
                        "polyoffset needs a vector of coefficients, not {}x{}",
                        m.rows, m.cols
                    ));
                }
                Func::PolyOffset(m)
            }
            k => return Err(format!("unknown function kind {k}")),
        })
    }
}

fn decode(b: &[u8]) -> Result<Vec<IncompData>, String> {
    if b.len() < 8 || &b[..8] != b"OFINCP01" {
        return Err("bad magic".into());
    }
    let mut r = Reader { b, pos: 8 };
    let n = r.u32()? as usize;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let name = r.string()?;
        let description = r.string()?;
        let reference = r.string()?;
        let basis = match r.u8()? {
            0 => FractionBasis::Pure,
            1 => FractionBasis::Mass,
            2 => FractionBasis::Volume,
            k => return Err(format!("{name}: unknown basis {k}")),
        };
        let mut s = [0.0; 7];
        for v in &mut s {
            *v = r.f64()?;
        }
        // CoolProp's `checkT`/`checkX` reject unset limits at run time; here
        // they are data errors.
        if !(s[0] > 0.0 && s[1] > 0.0) {
            return Err(format!("{name}: Tmin and Tmax must be positive"));
        }
        if !((0.0..=1.0).contains(&s[2]) && (0.0..=1.0).contains(&s[3])) {
            return Err(format!("{name}: xmin and xmax must lie in [0, 1]"));
        }
        let poly = |f: Func, what: &str| match f {
            Func::Polynomial(m) => Ok(m),
            _ => Err(format!("{name}: {what} must be a polynomial")),
        };
        let density = poly(r.func()?, "density")?;
        let specific_heat = poly(r.func()?, "specific heat")?;
        let viscosity = r.func()?;
        let conductivity = r.func()?;
        let saturation_pressure = r.func()?;
        let t_freeze = r.func()?;
        out.push(IncompData {
            d_density: density.derive_t(),
            d2_density: density.second_derivative_t(),
            int_cp: specific_heat.integrate_t(),
            int_cp_over_t_rest: specific_heat.rows_from(1).integrate_t(),
            name,
            description,
            reference,
            basis,
            t_min: s[0],
            t_max: s[1],
            x_min: s[2],
            x_max: s[3],
            t_min_psat: s[4],
            t_base: s[5],
            x_base: s[6],
            density,
            specific_heat,
            viscosity,
            conductivity,
            saturation_pressure,
            t_freeze,
        });
    }
    if r.pos != b.len() {
        return Err(format!("{} trailing bytes", b.len() - r.pos));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blob_decodes_all_fluids() {
        let f = fluids();
        assert_eq!(f.len(), 126);
        assert!(f.windows(2).all(|w| w[0].name < w[1].name));
        let pure = f.iter().filter(|d| d.is_pure()).count();
        assert_eq!(pure, 74);
        for d in f {
            assert_eq!(d.is_pure(), d.basis == FractionBasis::Pure, "{}", d.name);
            assert!(d.t_min > 0.0 && d.t_max > d.t_min, "{}", d.name);
        }
    }
}
