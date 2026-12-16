//! Flash routines and phase determination (CoolProp `FlashRoutines.cpp` and
//! the `*_phase_determination_pure_or_pseudopure` methods of
//! `HelmholtzEOSMixtureBackend.cpp`), restricted to pure and pseudo-pure
//! fluids with superancillaries enabled (CoolProp's default).

use crate::core::{Core, Param, Phase};
use crate::error::{HeosError, Result, saturation_err, value_err};
use crate::math::DetMath;
use crate::numerics::{
    DBL_EPSILON, HUGE, Resid1D, brent, colpiv_qr_solve2, eps_tolerance, halley, is_in_closed_range,
    toms748, valid,
};
use crate::state::HeosState;

const EPS100: f64 = 100.0 * DBL_EPSILON;

impl HeosState {
    fn value_of(&self, other: Param) -> f64 {
        match other {
            Param::Hmolar => self.core.c.hmolar.unwrap_or(0.0),
            Param::Smolar => self.core.c.smolar.unwrap_or(0.0),
            Param::Umolar => self.core.c.umolar.unwrap_or(0.0),
            Param::Dmolar => self.core.rhomolar,
            Param::T => self.core.t,
            Param::P => self.core.p,
            _ => f64::NAN,
        }
    }

    fn crit_hsu(&self, other: Param) -> Result<f64> {
        let (tc, rc) = (
            self.core.fluid.t_critical(),
            self.core.fluid.rhomolar_critical(),
        );
        match other {
            Param::Smolar => self.core.calc_smolar_nocache(tc, rc),
            Param::Hmolar => self.core.calc_hmolar_nocache(tc, rc),
            Param::Umolar => self.core.calc_umolar_nocache(tc, rc),
            _ => Err(value_err!("bad input for other")),
        }
    }

    fn sat_value(c: &mut Core, other: Param) -> Result<f64> {
        match other {
            Param::Dmolar => Ok(c.rhomolar),
            Param::Smolar => c.smolar_homog(),
            Param::Hmolar => c.hmolar_homog(),
            Param::Umolar => c.umolar_homog(),
            _ => Err(value_err!("bad input for other")),
        }
    }

    fn quality_from(&mut self, other: Param, value: f64) -> Result<f64> {
        Ok(match other {
            Param::Dmolar => {
                (1.0 / value - 1.0 / self.sat_l.rhomolar)
                    / (1.0 / self.sat_v.rhomolar - 1.0 / self.sat_l.rhomolar)
            }
            Param::Smolar | Param::Hmolar | Param::Umolar => {
                let l = Self::sat_value(&mut self.sat_l, other)?;
                let v = Self::sat_value(&mut self.sat_v, other)?;
                (value - l) / (v - l)
            }
            _ => return Err(value_err!("bad input for other")),
        })
    }

    fn has_melting_line(&self) -> bool {
        self.core.fluid.anc.melting_line.is_some()
    }

    fn check_melting(&self) -> Result<()> {
        if let Some(m) = &self.core.fluid.anc.melting_line {
            let tm = m.t_of_p(self.core.p)?;
            if self.core.t < tm - 0.001 {
                return Err(value_err!(
                    "For now, we don't support T [{} K] below Tmelt(p) [{} K]",
                    g(self.core.t),
                    g(tm)
                ));
            }
        }
        Ok(())
    }

    fn superanc_enabled(&self) -> bool {
        self.core.fluid.is_pure() && self.core.fluid.superanc.is_some()
    }

