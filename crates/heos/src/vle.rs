//! Pure-fluid saturation solvers (CoolProp `VLERoutines.cpp`) that remain in
//! use with superancillaries enabled: `saturation_D_pure` (density-energy
//! flashes) and `saturation_T_pure` (Maxwell → Akasaka → 1-D fallback, used
//! for pseudo-pure fluids).

use crate::core::{Param, Phase};
use crate::error::{HeosError, Result};
use crate::math::DetMath;
use crate::numerics::{DBL_EPSILON, HUGE, Resid1D, brent, linsolve2, secant, valid};
use crate::state::HeosState;

fn sol(m: String) -> HeosError {
    HeosError::Solution(m)
}

/// A failure of a saturation solver: [`HeosError::Saturation`], so a flash
/// that needed the saturation state is told apart from an unrelated failure.
fn sat(m: String) -> HeosError {
    HeosError::Saturation(m)
}

impl HeosState {
    /// `saturation_D_pure` (Akasaka-style Newton on τ and the other density).
    pub(crate) fn saturation_d_pure(
        &mut self,
        rhomolar: f64,
        imposed_liq: bool,
        omega_opt: f64,
        max_iterations: i32,
    ) -> Result<()> {
        let fluid = self.core.fluid.clone();
        let reduce = fluid.eos.reduce;
        let (mut t, mut rho_l, mut rho_v);
        if imposed_liq {
            t = fluid.anc.rho_l.invert(rhomolar)?;
            rho_v = fluid.anc.rho_v.evaluate(t)?;
            rho_l = rhomolar;
        } else {
            t = fluid.anc.rho_v.invert(rhomolar)?;
            rho_l = fluid.anc.rho_l.evaluate(t)?;
            rho_v = rhomolar;
        }
        let mut delta_l = rho_l / reduce.rhomolar;
        let mut delta_v = rho_v / reduce.rhomolar;
        let mut tau = reduce.t / t;
        let mut iter = 0;
        let mut p_error;
        loop {
            self.sat_l.update_dmolar_t_imposed(rho_l, t)?;
            self.sat_v.update_dmolar_t_imposed(rho_v, t)?;
            let p_l = self.sat_l.p;
            let p_v = self.sat_v.p;
            let al = *self.sat_l.ar();
            let av = *self.sat_v.ar();
            let r = [
                -(delta_v * (1.0 + delta_v * av.dalphar_ddelta)
                    - delta_l * (1.0 + delta_l * al.dalphar_ddelta)),
                -(delta_v * av.dalphar_ddelta + av.alphar + delta_v.dln()
                    - delta_l * al.dalphar_ddelta
                    - al.alphar
                    - delta_l.dln()),
            ];
            let j00 = delta_v.dpowf(2.0) * av.d2alphar_ddelta_dtau
                - delta_l.dpowf(2.0) * al.d2alphar_ddelta_dtau;
            let j10 = delta_v * av.d2alphar_ddelta_dtau + av.dalphar_dtau
                - delta_l * al.d2alphar_ddelta_dtau
                - al.dalphar_dtau;
            let (j01, j11) = if imposed_liq {
                (
                    1.0 + 2.0 * delta_v * av.dalphar_ddelta
                        + delta_v.dpowf(2.0) * av.d2alphar_ddelta2,
                    delta_v * av.d2alphar_ddelta2 + 2.0 * av.dalphar_ddelta + 1.0 / delta_v,
                )
            } else {
                (
                    -1.0 - 2.0 * delta_l * al.dalphar_ddelta
                        - delta_l.dpowf(2.0) * al.d2alphar_ddelta2,
                    -delta_l * al.d2alphar_ddelta2 - 2.0 * al.dalphar_ddelta - 1.0 / delta_l,
                )
            };
            let v = linsolve2([[j00, j01], [j10, j11]], r)?;
            let mut omega = omega_opt;
            if imposed_liq {
                if delta_v + omega * v[1] <= 0.0 {
                    omega = 0.5 * delta_v / v[1];
                }
                if tau + omega * v[0] <= 0.0 {
                    omega = 0.5 * tau / v[0];
                }
                delta_v += omega * v[1];
            } else {
                if delta_l + omega * v[1] <= 0.0 {
                    omega = 0.5 * delta_l / v[1];
                }
                if tau + omega * v[0] <= 0.0 {
                    omega = 0.5 * tau / v[0];
                }
                delta_l += omega * v[1];
            }
            tau += omega * v[0];
            rho_l = delta_l * reduce.rhomolar;
            rho_v = delta_v * reduce.rhomolar;
            t = reduce.t / tau;
            p_error = (p_l - p_v) / p_l;
            let error = (r[0].dpowf(2.0) + r[1].dpowf(2.0)).sqrt();
            iter += 1;
            if t < 0.0 {
                return Err(sat("saturation_D_pure solver T < 0".into()));
            }
            if iter > max_iterations {
                return Err(sat(format!(
                    "saturation_D_pure solver did not converge after {max_iterations} iterations with rho: {rhomolar} mol/m^3"
                )));
            }
            if error <= 1e-9 {
                break;
            }
        }
        if p_error.abs() > 1e-3 {
            return Err(sat(format!(
                "saturation_D_pure solver abs error on p [{p_error}] > limit [0.001]"
            )));
        }
        Ok(())
    }

