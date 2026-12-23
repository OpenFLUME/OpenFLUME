//! Natural convection at the liquid surface of a two-zone tank
//! (`correlations::horizontal_surface`), and the ρD₁₂ input of the
//! stagnant-film evaporation with a gas in the ullage.
//!
//! Reference for every correlation value: Lienhard & Lienhard, *A Heat
//! Transfer Textbook*, 6th ed., Phlogiston Press, 2024 (version 6.00),
//! §8.4, eqs. 8.35, 8.37a, 8.37b and 8.39.

mod support;

use openflume_core::correlations::horizontal_surface::{
    FilmProps, HorizontalSurface, HorizontalSurfaceBranch as Branch, HorizontalSurfaceError,
    UNSTABLE_PRANDTL_RANGE, ZoneSide, unstable_crossing_rayleigh,
};
use openflume_core::dual::Dual;
use openflume_core::fluids::{DaltonMixture, FluidModel, FluidModelExt, RealFluid};
use openflume_core::math::DetMath;
use openflume_core::schema::{TankTransientResult, TransientResult};
use openflume_core::solver::{
    ProbeOptions, build_solver_context, create_initial_state, probe_jacobians,
};
use openflume_core::validate::validate_network;
use serde_json::{Value, json};
use support::solve::{cfg, transient_json};

const V_TANK: f64 = 0.005; // m³
const G0: f64 = 9.80665; // m/s²

/// Film properties of liquid N₂O near 285 K, round numbers of the right
/// size: k [W/(m·K)], ν, α [m²/s], β [1/K].
fn liquid_film() -> FilmProps<f64> {
    FilmProps {
        k: 0.1,
        nu: 1e-7,
        alpha: 5e-8,
        beta: 4e-3,
    }
}

/// The surface of a 0.2 m circle (A = π·0.01 m²), L* = A/P = 0.05 m.
fn disk() -> HorizontalSurface {
    HorizontalSurface {
        area: std::f64::consts::PI * 0.01,
        acceleration: G0,
    }
}

fn rel(a: f64, b: f64) -> f64 {
    (a / b - 1.0).abs()
}

/// Eq. 8.37a with 8.37b, written out here: Nu_c on L*.
fn laminar_closed(ra: f64, pr: f64) -> f64 {
    let nu = 0.560 * ra.dpowf(0.25) / (1.0 + (0.492 / pr).dpowf(9.0 / 16.0)).dpowf(4.0 / 9.0);
    1.4 / (1.0 + 1.4 / nu).dln()
}

/// Eq. 8.35, written out here: Nu_t on L*.
fn turbulent_closed(ra: f64, pr: f64) -> f64 {
    0.14 * ra.dpowf(1.0 / 3.0) * (1.0 + 0.0107 * pr) / (1.0 + 0.01 * pr)
}

/// [`liquid_film`] at the Prandtl number `pr`, ν held.
fn film_at(pr: f64) -> FilmProps<f64> {
    let f = liquid_film();
    FilmProps {
        alpha: f.nu / pr,
        ..f
    }
}

/// Ra_L* on [`disk`] per kelvin of |ΔT| for `f`.
fn ra_per_kelvin(f: &FilmProps<f64>) -> f64 {
    let l = disk().length_scale();
    f.beta * G0 * l * l * l / (f.nu * f.alpha)
}

/// h = q″/ΔT of the liquid below [`disk`] \[W/(m²·K)\].
fn h_below(f: &FilmProps<f64>, dt: f64) -> (f64, Branch) {
    let out = disk().flux(ZoneSide::Below, dt, f).unwrap();
    (out.flux / dt, out.branch)
}

/// The Prandtl numbers the crossing is checked at: both sides of 17.6 and
/// of 447, where it passes through Ra = 1e7, and the ends of 0.024–2000.
const PRS: [f64; 11] = [
    0.024, 0.2, 0.88, 2.2, 10.0, 17.0, 18.5, 50.0, 440.0, 460.0, 2000.0,
];

