//! Residual and ideal-gas Helmholtz-energy terms (CoolProp `Helmholtz.cpp`).
//!
//! Every term accumulates into [`HelmholtzDerivatives`] in exactly CoolProp's
//! order (term containers in declaration order, elements in file order), so
//! sums are rounded identically.

use crate::data::Node;
use crate::error::{HeosError, Result};
use crate::math;
use crate::math::DetMath;
use crate::numerics::{DBL_EPSILON, pow_int, pow2, pow3, pow4, valid};

/// All partial derivatives of a Helmholtz-energy contribution with respect
/// to τ and δ up to fourth order.  For ideal-gas terms the same field names
/// hold the ideal-gas derivatives (as in CoolProp).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct HelmholtzDerivatives {
    pub alphar: f64,
    pub dalphar_ddelta: f64,
    pub dalphar_dtau: f64,
    pub d2alphar_ddelta2: f64,
    pub d2alphar_dtau2: f64,
    pub d2alphar_ddelta_dtau: f64,
    pub d3alphar_ddelta3: f64,
    pub d3alphar_ddelta_dtau2: f64,
    pub d3alphar_ddelta2_dtau: f64,
    pub d3alphar_dtau3: f64,
    pub d4alphar_ddelta4: f64,
    pub d4alphar_ddelta3_dtau: f64,
    pub d4alphar_ddelta2_dtau2: f64,
    pub d4alphar_ddelta_dtau3: f64,
    pub d4alphar_dtau4: f64,
}

impl HelmholtzDerivatives {
    fn scale(mut self, f: f64) -> Self {
        self.alphar *= f;
        self.dalphar_ddelta *= f;
        self.dalphar_dtau *= f;
        self.d2alphar_ddelta2 *= f;
        self.d2alphar_dtau2 *= f;
        self.d2alphar_ddelta_dtau *= f;
        self.d3alphar_ddelta3 *= f;
        self.d3alphar_ddelta_dtau2 *= f;
        self.d3alphar_ddelta2_dtau *= f;
        self.d3alphar_dtau3 *= f;
        self.d4alphar_ddelta4 *= f;
        self.d4alphar_ddelta3_dtau *= f;
        self.d4alphar_ddelta2_dtau2 *= f;
        self.d4alphar_ddelta_dtau3 *= f;
        self.d4alphar_dtau4 *= f;
        self
    }
}

// ---------------------------------------------------------------------------
// Residual: generalized exponential container
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
struct GenExpElement {
    n: f64,
    d: f64,
    t: f64,
    c: f64,
    l_double: f64,
    omega: f64,
    m_double: f64,
    eta1: f64,
    epsilon1: f64,
    eta2: f64,
    epsilon2: f64,
    beta1: f64,
    gamma1: f64,
    beta2: f64,
    gamma2: f64,
    l_int: i32,
    l_is_int: bool,
}

#[derive(Debug, Clone, Default)]
struct GenExp {
    elements: Vec<GenExpElement>,
    delta_li_in_u: bool,
    tau_mi_in_u: bool,
    eta1_in_u: bool,
    eta2_in_u: bool,
    beta1_in_u: bool,
    beta2_in_u: bool,
}

impl GenExp {
    fn finish(&mut self) {
        for el in &mut self.elements {
            el.l_is_int = ((el.l_double as i64) as f64 - el.l_double).abs() < 1e-14;
        }
    }

    fn all(&self, tau: f64, delta: f64, derivs: &mut HelmholtzDerivatives) {
        let log_tau = tau.dln();
        let log_delta = delta.dln();
        let one_over_delta = 1.0 / delta;
        let one_over_tau = 1.0 / tau;
        for el in &self.elements {
            let (ni, di, ti) = (el.n, el.d, el.t);
            let mut u = 0.0;
            let mut du_ddelta = 0.0;
            let mut du_dtau = 0.0;
            let mut d2u_ddelta2 = 0.0;
            let mut d2u_dtau2 = 0.0;
            let mut d3u_ddelta3 = 0.0;
            let mut d3u_dtau3 = 0.0;
            let mut d4u_ddelta4 = 0.0;
            let mut d4u_dtau4 = 0.0;

            if self.delta_li_in_u {
                let (ci, l_double) = (el.c, el.l_double);
                if valid(l_double) && l_double > 0.0 && ci.abs() > DBL_EPSILON {
                    let u_increment = if el.l_is_int {
                        -ci * pow_int(delta, el.l_int)
                    } else {
                        -ci * delta.dpowf(l_double)
                    };
                    let du = l_double * u_increment * one_over_delta;
                    let d2u = (l_double - 1.0) * du * one_over_delta;
                    let d3u = (l_double - 2.0) * d2u * one_over_delta;
                    let d4u = (l_double - 3.0) * d3u * one_over_delta;
                    u += u_increment;
                    du_ddelta += du;
                    d2u_ddelta2 += d2u;
                    d3u_ddelta3 += d3u;
                    d4u_ddelta4 += d4u;
                }
            }
            if self.tau_mi_in_u {
                let (omegai, m_double) = (el.omega, el.m_double);
                if m_double.abs() > 0.0 {
                    let u_increment = -omegai * tau.dpowf(m_double);
                    let du = m_double * u_increment * one_over_tau;
                    let d2u = (m_double - 1.0) * du * one_over_tau;
                    let d3u = (m_double - 2.0) * d2u * one_over_tau;
                    let d4u = (m_double - 3.0) * d3u * one_over_tau;
                    u += u_increment;
                    du_dtau += du;
                    d2u_dtau2 += d2u;
                    d3u_dtau3 += d3u;
                    d4u_dtau4 += d4u;
                }
            }
            if self.eta1_in_u && valid(el.eta1) {
                u += -el.eta1 * (delta - el.epsilon1);
                du_ddelta += -el.eta1;
            }
            if self.eta2_in_u && valid(el.eta2) {
                u += -el.eta2 * pow2(delta - el.epsilon2);
                du_ddelta += -2.0 * el.eta2 * (delta - el.epsilon2);
                d2u_ddelta2 += -2.0 * el.eta2;
            }
            if self.beta1_in_u && valid(el.beta1) {
                u += -el.beta1 * (tau - el.gamma1);
                du_dtau += -el.beta1;
            }
            if self.beta2_in_u && valid(el.beta2) {
                u += -el.beta2 * pow2(tau - el.gamma2);
                du_dtau += -2.0 * el.beta2 * (tau - el.gamma2);
                d2u_dtau2 += -2.0 * el.beta2;
            }

            let ndteu = ni * (ti * log_tau + di * log_delta + u).dexp();

            let db_delta_ddelta = delta * d2u_ddelta2 + du_ddelta;
            let d2b_delta_ddelta2 = delta * d3u_ddelta3 + 2.0 * d2u_ddelta2;
            let d3b_delta_ddelta3 = delta * d4u_ddelta4 + 3.0 * d3u_ddelta3;

            let b_delta = delta * du_ddelta + di;
            let b_delta2 = delta * db_delta_ddelta + (b_delta - 1.0) * b_delta;
            let db_delta2_ddelta = delta * d2b_delta_ddelta2 + 2.0 * b_delta * db_delta_ddelta;
            let b_delta3 = delta * db_delta2_ddelta + (b_delta - 2.0) * b_delta2;
            let db_delta3_ddelta = delta * delta * d3b_delta_ddelta3
                + 3.0 * delta * b_delta * d2b_delta_ddelta2
                + 3.0 * delta * pow2(db_delta_ddelta)
                + 3.0 * b_delta * (b_delta - 1.0) * db_delta_ddelta;
            let b_delta4 = delta * db_delta3_ddelta + (b_delta - 3.0) * b_delta3;

            let db_tau_dtau = tau * d2u_dtau2 + du_dtau;
            let d2b_tau_dtau2 = tau * d3u_dtau3 + 2.0 * d2u_dtau2;
            let d3b_tau_dtau3 = tau * d4u_dtau4 + 3.0 * d3u_dtau3;

            let b_tau = tau * du_dtau + ti;
            let b_tau2 = tau * db_tau_dtau + (b_tau - 1.0) * b_tau;
            let db_tau2_dtau = tau * d2b_tau_dtau2 + 2.0 * b_tau * db_tau_dtau;
            let b_tau3 = tau * db_tau2_dtau + (b_tau - 2.0) * b_tau2;
            let db_tau3_dtau = tau * tau * d3b_tau_dtau3
                + 3.0 * tau * b_tau * d2b_tau_dtau2
                + 3.0 * tau * pow2(db_tau_dtau)
                + 3.0 * b_tau * (b_tau - 1.0) * db_tau_dtau;
            let b_tau4 = tau * db_tau3_dtau + (b_tau - 3.0) * b_tau3;

            derivs.alphar += ndteu;
            derivs.dalphar_ddelta += ndteu * b_delta;
            derivs.dalphar_dtau += ndteu * b_tau;
            derivs.d2alphar_ddelta2 += ndteu * b_delta2;
            derivs.d2alphar_ddelta_dtau += ndteu * b_delta * b_tau;
            derivs.d2alphar_dtau2 += ndteu * b_tau2;
            derivs.d3alphar_ddelta3 += ndteu * b_delta3;
            derivs.d3alphar_ddelta2_dtau += ndteu * b_delta2 * b_tau;
            derivs.d3alphar_ddelta_dtau2 += ndteu * b_delta * b_tau2;
            derivs.d3alphar_dtau3 += ndteu * b_tau3;
            derivs.d4alphar_ddelta4 += ndteu * b_delta4;
            derivs.d4alphar_ddelta3_dtau += ndteu * b_delta3 * b_tau;
            derivs.d4alphar_ddelta2_dtau2 += ndteu * b_delta2 * b_tau2;
            derivs.d4alphar_ddelta_dtau3 += ndteu * b_delta * b_tau3;
            derivs.d4alphar_dtau4 += ndteu * b_tau4;
        }
        derivs.dalphar_ddelta *= one_over_delta;
        derivs.dalphar_dtau *= one_over_tau;
        derivs.d2alphar_ddelta2 *= pow2(one_over_delta);
        derivs.d2alphar_dtau2 *= pow2(one_over_tau);
        derivs.d2alphar_ddelta_dtau *= one_over_delta * one_over_tau;
        derivs.d3alphar_ddelta3 *= pow3(one_over_delta);
        derivs.d3alphar_dtau3 *= pow3(one_over_tau);
        derivs.d3alphar_ddelta2_dtau *= pow2(one_over_delta) * one_over_tau;
        derivs.d3alphar_ddelta_dtau2 *= one_over_delta * pow2(one_over_tau);
        derivs.d4alphar_ddelta4 *= pow4(one_over_delta);
        derivs.d4alphar_dtau4 *= pow4(one_over_tau);
        derivs.d4alphar_ddelta3_dtau *= pow3(one_over_delta) * one_over_tau;
        derivs.d4alphar_ddelta2_dtau2 *= pow2(one_over_delta) * pow2(one_over_tau);
        derivs.d4alphar_ddelta_dtau3 *= one_over_delta * pow3(one_over_tau);
    }
}

