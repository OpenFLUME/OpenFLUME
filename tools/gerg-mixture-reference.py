#!/usr/bin/env python3
"""GERG-2008 reference table for the cross-term envelope of the Dalton
mixture (`openflume_core::fluids::DaltonMixture`,
`crates/core/tests/gerg_envelope.rs`), from CoolProp's HEOS mixture
backend.

CoolProp version: the 7.2.0 wheel (gitrevision 98b3523d), the pure-fluid
equations `openflume-heos` follows.  The 8.1.0 wheel returns the same binary
parameters and the same kept and skipped states, with densities within
2.2e-8 relative and enthalpies within 3.5e-3 J/kg of 7.2.0's on this grid.

Model.  CoolProp's HEOS mixture is the multi-fluid Helmholtz model of
Kunz & Wagner (2012): reducing functions T_r(x), rho_r(x) with the binary
beta/gamma parameters, plus a departure function where one is fitted, over
CoolProp's reference pure-fluid equations (the ones `openflume-heos` ports).
The binary parameters are GERG-2008's; `binaryPairs` in the output records
what `get_mixture_binary_pair_data` returns for each pair (BibTeX key
Kunz-JCED-2012, F = 0: no departure function).  CoolProp has no pair for
helium with ParaHydrogen, so the He-H2 pair uses normal Hydrogen on both
sides; GERG-2008's hydrogen is normal hydrogen.

NORMALIZE_GAS_CONSTANTS is off, so the mixture's molar gas constant is the
mole-fraction mean of the components' own constants.  With that the model
reduces exactly to each pure fluid at x_k = 1 and to Dalton's ideal-gas
mixture at low density, the limits the Rust test uses as anchors.  CoolProp's
mixture enthalpy carries each component's own reference state (its ideal
part is sum x_k h0_k), so h compares directly with the Dalton sum
sum Y_k h_k, with no offset.

Boxes (ullage states of the mixing design, section 1.2, plus the warm
high-pressure class of its section 1.3 table):
  warm     250, 300, 350 K; 1, 10, 50, 100, 200 bar; every pair
  overLN2  He-N2 80, 90, 100 K; 1.5, 3, 5, 10 bar
  overLOX  He-O2 90, 95, 100 K; 3, 4, 5 bar
  overLH2  He-H2 20, 25, 30, 40 K; 1.5, 2.5, 3.5 bar
Helium mass fractions: 0.02, 0.1, 0.3, 0.6 (N2, O2); 0.2, 0.5, 0.8, 0.95
(H2).  Each (box, T) also gets the pure limits Y_He = 0 and 1 at every box
pressure ("pure") and every Y_He at 1 Pa ("ideal").

Phase check.  CoolProp's own PT flash does not decide these feeds: its
stability test raises "One stationary point (not good)" on stable
helium mixtures, and its dew-point flash returns spurious dew temperatures
(371 K for He-H2 at 200 bar).  The script finds the vapor and the liquid
root of p(rho, T, x) = P by a density scan with bisection on DmolarT updates
(roots on the oscillations of the equation inside the dome are no phase and
are passed over), takes the root of least Gibbs energy as the feed, and runs
Michelsen's (1982) tangent-plane test on it: the feed is unstable when
TPD(w) = sum w_i [ln f_i(w) - ln f_i(z)] < 0 for a trial composition w on
any of its stable roots (a 1e-6..1-1e-6 scan of the helium fraction).
Unstable feeds and feeds whose root is liquid-like (rho above the mixture's
reducing density) are listed under `skipped` with the reason.  The kept
values are those of the feed root.

Usage (no project environment needed; --offline works from the uv cache):
  uv run --offline --no-project --python 3.12 --with coolprop==7.2.0 \\
      python tools/gerg-mixture-reference.py

Output: crates/core/tests/reference/gerg_mixtures.json (deterministic:
shortest round-trip floats, one row per line).
"""

import json
import math
import os

import CoolProp
import CoolProp.CoolProp as CP

BAR = 1.0e5
IDEAL_P = 1.0
PAIRS = [
    ("He-N2", "Nitrogen", [0.02, 0.1, 0.3, 0.6]),
    ("He-O2", "Oxygen", [0.02, 0.1, 0.3, 0.6]),
    ("He-H2", "Hydrogen", [0.2, 0.5, 0.8, 0.95]),
]
WARM = ("warm", [250.0, 300.0, 350.0], [1.0, 10.0, 50.0, 100.0, 200.0])
COLD = {
    "Nitrogen": ("overLN2", [80.0, 90.0, 100.0], [1.5, 3.0, 5.0, 10.0]),
    "Oxygen": ("overLOX", [90.0, 95.0, 100.0], [3.0, 4.0, 5.0]),
    "Hydrogen": ("overLH2", [20.0, 25.0, 30.0, 40.0], [1.5, 2.5, 3.5]),
}
PAIR_KEYS = ["BibTeX", "F", "betaT", "gammaT", "betaV", "gammaV"]