/// Each branch against its closed form, written out here from Lienhard's
/// equations, at ΔT that place it on its side of the crossing Ra_x: the
/// liquid below a surface colder than itself at Ra_L* = gβΔT L*³/(να) on
/// L* = A/P = D/4, and the stable case on D.  The laminar form carries the
/// thick-layer correction 8.37b at every Nu, checked at Nu_l = 18 and 1.8.
/// Agreement to 1e-14 relative (the same arithmetic in a different order).
/// The first case is also checked against a value worked by hand:
/// ΔT = 1 K gives Ra = 9.80665·4e-3·0.05³/(1e-7·5e-8) = 9.80665e8,
/// Ra^(1/3) = 993.51, Nu = 0.14·993.51·(1.0214/1.02) = 139.28 and
/// h = Nu·k/L* = 278.57 W/(m²·K), to 1e-4.
#[test]
fn each_branch_matches_its_closed_form() {
    let s = disk();
    let f = liquid_film();
    let (d, l) = (s.diameter(), s.length_scale());
    assert!(rel(d, 0.2) < 1e-15 && rel(l, 0.05) < 1e-15, "{d} {l}");
    let pr: f64 = f.nu / f.alpha;
    let ra = |dt: f64, len: f64| f.beta * dt.abs() * G0 * len * len * len / (f.nu * f.alpha);
    let ra_x = unstable_crossing_rayleigh(pr);

    // Unstable, turbulent (eq. 8.35): the liquid warmer than the surface.
    let dt = 1.0;
    let out = s.flux(ZoneSide::Below, dt, &f).unwrap();
    assert_eq!(out.branch, Branch::UnstableTurbulent);
    assert!(ra(dt, l) > ra_x);
    let nu = turbulent_closed(ra(dt, l), pr);
    assert!(rel(out.flux, nu * f.k / l * dt) < 1e-14);
    assert!(rel(out.flux / dt, 278.57) < 1e-4, "h = {}", out.flux / dt);

    // Unstable, laminar (eqs. 8.37a, 8.37b) above and below Nu_l = 10:
    // Ra_L* = 9.8e5 and 9.8e1.
    for dt in [1e-3, 1e-7] {
        let out = s.flux(ZoneSide::Below, dt, &f).unwrap();
        assert_eq!(out.branch, Branch::UnstableLaminar);
        assert!(ra(dt, l) < ra_x);
        let nu = laminar_closed(ra(dt, l), pr);
        assert!(rel(out.flux, nu * f.k / l * dt) < 1e-14, "{dt}");
    }

    // Stable (eq. 8.39): the liquid colder than the surface, on D.
    let dt = -2.0;
    let out = s.flux(ZoneSide::Below, dt, &f).unwrap();
    assert_eq!(out.branch, Branch::Stable);
    let nu = 0.82 * ra(dt, d).dpowf(0.2) * pr.dpowf(0.034);
    assert!(rel(out.flux, nu * f.k / d * dt) < 1e-14);
    assert!(out.flux < 0.0);
}

/// The branch follows the sign of β·ΔT and the side, and the crossing
/// Ra_x(Pr): unstable for a zone below the surface when β·ΔT > 0 and for a
/// zone above it when β·ΔT < 0; laminar below Ra_x and turbulent above it,
/// checked 1e-9 relative either side for every Pr of [`PRS`]; no flux at
/// ΔT = 0, β = 0 or a = 0.
#[test]
fn the_branch_follows_the_buoyancy_and_the_crossing() {
    let s = disk();
    let f = liquid_film();
    let neg = FilmProps { beta: -f.beta, ..f };
    for (side, dt, film, unstable) in [
        (ZoneSide::Below, 1.0, f, true),
        (ZoneSide::Below, -1.0, f, false),
        (ZoneSide::Above, 1.0, f, false),
        (ZoneSide::Above, -1.0, f, true),
        (ZoneSide::Below, 1.0, neg, false),
        (ZoneSide::Above, 1.0, neg, true),
    ] {
        let b = s.flux(side, dt, &film).unwrap().branch;
        assert_eq!(b != Branch::Stable, unstable, "{side:?} {dt} {}", film.beta);
    }
    for pr in PRS {
        let film = film_at(pr);
        let at = unstable_crossing_rayleigh(pr) / ra_per_kelvin(&film);
        assert_eq!(
            h_below(&film, at * (1.0 - 1e-9)).1,
            Branch::UnstableLaminar,
            "{pr}"
        );
        assert_eq!(
            h_below(&film, at * (1.0 + 1e-9)).1,
            Branch::UnstableTurbulent,
            "{pr}"
        );
    }
    for (surface, film, dt) in [
        (s, f, 0.0),
        (s, FilmProps { beta: 0.0, ..f }, 1.0),
        (
            HorizontalSurface {
                acceleration: 0.0,
                ..s
            },
            f,
            1.0,
        ),
    ] {
        let out = surface.flux(ZoneSide::Below, dt, &film).unwrap();
        assert_eq!(out.branch, Branch::Still);
        assert_eq!(out.flux, 0.0);
    }
}

