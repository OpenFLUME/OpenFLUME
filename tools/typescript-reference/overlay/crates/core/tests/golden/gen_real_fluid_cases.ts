/**
 * Generates crates/core/tests/golden/real_fluid_cases.json: what the TypeScript
 * `RealFluid` (CoolProp via coolprop-wasm) answers for a fixed battery of
 * states, so the Rust port (`openflume_core::fluids::RealFluid` on
 * `openflume-heos`) is cross-checked against the original implementation —
 * not only against the pure EOS tables of `crates/heos`, but through every
 * layer `realFluid.ts` adds (region tests, HEM mixture rules, caches,
 * derivative algebra, clamps, limits).
 *
 * Fluids: Nitrogen, Water, ParaHydrogen, NitrousOxide, CarbonDioxide, Oxygen,
 * Helium, Methane.  Per fluid:
 *   - `critical`, `limits`;
 *   - `states`: statePH / derivativesPH / internalEnergyPH / reportingPropertiesPH
 *     at liquid, two-phase (x = 1e-3 … 1 − 1e-3, never exactly on an edge: an
 *     edge hit is decided by 1e-9-relative differences of h_f, which would
 *     make the comparison test the EOS, not the port), vapor and supercritical
 *     points over several subcritical pressures up to 0.999·Pc and
 *     supercritical pressures (Pc itself, 1.5·Pc, 5·Pc);
 *   - `criticalEdge`: the same bundle at P = Pc exactly (documented knife edge);
 *   - `sat`: saturationProperties / surfaceTension / saturationPressure /
 *     enthalpyPQ per subcritical pressure;
 *   - `pt`: the single-phase PT path (density … speedOfSound, transportPropsPT,
 *     enthalpy/internal-energy inverses);
 *   - `clampsPH` / `clampsPT`: clampToValidPH / clampToValidPT incl. the
 *     compressed-liquid floor;
 *   - `inverseU`: enthalpyFromInternalEnergy.
 * `catalogue`: criticals and limits of EVERY catalogue fluid.
 *
 * Every call is recorded as a value or as `{ "error": "<message>" }`.
 * Non-finite numbers are encoded as the strings "NaN", "Infinity",
 * "-Infinity" (see crates/core/tests/golden/README.md).
 *
 * Regenerate (only for a deliberate change): npx tsx crates/core/tests/golden/gen_real_fluid_cases.ts
 */
import { execSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { initRealFluids, RealFluid } from "../../../../src/core";
import {
  clampToValidPH,
  clampToValidPT,
  getFluidLimits,
  type SupportedRealFluid,
} from "../../../../src/core/fluids/realFluid";
import { FLUID_CATALOGUE } from "../../../../src/core/fluids/fluidCatalogue";

const OUT = join(
  dirname(fileURLToPath(import.meta.url)),
  "real_fluid_cases.json",
);

await initRealFluids();

const FLUIDS = [
  "Nitrogen",
  "Water",
  "ParaHydrogen",
  "NitrousOxide",
  "CarbonDioxide",
  "Oxygen",
  "Helium",
  "Methane",
] as const;

type Rec = Record<string, unknown>;

function attempt<T>(f: () => T): T | { error: string } {
  try {
    return f();
  } catch (e) {
    return { error: e instanceof Error ? e.message : String(e) };
  }
}

/** JSON replacer: non-finite numbers as strings, undefined as null. */
function encode(_k: string, v: unknown): unknown {
  if (typeof v === "number") {
    if (Number.isNaN(v)) return "NaN";
    if (v === Infinity) return "Infinity";
    if (v === -Infinity) return "-Infinity";
    if (Object.is(v, -0)) return "-0";
  }
  if (v === undefined) return null;
  return v;
}

const XS_DOME = [1e-3, 0.01, 0.25, 0.5, 0.75, 0.99, 1 - 1e-3];

function buildFluid(name: SupportedRealFluid): Rec {
  const f = new RealFluid(name);
  const limits = getFluidLimits(name);
  const Pc = f.criticalPressure();
  const Tc = f.criticalTemperature();

  // Subcritical pressures: fractions of Pc, kept above 1.5× the triple-point
  // pressure (CO2's triple point lies above 5 % of Pc).
  const subP = [
    ...new Set(
      [0.05, 0.2, 0.5, 0.9, 0.999].map((fr) =>
        Math.max(fr * Pc, 1.5 * limits.Pmin),
      ),
    ),
  ]
    .filter((P) => P < Pc)
    .sort((a, b) => a - b);
  // Supercritical pressures.  Exactly P = Pc is a knife edge on which CoolProp's
  // P–h flash is fluid-dependent (see `criticalEdge`), so the main battery
  // starts at 1.0001·Pc.
  const superP = [1.0001 * Pc, 1.5 * Pc, 5 * Pc];

  const sat: Rec[] = [];
  const states: Rec[] = [];
  const pt: Rec[] = [];
  const inverseU: Rec[] = [];

  const stateBundle = (label: string, P: number, h: number): Rec => ({
    label,
    P,
    h,
    state: attempt(() => f.statePH(P, h)),
    derivs: attempt(() => f.derivativesPH(P, h)),
    u: attempt(() => f.internalEnergyPH(P, h)),
    reporting: attempt(() => f.reportingPropertiesPH(P, h)),
  });

  for (const P of subP) {
    const sOrErr = attempt(() => f.saturationProperties(P));
    if ("error" in sOrErr) continue; // saturation solver refuses (very near Pc)
    const s = sOrErr;
    const hfg = s.hg - s.hf;
    sat.push({
      P,
      props: s,
      saturationTemperature: f.saturationTemperature(P),
      saturationPressureAtTsat: attempt(() => f.saturationPressure(s.Tsat)),
      sigma: attempt(() => f.surfaceTension(P)),
      hPQ: [0, 0.3, 1].map((q) => ({ q, h: attempt(() => f.enthalpyPQ(P, q)) })),
    });

    // Liquid states between the compressed-liquid floor (the lowest liquid
    // enthalpy the EOS accepts at this P) and the bubble point.
    const floor = clampToValidPH(name, P, limits.hmin - 1e6)[1];
    for (const fr of [0.1, 0.5, 0.95]) {
      states.push(stateBundle(`liquid floor+${fr}`, P, floor + fr * (s.hf - floor)));
    }
    states.push(stateBundle("liquid -1e-3hfg", P, s.hf - 1e-3 * hfg));
    for (const x of XS_DOME)
      states.push(stateBundle(`dome x=${x}`, P, s.hf + x * hfg));
    for (const [lab, dh] of [
      ["vapor +1e-3hfg", 1e-3],
      ["vapor +0.05hfg", 0.05],
      ["vapor +0.5hfg", 0.5],
    ] as const) {
      states.push(stateBundle(lab, P, s.hg + dh * hfg));
    }

    // PT path: subcooled liquid, superheated vapor.
    const Tliq = Math.max(1.05 * limits.Tmin, s.Tsat - 0.3 * (s.Tsat - limits.Tmin));
    for (const [lab, T] of [
      ["liquid", Tliq],
      ["vapor +10K", s.Tsat + 10],
      ["vapor x1.3", 1.3 * s.Tsat],
    ] as const) {
      pt.push(ptBundle(lab, P, T));
    }
  }

  function ptBundle(label: string, P: number, T: number): Rec {
    const h = attempt(() => f.enthalpy(P, T));
    const u = attempt(() => f.internalEnergy(P, T));
    return {
      label,
      P,
      T,
      density: attempt(() => f.density(P, T)),
      viscosity: attempt(() => f.viscosity(P, T)),
      cp: attempt(() => f.cp(P, T)),
      cv: attempt(() => f.cv(P, T)),
      enthalpy: h,
      internalEnergy: u,
      entropy: attempt(() => f.entropy(P, T)),
      speedOfSound: attempt(() => f.speedOfSound(P, T)),
      thermalConductivity: attempt(() => f.thermalConductivity(P, T)),
      transport: attempt(() => f.transportPropsPT(P, T)),
      TfromH: typeof h === "number" ? attempt(() => f.temperatureFromEnthalpy(P, h)) : null,
      TfromU: typeof u === "number" ? attempt(() => f.temperatureFromInternalEnergy(P, u)) : null,
    };
  }

  for (const P of superP) {
    for (const fr of [0.95, 1.05, 1.5, 3]) {
      const T = fr * Tc;
      const h = attempt(() => f.enthalpyPT(P, T));
      if (typeof h !== "number") continue;
      states.push(stateBundle(`supercritical T=${fr}Tc`, P, h));
      pt.push(ptBundle(`supercritical T=${fr}Tc`, P, T));
    }
  }

  // P = Pc exactly (the `P >= Pc` branch's boundary), T/Tc grid.
  const criticalEdge: Rec[] = [];
  for (const fr of [0.95, 1.05, 1.5, 3]) {
    const T = fr * Tc;
    const h = attempt(() => f.enthalpyPT(Pc, T));
    if (typeof h !== "number") continue;
    criticalEdge.push(stateBundle(`P=Pc T=${fr}Tc`, Pc, h));
  }

  // enthalpyFromInternalEnergy on a liquid, a dome and a vapor state of the
  // middle pressure.
  const Pm = subP[Math.floor(subP.length / 2)];
  const sm = f.saturationProperties(Pm);
  for (const [lab, h] of [
    ["liquid", sm.hf - 0.1 * (sm.hg - sm.hf)],
    ["dome", sm.hf + 0.4 * (sm.hg - sm.hf)],
    ["vapor", sm.hg + 0.3 * (sm.hg - sm.hf)],
  ] as const) {
    const u = f.internalEnergyPH(Pm, h);
    inverseU.push({
      label: lab,
      P: Pm,
      u,
      h: attempt(() => f.enthalpyFromInternalEnergy(Pm, u)),
    });
  }

  // Clamps: the compressed-liquid floor ladder, in-range states, extremes.
  const clampsPH: Rec[] = [];
  const Ps = [
    0.5 * limits.Pmin,
    limits.Pmin,
    1.1e5,
    1.5e5,
    2e5,
    3e5,
    5e5,
    8e5,
    2e6,
    5e6,
    Pc,
    2 * Pc,
    limits.Pmax,
    1e12,
  ];
  const Hs = [
    limits.hmin - 1e6,
    limits.hmin,
    limits.hmin + 2000,
    limits.hmin + 20000,
    0.5 * (limits.hmin + limits.hmax),
    limits.hmax,
    limits.hmax + 1e6,
    1e12,
  ];
  for (const P of Ps)
    for (const h of Hs)
      clampsPH.push({ P, h, out: clampToValidPH(name, P, h) });
  clampsPH.push({ P: NaN, h: 1e5, out: clampToValidPH(name, NaN, 1e5) });
  clampsPH.push({ P: 1e5, h: NaN, out: clampToValidPH(name, 1e5, NaN) });
  const clampsPT: Rec[] = [];
  for (const P of Ps)
    for (const T of [0.5, limits.Tmin, 300, limits.Tmax, 1e5])
      clampsPT.push({ P, T, out: clampToValidPT(name, P, T) });

  // Error behaviour on invalid inputs (message equality is NOT compared; only
  // that both sides fail).
  const invalid = [
    ["statePH P<0", () => f.statePH(-1, 1e5)],
    ["statePH P=0", () => f.statePH(0, 1e5)],
    ["statePH h=NaN", () => f.statePH(1e5, NaN)],
    ["derivativesPH P<0", () => f.derivativesPH(-1, 1e5)],
    ["saturationTemperature P<0", () => f.saturationTemperature(-100)],
    ["saturationPressure T<0", () => f.saturationPressure(-1)],
    ["enthalpyPQ q>1", () => f.enthalpyPQ(1e5, 1.5)],
    ["enthalpyFromInternalEnergy P<0", () => f.enthalpyFromInternalEnergy(-1, 1e5)],
    ["saturationProperties P>Pc", () => f.saturationProperties(2 * Pc)],
  ] as const;
  const errors = invalid.map(([label, fn]) => ({
    label,
    failed: "error" in (attempt(fn) as Rec),
  }));

  return {
    name,
    critical: { Pc, Tc },
    limits,
    subcriticalPressures: subP,
    sat,
    states,
    criticalEdge,
    pt,
    inverseU,
    clampsPH,
    clampsPT,
    errors,
  };
}

const fluids: Rec = {};
for (const n of FLUIDS) fluids[n] = buildFluid(n);

const catalogue: Rec = {};
for (const entry of FLUID_CATALOGUE) {
  const name = entry.name as SupportedRealFluid;
  catalogue[name] = attempt(() => {
    const f = new RealFluid(name);
    return {
      Pc: f.criticalPressure(),
      Tc: f.criticalTemperature(),
      limits: getFluidLimits(name),
    };
  });
}

const result = {
  format: "openflume-real-fluid-cases/1",
  provenance: {
    gitCommit: execSync("git rev-parse HEAD").toString().trim(),
    coolpropWasmVersion: "6.6.0",
    generator: "crates/core/tests/golden/gen_real_fluid_cases.ts",
  },
  fluids,
  catalogue,
};
writeFileSync(OUT, JSON.stringify(result, encode) + "\n");
console.log("wrote", OUT);