    /// `saturation_T_pure`.
    pub(crate) fn saturation_t_pure(&mut self, t: f64) -> Result<()> {
        if self.saturation_t_pure_maxwell(t).is_ok() {
            return Ok(());
        }
        match self.saturation_t_pure_akasaka(t) {
            Ok(()) => Ok(()),
            Err(_) => {
                // CoolProp hands the Akasaka iterate to the 1-D solver; the
                // values are only set when Akasaka's pressure check fails.
                let (p_l, rho_l, rho_v) = self.akasaka_guess.take().unwrap_or((HUGE, HUGE, HUGE));
                self.saturation_t_pure_1d_p(t, p_l, rho_l, rho_v)
            }
        }
    }

    fn saturation_t_pure_akasaka(&mut self, t: f64) -> Result<()> {
        let fluid = self.core.fluid.clone();
        let reduce = fluid.eos.reduce;
        let r_u = fluid.eos.r_u;
        let (mut rho_l, mut rho_v);
        if t > 0.99 * reduce.t {
            rho_l = fluid.anc.rho_l.evaluate(t - 0.1)?;
            rho_v = fluid.anc.rho_v.evaluate(t - 0.1)?;
        } else {
            rho_l = fluid.anc.rho_l.evaluate(t)?;
            rho_v = fluid.anc.rho_v.evaluate(t)?;
            self.sat_l.update_dmolar_t_imposed(rho_l, t)?;
            self.sat_v.update_dmolar_t_imposed(rho_v, t)?;
            self.core.specify_phase(Phase::Liquid);
            let pv = self.sat_v.p;
            let res = self.core.solver_rho_tp(t, pv, rho_l);
            self.core.unspecify_phase();
            rho_l = res?;
        }
        let mut delta_l = rho_l / reduce.rhomolar;
        let mut delta_v = rho_v / reduce.rhomolar;
        let mut iter = 0;
        let (mut p_l, mut p_v);
        loop {
            self.sat_l.update_dmolar_t_imposed(rho_l, t)?;
            self.sat_v.update_dmolar_t_imposed(rho_v, t)?;
            let al = *self.sat_l.ar();
            let av = *self.sat_v.ar();
            let jl = delta_l * (1.0 + delta_l * al.dalphar_ddelta);
            let jv = delta_v * (1.0 + delta_v * av.dalphar_ddelta);
            let kl = delta_l * al.dalphar_ddelta + al.alphar + delta_l.dln();
            let kv = delta_v * av.dalphar_ddelta + av.alphar + delta_v.dln();
            p_l = r_u * reduce.rhomolar * t * jl;
            p_v = r_u * reduce.rhomolar * t * jv;
            let djl =
                1.0 + 2.0 * delta_l * al.dalphar_ddelta + delta_l * delta_l * al.d2alphar_ddelta2;
            let djv =
                1.0 + 2.0 * delta_v * av.dalphar_ddelta + delta_v * delta_v * av.d2alphar_ddelta2;
            let dkl = 2.0 * al.dalphar_ddelta + delta_l * al.d2alphar_ddelta2 + 1.0 / delta_l;
            let dkv = 2.0 * av.dalphar_ddelta + delta_v * av.d2alphar_ddelta2 + 1.0 / delta_v;
            let big_delta = djv * dkl - djl * dkv;
            let error = ((kl - kv) * (kl - kv) + (jl - jv) * (jl - jv)).sqrt();
            let omega = 1.0;
            let step_l = omega / big_delta * ((kv - kl) * djv - (jv - jl) * dkv);
            let step_v = omega / big_delta * ((kv - kl) * djl - (jv - jl) * dkl);
            let (dl0, dv0) = (delta_l, delta_v);
            let mut omega_local = 1.0;
            while omega_local > 0.1 {
                delta_l = dl0 + omega_local * step_l;
                delta_v = dv0 + omega_local * step_v;
                if delta_l > 1.0 && delta_v < 1.0 && delta_v > 0.0 {
                    break;
                }
                omega_local /= 1.1;
            }
            rho_l = delta_l * reduce.rhomolar;
            rho_v = delta_v * reduce.rhomolar;
            iter += 1;
            if iter > 100 {
                return Err(sol(
                    "Akasaka solver did not converge after 100 iterations".into()
                ));
            }
            if !(error > 1e-10
                && step_l.abs() > 10.0 * DBL_EPSILON * step_l.abs()
                && step_v.abs() > 10.0 * DBL_EPSILON * step_v.abs())
            {
                break;
            }
        }
        let p_error = (p_l - p_v) / p_l;
        if p_error.abs() > 1e-3 {
            self.akasaka_guess = Some((p_l, rho_l, rho_v));
            return Err(sat(format!(
                "saturation_T_pure_Akasaka solver abs error on p [{}] > limit [0.001]",
                p_error.abs()
            )));
        }
        Ok(())
    }