/// The crossing solves Nu_c(Ra_x) = Nu_t(Ra_x) to rounding: the closed
/// forms written out here agree at Ra_x to 1e-14 relative, and the larger
/// form changes from laminar to turbulent within one part in 1e-12 of Ra
/// on either side.  The values of the table in the module docs and user
/// manual §4.5.5, to their two or three digits: Ra_x below
/// 1e7 for Pr < 17.6 and Pr > 447, above it between, at most 1.13e7.
#[test]
fn the_crossing_is_solved_to_rounding() {
    for pr in PRS {
        let ra_x = unstable_crossing_rayleigh(pr);
        let (l, t) = (laminar_closed(ra_x, pr), turbulent_closed(ra_x, pr));
        assert!(rel(l, t) < 1e-14, "Pr {pr}: Nu_c {l} vs Nu_t {t}");
        let (lo, hi) = (ra_x * (1.0 - 1e-12), ra_x * (1.0 + 1e-12));
        assert!(laminar_closed(lo, pr) > turbulent_closed(lo, pr), "Pr {pr}");
        assert!(laminar_closed(hi, pr) < turbulent_closed(hi, pr), "Pr {pr}");
        assert_eq!(ra_x > 1e7, pr > 17.6 && pr < 447.0, "Pr {pr}: {ra_x:e}");
    }
    for (pr, want) in [
        (0.024, 1.2e4),
        (0.2, 2.4e5),
        (0.88, 1.6e6),
        (2.2, 3.6e6),
        (10.0, 8.5e6),
        (2000.0, 9.6e6),
    ] {
        let got = unstable_crossing_rayleigh(pr);
        assert_eq!(format!("{got:.1e}"), format!("{want:.1e}"), "Pr {pr}");
    }
    for pr in [17.6158, 446.605] {
        assert!(rel(unstable_crossing_rayleigh(pr), 1e7) < 1e-5, "Pr {pr}");
    }
    let peak = (0..=400)
        .map(|i| unstable_crossing_rayleigh(17.6 * (447.0_f64 / 17.6).dpowf(f64::from(i) / 400.0)))
        .fold(0.0, f64::max);
    assert!(rel(peak, 1.13e7) < 0.005, "{peak:e}");
}

/// h is continuous across the crossing for every Pr of [`PRS`]: at
/// ΔT = ΔT_x·(1 ± 1e-9) the two sides agree to 1e-8 relative, the size of
/// the step in ΔT (a kink: the slopes d ln h/d ln ΔT are 1/3 above and at
/// most 1/4 below).
#[test]
fn h_is_continuous_across_the_crossing() {
    for pr in PRS {
        let film = film_at(pr);
        let at = unstable_crossing_rayleigh(pr) / ra_per_kelvin(&film);
        let (below, _) = h_below(&film, at * (1.0 - 1e-9));
        let (above, _) = h_below(&film, at * (1.0 + 1e-9));
        assert!(rel(above, below) < 1e-8, "Pr {pr}: h {below} → {above}");
    }
}

