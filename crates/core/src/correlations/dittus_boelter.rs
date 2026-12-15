//! Dittus–Boelter Nu correlation (port of `correlations/dittusBoelter.ts`).

use crate::closure_params::{DEFAULT_CLOSURE_PARAMS, DittusBoelterClosureParams};
use crate::js_compat::{js_max, js_pow};

/// Dittus–Boelter: Nu = C·Re^m·Pr^n (heating exponent n = 0.4 by default; the
/// constants are the calibratable closure parameters — see `closure_params`).
/// Below Re = 2000, laminar Nu = 3.66; above 4000, fully turbulent; smooth
/// linear blend across 2000 → 4000 (regime-boundary numerics — deliberately
/// NOT calibratable).
pub fn dittus_boelter_h(
    g: f64,
    d: f64,
    mu: f64,
    k: f64,
    cp: f64,
    p: &DittusBoelterClosureParams,
) -> f64 {
    let re = (g * d) / mu;
    let pr = (cp * mu) / k;
    let re_turb = js_max(re, 1e-6);
    let nu_turb = p.leading_coefficient
        * js_pow(re_turb, p.reynolds_exponent)
        * js_pow(pr, p.prandtl_exponent);

    let nu_lam = 3.66;
    let nu = if re < 2000.0 {
        nu_lam
    } else if re >= 4000.0 {
        nu_turb
    } else {
        let t = (re - 2000.0) / 2000.0;
        nu_lam * (1.0 - t) + nu_turb * t
    };
    (nu * k) / d
}

/// [`dittus_boelter_h`] with the published default constants.
pub fn dittus_boelter_h_default(g: f64, d: f64, mu: f64, k: f64, cp: f64) -> f64 {
    dittus_boelter_h(g, d, mu, k, cp, &DEFAULT_CLOSURE_PARAMS.dittus_boelter)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::DetMath;

    const D: f64 = 0.03;
    const MU: f64 = 1e-3;
    const K: f64 = 0.6;
    const CP: f64 = 4180.0;

    fn h_at_re(re: f64) -> f64 {
        dittus_boelter_h_default(re * MU / D, D, MU, K, CP)
    }

    #[test]
    fn laminar_below_2000_turbulent_above_4000_linear_blend_between() {
        let pr: f64 = CP * MU / K;
        let turb = |re: f64| 0.023 * re.dpowf(0.8) * pr.dpowf(0.4) * K / D;
        assert_eq!(h_at_re(1000.0), 3.66 * K / D);
        assert!((h_at_re(5000.0) - turb(5000.0)).abs() / turb(5000.0) < 1e-14);
        // midpoint of the blend is the average of laminar and turbulent Nu
        let mid = 0.5 * (3.66 * K / D + turb(3000.0));
        assert!((h_at_re(3000.0) - mid).abs() / mid < 1e-14);
        // continuous at both ends of the blend
        assert!((h_at_re(2000.0) - 3.66 * K / D).abs() < 1e-12);
        assert!((h_at_re(4000.0 - 1e-9) - turb(4000.0)).abs() / turb(4000.0) < 1e-9);
    }

    #[test]
    fn closure_constants_scale_the_turbulent_branch_only() {
        let mut p = DEFAULT_CLOSURE_PARAMS.dittus_boelter;
        p.leading_coefficient *= 2.0;
        let g = 1e5 * MU / D;
        let base = dittus_boelter_h_default(g, D, MU, K, CP);
        assert!((dittus_boelter_h(g, D, MU, K, CP, &p) / base - 2.0).abs() < 1e-14);
        let lam = 1000.0 * MU / D;
        assert_eq!(
            dittus_boelter_h(lam, D, MU, K, CP, &p),
            dittus_boelter_h_default(lam, D, MU, K, CP)
        );
    }
}