    /// `p_phase_determination_pure_or_pseudopure`; returns `saturation_called`.
    pub(crate) fn p_phase_determination(&mut self, other: Param, value: f64) -> Result<bool> {
        let fluid = self.core.fluid.clone();
        let psat_max = fluid.p_max_sat();
        let t_crit = fluid.t_critical();
        let rho_crit = fluid.rhomolar_critical();
        let ptriple = fluid.eos.ptriple;

        // Deliberate deviation from CoolProp a3c74302: a pressure bit-equal
        // to the superancillary's numerical critical pressure (= psat_max
        // for pure fluids) is treated as supercritical.  CoolProp sends it
        // to the saturation branch, where T_sat = Tc and ρL = ρV = ρc, so the
        // quality (y − yL)/(yV − yL) is a 0/0 whose sign is set by rounding:
        // native CoolProp refuses liquid-like states (Nitrogen, ParaHydrogen,
        // Methane: "below the minimum value") and returns T = Tc for hotter
        // ones (Water), while coolprop-wasm, rounding differently, solves
        // some of them.  The supercritical branch classifies against the
        // critical-point value of y instead and is continuous with
        // p = pc·(1 + 1 ulp).
        let at_numerical_pc = self.superanc_enabled() && self.core.p == psat_max;
        if self.core.p > psat_max || at_numerical_pc {
            self.core.q = 1e9;
            let ph = match other {
                Param::T => {
                    if self.has_melting_line() {
                        self.check_melting()?;
                    }
                    if self.core.t > t_crit {
                        Phase::Supercritical
                    } else {
                        Phase::SupercriticalLiquid
                    }
                }
                Param::Dmolar => {
                    if self.core.rhomolar < rho_crit {
                        Phase::SupercriticalGas
                    } else {
                        Phase::SupercriticalLiquid
                    }
                }
                Param::Smolar | Param::Hmolar | Param::Umolar => {
                    if self.value_of(other) > self.crit_hsu(other)? {
                        Phase::SupercriticalGas
                    } else {
                        Phase::SupercriticalLiquid
                    }
                }
                _ => {
                    return Err(value_err!(
                        "supercritical pressure but other invalid for now"
                    ));
                }
            };
            self.core.phase = ph;
            return Ok(false);
        } else if self.core.p >= ptriple * 0.9999 && self.core.p <= psat_max {
            if self.superanc_enabled() {
                let sa = fluid.superanc.as_ref().unwrap();
                let pmax_num = sa.pmax;
                if self.core.p > pmax_num {
                    return Err(value_err!(
                        "Pressure to PQ_flash [{} Pa] may not be above the numerical critical point of {} Pa",
                        self.core.p,
                        pmax_num
                    ));
                }
                let tsat = sa.t_from_p(self.core.p)?;
                let rho_l = sa.rho(tsat, 0);
                let rho_v = sa.rho(tsat, 1);
                let psat = self.core.p;
                if other == Param::T {
                    if value < tsat - EPS100 {
                        if self.has_melting_line() {
                            self.check_melting()?;
                        }
                        self.core.phase = Phase::Liquid;
                        self.core.q = -1000.0;
                        return Ok(false);
                    } else if value > tsat + EPS100 {
                        self.core.phase = Phase::Gas;
                        self.core.q = 1000.0;
                        return Ok(false);
                    } else {
                        self.core.phase = Phase::TwoPhase;
                    }
                }
                self.sat_l.update_tdp_unchecked(tsat, rho_l, psat)?;
                self.sat_v.update_tdp_unchecked(tsat, rho_v, psat)?;
                let q = self.quality_from(other, value)?;
                if q < -1e-9 {
                    self.core.phase = Phase::Liquid;
                    self.sat_l.clear();
                    self.sat_v.clear();
                    self.core.q = -1000.0;
                    self.core.c.t_l_anc = Some(tsat);
                } else if q > 1.0 + 1e-9 {
                    self.core.phase = Phase::Gas;
                    self.sat_l.clear();
                    self.sat_v.clear();
                    self.core.q = 1000.0;
                } else {
                    self.core.t = tsat;
                    self.core.q = q;
                    self.core.rhomolar =
                        1.0 / (q / self.sat_v.rhomolar + (1.0 - q) / self.sat_l.rhomolar);
                    self.core.phase = Phase::TwoPhase;
                }
                return Ok(false);
            }

            // Ancillary-based determination (pseudo-pure fluids)
            let t_l_anc = fluid.anc.p_l.invert(self.core.p)?;
            let t_v_anc = fluid.anc.p_v.invert(self.core.p)?;
            self.core.c.t_l_anc = Some(t_l_anc);
            self.core.c.t_v_anc = Some(t_v_anc);
            let mut definitely_two_phase = false;
            let anc = &fluid.anc;
            match other {
                Param::T => {
                    if let Some(m) = &anc.melting_line {
                        let tm = m.t_of_p(self.core.p)?;
                        if self.core.t < tm - 0.001 {
                            return Err(value_err!(
                                "For now, we don't support T [{} K] below Tmelt(p) [{} K]",
                                g(self.core.t),
                                g(tm)
                            ));
                        }
                    } else if self.core.t < fluid.eos.tmin - 0.001 {
                        return Err(saturation_err!(
                            "For now, we don't support T [{} K] below Tmin(saturation) [{} K]",
                            g(self.core.t),
                            g(fluid.eos.tmin)
                        ));
                    }
                    let t_vap = 0.1 + t_v_anc;
                    let t_liq = -0.1 + t_l_anc;
                    if value > t_vap {
                        self.core.phase = Phase::Gas;
                        self.core.q = -1000.0;
                        return Ok(false);
                    } else if value < t_liq {
                        self.core.phase = Phase::Liquid;
                        self.core.q = 1000.0;
                        return Ok(false);
                    }
                }
                Param::Hmolar if anc.h_l.enabled() => {
                    let h_liq = anc.h_l.evaluate(t_l_anc)? + fluid.eos.hs_anchor.hmolar;
                    let h_liq_err = anc.h_l.max_abs_error();
                    let h_vap = h_liq + anc.h_lv.evaluate(t_l_anc)?;
                    let h_vap_err = h_liq_err + anc.h_lv.max_abs_error();
                    if value > h_vap + h_vap_err {
                        self.core.phase = Phase::Gas;
                        self.core.q = -1000.0;
                        return Ok(false);
                    } else if value < h_liq - h_liq_err {
                        self.core.phase = Phase::Liquid;
                        self.core.q = 1000.0;
                        return Ok(false);
                    } else if value > h_liq + h_liq_err && value < h_vap - h_vap_err {
                        definitely_two_phase = true;
                    }
                }
                Param::Smolar if anc.s_l.enabled() => {
                    let s_anchor = fluid.eos.hs_anchor.smolar;
                    let s_liq = anc.s_l.evaluate(t_l_anc)? + s_anchor;
                    let s_liq_err = anc.s_l.max_abs_error();
                    let s_vap = s_liq + anc.s_lv.evaluate(t_v_anc)?;
                    let s_vap_err = s_liq_err + anc.s_lv.max_abs_error();
                    if value > s_vap + s_vap_err {
                        self.core.phase = Phase::Gas;
                        self.core.q = -1000.0;
                        return Ok(false);
                    } else if value < s_liq - s_liq_err {
                        self.core.phase = Phase::Liquid;
                        self.core.q = 1000.0;
                        return Ok(false);
                    } else if value > s_liq + s_liq_err && value < s_vap - s_vap_err {
                        definitely_two_phase = true;
                    }
                }
                Param::Umolar if anc.h_l.enabled() => {
                    let h_liq = anc.h_l.evaluate(t_l_anc)? + fluid.eos.hs_anchor.hmolar;
                    let h_liq_err = anc.h_l.max_abs_error();
                    let h_vap = h_liq + anc.h_lv.evaluate(t_l_anc)?;
                    let h_vap_err = h_liq_err + anc.h_lv.max_abs_error();
                    let rho_vap = anc.rho_v.evaluate(t_v_anc)?;
                    let rho_liq = anc.rho_l.evaluate(t_l_anc)?;
                    let u_liq = h_liq - self.core.p / rho_liq;
                    let u_vap = h_vap - self.core.p / rho_vap;
                    let u_liq_err = 1.5 * h_liq_err;
                    let u_vap_err = 1.5 * h_vap_err;
                    if value > u_vap + u_vap_err {
                        self.core.phase = Phase::Gas;
                        self.core.q = -1000.0;
                        return Ok(false);
                    } else if value < u_liq - u_liq_err {
                        self.core.phase = Phase::Liquid;
                        self.core.q = 1000.0;
                        return Ok(false);
                    } else if value > u_liq + u_liq_err && value < u_vap - u_vap_err {
                        definitely_two_phase = true;
                    }
                }
                _ => {}
            }
            if !definitely_two_phase {
                let rv = anc.rho_v.evaluate(t_v_anc)?;
                let rl = anc.rho_l.evaluate(t_l_anc)?;
                self.core.c.rho_v_anc = Some(rv);
                self.core.c.rho_l_anc = Some(rl);
                if other == Param::Dmolar {
                    if value < 0.95 * rv {
                        self.core.phase = Phase::Gas;
                        return Ok(false);
                    } else if value > 1.05 * rl {
                        self.core.phase = Phase::Liquid;
                        return Ok(false);
                    }
                }
            }

            // Full VLE: PQ flash on a temporary state.
            let mut tmp = HeosState::new(fluid.clone());
            tmp.core.p = self.core.p;
            tmp.core.q = 0.0;
            tmp.pq_flash()?;
            if other == Param::T {
                if value < tmp.sat_l.t - EPS100 {
                    self.core.phase = Phase::Liquid;
                    self.core.q = -1000.0;
                    return Ok(true);
                } else if value > tmp.sat_v.t + EPS100 {
                    self.core.phase = Phase::Gas;
                    self.core.q = 1000.0;
                    return Ok(true);
                } else {
                    self.core.phase = Phase::TwoPhase;
                }
            }
            let q = tmp.quality_from(other, value)?;
            let (rl, tl, rv, tv) = (
                tmp.sat_l.rhomolar,
                tmp.sat_l.t,
                tmp.sat_v.rhomolar,
                tmp.sat_v.t,
            );
            self.sat_l.update_dmolar_t_imposed(rl, tl)?;
            self.sat_v.update_dmolar_t_imposed(rv, tv)?;
            self.core.c.rho_l_molar = Some(rl);
            self.core.c.rho_v_molar = Some(rv);
            if q < -1e-9 {
                self.core.phase = Phase::Liquid;
                self.core.q = -1000.0;
                return Ok(true);
            } else if q > 1.0 + 1e-9 {
                self.core.phase = Phase::Gas;
                self.core.q = 1000.0;
                return Ok(true);
            }
            self.core.phase = Phase::TwoPhase;
            self.core.q = q;
            self.core.t = q * tv + (1.0 - q) * tl;
            self.core.rhomolar = 1.0 / (q / rv + (1.0 - q) / rl);
            return Ok(true);
        } else if self.core.p < ptriple * 0.9999 {
            if other == Param::T {
                let lim = fluid.eos.tmin.max(fluid.eos.ttriple);
                if self.core.t > lim {
                    self.core.phase = Phase::Gas;
                } else {
                    return Err(HeosError::NotImplemented(format!(
                        "For now, we don't support p [{} Pa] below ptriple [{} Pa] when T [{}] is less than Tmin [{}]",
                        g(self.core.p),
                        g(ptriple),
                        g(self.core.t),
                        g(lim)
                    )));
                }
            } else {
                self.core.phase = Phase::Gas;
            }
        } else {
            return Err(value_err!(
                "The pressure [{} Pa] cannot be used in p_phase_determination",
                g(self.core.p)
            ));
        }
        Ok(false)
    }