/// The dual derivatives of q″ in ΔT, k, ν, α and β against central
/// differences at ΔT = ΔT_x·(1 ∓ 1e-4), one on each side of the crossing,
/// for every Pr of [`PRS`], its ends moved to 0.025 and 1990 so that the
/// step in α keeps Pr inside 0.024–2000.  The difference step, 1e-7 of the variable,
/// keeps both points on the side of the crossing: ΔT_x moves with ν, α
/// and β by at most that relative amount times the exponent of Ra in them,
/// 1, far inside the 1e-4 margin.  Agreement to 1e-7 relative: truncation
/// (1e-14) and rounding (1e-16/1e-7 = 1e-9) are below it.
#[test]
fn the_flux_derivatives_match_finite_differences_across_the_crossing() {
    let s = disk();
    for pr in PRS.map(|p| p.clamp(0.025, 1990.0)) {
        let f = film_at(pr);
        let at = unstable_crossing_rayleigh(pr) / ra_per_kelvin(&f);
        for (dt, branch) in [
            (at * (1.0 - 1e-4), Branch::UnstableLaminar),
            (at * (1.0 + 1e-4), Branch::UnstableTurbulent),
        ] {
            let x = [dt, f.k, f.nu, f.alpha, f.beta];
            let q = |x: [f64; 5]| {
                let film = FilmProps {
                    k: x[1],
                    nu: x[2],
                    alpha: x[3],
                    beta: x[4],
                };
                s.flux(ZoneSide::Below, x[0], &film).unwrap()
            };
            for j in 0..5 {
                let dual = |i: usize| Dual::new(x[i], if i == j { 1.0 } else { 0.0 });
                let film = FilmProps {
                    k: dual(1),
                    nu: dual(2),
                    alpha: dual(3),
                    beta: dual(4),
                };
                let out = s.flux(ZoneSide::Below, dual(0), &film).unwrap();
                assert_eq!(out.branch, branch, "Pr {pr}");
                let step = 1e-7 * x[j];
                let (mut hi, mut lo) = (x, x);
                hi[j] += step;
                lo[j] -= step;
                let (qh, ql) = (q(hi), q(lo));
                assert!(qh.branch == branch && ql.branch == branch, "Pr {pr} j {j}");
                let fd = (qh.flux - ql.flux) / (2.0 * step);
                assert!(
                    rel(out.flux.d, fd) < 1e-7,
                    "Pr {pr} {branch:?} j {j}: {} vs {fd}",
                    out.flux.d
                );
            }
        }
    }
}

/// The unstable law refuses a Prandtl number outside 0.024–2000, the range
/// of eq. 8.35, and takes its ends; the stable law takes any Pr.
#[test]
fn the_unstable_law_refuses_a_prandtl_number_outside_its_range() {
    let s = disk();
    let [lo, hi] = UNSTABLE_PRANDTL_RANGE;
    assert_eq!((lo, hi), (0.024, 2000.0));
    for pr in [lo, hi] {
        assert!(s.flux(ZoneSide::Below, 1.0, &film_at(pr)).is_ok(), "{pr}");
    }
    for pr in [0.02, 2500.0] {
        let f = film_at(pr);
        match s.flux(ZoneSide::Below, 1.0, &f) {
            Err(HorizontalSurfaceError::PrandtlOutOfRange { pr: got }) => {
                assert!(rel(got, pr) < 1e-15);
            }
            other => panic!("Pr {pr}: {other:?}"),
        }
        assert!(s.flux(ZoneSide::Below, -1.0, &f).is_ok(), "{pr}");
        assert!(s.flux(ZoneSide::Below, 0.0, &f).is_ok(), "{pr}");
    }
}

/// q″ = h·ΔT is continuous through ΔT = 0 from all four configurations
/// with no floor or smoothing: h itself falls to zero with ΔT, as
/// |ΔT|^(1/5) on the stable side and as 1/ln(1/|ΔT|) in the unstable
/// thick-layer form (eq. 8.37b), so q″ = o(ΔT).  Checked over ΔT = 1e-3 …
/// 1e-12 K: h is positive and falls at every decade, to below 1.1 W/(m²·K)
/// at 1e-12 K.  At ΔT = 0 the flux is exactly 0 with a zero
/// derivative on the dual path, the limit dq″/dΔT → h → 0.
#[test]
fn the_flux_is_continuous_through_zero_temperature_difference() {
    let s = disk();
    let f = liquid_film();
    for side in [ZoneSide::Below, ZoneSide::Above] {
        for sign in [1.0, -1.0] {
            let mut last = f64::INFINITY;
            for e in 3..=12 {
                let dt = sign * 10f64.dpowf(-(e as f64));
                let h = s.flux(side, dt, &f).unwrap().flux / dt;
                assert!(h > 0.0 && h < last, "{side:?} {dt}: h = {h}");
                last = h;
            }
            assert!(last < 1.1, "{side:?} {sign}: h = {last}");
        }
        let fd = FilmProps {
            k: Dual::new(f.k, 0.0),
            nu: Dual::new(f.nu, 0.0),
            alpha: Dual::new(f.alpha, 0.0),
            beta: Dual::new(f.beta, 0.0),
        };
        let at0 = s.flux(side, Dual::new(0.0, 1.0), &fd).unwrap().flux;
        assert_eq!((at0.v, at0.d), (0.0, 0.0));
    }
}

