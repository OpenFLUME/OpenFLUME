/**
 * chill-sensitivity.ts — sensitivity of the NBS 9264 chilldown solve to a
 * relative perturbation of the initial WALL temperature (docs/dev/porting-record.md,
 * "FINDING 1 follow-up").  TypeScript half; `crates/validation/examples/
 * chill_sensitivity.rs` is the Rust half with the identical protocol.
 *
 * Protocol (identical on both sides): build the report's "P" configuration of
 * a Table-6 row (initial wall temperature of the row, fixed step of the
 * fluid, horizon of the report), then set every solid node's initial
 * temperature to T0·(1 + eps) (IEEE double arithmetic).  The fluid's initial
 * state is not touched.  Solve with the TypeScript solver (fixed stepping),
 * evaluate the report's knee definition (station 4, T_sat(P_local) + 15 K).
 *
 * Usage:
 *   npx tsx scripts/rust-port/chill-sensitivity.ts --row=subLN2-P61.74 \
 *       [--N=3] [--dt=5] [--eps=0,1e-15,1e-13] [--out=file.json] [--hist]
 *
 * One JSON line `RESULT {…}` per eps on stdout; with --out the full
 * histories (end-node and outlet state per step) are written for the
 * mechanism analysis.
 */

import { writeFileSync } from "node:fs";
import {
  initRealFluids,
  RealFluid,
  physicalPosition,
  solveTransient,
} from "../../src/core";
import {
  DEFAULT_CHILLDOWN_TIME_DEFINITION,
  NBS_CHILLDOWN_DATA,
  NBS_TIME_STEP_S,
  chilldownHorizonS,
} from "../../src/validation/nbsChilldown";
import { initialWallTemperatureForPoint } from "../../src/validation/nbsInitialTemperature";
import { predictedChilldownTime } from "../../src/validation/chilldownMetric";
import { buildSpecConfig, specConditions } from "../lib/chilldown-solves";

function arg<T>(name: string, dflt: T, parse: (s: string) => T): T {
  const hit = process.argv.find((a) => a.startsWith(`--${name}=`));
  return hit ? parse(hit.slice(name.length + 3)) : dflt;
}
const ROW = arg("row", "subLN2-P61.74", (s) => s);
const N = arg("N", 3, Number);
const EPS = arg("eps", [0], (s) => s.split(",").map(Number));
const OUT = arg("out", "", (s) => s);

await initRealFluids();
const p = NBS_CHILLDOWN_DATA.find((x) => x.id === ROW)!;
const DT = arg("dt", NBS_TIME_STEP_S[p.fluid], Number);
const T0 = initialWallTemperatureForPoint(p).K;
const spec = {
  id: p.id,
  N,
  dtS: DT,
  endTimeS: chilldownHorizonS(p.experimentalChilldownTimeS),
  initialK: T0,
};
const c = specConditions(spec);
const fluid = new RealFluid(c.fluidName);

for (const eps of EPS) {
  const cfg = buildSpecConfig(spec);
  for (const s of cfg.solidNodes!) s.temperature = T0 * (1 + eps);
  const t0 = Date.now();
  const res = solveTransient(cfg);
  const sr = res.stepResidualsScaled ?? [];
  const metric = predictedChilldownTime(
    {
      timesS: res.times,
      wallXM: cfg.solidNodes!.map((s) => physicalPosition(s)?.x ?? s.x),
      wallTracesK: cfg.solidNodes!.map(
        (s) => res.solidNodes![s.id].temperature,
      ),
      fluidXM: cfg.nodes.map((n) => physicalPosition(n)?.x ?? n.x),
      pressureTracesPa: cfg.nodes.map((n) => res.nodes[n.id].pressure),
      inletLiquidTempK:
        c.inletTemperatureK ?? fluid.saturationTemperature(c.drivingPressurePa),
      saturationTemperatureK: (pp) => fluid.saturationTemperature(pp),
    },
    DEFAULT_CHILLDOWN_TIME_DEFINITION,
  );
  const stalled = sr.filter((x) => x > 0.01).length;
  console.log(
    "RESULT " +
      JSON.stringify({
        side: "ts",
        row: ROW,
        N,
        dt: DT,
        eps,
        T0wall: T0 * (1 + eps),
        kneeS: metric.timeS ?? null,
        thresholdK: metric.thresholdK,
        pLocalLatePa: metric.pLocalLatePa ?? null,
        stalled,
        converged: res.converged,
        wallS: (Date.now() - t0) / 1000,
      }),
  );
  if (OUT) {
    const hist = {
      times: res.times,
      nodes: Object.fromEntries(
        cfg.nodes.map((n) => {
          const h = res.nodes[n.id];
          return [
            n.id,
            {
              type: n.type,
              pressure: h.pressure,
              temperature: h.temperature,
              density: h.density,
              enthalpy: h.enthalpy,
              quality: h.quality ?? null,
              phase: h.phase ?? null,
            },
          ];
        }),
      ),
      solid: Object.fromEntries(
        cfg.solidNodes!.map((s) => [s.id, res.solidNodes![s.id].temperature]),
      ),
      mdot: Object.fromEntries(
        cfg.branches.map((b) => [b.id, res.branches[b.id].mdot]),
      ),
      conductors: Object.fromEntries(
        (cfg.conductors ?? []).map((k) => [
          k.id,
          {
            heatRate: res.conductors![k.id].heatRate,
            h: res.conductors![k.id].heatTransferCoeff ?? null,
          },
        ]),
      ),
      stepResidualsScaled: sr,
      stepNewtonIterations: res.stepNewtonIterations ?? null,
      stepOuterIterations: res.stepOuterIterations ?? null,
    };
    writeFileSync(OUT.replace(/\.json$/, `.eps${eps}.json`), JSON.stringify(hist));
  }
}