    /// `T_phase_determination_pure_or_pseudopure` (other ∈ {P, Dmolar}).
    pub(crate) fn t_phase_determination(&mut self, other: Param, value: f64) -> Result<()> {
        if !valid(value) {
            return Err(value_err!(
                "value to T_phase_determination_pure_or_pseudopure is invalid"
            ));
        }
        let fluid = self.core.fluid.clone();
        let t_crit = fluid.t_critical();
        let p_crit = fluid.p_critical();
        let rho_crit = fluid.rhomolar_critical();
        if other == Param::P && self.has_melting_line() {
            self.check_melting()?;
        }
        let t = self.core.t;
        if t < t_crit && self.core.p > p_crit {
            self.core.phase = Phase::SupercriticalLiquid;
        } else if (t - t_crit).abs() < 10.0 * DBL_EPSILON {
            self.core.phase = match other {
                Param::Dmolar => {
                    if (self.core.rhomolar - rho_crit).abs() < 10.0 * DBL_EPSILON {
                        Phase::CriticalPoint
                    } else if self.core.rhomolar > rho_crit {
                        Phase::SupercriticalLiquid
                    } else {
                        Phase::SupercriticalGas
                    }
                }
                Param::P => {
                    if (self.core.p - p_crit).abs() < 10.0 * DBL_EPSILON {
                        Phase::CriticalPoint
                    } else if self.core.p > p_crit {
                        Phase::SupercriticalLiquid
                    } else {
                        Phase::SupercriticalGas
                    }
                }
                _ => {
                    return Err(value_err!(
                        "T=Tcrit; invalid input for other to T_phase_determination_pure_or_pseudopure"
                    ));
                }
            };
        } else if t < t_crit {
            if self.superanc_enabled() {
                let sa = fluid.superanc.as_ref().unwrap();
                let rho_l = sa.rho(t, 0);
                let rho_v = sa.rho(t, 1);
                let psat = sa.p(t);
                self.core.c.rho_l_anc = Some(rho_l);
                self.core.c.rho_v_anc = Some(rho_v);
                self.core.c.rho_l_molar = Some(rho_l);
                self.core.c.rho_v_molar = Some(rho_v);
                if other == Param::P {
                    if (psat / value - 1.0).abs() < 1e-6 {
                        return Err(saturation_err!(
                            "Saturation pressure [{} Pa] corresponding to T [{} K] is within 1e-4 % of given p [{} Pa]",
                            g(psat),
                            g(t),
                            g(value)
                        ));
                    } else if value < psat {
                        self.core.phase = Phase::Gas;
                        self.core.q = -1000.0;
                    } else if value > psat {
                        self.core.phase = Phase::Liquid;
                        self.core.q = 1000.0;
                    }
                    return Ok(());
                }
                if other == Param::Dmolar {
                    let q = (1.0 / value - 1.0 / rho_l) / (1.0 / rho_v - 1.0 / rho_l);
                    if q <= 0.0 {
                        self.core.phase = Phase::Liquid;
                        self.core.q = -1000.0;
                    } else if q >= 1.0 {
                        self.core.phase = Phase::Gas;
                        self.core.q = 1000.0;
                    } else {
                        self.core.phase = Phase::TwoPhase;
                        self.core.p = psat;
                        self.core.q = q;
                        self.sat_l.update_dmolar_t_imposed(rho_l, t)?;
                        self.sat_v.update_dmolar_t_imposed(rho_v, t)?;
                    }
                    self.core.rhomolar = value;
                    return Ok(());
                }
                return Err(value_err!("bad input for other"));
            }
            // Ancillary-based (pseudo-pure)
            match other {
                Param::P => {
                    let p_l = fluid.anc.p_l.evaluate(t)?;
                    let p_v = fluid.anc.p_v.evaluate(t)?;
                    let p_vap = 0.98 * p_v;
                    let p_liq = 1.02 * p_l;
                    if value < p_vap {
                        self.core.phase = Phase::Gas;
                        self.core.q = -1000.0;
                        return Ok(());
                    } else if value > p_liq {
                        self.core.phase = Phase::Liquid;
                        self.core.q = 1000.0;
                        return Ok(());
                    } else if !fluid.is_pure() {
                        if value > p_l {
                            self.core.phase = Phase::Liquid;
                            self.core.q = 1000.0;
                            return Ok(());
                        } else if value < p_v {
                            self.core.phase = Phase::Gas;
                            self.core.q = -1000.0;
                            return Ok(());
                        } else {
                            return Err(value_err!(
                                "Two-phase inputs not supported for pseudo-pure for now"
                            ));
                        }
                    }
                }
                Param::Dmolar => {
                    let rv_anc = fluid.anc.rho_v.evaluate(t)?;
                    let rl_anc = fluid.anc.rho_l.evaluate(t)?;
                    self.core.c.rho_v_anc = Some(rv_anc);
                    self.core.c.rho_l_anc = Some(rl_anc);
                    let rho_vap = 0.95 * rv_anc;
                    let rho_liq = 1.05 * rl_anc;
                    if value < rho_vap {
                        self.core.phase = Phase::Gas;
                        return Ok(());
                    } else if value > rho_liq {
                        self.core.phase = Phase::Liquid;
                        return Ok(());
                    }
                    let qanc = (1.0 / value - 1.0 / rl_anc) / (1.0 / rv_anc - 1.0 / rl_anc);
                    if value > 0.95 * rho_liq || value < 1.05 * rho_vap {
                        self.core.phase = Phase::Liquid;
                        self.core.q = -1000.0;
                        self.core.update_dmolar_t_direct(value, t)?;
                        let p_l = fluid.anc.p_l.evaluate(t)?;
                        if qanc < 0.01
                            && self.core.p > p_l * 1.05
                            && self
                                .core
                                .first_partial_deriv(Param::P, Param::Dmolar, Param::T)?
                                > 0.0
                            && self.core.second_partial_deriv(
                                Param::P,
                                Param::Dmolar,
                                Param::T,
                                Param::Dmolar,
                                Param::T,
                            )? > 0.0
                        {
                            self.core.phase = Phase::Liquid;
                            self.core.q = -1000.0;
                            return Ok(());
                        } else if qanc > 1.01 {
                            // fall through to the full saturation calculation
                        } else {
                            self.core.phase = Phase::Unknown;
                            self.core.p = HUGE;
                        }
                    }
                }
                _ => {
                    return Err(value_err!(
                        "invalid input for other to T_phase_determination_pure_or_pseudopure"
                    ));
                }
            }
            // Full saturation calculation at T
            let mut tmp = HeosState::new(fluid.clone());
            tmp.saturation_t_pure(t)?;
            if other == Param::P {
                if value > tmp.sat_l.p * (1e-6 + 1.0) {
                    self.core.phase = Phase::Liquid;
                    self.core.q = -1000.0;
                    return Ok(());
                } else if value < tmp.sat_v.p * (1.0 - 1e-6) {
                    self.core.phase = Phase::Gas;
                    self.core.q = 1000.0;
                    return Ok(());
                }
                return Err(saturation_err!(
                    "Saturation pressure [{} Pa] corresponding to T [{} K] is within 1e-4 % of given p [{} Pa]",
                    g(tmp.sat_l.p),
                    g(t),
                    g(value)
                ));
            }
            let q = tmp.quality_from(other, value)?;
            let (rl, tl, rv, tv, pl, pv) = (
                tmp.sat_l.rhomolar,
                tmp.sat_l.t,
                tmp.sat_v.rhomolar,
                tmp.sat_v.t,
                tmp.sat_l.p,
                tmp.sat_v.p,
            );
            self.sat_l.update_dmolar_t_imposed(rl, tl)?;
            self.sat_v.update_dmolar_t_imposed(rv, tv)?;
            self.core.c.rho_l_molar = Some(rl);
            self.core.c.rho_v_molar = Some(rv);
            if q < 0.0 {
                self.core.phase = Phase::Liquid;
                self.core.q = -1.0;
                return Ok(());
            } else if q > 1.0 {
                self.core.phase = Phase::Gas;
                self.core.q = 1.0;
                return Ok(());
            }
            self.core.phase = Phase::TwoPhase;
            self.core.q = q;
            self.core.p = q * pv + (1.0 - q) * pl;
            self.core.rhomolar = 1.0 / (q / rv + (1.0 - q) / rl);
        } else if t > t_crit && t > fluid.eos.ttriple {
            self.core.q = 1e9;
            self.core.phase = match other {
                Param::P => {
                    if self.core.p > p_crit {
                        Phase::Supercritical
                    } else {
                        Phase::SupercriticalGas
                    }
                }
                Param::Dmolar => {
                    if self.core.rhomolar > rho_crit {
                        Phase::SupercriticalLiquid
                    } else {
                        Phase::SupercriticalGas
                    }
                }
                _ => return Err(value_err!("supercritical temp but other invalid for now")),
            };
        } else {
            return Err(value_err!(
                "For now, we don't support T [{} K] below Ttriple [{} K]",
                g(t),
                g(fluid.eos.ttriple)
            ));
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // Flashes
    // ------------------------------------------------------------------

    /// `PT_flash` (pure / pseudo-pure).
    pub(crate) fn pt_flash(&mut self) -> Result<()> {
        if let Some(imposed) = self.core.imposed {
            self.core.phase = imposed;
        } else {
            let f = &self.core.fluid;
            if self.core.t < 0.9 * f.eos.ttriple + 0.1 * f.t_max_sat() {
                let t = self.core.t;
                self.p_phase_determination(Param::T, t)?;
            } else {
                let p = self.core.p;
                self.t_phase_determination(Param::P, p)?;
            }
            if !self.core.phase.is_homogeneous() {
                return Err(value_err!("twophase not implemented yet"));
            }
        }
        let (t, p) = (self.core.t, self.core.p);
        self.core.rhomolar = self.core.solver_rho_tp(t, p, -1.0)?;
        self.core.q = -1.0;
        Ok(())
    }

    /// `QT_flash` (pure / pseudo-pure).
    pub(crate) fn qt_flash(&mut self) -> Result<()> {
        let t = self.core.t;
        let q = self.core.q;
        let fluid = self.core.fluid.clone();
        if self.superanc_enabled() {
            let sa = fluid.superanc.as_ref().unwrap();
            if t > sa.tcrit_num {
                return Err(value_err!(
                    "Temperature to QT_flash [{t} K] may not be above the numerical critical point of {} K",
                    sa.tcrit_num
                ));
            }
            let rho_l = sa.rho(t, 0);
            let rho_v = sa.rho(t, 1);
            let p = sa.p(t);
            self.sat_l.update_tdp_unchecked(t, rho_l, p)?;
            self.sat_v.update_tdp_unchecked(t, rho_v, p)?;
            self.core.p = p;
            self.core.rhomolar = 1.0 / (q / rho_v + (1.0 - q) / rho_l);
            self.core.phase = Phase::TwoPhase;
            return Ok(());
        }
        let tmax_sat = fluid.t_max_sat() + 1e-13;
        let tmin_sat = fluid.eos.sat_min_liquid.t.max(fluid.eos.sat_min_vapor.t) - 1e-13;
        if (t - tmax_sat).abs() < 1e-6 {
            let rc = fluid.rhomolar_critical();
            self.sat_l.update_dmolar_t_imposed(rc, t)?;
            self.sat_v.update_dmolar_t_imposed(rc, t)?;
            self.core.rhomolar = rc;
            self.core.p = 0.5 * self.sat_v.p + 0.5 * self.sat_l.p;
        } else if !is_in_closed_range(tmin_sat - 0.1, tmax_sat, t) {
            return Err(value_err!(
                "Temperature to QT_flash [{} K] must be in range [{} K, {} K]",
                t,
                tmin_sat - 0.1,
                tmax_sat
            ));
        } else if !fluid.eos.pseudo_pure {
            return Err(HeosError::NotImplemented(
                "saturation solver without superancillary".into(),
            ));
        } else if q.abs() < DBL_EPSILON {
            self.core.p = fluid.anc.p_l.evaluate(t)?;
            let rho_anc = fluid.anc.rho_l.evaluate(t)?;
            let p = self.core.p;
            self.sat_l.update_tp_guessrho(t, p, rho_anc)?;
            self.core.rhomolar = self.sat_l.rhomolar;
        } else if (q - 1.0).abs() < DBL_EPSILON {
            self.core.p = fluid.anc.p_v.evaluate(t)?;
            let rho_anc = fluid.anc.rho_v.evaluate(t)?;
            let p = self.core.p;
            self.sat_v.update_tp_guessrho(t, p, rho_anc)?;
            self.core.rhomolar = self.sat_v.rhomolar;
        } else {
            return Err(value_err!(
                "For pseudo-pure fluid, quality must be equal to 0 or 1.  Two-phase quality is not defined"
            ));
        }
        self.core.phase = Phase::TwoPhase;
        Ok(())
    }

    /// `PQ_flash` (pure / pseudo-pure).
    pub(crate) fn pq_flash(&mut self) -> Result<()> {
        let fluid = self.core.fluid.clone();
        if self.superanc_enabled() {
            let sa = fluid.superanc.as_ref().unwrap();
            if self.core.p > sa.pmax {
                return Err(value_err!(
                    "Pressure to PQ_flash [{} Pa] may not be above the numerical critical point of {} Pa",
                    self.core.p,
                    sa.pmax
                ));
            }
            let t = sa.t_from_p(self.core.p)?;
            let rho_l = sa.rho(t, 0);
            let rho_v = sa.rho(t, 1);
            let p = self.core.p;
            self.sat_l.update_tdp_unchecked(t, rho_l, p)?;
            self.sat_v.update_tdp_unchecked(t, rho_v, p)?;
            self.core.t = t;
            self.core.p = p;
            let q = self.core.q;
            self.core.rhomolar = 1.0 / (q / self.sat_v.rhomolar + (1.0 - q) / self.sat_l.rhomolar);
            self.core.phase = Phase::TwoPhase;
            return Ok(());
        }
        if fluid.eos.pseudo_pure {
            let p = self.core.p;
            let tl = fluid.anc.p_l.invert(p)?;
            let tv = fluid.anc.p_v.invert(p)?;
            self.core.c.t_l_anc = Some(tl);
            self.core.c.t_v_anc = Some(tv);
            let rho_l = fluid.anc.rho_l.evaluate(tl)?;
            let rho_v = fluid.anc.rho_v.evaluate(tv)?;
            self.sat_l.update_tp_guessrho(tl, p, rho_l)?;
            self.sat_v.update_tp_guessrho(tv, p, rho_v)?;
            let q = self.core.q;
            self.core.phase = Phase::TwoPhase;
            self.core.p = q * self.sat_v.p + (1.0 - q) * self.sat_l.p;
            self.core.t = q * self.sat_v.t + (1.0 - q) * self.sat_l.t;
            self.core.rhomolar = 1.0 / (q / self.sat_v.rhomolar + (1.0 - q) / self.sat_l.rhomolar);
            return Ok(());
        }
        Err(HeosError::NotImplemented(
            "saturation solver without superancillary".into(),
        ))
    }

    /// `DHSU_T_flash` for other = Dmolar (no imposed phase).
    pub(crate) fn dhsu_t_flash(&mut self, other: Param) -> Result<()> {
        if let Some(imp) = self.core.imposed {
            let rho = self.core.rhomolar;
            let t = self.core.t;
            let _ = imp;
            return self.core.update_dmolar_t_imposed(rho, t);
        }
        let value = self.value_of(other);
        self.t_phase_determination(other, value)?;
        if (other == Param::Dmolar || self.core.phase.is_homogeneous()) && !valid(self.core.p) {
            self.core.calc_pressure();
            self.core.q = -1.0;
        }
        if self.core.phase != Phase::TwoPhase {
            self.core.recalculate_singlephase_phase();
        }
        Ok(())
    }

    /// `HSU_P_flash`.
    pub(crate) fn hsu_p_flash(&mut self, other: Param) -> Result<()> {
        let value = match other {
            Param::Smolar => self.smolar()?,
            Param::Hmolar => self.hmolar()?,
            Param::Umolar => self.umolar()?,
            _ => return Err(value_err!("Input for other is invalid")),
        };
        let saturation_called = self.p_phase_determination(other, value)?;
        if !self.core.phase.is_homogeneous() {
            return Ok(());
        }
        let fluid = self.core.fluid.clone();
        let p = self.core.p;
        let (tmin, tmax);
        let mut full_range = None;
        match self.core.phase {
            Phase::Gas => {
                tmax = 1.5 * fluid.eos.tmax;
                if p < fluid.eos.ptriple {
                    tmin = fluid.eos.tmin.max(fluid.eos.ttriple);
                } else if self.superanc_enabled() {
                    let sa = fluid.superanc.as_ref().unwrap();
                    if p > sa.pmax {
                        return Err(value_err!(
                            "Pressure to PQ_flash [{p} Pa] may not be above the numerical critical point of {} Pa",
                            sa.pmax
                        ));
                    }
                    tmin = sa.t_from_p(p)?;
                } else if saturation_called {
                    tmin = self.sat_v.t;
                } else {
                    tmin = self.core.c.t_v_anc.unwrap_or(0.0) - 0.01;
                }
            }
            Phase::Liquid => {
                tmin = match &fluid.anc.melting_line {
                    Some(m) if p > m.pmin => m.t_of_p(p)? - 1e-3,
                    _ => fluid.eos.tmin - 1e-3,
                };
                if self.superanc_enabled() {
                    let sa = fluid.superanc.as_ref().unwrap();
                    if p > sa.pmax {
                        return Err(value_err!(
                            "Pressure to PQ_flash [{p} Pa] may not be above the numerical critical point of {} Pa",
                            sa.pmax
                        ));
                    }
                    tmax = sa.t_from_p(p)?;
                } else if saturation_called {
                    tmax = self.sat_l.t;
                } else {
                    tmax = self.core.c.t_l_anc.unwrap_or(0.0) + 0.01;
                }
            }
            Phase::SupercriticalLiquid | Phase::SupercriticalGas | Phase::Supercritical => {
                let mut hi = 1.5 * fluid.eos.tmax;
                let mut lo = match &fluid.anc.melting_line {
                    Some(m) if p > m.pmin => m.t_of_p(p)? - 1e-3,
                    _ => fluid.eos.tmin - 1e-3,
                };
                // At p = pc exactly (see p_phase_determination) bracket on
                // the side of Tc where the root lies, as CoolProp's saturation
                // branch does with T_sat(pc) = Tc.
                // y(T, pc) is monotonic and equals y_crit at Tc, so the root
                // is in that half; the full-range bracket straddles the
                // critical point, where the (T, p) density solve and the
                // fallbacks fail (as they do for CoolProp at pc·(1 + 1 ulp)).
                // The side is decided by the same (T, p) evaluation the
                // residual uses, y(Tc, pc), so that a state at the critical
                // point itself is bracketed consistently.
                if self.superanc_enabled() && p == fluid.p_max_sat() {
                    full_range = Some((lo, hi));
                    let tc = fluid.t_critical();
                    let mut probe = HeosState::new(fluid.clone());
                    let y_tc = probe
                        .update(crate::InputPair::PT, p, tc)
                        .and_then(|_| keyed(&mut probe, other));
                    match y_tc {
                        Ok(y) if value >= y => lo = tc,
                        Ok(_) => hi = tc,
                        Err(_) => {}
                    }
                }
                tmin = lo;
                tmax = hi;
            }
            _ => return Err(value_err!("Not a valid homogeneous state")),
        }
        let phase = self.core.phase;
        let mut res = self.hsu_p_flash_singlephase_brent(other, value, tmin, tmax, phase);
        // At p = pc the half-range bracket can still fail for states at the
        // critical point itself (the (T, p) density solve just above Tc);
        // the full supercritical range then sometimes succeeds.
        if let (Err(_), Some((lo, hi))) = (&res, full_range) {
            self.core.p = p;
            self.core.phase = phase;
            self.core.unspecify_phase();
            if self
                .hsu_p_flash_singlephase_brent(other, value, lo, hi, phase)
                .is_ok()
            {
                res = Ok(());
            }
        }
        if let Err(e) = res {
            return Err(value_err!(
                "unable to solve 1phase PY flash with Tmin={}, Tmax={} due to error: {}",
                g(tmin),
                g(tmax),
                e
            ));
        }
        self.core.q = -1.0;
        self.core.recalculate_singlephase_phase();
        Ok(())
    }

    fn hsu_p_flash_singlephase_brent(
        &mut self,
        other: Param,
        value: f64,
        tmin: f64,
        tmax: f64,
        phase: Phase,
    ) -> Result<()> {
        if !valid(self.core.p) {
            return Err(value_err!(
                "value for p in HSU_P_flash_singlephase_Brent is invalid"
            ));
        }
        if !valid(value) {
            return Err(value_err!(
                "value for other in HSU_P_flash_singlephase_Brent is invalid"
            ));
        }
        let p = self.core.p;
        if matches!(self.core.phase, Phase::Liquid | Phase::Gas) {
            let ph = self.core.phase;
            self.core.specify_phase(ph);
        }
        let mut r = PyResid {
            st: self,
            p,
            value,
            other,
            iter: 0,
            eos0: -HUGE,
            eos1: -HUGE,
            rho: HUGE,
            rho0: HUGE,
            rho1: HUGE,
            tmin,
            tmax,
        };
        // These two evaluations are outside CoolProp's try block.
        let resid_tmin = r.call(tmin)?;
        let rho_tmin = r.st.core.rhomolar;
        let resid_tmax = r.call(tmax)?;
        let rho_tmax = r.st.core.rhomolar;
        let use_min = resid_tmin.abs() < resid_tmax.abs();
        let tstart = if use_min { tmin } else { tmax };
        let rhostart = if use_min { rho_tmin } else { rho_tmax };

        let main: Result<()> = if resid_tmin * resid_tmax < 0.0 {
            r.iter = 0;
            let res = {
                let mut f = |t: f64| r.call(t);
                toms748(
                    &mut f,
                    tmin,
                    tmax,
                    resid_tmin,
                    resid_tmax,
                    eps_tolerance(44),
                    100,
                )
            };
            match res {
                Err(e) => Err(e),
                Ok(_) if !is_in_closed_range(tmin, tmax, r.st.core.t) => Err(value_err!(
                    "TOMS748 method yielded out of bound T of {}",
                    g(r.st.core.t)
                )),
                Ok(_) => Ok(()),
            }
        } else {
            r.iter = 0;
            match halley(&mut r, tstart, 1e-12, 100, 1e-12, 1.0) {
                Err(e) => Err(e),
                Ok(_)
                    if !is_in_closed_range(tmin, tmax, r.st.core.t) || r.st.core.phase != phase =>
                {
                    Err(value_err!(
                        "Halley's method was unable to find a solution in HSU_P_flash_singlephase_Brent"
                    ))
                }
                Ok(_) => Ok(()),
            }
        };
        let err = match main {
            Ok(()) => {
                r.st.core.unspecify_phase();
                r.st.core.recalculate_singlephase_phase();
                return Ok(());
            }
            Err(e) => e,
        };
        let pc = r.st.core.fluid.p_critical();
        // CoolProp tests the state's current `_p` here, which is NaN when the
        // failing evaluation left the state invalid; the 2-D Newton fallback
        // then runs even at supercritical pressures.
        let p_now = r.st.core.p;
        let nd: Result<()> = if 0.95 * pc > p_now || p_now > pc {
            Err(err)
        } else {
            match nd_newton_2d(r.st, p, value, other, tstart, rhostart) {
                Err(e) => Err(e),
                Ok(())
                    if !is_in_closed_range(tmin, tmax, r.st.core.t) || r.st.core.phase != phase =>
                {
                    Err(value_err!(
                        "2D Newton method was unable to find a solution in HSU_P_flash_singlephase_Brent"
                    ))
                }
                Ok(()) => Ok(()),
            }
        };
        let e = match nd {
            Ok(()) => {
                r.st.core.unspecify_phase();
                r.st.core.recalculate_singlephase_phase();
                return Ok(());
            }
            Err(e) => e,
        };
        r.st.core.unspecify_phase();
        let (eos0, eos1) = (r.eos0, r.eos1);
        let (name, units) = match other {
            Param::Hmolar => ("Hmolar", "J/mol"),
            Param::Smolar => ("Smolar", "J/mol/K"),
            _ => ("Umolar", "J/mol"),
        };
        if eos1 > eos0 && value > eos1 {
            return Err(value_err!(
                "HSU_P_flash_singlephase_Brent could not find a solution because {name} [{} {units}] is above the maximum value of {} {units}",
                g(value),
                g12(eos1)
            ));
        }
        if eos1 > eos0 && value < eos0 {
            return Err(value_err!(
                "HSU_P_flash_singlephase_Brent could not find a solution because {name} [{} {units}] is below the minimum value of {} {units}",
                g(value),
                g12(eos0)
            ));
        }
        Err(e)
    }

    /// `HSU_D_flash` (D given and one of H, S, U).
    pub(crate) fn hsu_d_flash(&mut self, other: Param) -> Result<()> {
        let fluid = self.core.fluid.clone();
        let rho_l_tr = fluid.triple_liquid.rhomolar;
        let rho_v_tr = fluid.triple_vapor.rhomolar;
        let rho = self.core.rhomolar;
        let value = self.value_of(other);
        let tmax15 = fluid.eos.tmax * 1.5;
        let y_nocache = |c: &Core, t: f64, r: f64| -> Result<f64> {
            match other {
                Param::Smolar => c.calc_smolar_nocache(t, r),
                Param::Hmolar => c.calc_hmolar_nocache(t, r),
                Param::Umolar => c.calc_umolar_nocache(t, r),
                Param::P => Ok(c.calc_pressure_nocache(t, r)),
                _ => Err(value_err!("Input is invalid")),
            }
        };
        if rho >= rho_v_tr && rho <= rho_l_tr {
            let tl_tr = fluid.triple_liquid.t;
            let tv_tr = fluid.triple_vapor.t;
            let yl = y_nocache(&self.core, tl_tr, rho_l_tr)?;
            let yv = y_nocache(&self.core, tv_tr, rho_v_tr)?;
            let y_solid =
                (yv - yl) / (1.0 / rho_v_tr - 1.0 / rho_l_tr) * (1.0 / rho - 1.0 / rho_l_tr) + yl;
            if value < y_solid {
                return Err(value_err!(
                    "Other input [{}:{}] is solid",
                    other_index(other),
                    g(value)
                ));
            }
            let mut omega = 1.0;
            let mut max_iter = 200;
            let mut use_liq = false;
            for i_try in 0..7 {
                use_liq = rho > fluid.rhomolar_critical();
                match self.saturation_d_pure(rho, use_liq, omega, max_iter) {
                    Ok(()) => break,
                    Err(e) => {
                        omega /= 2.0;
                        max_iter *= 2;
                        if i_try >= 6 {
                            return Err(e);
                        }
                    }
                }
            }
            let sat = if use_liq {
                &mut self.sat_l
            } else {
                &mut self.sat_v
            };
            let sat_y = Self::sat_value(sat, other)?;
            let sat_t = sat.t;
            if value > sat_y {
                self.core.specify_phase(Phase::Gas);
                let mut r = DResid {
                    core: &mut self.core,
                    rho,
                    value,
                    other,
                    tmin: sat_t,
                    tmax: tmax15,
                };
                let t = match halley(&mut r, 0.5 * (sat_t + tmax15), 1e-10, 100, 1e-12, 1.0) {
                    Ok(t) => t,
                    Err(_) => brent(&mut r, sat_t, tmax15, DBL_EPSILON, 1e-12, 100)?,
                };
                self.core.t = t;
                self.core.q = 10000.0;
                self.core.p = self
                    .core
                    .calc_pressure_nocache(self.core.t, self.core.rhomolar);
                self.core.unspecify_phase();
                self.core.recalculate_singlephase_phase();
            } else {
                if other == Param::P {
                    return Err(HeosError::NotImplemented("DP two-phase flash".into()));
                }
                self.hsu_d_flash_twophase(rho, other, value)?;
                self.core.phase = Phase::TwoPhase;
            }
        } else if rho < rho_v_tr {
            let tv_tr = fluid.triple_vapor.t;
            let y = y_nocache(&self.core, tv_tr, rho)?;
            if value > y {
                self.core.specify_phase(Phase::Gas);
                self.core.phase = Phase::Gas;
                let mut r = DResid {
                    core: &mut self.core,
                    rho,
                    value,
                    other,
                    tmin: tv_tr,
                    tmax: tmax15,
                };
                let t = match halley(&mut r, 0.5 * (tv_tr + tmax15), DBL_EPSILON, 100, 1e-12, 1.0) {
                    Ok(t) => t,
                    Err(_) => brent(&mut r, tv_tr, tmax15, DBL_EPSILON, 1e-12, 100)?,
                };
                self.core.t = t;
                self.core.q = 10000.0;
                self.core.calc_pressure();
            } else {
                return Err(value_err!("D < DLtriple {} {}", g(value), g(y)));
            }
        } else {
            let tl_tr = fluid.eos.ttriple;
            let y = y_nocache(&self.core, tl_tr, rho)?;
            if value > y {
                self.core.specify_phase(Phase::Gas);
                self.core.phase = Phase::Liquid;
                let mut r = DResid {
                    core: &mut self.core,
                    rho,
                    value,
                    other,
                    tmin: tl_tr,
                    tmax: tmax15,
                };
                let t = match halley(&mut r, 0.5 * (tl_tr + tmax15), DBL_EPSILON, 100, 1e-12, 1.0) {
                    Ok(t) => t,
                    Err(_) => brent(&mut r, tl_tr, tmax15, DBL_EPSILON, 1e-12, 100)?,
                };
                self.core.t = t;
                self.core.q = 10000.0;
                self.core.calc_pressure();
            } else {
                return Err(value_err!("D < DLtriple {} {}", g(value), g(y)));
            }
        }
        if self.core.phase != Phase::TwoPhase {
            self.core.recalculate_singlephase_phase();
        }
        Ok(())
    }

    fn hsu_d_flash_twophase(&mut self, rho_spec: f64, other: Param, value: f64) -> Result<()> {
        let fluid = self.core.fluid.clone();
        let tmax_sat = fluid.t_max_sat() - 1e-13;
        let tmin_sat = fluid.eos.sat_min_liquid.t.max(fluid.eos.sat_min_vapor.t) - 1e-13;
        let mut qd = HUGE;
        {
            let st = &mut *self;
            let mut f = crate::numerics::Fn1(|t: f64| -> Result<f64> {
                st.update(crate::InputPair::QT, 0.0, t)?;
                qd = (1.0 / rho_spec - 1.0 / st.sat_l.rhomolar)
                    / (1.0 / st.sat_v.rhomolar - 1.0 / st.sat_l.rhomolar);
                let l = Self::sat_value(&mut st.sat_l, other)?;
                let v = Self::sat_value(&mut st.sat_v, other)?;
                let qo = (value - l) / (v - l);
                Ok(qo - qd)
            });
            brent(&mut f, tmin_sat, tmax_sat - 0.01, DBL_EPSILON, 1e-12, 20)?;
        }
        let t = self.core.t;
        self.update(crate::InputPair::QT, qd, t)
    }
}

/// HSU_P_flash_singlephase_Brent residual.
struct PyResid<'a> {
    st: &'a mut HeosState,
    p: f64,
    value: f64,
    other: Param,
    iter: i32,
    eos0: f64,
    eos1: f64,
    rho: f64,
    rho0: f64,
    rho1: f64,
    tmin: f64,
    tmax: f64,
}

impl Resid1D for PyResid<'_> {
    fn call(&mut self, t: f64) -> Result<f64> {
        if self.iter < 2 || (self.rho1 / self.rho0 - 1.0).abs() > 0.05 {
            self.st.update(crate::InputPair::PT, self.p, t)?;
        } else {
            let rho = self.rho;
            self.st.core.update_tp_guessrho(t, self.p, rho)?;
        }
        let eos = keyed(self.st, self.other)?;
        self.rho = self.st.core.rhomolar;
        let r = eos - self.value;
        if self.iter == 0 {
            self.eos0 = eos;
            self.rho0 = self.rho;
        } else if self.iter == 1 {
            self.eos1 = eos;
            self.rho1 = self.rho;
        } else {
            self.eos0 = self.eos1;
            self.eos1 = eos;
            self.rho0 = self.rho1;
            self.rho1 = self.rho;
        }
        self.iter += 1;
        Ok(r)
    }
    fn deriv(&mut self, _t: f64) -> Result<f64> {
        self.st
            .core
            .first_partial_deriv(self.other, Param::T, Param::P)
    }
    fn second_deriv(&mut self, _t: f64) -> Result<f64> {
        self.st
            .core
            .second_partial_deriv(self.other, Param::T, Param::P, Param::T, Param::P)
    }
    fn input_not_in_range(&self, x: f64) -> bool {
        x < self.tmin || x > self.tmax
    }
}