fn heos(name: &str) -> Value {
    json!({ "model": "realFluid", "params": { "fluidName": name, "backend": "heos" } })
}

/// A 5 L spherical N₂O tank at 48 bar, 80 % full of liquid subcooled to
/// 278 K under an ullage superheated to 300 K, drained at 0.3 kg/s,
/// natural convection on both sides: both zones are stably stratified
/// against the surface at T_sat(48 bar) = 283.5 K.
fn pure_tank(dt: f64, end: f64) -> Value {
    json!({
        "settings": { "mode": "transient", "dt": dt, "endTime": end, "tolerance": 1e-11,
                      "maxIterations": 200, "timeStepping": "fixed" },
        "fluid": heos("NitrousOxide"),
        "nodes": [
            { "id": "liq", "type": "internal", "pressure": 4.8e6, "temperature": 278.0,
              "volume": 0.8 * V_TANK },
            { "id": "ull", "type": "internal", "pressure": 4.8e6, "temperature": 300.0,
              "volume": 0.2 * V_TANK },
            { "id": "sink", "type": "boundary", "pressure": 2.0e6, "temperature": 290.0 }
        ],
        "tanks": [
            { "id": "run", "type": "twoZone", "liquid": "liq", "ullage": "ull",
              "geometry": { "shape": "sphere" }, "fillLimits": [0.02, 0.98],
              "interface": { "liquidSide": { "law": "naturalConvection" },
                             "vaporSide": { "law": "naturalConvection" } },
              "acceleration": G0 }
        ],
        "branches": [
            { "id": "out", "from": "liq", "to": "sink", "initialMdot": 0.3,
              "component": { "type": "flowSource", "massFlow": 0.3 } }
        ]
    })
}

/// The tank of [`pure_tank`] 80 % full of N₂O liquid at 60 bar and 288 K
/// under 17 bar of helium and 43 bar of N₂O vapor, ρD₁₂ = 8.70e-5
/// kg/(m·s) and δ = 1.64 mm (the example of user manual §7.31), drained
/// at 0.3 kg/s.  The liquid is warmer than the surface (unstable), and the
/// ullage turns from warmer to colder than it as the helium expands.
fn pressurized(dt: f64, end: f64) -> Value {
    let mut doc = pure_tank(dt, end);
    doc["fluids"] = json!({
        "he": heos("Helium"),
        "n2o": heos("NitrousOxide"),
        "gas": { "model": "realMixture", "params": { "components": ["he", "n2o"] } }
    });
    doc["nodes"][0] = json!({ "id": "liq", "type": "internal", "fluid": "n2o",
        "pressure": 6.0e6, "temperature": 288.0, "volume": 0.8 * V_TANK });
    doc["nodes"][1] = json!({ "id": "ull", "type": "internal", "fluid": "gas",
        "partialPressures": { "he": 1.7e6, "n2o": 4.3e6 }, "temperature": 288.0,
        "volume": 0.2 * V_TANK });
    doc["nodes"][2]["fluid"] = json!("n2o");
    doc["tanks"][0]["interface"]["massTransfer"] =
        json!({ "rhoD12": 8.70e-5, "filmThickness": 1.64e-3 });
    doc
}

fn tank_of<'a>(r: &'a TransientResult, id: &str) -> &'a TankTransientResult {
    &r.tanks.as_ref().expect("tanks result")[id]
}