// ---------------------------------------------------------------------------
// Residual: non-analytic terms (Span-Wagner critical terms)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct NonAnalyticElement {
    n: f64,
    a: f64,
    b: f64,
    beta: f64,
    big_a: f64,
    big_b: f64,
    big_c: f64,
    big_d: f64,
}

fn nonanalytic_all(
    elements: &[NonAnalyticElement],
    tau_in: f64,
    delta_in: f64,
    derivs: &mut HelmholtzDerivatives,
) {
    if elements.is_empty() {
        return;
    }
    // Avoid evaluation exactly at the critical point.
    let mut tau = tau_in;
    let mut delta = delta_in;
    if (tau_in - 1.0).abs() < 10.0 * DBL_EPSILON {
        tau = 1.0 + 10.0 * DBL_EPSILON;
    }
    if (delta_in - 1.0).abs() < 10.0 * DBL_EPSILON {
        delta = 1.0 + 10.0 * DBL_EPSILON;
    }
    let pw = math::pow;
    for el in elements {
        let (ni, ai, bi, betai) = (el.n, el.a, el.b, el.beta);
        let (a_i, b_i, c_i, d_i) = (el.big_a, el.big_b, el.big_c, el.big_d);

        let theta = (1.0 - tau) + a_i * pw(pow2(delta - 1.0), 1.0 / (2.0 * betai));
        let dtheta_dtau = -1.0;
        let dtheta_ddelta =
            a_i / betai * pw(pow2(delta - 1.0), 1.0 / (2.0 * betai) - 1.0) * (delta - 1.0);
        let d2theta_ddelta2 =
            a_i / betai * (1.0 / betai - 1.0) * pw(pow2(delta - 1.0), 1.0 / (2.0 * betai) - 1.0);
        let d3theta_ddelta3 = a_i / betai
            * (2.0 - 3.0 / betai + 1.0 / pow2(betai))
            * pw(pow2(delta - 1.0), 1.0 / (2.0 * betai))
            / pow3(delta - 1.0);
        let d4theta_ddelta4 = a_i / betai
            * (-6.0 + 11.0 / betai - 6.0 / pow2(betai) + 1.0 / pow3(betai))
            * pw(pow2(delta - 1.0), 1.0 / (2.0 * betai) - 2.0);

        let psi = (-c_i * pow2(delta - 1.0) - d_i * pow2(tau - 1.0)).dexp();
        let dpsi_ddelta_over_psi = -2.0 * c_i * (delta - 1.0);
        let dpsi_ddelta = dpsi_ddelta_over_psi * psi;
        let dpsi_dtau_over_psi = -2.0 * d_i * (tau - 1.0);
        let dpsi_dtau = dpsi_dtau_over_psi * psi;
        let d2psi_ddelta2_over_psi = (2.0 * c_i * pow2(delta - 1.0) - 1.0) * 2.0 * c_i;
        let d2psi_ddelta2 = d2psi_ddelta2_over_psi * psi;
        let d3psi_ddelta3 =
            2.0 * c_i * psi * (-4.0 * c_i * c_i * pow3(delta - 1.0) + 6.0 * c_i * (delta - 1.0));
        let d4psi_ddelta4 = 4.0
            * c_i
            * c_i
            * psi
            * (4.0 * c_i * c_i * pow4(delta - 1.0) - 12.0 * c_i * pow2(delta - 1.0) + 3.0);
        let d2psi_dtau2 = (2.0 * d_i * pow2(tau - 1.0) - 1.0) * 2.0 * d_i * psi;
        let d3psi_dtau3 =
            2.0 * d_i * psi * (-4.0 * d_i * d_i * pow3(tau - 1.0) + 6.0 * d_i * (tau - 1.0));
        let d4psi_dtau4 = 4.0
            * d_i
            * d_i
            * psi
            * (4.0 * d_i * d_i * pow4(tau - 1.0) - 12.0 * d_i * pow2(tau - 1.0) + 3.0);
        let d2psi_ddelta_dtau = dpsi_ddelta * dpsi_dtau_over_psi;
        let d3psi_ddelta2_dtau = d2psi_ddelta2 * dpsi_dtau_over_psi;
        let d3psi_ddelta_dtau2 = d2psi_dtau2 * dpsi_ddelta_over_psi;
        let d4psi_ddelta_dtau3 = d3psi_dtau3 * dpsi_ddelta_over_psi;
        let d4psi_ddelta2_dtau2 = d2psi_dtau2 * d2psi_ddelta2_over_psi;
        let d4psi_ddelta3_dtau = d3psi_ddelta3 * dpsi_dtau_over_psi;

        let big_delta = pow2(theta) + b_i * pw(pow2(delta - 1.0), ai);
        let dbd_dtau = 2.0 * theta * dtheta_dtau;
        let dbd_ddelta = 2.0 * theta * dtheta_ddelta
            + 2.0 * b_i * ai * pw(pow2(delta - 1.0), ai - 1.0) * (delta - 1.0);
        let d2bd_dtau2 = 2.0;
        let d2bd_ddelta_dtau = 2.0 * dtheta_dtau * dtheta_ddelta;
        let d2bd_ddelta2 = 2.0
            * (theta * d2theta_ddelta2
                + pow2(dtheta_ddelta)
                + b_i * (2.0 * ai * ai - ai) * pw(pow2(delta - 1.0), ai - 1.0));
        let d3bd_dtau3 = 0.0;
        let d3bd_ddelta_dtau2 = 0.0;
        let d3bd_ddelta2_dtau = 2.0 * dtheta_dtau * d2theta_ddelta2;
        let d3bd_ddelta3 = 2.0
            * (theta * d3theta_ddelta3
                + 3.0 * dtheta_ddelta * d2theta_ddelta2
                + 2.0
                    * b_i
                    * ai
                    * (2.0 * ai * ai - 3.0 * ai + 1.0)
                    * pw(pow2(delta - 1.0), ai - 1.0)
                    / (delta - 1.0));
        let d4bd_dtau4 = 0.0;
        let d4bd_ddelta_dtau3 = 0.0;
        let d4bd_ddelta2_dtau2 = 0.0;
        let d4bd_ddelta3_dtau = 2.0 * dtheta_dtau * d3theta_ddelta3;
        let d4bd_ddelta4 = 2.0
            * (theta * d4theta_ddelta4
                + 4.0 * dtheta_ddelta * d3theta_ddelta3
                + 3.0 * pow2(d2theta_ddelta2)
                + 2.0
                    * b_i
                    * ai
                    * (4.0 * ai * ai * ai - 12.0 * ai * ai + 11.0 * ai - 3.0)
                    * pw(pow2(delta - 1.0), ai - 2.0));

        let dbdbi_ddelta = bi * pw(big_delta, bi - 1.0) * dbd_ddelta;
        let dbdbi_dtau = -2.0 * theta * bi * pw(big_delta, bi - 1.0);
        let d2bdbi_ddelta2 = bi
            * (pw(big_delta, bi - 1.0) * d2bd_ddelta2
                + (bi - 1.0) * pw(big_delta, bi - 2.0) * pw(dbd_ddelta, 2.0));
        let d3bdbi_ddelta3 = bi
            * (pw(big_delta, bi - 1.0) * d3bd_ddelta3
                + d2bd_ddelta2 * (bi - 1.0) * pw(big_delta, bi - 2.0) * dbd_ddelta
                + (bi - 1.0)
                    * (pw(big_delta, bi - 2.0) * 2.0 * dbd_ddelta * d2bd_ddelta2
                        + pw(dbd_ddelta, 2.0) * (bi - 2.0) * pw(big_delta, bi - 3.0) * dbd_ddelta));
        let d2bdbi_ddelta_dtau = -a_i * bi * 2.0 / betai
            * pw(big_delta, bi - 1.0)
            * (delta - 1.0)
            * pw(pw(delta - 1.0, 2.0), 1.0 / (2.0 * betai) - 1.0)
            - 2.0 * theta * bi * (bi - 1.0) * pw(big_delta, bi - 2.0) * dbd_ddelta;
        let d2bdbi_dtau2 = 2.0 * bi * pw(big_delta, bi - 1.0)
            + 4.0 * pw(theta, 2.0) * bi * (bi - 1.0) * pw(big_delta, bi - 2.0);
        let d3bdbi_dtau3 = -12.0 * theta * bi * (bi - 1.0) * pw(big_delta, bi - 2.0)
            - 8.0 * pw(theta, 3.0) * bi * (bi - 1.0) * (bi - 2.0) * pw(big_delta, bi - 3.0);
        let d3bdbi_ddelta_dtau2 = 2.0 * bi * (bi - 1.0) * pw(big_delta, bi - 2.0) * dbd_ddelta
            + 4.0
                * pw(theta, 2.0)
                * bi
                * (bi - 1.0)
                * (bi - 2.0)
                * pw(big_delta, bi - 3.0)
                * dbd_ddelta
            + 8.0 * theta * bi * (bi - 1.0) * pw(big_delta, bi - 2.0) * dtheta_ddelta;
        let d3bdbi_ddelta2_dtau = bi
            * ((bi - 1.0) * pw(big_delta, bi - 2.0) * dbd_dtau * d2bd_ddelta2
                + pw(big_delta, bi - 1.0) * d3bd_ddelta2_dtau
                + (bi - 1.0)
                    * ((bi - 2.0) * pw(big_delta, bi - 3.0) * dbd_dtau * pw(dbd_ddelta, 2.0)
                        + pw(big_delta, bi - 2.0) * 2.0 * dbd_ddelta * d2bd_ddelta_dtau));

        let delta_bi = pw(big_delta, bi);
        let bd = big_delta;
        let d4bdbi_dtau4 = bi * delta_bi / bd
            * ((pow3(bi) - 6.0 * pow2(bi) + 11.0 * bi - 6.0) * pow4(dbd_dtau) / pow3(bd)
                + 6.0 * (bi * bi - 3.0 * bi + 2.0) * pow2(dbd_dtau / bd) * d2bd_dtau2
                + 4.0 * (bi - 1.0) * dbd_dtau / bd * d3bd_dtau3
                + 3.0 * (bi - 1.0) * pow2(d2bd_dtau2) / bd
                + d4bd_dtau4);
        let d4bdbi_ddelta4 = bi * delta_bi / bd
            * ((pow3(bi) - 6.0 * pow2(bi) + 11.0 * bi - 6.0) * pow4(dbd_ddelta) / pow3(bd)
                + 6.0 * (bi * bi - 3.0 * bi + 2.0) * pow2(dbd_ddelta / bd) * d2bd_ddelta2
                + 4.0 * (bi - 1.0) * dbd_ddelta / bd * d3bd_ddelta3
                + 3.0 * (bi - 1.0) * pow2(d2bd_ddelta2) / bd
                + d4bd_ddelta4);
        let d4bdbi_ddelta_dtau3 = bi * (bi - 1.0) * delta_bi / pow2(bd)
            * dbd_ddelta
            * ((bi - 1.0) * (bi - 2.0) * pow3(dbd_dtau) / pow2(bd)
                + 3.0 * (bi - 1.0) * dbd_dtau / bd * d2bd_dtau2
                + d3bd_dtau3)
            + bi * delta_bi / bd
                * ((bi - 1.0)
                    * (bi - 2.0)
                    * (3.0 * pow2(dbd_dtau) / pow2(bd) * d2bd_ddelta_dtau
                        - 2.0 * pow3(dbd_dtau) / pow3(bd) * dbd_ddelta)
                    + 3.0
                        * (bi - 1.0)
                        * (dbd_dtau / bd * d3bd_ddelta_dtau2 + d2bd_dtau2 / bd * d2bd_ddelta_dtau
                            - dbd_ddelta / pow2(bd) * dbd_dtau * d2bd_dtau2)
                    + d4bd_ddelta_dtau3);
        let d4bdbi_ddelta3_dtau = bi * (bi - 1.0) * delta_bi / pow2(bd)
            * dbd_dtau
            * ((bi - 1.0) * (bi - 2.0) * pow3(dbd_ddelta) / pow2(bd)
                + 3.0 * (bi - 1.0) * dbd_ddelta / bd * d2bd_ddelta2
                + d3bd_ddelta3)
            + bi * delta_bi / bd
                * ((bi - 1.0)
                    * (bi - 2.0)
                    * (3.0 * pow2(dbd_ddelta) / pow2(bd) * d2bd_ddelta_dtau
                        - 2.0 * pow3(dbd_ddelta) / pow3(bd) * dbd_dtau)
                    + 3.0
                        * (bi - 1.0)
                        * (dbd_ddelta / bd * d3bd_ddelta2_dtau
                            + d2bd_ddelta2 / bd * d2bd_ddelta_dtau
                            - dbd_dtau / pow2(bd) * dbd_ddelta * d2bd_ddelta2)
                    + d4bd_ddelta3_dtau);
        let d4bdbi_ddelta2_dtau2 = bi * delta_bi / pow4(bd)
            * ((pow3(bi) - 6.0 * bi * bi + 11.0 * bi - 6.0) * pow2(dbd_ddelta) * pow2(dbd_dtau)
                + (bi - 1.0) * (bi - 2.0) * bd * pow2(dbd_ddelta) * d2bd_dtau2
                + (bi - 1.0) * (bi - 2.0) * bd * pow2(dbd_dtau) * d2bd_ddelta2
                + 4.0 * (bi - 1.0) * (bi - 2.0) * bd * dbd_ddelta * dbd_dtau * d2bd_ddelta_dtau
                + 2.0 * (bi - 1.0) * pow2(bd * d2bd_ddelta_dtau)
                + 2.0 * (bi - 1.0) * pow2(bd) * dbd_dtau * d3bd_ddelta2_dtau
                + 2.0 * (bi - 1.0) * pow2(bd) * dbd_ddelta * d3bd_ddelta_dtau2
                + (bi - 1.0) * pow2(bd) * d2bd_ddelta2 * d2bd_dtau2
                + pow3(bd) * d4bd_ddelta2_dtau2);

        derivs.alphar += delta * ni * delta_bi * psi;

        derivs.dalphar_dtau += ni * delta * (delta_bi * dpsi_dtau + dbdbi_dtau * psi);
        derivs.dalphar_ddelta +=
            ni * (delta_bi * (psi + delta * dpsi_ddelta) + dbdbi_ddelta * delta * psi);

        derivs.d2alphar_dtau2 += ni
            * delta
            * (d2bdbi_dtau2 * psi + 2.0 * dbdbi_dtau * dpsi_dtau + delta_bi * d2psi_dtau2);
        derivs.d2alphar_ddelta_dtau += ni
            * (delta_bi * (dpsi_dtau + delta * d2psi_ddelta_dtau)
                + delta * dbdbi_ddelta * dpsi_dtau
                + dbdbi_dtau * (psi + delta * dpsi_ddelta)
                + d2bdbi_ddelta_dtau * delta * psi);
        derivs.d2alphar_ddelta2 += ni
            * (delta_bi * (2.0 * dpsi_ddelta + delta * d2psi_ddelta2)
                + 2.0 * dbdbi_ddelta * (psi + delta * dpsi_ddelta)
                + d2bdbi_ddelta2 * delta * psi);

        derivs.d3alphar_dtau3 += ni
            * delta
            * (d3bdbi_dtau3 * psi
                + 3.0 * d2bdbi_dtau2 * dpsi_dtau
                + 3.0 * dbdbi_dtau * d2psi_dtau2
                + delta_bi * d3psi_dtau3);
        derivs.d3alphar_ddelta_dtau2 += ni
            * delta
            * (d2bdbi_dtau2 * dpsi_ddelta
                + d3bdbi_ddelta_dtau2 * psi
                + 2.0 * dbdbi_dtau * d2psi_ddelta_dtau
                + 2.0 * d2bdbi_ddelta_dtau * dpsi_dtau
                + delta_bi * d3psi_ddelta_dtau2
                + dbdbi_ddelta * d2psi_dtau2)
            + ni * (d2bdbi_dtau2 * psi + 2.0 * dbdbi_dtau * dpsi_dtau + delta_bi * d2psi_dtau2);
        derivs.d3alphar_ddelta3 += ni
            * (delta_bi * (3.0 * d2psi_ddelta2 + delta * d3psi_ddelta3)
                + 3.0 * dbdbi_ddelta * (2.0 * dpsi_ddelta + delta * d2psi_ddelta2)
                + 3.0 * d2bdbi_ddelta2 * (psi + delta * dpsi_ddelta)
                + d3bdbi_ddelta3 * psi * delta);
        let line1 = delta_bi * (2.0 * d2psi_ddelta_dtau + delta * d3psi_ddelta2_dtau)
            + dbdbi_dtau * (2.0 * dpsi_ddelta + delta * d2psi_ddelta2);
        let line2 = 2.0 * dbdbi_ddelta * (dpsi_dtau + delta * d2psi_ddelta_dtau)
            + 2.0 * d2bdbi_ddelta_dtau * (psi + delta * dpsi_ddelta);
        let line3 = d2bdbi_ddelta2 * delta * dpsi_dtau + d3bdbi_ddelta2_dtau * delta * psi;
        derivs.d3alphar_ddelta2_dtau += ni * (line1 + line2 + line3);

        derivs.d4alphar_dtau4 += ni
            * delta
            * (delta_bi * d4psi_dtau4
                + 4.0 * dbdbi_dtau * d3psi_dtau3
                + 6.0 * d2bdbi_dtau2 * d2psi_dtau2
                + 4.0 * d3bdbi_dtau3 * dpsi_dtau
                + psi * d4bdbi_dtau4);
        derivs.d4alphar_ddelta4 += ni
            * (delta * delta_bi * d4psi_ddelta4
                + delta * psi * d4bdbi_ddelta4
                + 4.0 * delta * dbdbi_ddelta * d3psi_ddelta3
                + 4.0 * delta * dpsi_ddelta * d3bdbi_ddelta3
                + 6.0 * delta * d2bdbi_ddelta2 * d2psi_ddelta2
                + 4.0 * delta_bi * d3psi_ddelta3
                + 4.0 * psi * d3bdbi_ddelta3
                + 12.0 * dbdbi_ddelta * d2psi_ddelta2
                + 12.0 * dpsi_ddelta * d2bdbi_ddelta2);
        derivs.d4alphar_ddelta_dtau3 += ni
            * (delta * delta_bi * d4psi_ddelta_dtau3
                + delta * psi * d4bdbi_ddelta_dtau3
                + delta * dbdbi_ddelta * d3psi_dtau3
                + 3.0 * delta * dbdbi_dtau * d3psi_ddelta_dtau2
                + delta * dpsi_ddelta * d3bdbi_dtau3
                + 3.0 * delta * dpsi_dtau * d3bdbi_ddelta_dtau2
                + 3.0 * delta * d2bdbi_ddelta_dtau * d2psi_dtau2
                + 3.0 * delta * d2bdbi_dtau2 * d2psi_ddelta_dtau
                + delta_bi * d3psi_dtau3
                + psi * d3bdbi_dtau3
                + 3.0 * dbdbi_dtau * d2psi_dtau2
                + 3.0 * dpsi_dtau * d2bdbi_dtau2);
        derivs.d4alphar_ddelta3_dtau += ni
            * (delta * delta_bi * d4psi_ddelta3_dtau
                + delta * psi * d4bdbi_ddelta3_dtau
                + 3.0 * delta * dbdbi_ddelta * d3psi_ddelta2_dtau
                + delta * dbdbi_dtau * d3psi_ddelta3
                + 3.0 * delta * dpsi_ddelta * d3bdbi_ddelta2_dtau
                + delta * dpsi_dtau * d3bdbi_ddelta3
                + 3.0 * delta * d2bdbi_ddelta2 * d2psi_ddelta_dtau
                + 3.0 * delta * d2bdbi_ddelta_dtau * d2psi_ddelta2
                + 3.0 * delta_bi * d3psi_ddelta2_dtau
                + 3.0 * psi * d3bdbi_ddelta2_dtau
                + 6.0 * dbdbi_ddelta * d2psi_ddelta_dtau
                + 3.0 * dbdbi_dtau * d2psi_ddelta2
                + 6.0 * dpsi_ddelta * d2bdbi_ddelta_dtau
                + 3.0 * dpsi_dtau * d2bdbi_ddelta2);
        derivs.d4alphar_ddelta2_dtau2 += ni
            * (delta * delta_bi * d4psi_ddelta2_dtau2
                + delta * psi * d4bdbi_ddelta2_dtau2
                + 2.0 * delta * dbdbi_ddelta * d3psi_ddelta_dtau2
                + 2.0 * delta * dbdbi_dtau * d3psi_ddelta2_dtau
                + 2.0 * delta * dpsi_ddelta * d3bdbi_ddelta_dtau2
                + 2.0 * delta * dpsi_dtau * d3bdbi_ddelta2_dtau
                + delta * d2bdbi_ddelta2 * d2psi_dtau2
                + 4.0 * delta * d2bdbi_ddelta_dtau * d2psi_ddelta_dtau
                + delta * d2bdbi_dtau2 * d2psi_ddelta2
                + 2.0 * delta_bi * d3psi_ddelta_dtau2
                + 2.0 * psi * d3bdbi_ddelta_dtau2
                + 2.0 * dbdbi_ddelta * d2psi_dtau2
                + 4.0 * dbdbi_dtau * d2psi_ddelta_dtau
                + 2.0 * dpsi_ddelta * d2bdbi_dtau2
                + 4.0 * dpsi_dtau * d2bdbi_ddelta_dtau);
    }
}