    fn saturation_t_pure_maxwell(&mut self, t: f64) -> Result<()> {
        let fluid = self.core.fluid.clone();
        let crit = fluid.crit;
        let (mut rho_l, mut rho_v);
        if t > 0.9999 * fluid.eos.reduce.t {
            rho_l = fluid.anc.rho_l.evaluate(t - 0.1)?;
            rho_v = fluid.anc.rho_v.evaluate(t - 0.1)?;
        } else {
            rho_l = fluid.anc.rho_l.evaluate(t)?;
            rho_v = fluid.anc.rho_v.evaluate(t)?;
            let p = fluid.anc.p_v.evaluate(t)?;
            let tl = fluid.triple_liquid;
            let tv = fluid.triple_vapor;
            if rho_l < crit.rhomolar * 0.8
                || rho_l > tl.rhomolar * 1.2
                || rho_v > crit.rhomolar * 1.2
                || rho_v < tv.rhomolar * 0.8
            {
                rho_l = (crit.rhomolar - tl.rhomolar) / (crit.t - tl.t) * (t - tl.t) + tl.rhomolar;
                self.sat_l.update_dmolar_t_direct(rho_l, t)?;
                rho_v = if self.sat_l.p > 0.0 {
                    self.sat_l.p / (self.sat_l.r() * t)
                } else {
                    p / (self.sat_l.r() * t)
                };
                self.sat_v.update_dmolar_t_direct(rho_v, t)?;
            } else {
                self.sat_l.update_dmolar_t_direct(rho_l, t)?;
                self.sat_v.update_dmolar_t_direct(rho_v, t)?;
            }
            if ((self.sat_l.p - p) / p).abs() > 0.1 {
                for _ in 0..6 {
                    let f = self.sat_l.p - self.sat_v.p;
                    let dpdrho =
                        self.sat_l
                            .first_partial_deriv(Param::P, Param::Dmolar, Param::T)?;
                    let d2 = self.sat_l.second_partial_deriv(
                        Param::P,
                        Param::Dmolar,
                        Param::T,
                        Param::Dmolar,
                        Param::T,
                    )?;
                    let dr = -(2.0 * f * dpdrho) / (2.0 * dpdrho.dpowf(2.0) - f * d2);
                    rho_l += dr;
                    if (dr / rho_l).abs() < DBL_EPSILON {
                        break;
                    }
                    self.sat_l.update_dmolar_t_direct(rho_l, t)?;
                }
            }
            self.sat_l.update_dmolar_t_direct(rho_l, t)?;
            self.sat_v.update_dmolar_t_direct(rho_v, t)?;
            if ((self.sat_v.p - p) / p).abs() > 0.1 {
                self.core.specify_phase(Phase::Gas);
                let res = self.sat_v.solver_rho_tp(t, p, rho_v);
                self.core.unspecify_phase();
                rho_v = res?;
            }
        }
        if rho_l < crit.rhomolar {
            rho_l = 1.01 * crit.rhomolar;
        }
        if rho_v > crit.rhomolar {
            rho_v = 0.99 * crit.rhomolar;
        }
        let mut last_error = HUGE;
        self.sat_l.update_dmolar_t_direct(rho_l, t)?;
        self.sat_v.update_dmolar_t_direct(rho_v, t)?;
        let (mut iter, mut small_step_count, mut backwards_step_count) = (0, 0, 0);
        loop {
            let p_l = self.sat_l.p;
            let p_v = self.sat_v.p;
            let v_l = 1.0 / self.sat_l.rhomolar;
            let v_v = 1.0 / self.sat_v.rhomolar;
            let alpha_l = self
                .sat_l
                .first_partial_deriv(Param::P, Param::Dmolar, Param::T)?
                * (-self.sat_l.rhomolar.dpowi(2));
            let alpha_v = self
                .sat_v
                .first_partial_deriv(Param::P, Param::Dmolar, Param::T)?
                * (-self.sat_v.rhomolar.dpowi(2));
            let rt = self.sat_l.r() * t;
            let hl = (self.sat_l.a0(0, 0)? + self.sat_l.ar().alphar) * rt;
            let hv = (self.sat_v.a0(0, 0)? + self.sat_v.ar().alphar) * rt;
            let p_m = (hl - hv) / (v_v - v_l);
            let a = 0.5 * alpha_l * (alpha_l - alpha_v);
            let b = alpha_l * (p_l - p_v - alpha_v * (v_l - v_v));
            let c = alpha_v * (v_l - v_v) * (p_m - p_l) + 0.5 * (p_l - p_v).dpowi(2);
            let sqrt_arg = (b * b / (4.0 * a * a) - c / a).abs();
            let sgn = if (alpha_l - alpha_v) / alpha_v > 0.0 {
                1.0
            } else {
                -1.0
            };
            let dv_l = if sqrt_arg.abs() > 1e-10 {
                -0.5 * b / a + sgn * sqrt_arg.sqrt()
            } else {
                let pf = -sqrt_arg.dlog10();
                -0.5 * b / a + sgn * (sqrt_arg * pf).sqrt() / pf.sqrt()
            };
            let dv_v = (p_l - p_v + alpha_l * dv_l) / alpha_v;
            rho_l = 1.0 / (v_l + dv_l);
            rho_v = 1.0 / (v_v + dv_v);
            if b * b / (4.0 * a * a) - c / a < -10.0 * DBL_EPSILON {
                rho_l *= 1.01;
                rho_v /= 1.01;
            }
            self.sat_l.update_dmolar_t_direct(rho_l, t)?;
            self.sat_v.update_dmolar_t_direct(rho_v, t)?;
            let error = ((self.sat_l.p - self.sat_v.p) / self.sat_l.p).abs();
            if (dv_l * rho_l).abs() < 1e-13 || (dv_v * rho_v).abs() < 1e-13 {
                small_step_count += 1;
            }
            if error.abs() > last_error.abs() {
                backwards_step_count += 1;
            }
            iter += 1;
            last_error = error;
            if iter > 30 {
                return Err(sol(format!(
                    "Maxwell solver did not converge after 30 iterations;  rhoL: {rho_l} rhoV: {rho_v} error: {error}"
                )));
            }
            if !(self.sat_l.p < 0.0
                || (error > 1e-10 && small_step_count < 4 && backwards_step_count < 6))
            {
                break;
            }
        }
        Ok(())
    }