fn keyed(st: &mut HeosState, other: Param) -> Result<f64> {
    match other {
        Param::Hmolar => st.hmolar(),
        Param::Smolar => st.smolar(),
        Param::Umolar => st.umolar(),
        Param::P => Ok(st.core.p),
        _ => Err(value_err!("bad key")),
    }
}

fn other_index(p: Param) -> i32 {
    match p {
        Param::Hmolar => 19,
        Param::Smolar => 22,
        Param::Umolar => 25,
        Param::P => 2,
        _ => -1,
    }
}

/// HSU_D_flash residual (update at fixed density, phase imposed gas).
struct DResid<'a> {
    core: &'a mut Core,
    rho: f64,
    value: f64,
    other: Param,
    tmin: f64,
    tmax: f64,
}

impl Resid1D for DResid<'_> {
    fn call(&mut self, t: f64) -> Result<f64> {
        self.core.update_dmolar_t_direct(self.rho, t)?;
        let eos = match self.other {
            Param::Hmolar => self.core.hmolar_homog()?,
            Param::Smolar => self.core.smolar_homog()?,
            Param::Umolar => self.core.umolar_homog()?,
            _ => self.core.p,
        };
        if self.other == Param::P {
            Ok((eos - self.value) / self.value)
        } else {
            Ok(eos - self.value)
        }
    }
    fn deriv(&mut self, _t: f64) -> Result<f64> {
        let d = self
            .core
            .first_partial_deriv(self.other, Param::T, Param::Dmolar)?;
        Ok(if self.other == Param::P {
            d / self.value
        } else {
            d
        })
    }
    fn second_deriv(&mut self, _t: f64) -> Result<f64> {
        let d = self.core.second_partial_deriv(
            self.other,
            Param::T,
            Param::Dmolar,
            Param::T,
            Param::Dmolar,
        )?;
        Ok(if self.other == Param::P {
            d / self.value
        } else {
            d
        })
    }
    fn input_not_in_range(&self, t: f64) -> bool {
        t < self.tmin || t > self.tmax
    }
}