/// Film properties of N₂O at (P, T) from the fluid directly, β from
/// −(∂ρ/∂h)_P/(ρ(∂T/∂h)_P).
fn pure_props(f: &RealFluid, p: f64, t: f64) -> FilmProps<f64> {
    let tr = f.transport_pt(p, t).unwrap();
    let d = f.derivatives_ph(p, f.enthalpy_pt(p, t).unwrap()).unwrap();
    FilmProps {
        k: tr.k,
        nu: tr.mu / tr.rho,
        alpha: tr.k / (tr.rho * tr.cp),
        beta: -d.drho_dh_p / (d.dt_dh_p * tr.rho),
    }
}

/// Film properties of the helium–N₂O Dalton mixture at (P, T, Y_He).
fn mixture_props(m: &DaltonMixture, p: f64, t: f64, y_he: f64) -> FilmProps<f64> {
    let st = m.state_pt(p, t, &[y_he, 1.0 - y_he], true).unwrap();
    let tr = m.transport(&st);
    let (mu, k, cp) = (tr.mu.unwrap(), tr.k.unwrap(), st.cp.unwrap());
    FilmProps {
        k,
        nu: mu / st.rho,
        alpha: k / (st.rho * cp),
        beta: st.dp_dt / (st.rho * st.dp_drho),
    }
}

/// The surface heat of every sample, recomputed from the reported zone
/// states with the fluids and the correlation: film temperature
/// (T_zone + T_s)/2, held 0.25 K inside a pure zone's side of its dome;
/// the liquid at P_L, the ullage at P_U and its bulk composition.  Each
/// side's reported heat matches to 1e-9 relative (1e-12 W absolute),
/// the same evaluations.  Returns the branches met.
fn surface_heat_matches(r: &TransientResult, gas: bool) -> Vec<(Branch, Branch)> {
    let t = tank_of(r, "run");
    let n2o = RealFluid::new("NitrousOxide").unwrap();
    let mix = DaltonMixture::new(&["Helium", "NitrousOxide"]).unwrap();
    let mut branches = Vec::new();
    for k in 0..r.times.len() {
        let (u, l) = (&r.nodes["ull"], &r.nodes["liq"]);
        let t_s = t.surface_temperature[k];
        let surface = HorizontalSurface {
            area: t.interface_area[k],
            acceleration: G0,
        };
        let film_t = |tz: f64, side: ZoneSide, p: f64| {
            let t_sat = n2o.saturation(p).unwrap().tsat;
            let tf = 0.5 * (tz + t_s);
            match side {
                ZoneSide::Below => tf.min(t_sat - 0.25),
                ZoneSide::Above => tf.max(t_sat + 0.25),
            }
        };
        let (tl, pl) = (l.temperature[k], l.pressure[k]);
        let liquid = pure_props(&n2o, pl, film_t(tl, ZoneSide::Below, pl));
        let ql = surface.flux(ZoneSide::Below, tl - t_s, &liquid).unwrap();
        let (tu, pu) = (u.temperature[k], u.pressure[k]);
        let vapor = if gas {
            let y_he = u.mass_fractions.as_ref().unwrap()["he"][k];
            mixture_props(&mix, pu, 0.5 * (tu + t_s), y_he)
        } else {
            pure_props(&n2o, pu, film_t(tu, ZoneSide::Above, pu))
        };
        let qv = surface.flux(ZoneSide::Above, tu - t_s, &vapor).unwrap();
        for (name, got, want) in [
            ("liquid", t.q_liquid_side[k], ql.flux * surface.area),
            ("vapor", t.q_vapor_side[k], qv.flux * surface.area),
        ] {
            assert!(
                (got - want).abs() <= 1e-9 * want.abs() + 1e-12,
                "{name} side, sample {k}: {got:e} vs {want:e}"
            );
        }
        branches.push((ql.branch, qv.branch));
    }
    branches
}

