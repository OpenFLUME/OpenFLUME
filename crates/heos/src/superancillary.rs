//! Superancillary equations (Bell & Deiters, J. Phys. Chem. Ref. Data 53,
//! 013102, 2024): piecewise Chebyshev expansions of ρ'(T), ρ''(T) and p(T)
//! that reproduce the EOS phase equilibrium to near machine precision.
//! CoolProp uses them for every pure-fluid saturation calculation; this is a
//! port of `superancillary.h` restricted to the parts CoolProp's HEOS backend
//! calls (eval_sat, get_T_from_p and the critical/limit getters).
//!
//! Deviation: CoolProp locates the monotonic intervals of p(T) by eigenvalue
//! root finding of the derivative expansions.  p(T) is monotonic on the whole
//! saturation curve, so the inverse here treats the full range as a single
//! monotonic interval; any (spurious) extrema CoolProp might find would only
//! split the same expansions at interior points without changing the root.

use crate::data::Node;
use crate::error::{HeosError, Result};
use crate::math::DetMath;
use crate::numerics::{DBL_EPSILON, eps_tolerance, toms748};
use std::sync::OnceLock;

#[derive(Debug, Clone)]
pub(crate) struct ChebExp {
    xmin: f64,
    xmax: f64,
    coef: Vec<f64>,
}

impl ChebExp {
    #[inline]
    fn eval(&self, x: f64) -> f64 {
        let xs = (2.0 * x - (self.xmax + self.xmin)) / (self.xmax - self.xmin);
        let norder = self.coef.len() - 1;
        let mut u_kp1 = self.coef[norder];
        let mut u_kp2 = 0.0;
        let mut k = norder as isize - 1;
        while k > 0 {
            let u_k = 2.0 * xs * u_kp1 - u_kp2 + self.coef[k as usize];
            u_kp2 = u_kp1;
            u_kp1 = u_k;
            k -= 1;
        }
        self.coef[0] + xs * u_kp1 - u_kp2
    }