    fn saturation_t_pure_1d_p(&mut self, t: f64, p: f64, rho_l: f64, rho_v: f64) -> Result<()> {
        if !valid(p) {
            return Err(HeosError::Saturation(format!(
                "options.p is not valid in saturation_T_pure_1D_P for T = {t}"
            )));
        }
        if !valid(rho_l) {
            return Err(HeosError::Saturation(format!(
                "options.rhoL is not valid in saturation_T_pure_1D_P for T = {t}"
            )));
        }
        if !valid(rho_v) {
            return Err(HeosError::Saturation(format!(
                "options.rhoV is not valid in saturation_T_pure_1D_P for T = {t}"
            )));
        }
        struct R<'a> {
            st: &'a mut HeosState,
            t: f64,
            rho_l: f64,
            rho_v: f64,
        }
        impl Resid1D for R<'_> {
            fn call(&mut self, p: f64) -> Result<f64> {
                self.st.sat_l.update_tp_guessrho(self.t, p, self.rho_l)?;
                self.st.sat_v.update_tp_guessrho(self.t, p, self.rho_v)?;
                Ok(self.st.sat_l.gibbsmolar_homog()? - self.st.sat_v.gibbsmolar_homog()?)
            }
        }
        let fluid = self.core.fluid.clone();
        let mut r = R {
            st: self,
            t,
            rho_l,
            rho_v,
        };
        if secant(&mut r, p, p * 1.1, 1e-10, 100).is_err() {
            let pmax = (p * 1.03).min(fluid.p_critical() + 1e-6);
            let pmin = (p * 0.97).max(fluid.p_triple() - 1e-6);
            brent(&mut r, pmin, pmax, f64::EPSILON, 1e-8, 100)?;
        }
        Ok(())
    }
}