// ---------------------------------------------------------------------------
// Residual: Gao-B terms (Gao et al., ammonia)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
struct GaoB {
    n: Vec<f64>,
    t: Vec<f64>,
    d: Vec<f64>,
    eta: Vec<f64>,
    beta: Vec<f64>,
    gamma: Vec<f64>,
    epsilon: Vec<f64>,
    b: Vec<f64>,
}

impl GaoB {
    fn all(&self, tau: f64, delta: f64, derivs: &mut HelmholtzDerivatives) {
        let pw = math::pow;
        for i in 0..self.n.len() {
            let (n, t, d, eta, beta, gamma, epsilon, b) = (
                self.n[i],
                self.t[i],
                self.d[i],
                self.eta[i],
                self.beta[i],
                self.gamma[i],
                self.epsilon[i],
                self.b[i],
            );
            let bb = b + beta * pw(gamma - tau, 2.0);
            let ex = (1.0 / bb).dexp();
            let ftau = pw(tau, t) * (1.0 / (b + beta * pw(-gamma + tau, 2.0))).dexp();
            let fdelta = pw(delta, d) * (eta * pw(delta - epsilon, 2.0)).dexp();
            let tau_dftau =
                (2.0 * beta * pw(tau, t + 1.0) * (gamma - tau) + t * pw(tau, t) * pw(bb, 2.0)) * ex
                    / pw(bb, 2.0);
            let g2 = pw(gamma - tau, 2.0);
            let tau2_d2 = pw(tau, t)
                * (4.0 * beta * t * tau * pw(bb, 2.0) * (gamma - tau)
                    + 2.0
                        * beta
                        * pw(tau, 2.0)
                        * (4.0 * beta * bb * g2 + 2.0 * beta * g2 - pw(bb, 2.0))
                    + t * pw(bb, 4.0) * (t - 1.0))
                * ex
                / pw(bb, 4.0);
            let tau3_d3 = pw(tau, t)
                * (4.0
                    * pw(beta, 2.0)
                    * pw(tau, 3.0)
                    * (gamma - tau)
                    * (12.0 * beta * bb * g2 + 2.0 * beta * g2 - 6.0 * pw(bb, 3.0)
                        + pw(bb, 2.0) * (12.0 * beta * g2 - 3.0))
                    + 6.0
                        * beta
                        * t
                        * pw(tau, 2.0)
                        * pw(bb, 2.0)
                        * (4.0 * beta * bb * g2 + 2.0 * beta * g2 - pw(bb, 2.0))
                    + 6.0 * beta * t * tau * pw(bb, 4.0) * (gamma - tau) * (t - 1.0)
                    + t * pw(bb, 6.0) * (pw(t, 2.0) - 3.0 * t + 2.0))
                * ex
                / pw(bb, 6.0);
            let tau4_d4 = pw(tau, t)
                * (16.0
                    * pw(beta, 2.0)
                    * t
                    * pw(tau, 3.0)
                    * pw(bb, 2.0)
                    * (gamma - tau)
                    * (12.0 * beta * bb * g2 + 2.0 * beta * g2 - 6.0 * pw(bb, 3.0)
                        + pw(bb, 2.0) * (12.0 * beta * g2 - 3.0))
                    + pw(beta, 2.0)
                        * pw(tau, 4.0)
                        * (pw(beta, 2.0) * (192.0 * b + 192.0 * beta * g2) * pw(gamma - tau, 4.0)
                            + 16.0 * pw(beta, 2.0) * pw(gamma - tau, 4.0)
                            + 96.0 * beta * pw(bb, 3.0) * g2 * (4.0 * beta * g2 - 3.0)
                            + 48.0 * beta * pw(bb, 2.0) * g2 * (12.0 * beta * g2 - 1.0)
                            + 24.0 * pw(bb, 5.0)
                            + pw(bb, 4.0) * (-288.0 * beta * g2 + 12.0))
                    + 12.0
                        * beta
                        * t
                        * pw(tau, 2.0)
                        * pw(bb, 4.0)
                        * (t - 1.0)
                        * (4.0 * beta * bb * g2 + 2.0 * beta * g2 - pw(bb, 2.0))
                    + 8.0
                        * beta
                        * t
                        * tau
                        * pw(bb, 6.0)
                        * (gamma - tau)
                        * (pw(t, 2.0) - 3.0 * t + 2.0)
                    + t * pw(bb, 8.0) * (pw(t, 3.0) - 6.0 * pw(t, 2.0) + 11.0 * t - 6.0))
                * ex
                / pw(bb, 8.0);
            let de2 = pw(delta - epsilon, 2.0);
            let exd = (eta * de2).dexp();
            let delta_dfd =
                (d * pw(delta, d) + 2.0 * pw(delta, d + 1.0) * eta * (delta - epsilon)) * exd;
            let delta2_d2 = pw(delta, d)
                * (4.0 * d * delta * eta * (delta - epsilon)
                    + d * (d - 1.0)
                    + 2.0 * pw(delta, 2.0) * eta * (2.0 * eta * de2 + 1.0))
                * exd;
            let delta3_d3 = pw(delta, d)
                * (6.0 * d * pw(delta, 2.0) * eta * (2.0 * eta * de2 + 1.0)
                    + 6.0 * d * delta * eta * (d - 1.0) * (delta - epsilon)
                    + d * (pw(d, 2.0) - 3.0 * d + 2.0)
                    + 4.0
                        * pw(delta, 3.0)
                        * pw(eta, 2.0)
                        * (delta - epsilon)
                        * (2.0 * eta * de2 + 3.0))
                * exd;
            let delta4_d4 = pw(delta, d)
                * (16.0
                    * d
                    * pw(delta, 3.0)
                    * pw(eta, 2.0)
                    * (delta - epsilon)
                    * (2.0 * eta * de2 + 3.0)
                    + 12.0 * d * pw(delta, 2.0) * eta * (d - 1.0) * (2.0 * eta * de2 + 1.0)
                    + 8.0 * d * delta * eta * (delta - epsilon) * (pw(d, 2.0) - 3.0 * d + 2.0)
                    + d * (pw(d, 3.0) - 6.0 * pw(d, 2.0) + 11.0 * d - 6.0)
                    + pw(delta, 4.0)
                        * pw(eta, 2.0)
                        * (16.0 * pw(eta, 2.0) * pw(delta - epsilon, 4.0)
                            + 48.0 * eta * de2
                            + 12.0))
                * exd;

            derivs.alphar += n * ftau * fdelta;
            derivs.dalphar_ddelta += n * ftau * delta_dfd / delta;
            derivs.dalphar_dtau += n * fdelta * tau_dftau / tau;
            derivs.d2alphar_ddelta2 += n * ftau * delta2_d2 / pow2(delta);
            derivs.d2alphar_ddelta_dtau += n * tau_dftau * delta_dfd / tau / delta;
            derivs.d2alphar_dtau2 += n * fdelta * tau2_d2 / pow2(tau);
            derivs.d3alphar_ddelta3 += n * ftau * delta3_d3 / pow3(delta);
            derivs.d3alphar_ddelta2_dtau += n * tau_dftau * delta2_d2 / pow2(delta) / tau;
            derivs.d3alphar_ddelta_dtau2 += n * tau2_d2 * delta_dfd / pow2(tau) / delta;
            derivs.d3alphar_dtau3 += n * fdelta * tau3_d3 / pow3(tau);
            derivs.d4alphar_ddelta4 += n * ftau * delta4_d4 / pow4(delta);
            derivs.d4alphar_ddelta3_dtau += n * tau_dftau * delta3_d3 / pow3(delta) / tau;
            derivs.d4alphar_ddelta2_dtau2 += n * tau2_d2 * delta2_d2 / pow2(delta) / pow2(tau);
            derivs.d4alphar_ddelta_dtau3 += n * tau3_d3 * delta_dfd / pow3(tau) / delta;
            derivs.d4alphar_dtau4 += n * fdelta * tau4_d4 / pow4(tau);
        }
    }
}