/// `NDNewtonRaphson_Jacobian` on the (T, ρ) residual of
/// HSU_P_flash_singlephase_Brent (the step is solved with Eigen's
/// column-pivoting Householder QR, as in CoolProp).
fn nd_newton_2d(
    st: &mut HeosState,
    p: f64,
    value: f64,
    other: Param,
    t0: f64,
    rho0: f64,
) -> Result<()> {
    let mut x = [t0, rho0];
    let tol = 1e-12;
    let maxiter = 20;
    let mut iter = 0;
    let mut error: f64 = 999.0;
    while iter == 0 || error.abs() > tol {
        st.core.update_dmolar_t_direct(x[1], x[0])?;
        let j = [
            [
                st.core
                    .first_partial_deriv(Param::P, Param::T, Param::Dmolar)?
                    / p,
                st.core
                    .first_partial_deriv(Param::P, Param::Dmolar, Param::T)?
                    / p,
            ],
            [
                st.core
                    .first_partial_deriv(other, Param::T, Param::Dmolar)?,
                st.core
                    .first_partial_deriv(other, Param::Dmolar, Param::T)?,
            ],
        ];
        let f0 = [(st.core.p - p) / p, keyed(st, other)? - value];
        let v = colpiv_qr_solve2(j, [-f0[0], -f0[1]]);
        let mut max_relchange: f64 = -1.0;
        for i in 0..2 {
            x[i] += v[i];
            let rel = (v[i] / x[i]).abs();
            if x[i].abs() > 1e-16 && rel > max_relchange {
                max_relchange = rel;
            }
        }
        let max_abs = v[0].abs().max(v[1].abs());
        if max_abs < DBL_EPSILON * 100.0 || max_relchange < 1e-12 {
            return Ok(());
        }
        error = (f0[0] * f0[0] + f0[1] * f0[1]).sqrt();
        // Deliberate deviation from CoolProp a3c74302, which records "reached
        // maximum number of iterations", sets T = _HUGE and keeps looping:
        // termination then relies on the next residual evaluation at T = ∞
        // failing (here, as in CoolProp, `post_update` rejects the
        // non-finite pressure with "p is not a valid number") or turning the
        // iterate into NaN (`|NaN| > tol` is false).  Whether the loop ends
        // thus hinges on how the EOS behaves at T = ∞; stop here instead,
        // with a typed error.  The flash fails either way through the same
        // `HSU_P_flash_singlephase_Brent` error cascade; only the inner
        // message differs (no reference row reaches this path).
        if iter > maxiter {
            return Err(HeosError::Solution(format!(
                "2D Newton method reached the maximum number of iterations ({maxiter}) in HSU_P_flash_singlephase_Brent"
            )));
        }
        iter += 1;
    }
    Ok(())
}

