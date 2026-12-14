/**
 * Throughput of the TypeScript RealFluid.statePH (Nitrogen, 1 MPa) in the
 * liquid, two-phase and vapor regions — the counterpart of
 * crates/core/examples/bench_real_fluid.rs.  Same sweeps: 1000 enthalpies
 * across a band; "miss" shifts every pass by a few ulps so no call hits the
 * (P, h) cache, "hit" repeats the sweep.
 *
 *   npx tsx scripts/rust-port/bench-real-fluid-state-ph.ts
 */
import { initRealFluids, RealFluid } from "../../src/core";

await initRealFluids();
const P = 1.0e6;
const f = new RealFluid("Nitrogen");
const sat = f.saturationProperties(P);
const hfg = sat.hg - sat.hf;
const bands: Array<[string, number, number]> = [
  ["liquid", f.enthalpyPT(P, 70), f.enthalpyPT(P, 100)],
  ["two-phase", sat.hf + 0.05 * hfg, sat.hf + 0.95 * hfg],
  ["vapor", f.enthalpyPT(P, 110), f.enthalpyPT(P, 300)],
];

function sweep(h0: number, h1: number, shift: number): void {
  for (let i = 0; i < 1000; i++) {
    f.statePH(P, h0 + ((h1 - h0) * (i + 0.5)) / 1000 + shift);
  }
}

function rate(budgetMs: number, pass: (k: number) => void): number {
  const t0 = performance.now();
  let n = 0;
  while (performance.now() - t0 < budgetMs) {
    pass(n);
    n++;
  }
  return (n * 1000 * 1000) / (performance.now() - t0);
}

console.log("Nitrogen RealFluid.statePH at p = 1 MPa (TypeScript, coolprop-wasm)");
for (const [name, h0, h1] of bands) {
  sweep(h0, h1, 0);
  const miss = rate(1500, (k) => sweep(h0, h1, (k + 1) * 1e-6));
  sweep(h0, h1, 0);
  const hit = rate(500, () => sweep(h0, h1, 0));
  console.log(
    `${name.padStart(10)}: miss ${miss.toFixed(0).padStart(10)} calls/s (${(1e6 / miss).toFixed(2)} µs)   hit ${hit.toFixed(0).padStart(11)} calls/s (${(1e6 / hit).toFixed(3)} µs)`,
  );
}