/// The residual Helmholtz energy of one fluid.
#[derive(Debug, Clone, Default)]
pub(crate) struct ResidualHelmholtz {
    genexp: GenExp,
    nonanalytic: Vec<NonAnalyticElement>,
    gaob: Option<GaoB>,
}

impl ResidualHelmholtz {
    /// All derivatives at (τ, δ) — `ResidualHelmholtzContainer::all`.
    pub fn all(&self, tau: f64, delta: f64) -> HelmholtzDerivatives {
        let mut d = HelmholtzDerivatives::default();
        self.genexp.all(tau, delta, &mut d);
        nonanalytic_all(&self.nonanalytic, tau, delta, &mut d);
        if let Some(g) = &self.gaob {
            g.all(tau, delta, &mut d);
        }
        // CorrespondingStatesTerm adds `0 + derivs * x[0]` with x[0] = 1 and
        // an empty excess term: value-preserving.
        d
    }

    pub fn parse(arr: Node<'_>) -> Result<Self> {
        let mut out = ResidualHelmholtz::default();
        for c in arr.items() {
            let ty = c.str("type")?;
            let v = |k: &str| c.vec(k);
            match ty {
                "ResidualHelmholtzPower" => {
                    let (n, d, t, l) = (v("n")?, v("d")?, v("t")?, v("l")?);
                    for i in 0..n.len() {
                        out.genexp.elements.push(GenExpElement {
                            n: n[i],
                            d: d[i],
                            t: t[i],
                            l_double: l[i],
                            l_int: l[i] as i32,
                            c: if l[i] > 0.0 { 1.0 } else { 0.0 },
                            ..Default::default()
                        });
                    }
                    out.genexp.delta_li_in_u = true;
                }
                "ResidualHelmholtzGaussian" => {
                    let (n, d, t) = (v("n")?, v("d")?, v("t")?);
                    let (eta, eps, beta, gamma) =
                        (v("eta")?, v("epsilon")?, v("beta")?, v("gamma")?);
                    for i in 0..n.len() {
                        out.genexp.elements.push(GenExpElement {
                            n: n[i],
                            d: d[i],
                            t: t[i],
                            eta2: eta[i],
                            epsilon2: eps[i],
                            beta2: beta[i],
                            gamma2: gamma[i],
                            ..Default::default()
                        });
                    }
                    out.genexp.eta2_in_u = true;
                    out.genexp.beta2_in_u = true;
                }
                "ResidualHelmholtzGaoB" => {
                    out.gaob = Some(GaoB {
                        n: v("n")?,
                        t: v("t")?,
                        d: v("d")?,
                        eta: v("eta")?,
                        beta: v("beta")?,
                        gamma: v("gamma")?,
                        epsilon: v("epsilon")?,
                        b: v("b")?,
                    });
                }
                "ResidualHelmholtzNonAnalytic" => {
                    if !out.nonanalytic.is_empty() {
                        return Err(HeosError::Data("Cannot add ".into()));
                    }
                    let (n, a, b, beta) = (v("n")?, v("a")?, v("b")?, v("beta")?);
                    let (aa, bb, cc, dd) = (v("A")?, v("B")?, v("C")?, v("D")?);
                    for i in 0..n.len() {
                        out.nonanalytic.push(NonAnalyticElement {
                            n: n[i],
                            a: a[i],
                            b: b[i],
                            beta: beta[i],
                            big_a: aa[i],
                            big_b: bb[i],
                            big_c: cc[i],
                            big_d: dd[i],
                        });
                    }
                }
                "ResidualHelmholtzLemmon2005" => {
                    let (n, d, t, l, m) = (v("n")?, v("d")?, v("t")?, v("l")?, v("m")?);
                    for i in 0..n.len() {
                        out.genexp.elements.push(GenExpElement {
                            n: n[i],
                            d: d[i],
                            t: t[i],
                            c: 1.0,
                            omega: 1.0,
                            l_double: l[i],
                            m_double: m[i],
                            l_int: l[i] as i32,
                            ..Default::default()
                        });
                    }
                    out.genexp.delta_li_in_u = true;
                    out.genexp.tau_mi_in_u = true;
                }
                "ResidualHelmholtzDoubleExponential" => {
                    let (n, d, t) = (v("n")?, v("d")?, v("t")?);
                    let (gd, ld, gt, lt) = (v("gd")?, v("ld")?, v("gt")?, v("lt")?);
                    for i in 0..n.len() {
                        out.genexp.elements.push(GenExpElement {
                            n: n[i],
                            d: d[i],
                            t: t[i],
                            c: gd[i],
                            l_double: ld[i],
                            l_int: ld[i] as i32,
                            omega: gt[i],
                            m_double: lt[i],
                            ..Default::default()
                        });
                    }
                    out.genexp.delta_li_in_u = true;
                    out.genexp.tau_mi_in_u = true;
                }
                "ResidualHelmholtzExponential" => {
                    let (n, d, t, g, l) = (v("n")?, v("d")?, v("t")?, v("g")?, v("l")?);
                    for i in 0..n.len() {
                        out.genexp.elements.push(GenExpElement {
                            n: n[i],
                            d: d[i],
                            t: t[i],
                            c: g[i],
                            l_double: l[i],
                            l_int: l[i] as i32,
                            ..Default::default()
                        });
                    }
                    out.genexp.delta_li_in_u = true;
                }
                other => {
                    return Err(HeosError::Data(format!(
                        "Unsupported Residual helmholtz type: {other}"
                    )));
                }
            }
        }
        out.genexp.finish();
        Ok(out)
    }
}