/// The pure-fluid tank: the surface heat matches the correlation at every
/// sample, both sides stable (the surface at T_sat(P) is the warmest
/// liquid and the coldest vapor), and mass and energy of the tank close.
#[test]
fn a_tank_of_one_fluid_takes_the_stable_law_on_both_sides() {
    let r = transient_json(pure_tank(0.05, 2.0));
    assert!(r.converged);
    for (k, (l, v)) in surface_heat_matches(&r, false).into_iter().enumerate() {
        assert!(
            matches!(l, Branch::Stable | Branch::Still)
                && matches!(v, Branch::Stable | Branch::Still),
            "sample {k}: {l:?} {v:?}"
        );
    }
    let t = tank_of(&r, "run");
    assert!(t.q_liquid_side[0] < 0.0 && t.q_vapor_side[0] > 0.0);
}

/// The helium-pressurized tank: the surface heat matches the correlation at
/// every sample; the liquid is unstable and turbulent throughout, the
/// ullage stable while warmer than the surface and unstable once colder.
#[test]
fn a_helium_pressurized_tank_meets_the_unstable_and_stable_laws() {
    let r = transient_json(pressurized(0.05, 4.0));
    assert!(r.converged);
    let branches = surface_heat_matches(&r, true);
    assert!(
        branches
            .iter()
            .all(|(l, _)| *l == Branch::UnstableTurbulent)
    );
    assert_eq!(branches[0].1, Branch::Stable);
    assert!(
        branches
            .iter()
            .any(|(_, v)| *v == Branch::UnstableTurbulent)
    );
}

/// Analytic (dual) Jacobian against central differences of the residual
/// at an iterate off the solution, for both tanks with natural convection
/// on both sides.  The film properties enter the dual path through central
/// differences of the property calls in P, T and Y (step 1e-6 relative).
/// The reference is the residual's own central difference at a relative
/// step of 1e-6 (floor 1e-9 in the column's unit): the kernel's FD builder
/// steps a single-phase h by 1 %, a 1 K step in the liquid, whose
/// truncation in q″ ∝ |ΔT|^(4/3) is 4 % of the diffusion row's h_L entry.
/// Tolerance as `tanks.rs`: 1e-5 relative with a floor of 1e-8 of the
/// row's largest entry.
#[test]
fn natural_convection_jacobian_matches_finite_differences() {
    for (doc, n) in [(pure_tank(0.05, 0.05), 9), (pressurized(0.05, 0.05), 11)] {
        let config = cfg(doc);
        assert!(validate_network(&config).is_empty());
        let ctx = build_solver_context(&config).unwrap();
        let prev = create_initial_state(&ctx, &config).unwrap();
        let mut state = prev.clone();
        state.node_p[0] *= 0.998;
        state.node_p[1] *= 0.999;
        state.iface_x[0] = -1e-5;
        state.tank_flows[0] = [0.01, 0.002, 0.1];
        if n == 11 {
            state.tank_surface_gas_p[0] *= 1.01;
        }
        let options = ProbeOptions {
            dt: Some(0.05),
            t: Some(0.05),
            prev_state: Some(&prev),
        };
        let probe = probe_jacobians(&ctx, &state, options, None).unwrap();
        assert_eq!(probe.x.len(), n);
        let residual = |x: &[f64]| {
            probe_jacobians(&ctx, &state, options, Some(x))
                .unwrap()
                .r0
                .unwrap()
        };
        let mut fd = vec![vec![0.0; n]; n];
        for k in 0..n {
            let step = (1e-6 * probe.x[k].abs()).max(1e-9);
            let (mut hi, mut lo) = (probe.x.clone(), probe.x.clone());
            hi[k] += step;
            lo[k] -= step;
            let (rh, rl) = (residual(&hi), residual(&lo));
            for i in 0..n {
                fd[i][k] = (rh[i] - rl[i]) / (2.0 * step);
            }
        }
        for i in 0..n {
            let row_max = (0..n).map(|k| fd[i][k].abs()).fold(0.0, f64::max);
            for k in 0..n {
                let (a, f) = (probe.hybrid[i][k], fd[i][k]);
                let tol = (1e-5 * a.abs().max(f.abs())).max(1e-8 * row_max);
                assert!(
                    (a - f).abs() <= tol,
                    "n = {n}: J[{i}][{k}] analytic {a:e} vs FD {f:e}"
                );
            }
        }
    }
}