def molar_mass(name):
    return CP.AbstractState("HEOS", name).molar_mass()


def mole_fractions(y, m):
    n = [yk / mk for yk, mk in zip(y, m)]
    total = sum(n)
    return [v / total for v in n]


def mixture(other, x):
    """A state for direct (rho, T) evaluation.  CoolProp's mixture DmolarT
    update runs a phase flash it does not support unless a phase is imposed;
    with one it evaluates the Helmholtz function at (rho, T) directly,
    whichever root that is."""
    s = CP.AbstractState("HEOS", "Helium&" + other)
    s.set_mole_fractions(x)
    s.specify_phase(CP.iphase_gas)
    return s


# Density scan of the root finder: log-spaced from half the ideal-gas
# density to SCAN_DELTA_MAX times the reducing density, which brackets the
# liquid roots of these mixtures (delta of saturated liquid N2, O2 and H2 is
# below 3).
SCAN_POINTS = 400
SCAN_DELTA_MAX = 3.5
BISECTIONS = 200
# A negative tangent-plane distance below this (dimensionless, in units of
# RT) is instability; above it is rounding of ln f.
TPD_TOLERANCE = 1e-10
TRIAL_HELIUM = [1e-6, 1e-5, 1e-4, 1e-3, 0.003, 0.01, 0.03] + [
    0.05 * i for i in range(1, 20)
] + [0.97, 0.99, 0.999, 1 - 1e-4, 1 - 1e-6]


def pressure_at(s, rho, t):
    try:
        s.update(CP.DmolarT_INPUTS, rho, t)
        return s.p()
    except Exception:  # noqa: BLE001 - CoolProp raises ValueError & co.
        return None


def bisect(s, a, b, p, t):
    for _ in range(BISECTIONS):
        m = 0.5 * (a + b)
        if m in (a, b):
            break
        fm = pressure_at(s, m, t)
        if fm is None:
            break
        if fm < p:
            a = m
        else:
            b = m
    return 0.5 * (a + b)


def stable_roots(other, x, p, t):
    """The vapor and liquid densities [mol/m3] where p(rho) = P.  The vapor
    root lies on the branch where p rises monotonically from the ideal-gas
    end of the scan, the liquid root on the branch where it rises
    monotonically to the dense end.  Roots between the two branches sit in
    the oscillations a multiparameter equation has inside the dome and are
    no phase."""
    s = mixture(other, x)
    lo_rho = 0.5 * p / (8.314462618 * t)
    hi_rho = SCAN_DELTA_MAX * s.rhomolar_reducing()
    if lo_rho >= hi_rho:
        return []
    grid = [lo_rho * (hi_rho / lo_rho) ** (i / (SCAN_POINTS - 1)) for i in range(SCAN_POINTS)]
    vals = [pressure_at(s, r, t) for r in grid]
    n = len(grid)
    top = 0
    while top + 1 < n and vals[top + 1] is not None and vals[top] is not None and vals[top + 1] > vals[top]:
        top += 1
    bottom = n - 1
    while bottom > 0 and vals[bottom - 1] is not None and vals[bottom] is not None and vals[bottom - 1] < vals[bottom]:
        bottom -= 1
    roots = []
    for lo, hi in ((0, top), (bottom, n - 1)):
        for k in range(lo, hi):
            if vals[k] < p <= vals[k + 1]:
                roots.append(bisect(s, grid[k], grid[k + 1], p, t))
    return sorted(set(roots))


def ln_fugacities(other, x, rho, t):
    s = mixture(other, x)
    s.update(CP.DmolarT_INPUTS, rho, t)
    f = [s.fugacity(i) for i in range(2)]
    if any(fi <= 0.0 or not math.isfinite(fi) for fi, xi in zip(f, x) if xi > 0.0):
        return None, s
    return [math.log(fi) if xi > 0.0 else 0.0 for fi, xi in zip(f, x)], s