// ---------------------------------------------------------------------------
// Ideal-gas terms
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
struct CP0PolyT {
    c: Vec<f64>,
    t: Vec<f64>,
    tc: f64,
    t0: f64,
    tau0: f64,
}

/// The ideal-gas Helmholtz energy of one fluid (`IdealHelmholtzContainer`).
/// Generalized Planck-Einstein coefficients (n, θ, c, d).
type PlanckEinstein = (Vec<f64>, Vec<f64>, Vec<f64>, Vec<f64>);

#[derive(Debug, Clone, Default)]
pub(crate) struct IdealHelmholtz {
    lead: Option<(f64, f64)>,
    offset_core: Option<(f64, f64)>,
    log_tau: Option<f64>,
    power: Option<(Vec<f64>, Vec<f64>)>,
    /// Generalized Planck-Einstein: (n, theta, c, d)
    pe: Option<PlanckEinstein>,
    cp0_constant: Option<(f64, f64)>, // (cp_over_R, tau0)
    cp0_poly: Option<CP0PolyT>,
    prefactor: f64,
}

impl IdealHelmholtz {
    pub fn all(&self, tau: f64, delta: f64) -> HelmholtzDerivatives {
        let mut d = HelmholtzDerivatives::default();
        if let Some((a1, a2)) = self.lead {
            d.alphar += delta.dln() + a1 + a2 * tau;
            d.dalphar_ddelta += 1.0 / delta;
            d.dalphar_dtau += a2;
            d.d2alphar_ddelta2 += -1.0 / delta / delta;
            d.d3alphar_ddelta3 += 2.0 / delta / delta / delta;
            d.d4alphar_ddelta4 += -6.0 / pow4(delta);
        }
        if let Some((a1, a2)) = self.offset_core {
            d.alphar += a1 + a2 * tau;
            d.dalphar_dtau += a2;
        }
        if let Some(a1) = self.log_tau {
            d.alphar += a1 * tau.dln();
            d.dalphar_dtau += a1 / tau;
            d.d2alphar_dtau2 += -a1 / tau / tau;
            d.d3alphar_dtau3 += 2.0 * a1 / tau / tau / tau;
            d.d4alphar_dtau4 += -6.0 * a1 / pow4(tau);
        }
        if let Some((n, t)) = &self.power {
            let mut s = 0.0;
            for i in 0..n.len() {
                s += n[i] * tau.dpowf(t[i]);
            }
            d.alphar += s;
            let mut s = 0.0;
            for i in 0..n.len() {
                s += n[i] * t[i] * tau.dpowf(t[i] - 1.0);
            }
            d.dalphar_dtau += s;
            let mut s = 0.0;
            for i in 0..n.len() {
                s += n[i] * t[i] * (t[i] - 1.0) * tau.dpowf(t[i] - 2.0);
            }
            d.d2alphar_dtau2 += s;
            let mut s = 0.0;
            for i in 0..n.len() {
                s += n[i] * t[i] * (t[i] - 1.0) * (t[i] - 2.0) * tau.dpowf(t[i] - 3.0);
            }
            d.d3alphar_dtau3 += s;
            let mut s = 0.0;
            for i in 0..n.len() {
                s += n[i]
                    * t[i]
                    * (t[i] - 1.0)
                    * (t[i] - 2.0)
                    * (t[i] - 3.0)
                    * tau.dpowf(t[i] - 4.0);
            }
            d.d4alphar_dtau4 += s;
        }
        if let Some((n, theta, c, dd)) = &self.pe {
            let (mut s00, mut s01, mut s02, mut s03, mut s04) = (0.0, 0.0, 0.0, 0.0, 0.0);
            for i in 0..n.len() {
                let e = (theta[i] * tau).dexp();
                let para = c[i] + dd[i] * e;
                s00 += n[i] * para.dln();
                s01 += n[i] * theta[i] * dd[i] * e / para;
                s02 += n[i] * pow2(theta[i]) * c[i] * dd[i] * e / pow2(para);
                s03 += n[i] * pow3(theta[i]) * c[i] * dd[i] * (c[i] - dd[i] * e) * e / pow3(para);
                let bracket = 6.0 * pow3(dd[i]) * pow3(e) - 12.0 * dd[i] * dd[i] * para * pow2(e)
                    + 7.0 * dd[i] * pow2(para) * e
                    - pow3(para);
                s04 += -n[i] * dd[i] * pow4(theta[i]) * bracket * e / pow4(para);
            }
            d.alphar += s00;
            d.dalphar_dtau += s01;
            d.d2alphar_dtau2 += s02;
            d.d3alphar_dtau3 += s03;
            d.d4alphar_dtau4 += s04;
        }
        if let Some((cp, tau0)) = self.cp0_constant {
            d.alphar += cp - cp * tau / tau0 + cp * (tau / tau0).dln();
            d.dalphar_dtau += cp / tau - cp / tau0;
            d.d2alphar_dtau2 += -cp / (tau * tau);
            d.d3alphar_dtau3 += 2.0 * cp / (tau * tau * tau);
            d.d4alphar_dtau4 += -6.0 * cp / pow4(tau);
        }
        if let Some(p) = &self.cp0_poly {
            let (c, t, tc, t0, tau0) = (&p.c, &p.t, p.tc, p.t0, p.tau0);
            let n = c.len();
            let zero = |x: f64| x.abs() < 10.0 * DBL_EPSILON;
            let mut sum = 0.0;
            for i in 0..n {
                if zero(t[i]) {
                    sum += c[i] - c[i] * tau / tau0 + c[i] * (tau / tau0).dln();
                } else if zero(t[i] + 1.0) {
                    sum += c[i] * tau / tc * (tau0 / tau).dln() + c[i] / tc * (tau - tau0);
                } else {
                    sum += -c[i] * tc.dpowf(t[i]) * tau.dpowf(-t[i]) / (t[i] * (t[i] + 1.0))
                        - c[i] * t0.dpowf(t[i] + 1.0) * tau / (tc * (t[i] + 1.0))
                        + c[i] * t0.dpowf(t[i]) / t[i];
                }
            }
            d.alphar += sum;
            let mut sum = 0.0;
            for i in 0..n {
                if zero(t[i]) {
                    sum += c[i] / tau - c[i] / tau0;
                } else if zero(t[i] + 1.0) {
                    sum += c[i] / tc * (tau0 / tau).dln();
                } else {
                    sum += c[i] * tc.dpowf(t[i]) * tau.dpowf(-t[i] - 1.0) / (t[i] + 1.0)
                        - c[i] * tc.dpowf(t[i]) / (tau0.dpowf(t[i] + 1.0) * (t[i] + 1.0));
                }
            }
            d.dalphar_dtau += sum;
            let mut sum = 0.0;
            for i in 0..n {
                if zero(t[i]) {
                    sum += -c[i] / (tau * tau);
                } else if zero(t[i] + 1.0) {
                    sum += -c[i] / (tau * tc);
                } else {
                    sum += -c[i] * (tc / tau).dpowf(t[i]) / (tau * tau);
                }
            }
            d.d2alphar_dtau2 += sum;
            let mut sum = 0.0;
            for i in 0..n {
                if zero(t[i]) {
                    sum += 2.0 * c[i] / (tau * tau * tau);
                } else if zero(t[i] + 1.0) {
                    sum += c[i] / (tau * tau * tc);
                } else {
                    sum += c[i] * (tc / tau).dpowf(t[i]) * (t[i] + 2.0) / (tau * tau * tau);
                }
            }
            d.d3alphar_dtau3 += sum;
            let mut sum = 0.0;
            for i in 0..n {
                if zero(t[i]) {
                    sum += -6.0 * c[i] / pow4(tau);
                } else if zero(t[i] + 1.0) {
                    sum += -3.0 * c[i] / (pow3(tau) * tc);
                } else {
                    sum += -c[i] * (t[i] + 2.0) * (t[i] + 3.0) * (tc / tau).dpowf(t[i])
                        / (tau * tau * tau * tau);
                }
            }
            d.d4alphar_dtau4 += sum;
        }
        d.scale(self.prefactor)
    }