/// printf("%g")-style formatting for error messages.
pub(crate) fn g(x: f64) -> String {
    fmt_g(x, 6)
}
fn g12(x: f64) -> String {
    fmt_g(x, 12)
}
fn fmt_g(x: f64, prec: usize) -> String {
    if !x.is_finite() {
        return format!("{x}");
    }
    if x == 0.0 {
        return "0".into();
    }
    let exp = x.abs().dlog10().floor() as i32;
    if exp < -4 || exp >= prec as i32 {
        let s = format!("{:.*e}", prec - 1, x);
        let (m, e) = s.split_once('e').unwrap();
        let m = if m.contains('.') {
            m.trim_end_matches('0').trim_end_matches('.')
        } else {
            m
        };
        let ev: i32 = e.parse().unwrap();
        format!("{m}e{}{:02}", if ev < 0 { '-' } else { '+' }, ev.abs())
    } else {
        let decimals = (prec as i32 - 1 - exp).max(0) as usize;
        let s = format!("{:.*}", decimals, x);
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 2-D Newton run that does not converge within `maxiter` (Nitrogen
    /// liquid branch at 0.95·pc, h = 0 J/mol, started at 0.8·Tc, 0.2·ρc) must
    /// stop with a typed error instead of iterating on.
    #[test]
    fn nd_newton_2d_stops_with_an_error_after_maxiter() {
        let f = crate::Fluid::by_name("Nitrogen").unwrap();
        let (pc, tc, rhoc) = (f.p_critical(), f.t_critical(), f.rhomolar_critical());
        let mut st = HeosState::new(f);
        st.core.specify_phase(Phase::Liquid);
        let r = nd_newton_2d(&mut st, 0.95 * pc, 0.0, Param::Hmolar, 0.8 * tc, 0.2 * rhoc);
        match r {
            Err(HeosError::Solution(m)) => {
                assert!(m.contains("maximum number of iterations"), "{m}")
            }
            other => panic!("expected a Solution error, got {other:?}"),
        }
    }
}