def feed_state(other, x, p, t):
    """(keep, label, state at the feed root) after the tangent-plane test."""
    roots = stable_roots(other, x, p, t)
    if not roots:
        return False, "no density root", None
    # A fugacity that under- or overflows marks an unphysical root.
    feeds = [f for f in (ln_fugacities(other, x, r, t) for r in roots) if f[0] is not None]
    if not feeds:
        return False, "no density root with finite fugacities", None
    gibbs = [sum(xi * lf for xi, lf in zip(x, f)) for f, _ in feeds]
    lnf_z, s = feeds[gibbs.index(min(gibbs))]
    if s.rhomolar() > s.rhomolar_reducing():
        return False, "liquid-like root (rho > rho_r)", None
    if 0.0 < x[0] < 1.0:
        tpd_min, at = 0.0, None
        for w1 in TRIAL_HELIUM:
            w = [w1, 1.0 - w1]
            for r in stable_roots(other, w, p, t):
                lnf_w, sw = ln_fugacities(other, w, r, t)
                if lnf_w is None:
                    continue
                tpd = sum(wi * (a - b) for wi, a, b in zip(w, lnf_w, lnf_z))
                if tpd < tpd_min:
                    tpd_min, at = tpd, (w1, r / sw.rhomolar_reducing())
        if tpd_min < -TPD_TOLERANCE:
            return (
                False,
                "two-phase: TPD = %.3g at trial x_He = %.3g, delta = %.3g" % (tpd_min, *at),
                None,
            )
    return True, "gas", s


def states(pair, other, y_he):
    boxes = [WARM, COLD[other]]
    for box, temps, pressures in boxes:
        for t in temps:
            for pb in pressures:
                for y in y_he:
                    yield box, "mixture", pb * BAR, t, y
                for y in (0.0, 1.0):
                    yield box, "pure", pb * BAR, t, y
            for y in y_he:
                yield box, "ideal", IDEAL_P, t, y


def pair_evidence(other):
    a = CP.get_fluid_param_string("Helium", "CAS")
    b = CP.get_fluid_param_string(other, "CAS")
    try:
        CP.get_mixture_binary_pair_data(a, b, "BibTeX")
    except (RuntimeError, ValueError):  # CoolProp stores each pair in one CAS order
        a, b = b, a
    out = {"CAS": [a, b]}
    for k in PAIR_KEYS:
        v = CP.get_mixture_binary_pair_data(a, b, k)
        out[k] = v if k == "BibTeX" else float(v)
    return out


def dump(v):
    return json.dumps(v, sort_keys=True, separators=(",", ":"))


def main():
    CP.set_config_bool(CP.NORMALIZE_GAS_CONSTANTS, False)
    rows, skipped, evidence, masses = [], [], {}, {"Helium": molar_mass("Helium")}
    for pair, other, y_he in PAIRS:
        evidence[pair] = pair_evidence(other)
        m = [masses["Helium"], molar_mass(other)]
        masses[other] = m[1]
        for box, kind, p, t, y1 in states(pair, other, y_he):
            y = [y1, 1.0 - y1]
            x = mole_fractions(y, m)
            base = {"pair": pair, "box": box, "kind": kind, "p": p, "t": t, "y": y}
            keep, label, st = feed_state(other, x, p, t)
            if not keep:
                skipped.append(dict(base, reason=label))
                continue
            rows.append(dict(base, x=x, rho=st.rhomass(), h=st.hmass()))
    doc = {
        "coolprop": CoolProp.__version__ + " " + CoolProp.__gitrevision__,
        "backend": "HEOS mixture, NORMALIZE_GAS_CONSTANTS = false, feed root of least Gibbs energy",
        "units": "p Pa, t K, y and x mass and mole fractions (helium first), rho kg/m3, h J/kg",
        "molarMass": masses,
        "binaryPairs": evidence,
    }
    out = os.path.join(
        os.path.dirname(os.path.abspath(__file__)),
        "..", "crates", "core", "tests", "reference", "gerg_mixtures.json",
    )
    os.makedirs(os.path.dirname(out), exist_ok=True)
    head = dump(doc)[:-1]
    lines = [head + ',"rows":[']
    lines += [dump(r) + "," for r in rows[:-1]] + [dump(rows[-1])]
    lines += ['],"skipped":[']
    lines += [dump(r) + "," for r in skipped[:-1]] + ([dump(skipped[-1])] if skipped else [])
    lines += ["]}"]
    with open(out, "w") as fp:
        fp.write("\n".join(lines) + "\n")
    print("%d states, %d skipped -> %s" % (len(rows), len(skipped), out))
    for r in skipped:
        print("  skipped", r["pair"], r["box"], r["kind"], r["p"], r["t"], r["y"][0], r["reason"])


if __name__ == "__main__":
    main()