    fn extend_pe(&mut self, n: Vec<f64>, t: Vec<f64>, c: Vec<f64>, d: Vec<f64>) {
        match &mut self.pe {
            Some(pe) => {
                pe.0.extend(n);
                pe.1.extend(t);
                pe.2.extend(c);
                pe.3.extend(d);
            }
            None => self.pe = Some((n, t, c, d)),
        }
    }

    pub fn parse(arr: Node<'_>, prefactor: f64) -> Result<Self> {
        let mut out = IdealHelmholtz {
            prefactor,
            ..Default::default()
        };
        let dup = |what: &str| HeosError::Data(format!("Cannot add another {what} term"));
        for c in arr.items() {
            let ty = c.str("type")?;
            match ty {
                "IdealGasHelmholtzLead" => {
                    if out.lead.is_some() {
                        return Err(dup(ty));
                    }
                    out.lead = Some((c.f64("a1")?, c.f64("a2")?));
                }
                "IdealGasHelmholtzPower" => {
                    if out.power.is_some() {
                        return Err(dup(ty));
                    }
                    out.power = Some((c.vec("n")?, c.vec("t")?));
                }
                "IdealGasHelmholtzLogTau" => {
                    if out.log_tau.is_some() {
                        return Err(dup(ty));
                    }
                    out.log_tau = Some(c.f64("a")?);
                }
                "IdealGasHelmholtzPlanckEinsteinGeneralized" => {
                    out.extend_pe(c.vec("n")?, c.vec("t")?, c.vec("c")?, c.vec("d")?);
                }
                "IdealGasHelmholtzPlanckEinstein" => {
                    let n = c.vec("n")?;
                    let t: Vec<f64> = c.vec("t")?.iter().map(|x| x * -1.0).collect();
                    let len = n.len();
                    out.extend_pe(n, t, vec![1.0; len], vec![-1.0; len]);
                }
                "IdealGasHelmholtzPlanckEinsteinFunctionT" => {
                    let n = c.vec("n")?;
                    let v = c.vec("v")?;
                    let tc = c.f64("Tcrit")?;
                    let theta = v.iter().map(|vi| -vi / tc).collect();
                    let len = n.len();
                    out.extend_pe(n, theta, vec![1.0; len], vec![-1.0; len]);
                }
                "IdealGasHelmholtzCP0Constant" => {
                    if out.cp0_constant.is_some() {
                        return Err(dup(ty));
                    }
                    let cp = c.f64("cp_over_R")?;
                    let tc = c.f64("Tc")?;
                    let t0 = c.f64("T0")?;
                    out.cp0_constant = Some((cp, tc / t0));
                }
                "IdealGasHelmholtzCP0PolyT" => {
                    if out.cp0_poly.is_some() {
                        return Err(dup(ty));
                    }
                    let tc = c.f64("Tc")?;
                    let t0 = c.f64("T0")?;
                    out.cp0_poly = Some(CP0PolyT {
                        c: c.vec("c")?,
                        t: c.vec("t")?,
                        tc,
                        t0,
                        tau0: tc / t0,
                    });
                }
                "IdealGasHelmholtzCP0AlyLee" => {
                    let k = c.vec("c")?;
                    let tc = c.f64("Tc")?;
                    let t0 = c.f64("T0")?;
                    if k[0].abs() > 1e-14 {
                        match &mut out.cp0_poly {
                            Some(p) => {
                                p.c.push(k[0]);
                                p.t.push(0.0);
                            }
                            None => {
                                out.cp0_poly = Some(CP0PolyT {
                                    c: vec![k[0]],
                                    t: vec![0.0],
                                    tc,
                                    t0,
                                    tau0: tc / t0,
                                })
                            }
                        }
                    }
                    let (mut n, mut t, mut cc, mut d) = (vec![], vec![], vec![], vec![]);
                    if k[1].abs() > 1e-14 {
                        n.push(k[1]);
                        t.push(-2.0 * k[2] / tc);
                        cc.push(1.0);
                        d.push(-1.0);
                    }
                    if k[3].abs() > 1e-14 {
                        n.push(-k[3]);
                        t.push(-2.0 * k[4] / tc);
                        cc.push(1.0);
                        d.push(1.0);
                    }
                    out.extend_pe(n, t, cc, d);
                }
                "IdealGasHelmholtzEnthalpyEntropyOffset" => {
                    let a1 = c.f64("a1")?;
                    let a2 = c.f64("a2")?;
                    let reference = c.str("reference").unwrap_or("");
                    out.offset_core = match out.offset_core {
                        None => Some((a1, a2)),
                        Some(_) if reference == "DEF" => None,
                        Some((b1, b2)) => Some((b1 + a1, b2 + a2)),
                    };
                }
                other => {
                    // CoolProp only prints a warning for unknown ideal-gas terms.
                    let _ = other;
                }
            }
        }
        Ok(out)
    }
}