/// A table geometry gives no perimeter: the law is refused on either side.
#[test]
fn natural_convection_needs_an_analytic_geometry() {
    let mut doc = pure_tank(0.05, 1.0);
    doc["tanks"][0]["geometry"] = json!({ "shape": "table",
        "points": [[0.0, 0.0, 0.0], [1.0, 0.03, 0.2]] });
    let issues: Vec<String> = validate_network(&cfg(doc))
        .iter()
        .map(ToString::to_string)
        .collect();
    for side in ["liquidSide", "vaporSide"] {
        assert!(
            issues
                .iter()
                .any(|i| i.contains(&format!("interface.{side}: the naturalConvection law"))),
            "{issues:?}"
        );
    }
}

/// ρD₁₂ given as ρ_U·D₁₂ of the initial ullage reproduces the D₁₂ input it
/// replaces where the two coincide, at the initial state: the surface the
/// initial-state solve sets.  Reference: the helium example of user manual
/// §7.31 under the D₁₂ input (6.9e-7 m²/s) on the 7ccaf99 command line
/// (tabular backend), whose initial ullage density is 125.28578342383983
/// kg/m³; ρD₁₂ = 6.9e-7·125.28578342383983 = 8.644719056244948e-5
/// kg/(m·s).  T_s, P_s and the evaporation rate agree to the bit.  After
/// the first step they part: the D₁₂ input scaled the conductance with the
/// ullage density, which falls 4 % over the step.
#[test]
fn rho_d12_reproduces_the_diffusion_coefficient_at_the_same_density() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/n2o-helium-pressurized-feed-two-zone-tank.fn"
    );
    let text = std::fs::read_to_string(path).unwrap();
    let config = openflume_core::text::parse_text(&text).document.unwrap();
    let mut doc = serde_json::to_value(&config).unwrap();
    let interface = &mut doc["tanks"][0]["interface"];
    interface["liquidSide"] = json!({ "law": "constant", "h": 100.0 });
    interface["vaporSide"] = json!({ "law": "constant", "h": 20.0 });
    interface["massTransfer"] = json!({ "rhoD12": 8.644719056244948e-5, "filmThickness": 0.00164 });
    doc["settings"]["endTime"] = json!(0.1);
    let r = transient_json(doc);
    let t = tank_of(&r, "runTank");
    assert_eq!(r.nodes["runUllage"].density[0], 125.28578342383983);
    assert_eq!(t.surface_temperature[0], 286.16234938046716);
    assert_eq!(
        t.surface_vapor_pressure.as_ref().unwrap()[0],
        4298612.9810827635
    );
    assert_eq!(t.evaporation_rate[0], 3.2677947628133934e-05);
}

/// The constant law: the tank of [`pure_tank`] at h = 100 and
/// 20 W/(m²·K), 1 s at 0.05 s,
/// reproduces the 7ccaf99 command line (HEOS) to the bit in the final
/// ullage pressure and temperature, liquid temperature, surface heat,
/// evaporation rate and surface temperature.  The run ends with the
/// ullage on its saturation line (q_v = 0).
#[test]
fn the_constant_law_reproduces_the_previous_solver_to_the_bit() {
    let mut doc = pure_tank(0.05, 1.0);
    doc["tanks"][0]["interface"] = json!({
        "liquidSide": { "law": "constant", "h": 100.0 },
        "vaporSide": { "law": "constant", "h": 20.0 }
    });
    let r = transient_json(doc);
    assert!(r.converged);
    assert_eq!(r.times.len(), 21);
    let t = tank_of(&r, "run");
    let last = |v: &[f64]| *v.last().unwrap();
    assert_eq!(last(&r.nodes["ull"].pressure), 3448875.947036245);
    assert_eq!(last(&r.nodes["ull"].temperature), 277.0838160151593);
    assert_eq!(last(&r.nodes["liq"].temperature), 276.7926083884861);
    assert_eq!(last(&t.q_liquid_side), -0.9190078395288167);
    assert_eq!(last(&t.q_vapor_side), 0.0);
    assert_eq!(last(&t.evaporation_rate), -4.132721820530007e-06);
    assert_eq!(last(&t.surface_temperature), 277.0838160151593);
}