    /// `solve_for_x_count`: root of eval(x) = y on [a, b] with TOMS 748.
    fn solve_for_x(
        &self,
        y: f64,
        a: f64,
        b: f64,
        bits: u32,
        max_iter: u64,
        boundsytol: f64,
    ) -> Result<f64> {
        let mut f = |x: f64| Ok(self.eval(x) - y);
        let fa = f(a)?;
        if fa.abs() < boundsytol {
            return Ok(a);
        }
        let fb = f(b)?;
        if fb.abs() < boundsytol {
            return Ok(b);
        }
        let (l, r) = toms748(&mut f, a, b, fa, fb, eps_tolerance(bits), max_iter)?;
        Ok((r + l) / 2.0)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Approx1D {
    exps: Vec<ChebExp>,
}

impl Approx1D {
    fn xmin(&self) -> f64 {
        self.exps[0].xmin
    }
    fn xmax(&self) -> f64 {
        self.exps[self.exps.len() - 1].xmax
    }

    #[inline]
    fn get_index(&self, x: f64) -> usize {
        let mut il: i64 = 0;
        let mut ir: i64 = self.exps.len() as i64 - 1;
        while ir - il > 1 {
            let im = (il & ir) + ((il ^ ir) >> 1);
            if x >= self.exps[im as usize].xmin {
                il = im;
            } else {
                ir = im;
            }
        }
        if x < self.exps[il as usize].xmax {
            il as usize
        } else {
            ir as usize
        }
    }

    #[inline]
    pub fn eval(&self, x: f64) -> f64 {
        self.exps[self.get_index(x)].eval(x)
    }

    /// `get_x_for_y` for a monotonic approximation (one interval).
    fn get_x_for_y(&self, y: f64, bits: u32, max_iter: u64, boundsftol: f64) -> Result<Vec<f64>> {
        let mut solns = Vec::new();
        let sorted = |a: f64, b: f64| if a > b { (b, a) } else { (a, b) };
        let (ymin, ymax) = sorted(self.eval(self.xmin()), self.eval(self.xmax()));
        if !(y >= ymin && y <= ymax) {
            return Ok(solns);
        }
        for e in &self.exps {
            let (emin, emax) = sorted(e.eval(e.xmin), e.eval(e.xmax));
            if y >= emin && y <= emax {
                solns.push(e.solve_for_x(y, e.xmin, e.xmax, bits, max_iter, boundsftol)?);
            }
        }
        Ok(solns)
    }

    fn parse(arr: Node<'_>) -> Result<Self> {
        let mut exps = Vec::new();
        for b in arr.items() {
            exps.push(ChebExp {
                xmin: b.f64("xmin")?,
                xmax: b.f64("xmax")?,
                coef: b.vec("coef")?,
            });
        }
        if exps.is_empty() {
            return Err(HeosError::Data("empty superancillary expansion".into()));
        }
        Ok(Approx1D { exps })
    }
}

/// The superancillary of one pure fluid.
#[derive(Debug)]
pub(crate) struct SuperAncillary {
    rho_l: Approx1D,
    rho_v: Approx1D,
    p: Approx1D,
    invlnp: OnceLock<std::result::Result<Approx1D, HeosError>>,
    pub tcrit_num: f64,
    pub rhocrit_num: f64,
    pub pmax: f64,
}

impl SuperAncillary {
    pub fn parse(c: Node<'_>) -> Result<Self> {
        let rho_l = Approx1D::parse(c.at("jexpansions_rhoL")?)?;
        let rho_v = Approx1D::parse(c.at("jexpansions_rhoV")?)?;
        let p = Approx1D::parse(c.at("jexpansions_p")?)?;
        let meta = c.at("meta")?;
        let pmax = p.eval(p.xmax());
        Ok(SuperAncillary {
            tcrit_num: meta.f64("Tcrittrue / K")?,
            rhocrit_num: meta.f64("rhocrittrue / mol/m^3")?,
            pmax,
            rho_l,
            rho_v,
            p,
            invlnp: OnceLock::new(),
        })
    }

    /// Saturated liquid (Q=0) or vapor (Q=1) molar density at T.
    #[inline]
    pub fn rho(&self, t: f64, q: u8) -> f64 {
        if q == 0 {
            self.rho_l.eval(t)
        } else {
            self.rho_v.eval(t)
        }
    }

    /// Saturation pressure at T.
    #[inline]
    pub fn p(&self, t: f64) -> f64 {
        self.p.eval(t)
    }

    /// Saturation temperature at p (`get_T_from_p`), via the lazily built
    /// inverse expansion T(ln p).
    pub fn t_from_p(&self, p: f64) -> Result<f64> {
        let inv = self.invlnp.get_or_init(|| self.make_invlnp());
        match inv {
            Ok(a) => Ok(a.eval(p.dln())),
            Err(e) => Err(e.clone()),
        }
    }

    fn make_invlnp(&self) -> Result<Approx1D> {
        let pmin = self.p.eval(self.p.xmin());
        let pmax = self.p.eval(self.p.xmax());
        let ndegree = self.p.exps[0].coef.len() - 1;
        let eps = DBL_EPSILON;
        let func = |i: usize, npts: usize, lnp: f64| -> Result<f64> {
            let p = lnp.dexp();
            let solns = self.p.get_x_for_y(p, 64, 100, 1e-8)?;
            if solns.len() != 1 {
                if (i == 0 || i == npts - 1)
                    && (p > pmin * (1.0 - eps * 1000.0) && p < pmin * (1.0 + eps * 1000.0))
                {
                    return Ok(self.p.xmin());
                }
                if (i == 0 || i == npts - 1)
                    && (p > pmax * (1.0 - eps * 1000.0) && p < pmax * (1.0 + eps * 1000.0))
                {
                    return Ok(self.p.xmax());
                }
                if solns.len() > 1 {
                    // Coincides with a boundary between two expansions; both
                    // roots agree to the solver tolerance.
                    return Ok(solns[0]);
                }
                return Err(HeosError::Value(format!(
                    "Must have one solution for T(p), got {} for {p} Pa; limits are [{pmin} Pa , {pmax} Pa]; i is {i}",
                    solns.len()
                )));
            }
            Ok(solns[0])
        };
        let exps = dyadic_splitting(ndegree, &func, pmin.dln(), pmax.dln(), 3, 1e-12, 26)?;
        Ok(Approx1D { exps })
    }
}

fn get_l_matrix(n: usize) -> Vec<Vec<f64>> {
    let mut l = vec![vec![0.0; n + 1]; n + 1];
    let pi = std::f64::consts::PI;
    for j in 0..=n {
        for k in j..=n {
            let p_j = if j == 0 || j == n { 2.0 } else { 1.0 };
            let p_k = if k == 0 || k == n { 2.0 } else { 1.0 };
            let c = ((j as f64) * pi * (k as f64) / (n as f64)).dcos();
            l[j][k] = 2.0 / (p_j * p_k * n as f64) * c;
            l[k][j] = l[j][k];
        }
    }
    l
}

fn m_element_norm(c: &[f64], m: usize) -> f64 {
    let norm = |s: &[f64]| s.iter().map(|x| x * x).sum::<f64>().sqrt();
    norm(&c[c.len() - m..]) / norm(&c[..m])
}

fn dyadic_splitting(
    n: usize,
    func: &dyn Fn(usize, usize, f64) -> Result<f64>,
    xmin: f64,
    xmax: f64,
    m: usize,
    tol: f64,
    max_refine_passes: usize,
) -> Result<Vec<ChebExp>> {
    let lmat = get_l_matrix(n);
    let pi = std::f64::consts::PI;
    let builder = |xmin: f64, xmax: f64| -> Result<ChebExp> {
        let mut x: Vec<f64> = (0..=n)
            .map(|i| {
                let node = ((i as f64) * pi / n as f64).dcos();
                ((xmax - xmin) * node + (xmax + xmin)) * 0.5
            })
            .collect();
        let npts = x.len();
        for (j, xj) in x.iter_mut().enumerate() {
            *xj = func(j, npts, *xj)?;
        }
        // Column-major accumulation, as Eigen's matrix-vector product.
        let mut c = vec![0.0; n + 1];
        for k in 0..=n {
            for (j, cj) in c.iter_mut().enumerate() {
                *cj += lmat[j][k] * x[k];
            }
        }
        if c.iter().any(|v| !v.is_finite()) {
            return Err(HeosError::Value(
                "At least one coefficient is non-finite".into(),
            ));
        }
        Ok(ChebExp {
            xmin,
            xmax,
            coef: c,
        })
    };
    let mut exps = vec![builder(xmin, xmax)?];
    for _ in 0..max_refine_passes {
        let mut all_converged = true;
        let mut i = exps.len() as isize - 1;
        while i >= 0 {
            let iu = i as usize;
            let err = m_element_norm(&exps[iu].coef, m);
            if err > tol {
                let (a, b) = (exps[iu].xmin, exps[iu].xmax);
                let mid = (a + b) / 2.0;
                let left = builder(a, mid)?;
                let right = builder(mid, b)?;
                exps[iu] = left;
                exps.insert(iu + 1, right);
                all_converged = false;
            }
            i -= 1;
        }
        if all_converged {
            break;
        }
    }
    Ok(exps)
}
