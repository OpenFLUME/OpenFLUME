/**
 * chill-closure-probe.ts — the Miropolskii closure h(P, h_node) of the NBS
 * chilldown model across the saturated-liquid edge of the dome
 * (docs/dev/porting-record.md, "FINDING 1 follow-up", mechanism).  Pure property/closure
 * evaluation, no solve: a fluid node at P = 244 kPa, ṁ = 0.50 kg/s (the f3
 * node of subLN2-P61.74 near t = 150 s), enthalpy swept through
 * h_f(P) ± 3 kJ/kg.
 *
 *   npx tsx scripts/rust-port/chill-closure-probe.ts [P_Pa] [mdot]
 */
import { initRealFluids, RealFluid } from "../../src/core";
import { miropolskiiPipeH } from "../../src/core/correlations";

await initRealFluids();
const P = Number(process.argv[2] ?? 244e3);
const mdot = Number(process.argv[3] ?? 0.5);
const D = 0.015875;
const f = new RealFluid("Nitrogen");
const hf = f.saturationProperties(P).hf;
console.log(`P = ${P} Pa, mdot = ${mdot} kg/s, hf(P) = ${hf.toFixed(1)} J/kg`);
console.log("h - hf [J/kg] | phase | quality | h_conv [W/m²K]");
for (const d of [-3000, -1000, -100, -10, -1, 0, 1, 10, 100, 300, 600, 1000, 2000, 3000]) {
  const h = hf + d;
  const s = f.statePH(P, h);
  const hc = miropolskiiPipeH(mdot, D, f, P, h);
  console.log(
    `${String(d).padStart(6)} | ${s.phase.padEnd(8)} | ${s.quality === undefined ? "-" : s.quality.toExponential(2)} | ${hc.toFixed(2)}`,
  );
}
