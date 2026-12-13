/**
 * Generates crates/core/tests/golden/lh2_properties.json: the para-hydrogen
 * property inputs that darrHartwig.test.ts / ttWf.test.ts (and their Rust
 * ports crates/core/tests/dar_hartwig.rs, tt_wf.rs) take from RealFluid, so
 * the pure Darr–Hartwig / TT-WF correlations stay tested before the Rust
 * real-fluid package exists.
 *
 * For each pressure used by those tests:
 *   - `sat`: the DHSatState bundle, built exactly as the tests' makeSat();
 *   - `vapor`: the superheated-vapor transportPropsPT(P, T) lookup on a
 *     non-uniform temperature grid over the validity window
 *     [Tsat + 0.25, TvapMax] (fine near saturation where c_p,v moves fastest);
 *     the Rust tests interpolate linearly and clamp T into the window exactly
 *     as the tests' makeVap() does;
 *   - `tempFromEnthalpy` / `statePHT`: temperatureFromEnthalpy(P, h) and
 *     statePH(P, h).T at h = hf + xe·hfg for the qualities the tests use for
 *     superheated nodes (the tests use one or the other at each pressure).
 *
 * Regenerate (only for a deliberate change): npx tsx crates/core/tests/golden/gen_lh2_properties.ts
 */
import { execSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { initRealFluids, RealFluid } from "../../../../src/core";
import { getFluidLimits } from "../../../../src/core/fluids/realFluid";

const OUT = join(dirname(fileURLToPath(import.meta.url)), "lh2_properties.json");

await initRealFluids();
const fluid = new RealFluid("ParaHydrogen");

const PRESSURES: Array<{ key: string; P: number; xes: number[] }> = [
  { key: "2bar", P: 2e5, xes: [1.5, 20] },
  { key: "5.169bar", P: 5.169e5, xes: [2, 4, 8] },
  { key: "12bar", P: 1.2e6, xes: [] },
];

function makeSat(P: number) {
  const s = fluid.saturationProperties(P);
  return {
    Tsat: s.Tsat,
    hf: s.hf,
    hfg: s.hg - s.hf,
    rhof: s.rhof,
    rhog: s.rhog,
    muf: s.muf,
    mug: s.mug,
    cpf: s.cpf,
    cpg: s.cpg,
    kf: s.kf,
    kg: s.kg,
    sigma: fluid.surfaceTension(P),
    Tcr: fluid.criticalTemperature(),
    TvapMax: 0.95 * getFluidLimits(fluid.fluidName).Tmax,
  };
}

function grid(lo: number, hi: number): number[] {
  const out: number[] = [];
  let T = lo;
  while (T < hi) {
    out.push(T);
    const dT = T < lo + 4 ? 0.05 : T < lo + 20 ? 0.25 : 1;
    T += dT;
  }
  out.push(hi);
  return out;
}

const round = (x: number) => Number(x.toPrecision(10));

const result: Record<string, unknown> = {
  format: "openflume-lh2-properties/1",
  fluid: "ParaHydrogen",
  provenance: {
    gitCommit: execSync("git rev-parse HEAD").toString().trim(),
    generator: "crates/core/tests/golden/gen_lh2_properties.ts",
    note: "sat/tempFromEnthalpy are full-precision; vapor table values are rounded to 10 significant digits",
  },
  pressures: {} as Record<string, unknown>,
};
for (const { key, P, xes } of PRESSURES) {
  const sat = makeSat(P);
  const lo = sat.Tsat + 0.25;
  const hi = Math.max(sat.TvapMax, lo);
  const T = grid(lo, hi);
  const rho: number[] = [];
  const mu: number[] = [];
  const cp: number[] = [];
  const k: number[] = [];
  for (const t of T) {
    const p = fluid.transportPropsPT(P, t);
    rho.push(round(p.rho));
    mu.push(round(p.mu));
    cp.push(round(p.cp));
    k.push(round(p.k));
  }
  const tempFromEnthalpy: Record<string, number> = {};
  const statePHT: Record<string, number> = {};
  for (const xe of xes) {
    const h = sat.hf + xe * sat.hfg;
    tempFromEnthalpy[String(xe)] = fluid.temperatureFromEnthalpy(P, h);
    statePHT[String(xe)] = fluid.statePH(P, h).T;
  }
  (result.pressures as Record<string, unknown>)[key] = {
    P,
    sat,
    vapor: { T: T.map(round), rho, mu, cp, k },
    tempFromEnthalpy,
    statePHT,
  };
}
writeFileSync(OUT, JSON.stringify(result) + "\n");
console.log("wrote", OUT);
