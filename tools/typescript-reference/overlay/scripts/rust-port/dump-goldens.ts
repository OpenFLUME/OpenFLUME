/**
 * Dump TypeScript-solver reference results ("goldens") for the Rust port.
 *
 *   npx tsx scripts/rust-port/dump-goldens.ts [--only=slug,slug] [--kind=examples|builders]
 *                                             [--time-limit=120] [--max-samples=2000]
 *
 * Writes
 *   crates/core/tests/golden/examples/<slug>.json     every Examples-menu model
 *   crates/core/tests/golden/builders/<id>.fn         parameterized-builder configs …
 *   crates/core/tests/golden/builders/<id>.json       … and their results
 *   crates/core/tests/golden/manifest.json            what was written / skipped
 *
 * The solve path mirrors the app's worker (src/ui/solverWorker.ts): clone the
 * config (runPreflight), decodeAndValidateNetwork, initRealFluids when
 * networkUsesRealFluid, then solveSteady / solveTransient by settings.mode.
 * Parameter bindings are resolved inside the solvers themselves
 * (resolveNetworkParametersOrThrow). See crates/core/tests/golden/README.md
 * for the file format, number encoding and decimation rule.
 */
import { mkdirSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { isDeepStrictEqual } from "node:util";
import {
  decodeAndValidateNetwork,
  initRealFluids,
  networkUsesRealFluid,
  solveSteady,
  solveTransient,
} from "../../src/core";
import type { NetworkConfig } from "../../src/core";
import { parseText, serializeText } from "../../src/substrate/textProjection";
import { cloneConfig } from "../../src/ui/utils";
import * as ex from "../../src/ui/examples";
import {
  NBS_CHILLDOWN_DATA,
  NBS_CHILLDOWN_RIG,
  NBS_LINE_FLOW_MODEL,
  NBS_LINE_WALL_MODEL,
  NBS_TIME_STEP_S,
} from "../../src/validation/nbsChilldown";
import { initialWallTemperatureForPoint } from "../../src/validation/nbsInitialTemperature";
import { listExamples, REPO_ROOT, tsTreeProvenance } from "./lib";

/* ------------------------------------------------------------------ */
/* CLI                                                                 */
/* ------------------------------------------------------------------ */

const arg = (name: string): string | undefined =>
  process.argv
    .find((a) => a.startsWith(`--${name}=`))
    ?.slice(name.length + 3);
const only = arg("only")?.split(",");
const kind = arg("kind");
const TIME_LIMIT_S = Number(arg("time-limit") ?? 120);
const MAX_SAMPLES = Number(arg("max-samples") ?? 2000);

const goldenDir = join(REPO_ROOT, "crates/core/tests/golden");

/* ------------------------------------------------------------------ */
/* Number encoding                                                     */
/* ------------------------------------------------------------------ */

/**
 * JSON has no NaN/±Infinity and loses the sign of zero. Non-finite numbers
 * and negative zero are written as the strings "NaN", "Infinity",
 * "-Infinity" and "-0"; every other number is a plain JSON number, which
 * JSON.stringify prints as the shortest decimal that round-trips the double
 * exactly. `undefined` object members are omitted (as in the app's own
 * JSON); `undefined` array elements become null. Typed arrays become arrays.
 */
function enc(v: unknown): unknown {
  if (typeof v === "number") {
    if (Number.isNaN(v)) return "NaN";
    if (v === Infinity) return "Infinity";
    if (v === -Infinity) return "-Infinity";
    if (Object.is(v, -0)) return "-0";
    return v;
  }
  if (v === null || typeof v === "string" || typeof v === "boolean") return v;
  if (v === undefined) return null;
  if (typeof v === "bigint" || typeof v === "function" || typeof v === "symbol")
    throw new Error(`unencodable ${typeof v}`);
  if (ArrayBuffer.isView(v)) return Array.from(v as unknown as ArrayLike<number>).map(enc);
  if (Array.isArray(v)) return v.map(enc);
  if (v instanceof Map || v instanceof Set)
    throw new Error("unexpected Map/Set in result");
  const out: Record<string, unknown> = {};
  for (const [k, x] of Object.entries(v as Record<string, unknown>)) {
    if (x !== undefined) out[k] = enc(x);
  }
  return out;
}

/* ------------------------------------------------------------------ */
/* Decimation (transient results only)                                 */
/* ------------------------------------------------------------------ */

interface Decimation {
  originalSamples: number;
  keptSamples: number;
  /** Indices into the ORIGINAL history that were kept, ascending. */
  indices: number[];
  rule: string;
}

/**
 * Keep every sample when the history has ≤ MAX_SAMPLES points. Otherwise keep
 * (a) first and last, (b) the strongest "event" samples — those where any
 * series jumps by > 20 % of its own range in one step — with ±3 neighbours,
 * (c) capillary event samples, and (d) a uniform stride to fill the budget.
 * All time-aligned series are cut with the same indices, so they stay
 * mutually aligned; `decimation.indices` maps kept → original index.
 * Series whose length is times.length - 1 (per-step diagnostics) are cut with
 * i - 1 for each kept i ≥ 1 ("step arrays").
 */
function decimate(result: Record<string, unknown>): Decimation | null {
  const times = result.times as number[] | undefined;
  if (!Array.isArray(times) || times.length <= MAX_SAMPLES) return null;
  const n = times.length;

  const aligned: number[][] = [];
  const walk = (o: unknown, path: string) => {
    if (Array.isArray(o)) {
      if (o.length === n && o.every((x) => typeof x === "number"))
        aligned.push(o as number[]);
      return;
    }
    if (o && typeof o === "object")
      for (const [k, v] of Object.entries(o)) walk(v, `${path}/${k}`);
  };
  walk(result, "");

  const score = new Float64Array(n);
  for (const s of aligned) {
    let lo = Infinity;
    let hi = -Infinity;
    for (const x of s)
      if (Number.isFinite(x)) {
        if (x < lo) lo = x;
        if (x > hi) hi = x;
      }
    const range = hi - lo;
    if (!(range > 0)) continue;
    for (let i = 1; i < n; i++) {
      const j = Math.abs(s[i] - s[i - 1]) / range;
      if (j > score[i]) score[i] = j;
    }
  }
  const eventBudget = Math.floor(MAX_SAMPLES / 4);
  const cand = [...score.keys()].filter((i) => score[i] > 0.2);
  cand.sort((a, b) => score[b] - score[a]);

  const keep = new Set<number>([0, n - 1]);
  for (const i of cand.slice(0, Math.floor(eventBudget / 7)))
    for (let d = -3; d <= 3; d++) {
      const j = i + d;
      if (j >= 0 && j < n) keep.add(j);
    }
  // Capillary events (stop/trigger valve, wetting) carry their own times.
  const cap = result.capillary as { events?: Array<{ time?: number }> } | undefined;
  for (const e of cap?.events ?? []) {
    if (typeof e.time !== "number") continue;
    let lo = 0;
    let hi = n - 1;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (times[mid] < e.time) lo = mid + 1;
      else hi = mid;
    }
    for (let d = -3; d <= 3; d++) {
      const j = lo + d;
      if (j >= 0 && j < n) keep.add(j);
    }
  }
  const remaining = Math.max(MAX_SAMPLES - keep.size, 2);
  for (let k = 0; k < remaining; k++) keep.add(Math.round((k * (n - 1)) / (remaining - 1)));

  const indices = [...keep].sort((a, b) => a - b);
  const cut = (o: unknown): unknown => {
    if (Array.isArray(o)) {
      if (o.length === n) return indices.map((i) => o[i]);
      if (o.length === n - 1)
        return indices.filter((i) => i >= 1).map((i) => o[i - 1]);
      return o;
    }
    if (o && typeof o === "object") {
      const out: Record<string, unknown> = {};
      for (const [k, v] of Object.entries(o)) out[k] = cut(v);
      return out;
    }
    return o;
  };
  const decimated = cut(result) as Record<string, unknown>;
  for (const k of Object.keys(result)) delete result[k];
  Object.assign(result, decimated);
  return {
    originalSamples: n,
    keptSamples: indices.length,
    indices,
    rule: `time-aligned arrays cut at 'indices'; arrays of length originalSamples-1 cut at i-1 for kept i>=1; keeps first/last, ±3 samples around the strongest >20%-of-range single-step jumps (<= ${Math.floor(eventBudget / 7)} such events) and capillary events, then a uniform stride`,
  };
}

/* ------------------------------------------------------------------ */
/* Solve like the worker                                               */
/* ------------------------------------------------------------------ */

interface Solved {
  mode: "steady" | "transient";
  wallTimeMs: number;
  result: Record<string, unknown>;
  aborted: boolean;
}

async function solveLikeWorker(config: NetworkConfig): Promise<Solved> {
  const decoded = decodeAndValidateNetwork(cloneConfig(config));
  if (decoded.errors.length > 0) throw new Error(decoded.errors.join("; "));
  const cfg = decoded.config;
  if (networkUsesRealFluid(cfg)) await initRealFluids();
  const mode = cfg.settings.mode as "steady" | "transient";
  const t0 = performance.now();
  const shouldAbort = () => performance.now() - t0 > TIME_LIMIT_S * 1000;
  const result =
    mode === "transient"
      ? solveTransient(cfg, { shouldAbort })
      : solveSteady(cfg, { shouldAbort });
  const wallTimeMs = performance.now() - t0;
  return {
    mode,
    wallTimeMs,
    result: result as unknown as Record<string, unknown>,
    aborted: (result as { aborted?: boolean }).aborted === true,
  };
}

/* ------------------------------------------------------------------ */
/* Builder cases                                                       */
/* ------------------------------------------------------------------ */

interface BuilderCase {
  id: string;
  builder: string;
  options: unknown;
  source: string;
  build: () => NetworkConfig;
}

function applySegregatedTemps(config: NetworkConfig) {
  // Copy of the helper in src/ui/tests/nureth.test.ts (laminar-branch seed).
  const seg: Record<string, number> = {
    ANCHOR: 700,
    CORE: 373,
    RISER_BOT: 1100,
    RISER_TOP: 1100,
    HX: 1100,
    HX_OUT: 373,
    DC_BOT: 373,
  };
  for (const node of config.nodes)
    if (seg[node.id] !== undefined) node.temperature = seg[node.id];
}

function nbsRow(
  rowId: string,
  flow: Record<string, unknown>,
  endTime = 60,
): NetworkConfig {
  const p = NBS_CHILLDOWN_DATA.find((x) => x.id === rowId)!;
  return ex.buildChilldownTwoPhase({
    segments: 3,
    length: NBS_CHILLDOWN_RIG.lengthM,
    drivingPressure: p.drivingPressure.pa,
    outletPressure: 101325,
    fluidName: p.fluid === "LH2" ? "ParaHydrogen" : "Nitrogen",
    ...(p.inletCondition === "subcooled"
      ? { inletTemperature: p.subcooledAtTemperature!.K }
      : {}),
    ...NBS_LINE_WALL_MODEL,
    ...flow,
    initialTemperature: initialWallTemperatureForPoint(p).K,
    dt: NBS_TIME_STEP_S[p.fluid],
    endTime,
    timeStepping: "fixed",
  } as Parameters<typeof ex.buildChilldownTwoPhase>[0]);
}

const PSI = 6894.757293168;
const cd = (id: string, source: string, options: Parameters<typeof ex.buildChilldown>[0]): BuilderCase => ({
  id, builder: "buildChilldown", options, source, build: () => ex.buildChilldown(options),
});
const cd2 = (id: string, source: string, options: NonNullable<Parameters<typeof ex.buildChilldownTwoPhase>[0]>): BuilderCase => ({
  id, builder: "buildChilldownTwoPhase", options, source, build: () => ex.buildChilldownTwoPhase(options),
});
const lm = (id: string, source: string, options: Parameters<typeof ex.buildLeeMartin>[0]): BuilderCase => ({
  id, builder: "buildLeeMartin", options, source, build: () => ex.buildLeeMartin(options),
});
const gfr = (
  id: string,
  source: string,
  options: Parameters<typeof ex.buildGfrLoop>[0],
  segregated = false,
): BuilderCase => ({
  id, builder: "buildGfrLoop", options: { ...options, segregatedTemps: segregated || undefined }, source,
  build: () => {
    const c = ex.buildGfrLoop(options);
    if (segregated) applySegregatedTemps(c);
    return c;
  },
});

const chilldownBase = {
  segments: 15, endTime: 300, dt: 1, h: 3500, timeStepping: "fixed" as const,
  inletPressure: 5.0e6, outletPressure: 0.5e6, inletTemperature: 90,
};

const BUILDER_CASES: BuilderCase[] = [
  // Lee–Martin entrapped-air (leeMartin.test.ts, benchmarks-report.ts)
  lm("lee-martin-default", "leeMartin.test.ts, benchmarks-report.ts", undefined),
  lm("lee-martin-dt0.003-end4", "leeMartin.test.ts (RK4 convergence)", { dt: 0.003, endTime: 4 }),
  lm("lee-martin-dt0.01-end4", "leeMartin.test.ts (parameter sensitivity baseline)", { dt: 0.01, endTime: 4 }),
  lm("lee-martin-pr3.5-dt0.01-end4", "leeMartin.test.ts (parameter sensitivity)", { pressureRatio: 3.5, dt: 0.01, endTime: 4 }),
  lm("lee-martin-alpha0.55-dt0.01-end4", "leeMartin.test.ts (parameter sensitivity)", { alphaG: 0.55, dt: 0.01, endTime: 4 }),
  // GFR passive cooling loop (nureth.test.ts)
  gfr("gfr-transient-default", "nureth.test.ts #1/#6", { mode: "transient" }),
  gfr("gfr-steady-default", "nureth.test.ts #2/#5", { mode: "steady" }),
  gfr("gfr-steady-p1.05e4-d0.05-segregated", "nureth.test.ts #3 (laminar scaling)", { mode: "steady", pressure: 1.05e4, diameter: 0.05 }, true),
  gfr("gfr-steady-p2.1e4-d0.05-segregated", "nureth.test.ts #3 (laminar scaling)", { mode: "steady", pressure: 2.1e4, diameter: 0.05 }, true),
  gfr("gfr-steady-p1.5e5-d0.05", "nureth.test.ts #4 (turbulent scaling)", { mode: "steady", pressure: 1.5e5, diameter: 0.05 }),
  gfr("gfr-steady-p3e5-d0.05", "nureth.test.ts #4 (turbulent scaling)", { mode: "steady", pressure: 3e5, diameter: 0.05 }),
  gfr("gfr-steady-helium", "nureth.test.ts #5 (CO2 vs helium)", { mode: "steady", fluidParams: { R: 2077, gamma: 1.667, mu: 1.9e-5, cp: 5193 } }),
  // Single-phase chilldown (chilldown.test.ts)
  cd("chilldown-default", "canvasLayout.test.ts (default options)", undefined),
  cd("chilldown-n15-dt1-end300", "chilldown.test.ts baseOptions (Fig-14/15 structure)", chilldownBase),
  cd("chilldown-n15-p3e6-dt2-end200", "chilldown.test.ts #3 trend (lowest dP)", { ...chilldownBase, inletPressure: 0.5e6 + 1.0e6, endTime: 200, dt: 2 }),
  cd("chilldown-n10-fixed-dt1-end200", "chilldown.test.ts fixed-vs-adaptive", { ...chilldownBase, segments: 10, endTime: 200, dt: 1 }),
  cd("chilldown-n10-adaptive-end200", "chilldown.test.ts fixed-vs-adaptive", { ...chilldownBase, segments: 10, timeStepping: "adaptive", endTime: 200 }),
  // Two-phase real-fluid chilldown (chilldownTwoPhase.test.ts and friends)
  cd2("chilldown2p-default", "canvasLayout.test.ts / real-fluid-performance.ts (default options)", {}),
  cd2("chilldown2p-n4-l60.96-p0.5169e6-dt15-end300", "chilldownTwoPhase.test.ts base N=4 solve", { segments: 4, length: 60.96, drivingPressure: 0.5169e6, outletPressure: 101325, dt: 15, endTime: 300, timeStepping: "fixed" }),
  cd2("chilldown2p-n3-l60.96-p0.4257e6-dt10-end300", "chilldownTwoPhase.test.ts pressure sweep", { segments: 3, length: 60.96, drivingPressure: 0.4257e6, outletPressure: 101325, dt: 10, endTime: 300, timeStepping: "fixed" }),
  cd2("chilldown2p-n3-subcooled-76K-p86.73psia-dt10-end200", "chilldownTwoPhase.test.ts subcooled flashing energy balance", { segments: 3, length: 60.96, drivingPressure: 86.73 * 6894.757, outletPressure: 101325, outletTemperature: 300, initialTemperature: 300, inletTemperature: 76.0, outletWallCoupling: "upwind", dt: 10, endTime: 200, timeStepping: "fixed" }),
  cd2("chilldown2p-n3-lh2-darr-hartwig-p74.97psia-dt5-end150", "chilldownTwoPhase.test.ts Darr–Hartwig LH2 trend", { segments: 3, length: 60.96, drivingPressure: 74.97 * PSI, outletPressure: 101325, outletTemperature: 300, initialTemperature: 300, fluidName: "ParaHydrogen", outletWallCoupling: "upwind", correlationModel: "darrHartwig", dt: 5, endTime: 150, timeStepping: "fixed" }),
  cd2("chilldown2p-n2-l6-ttwf-dt2.5-end5", "chilldownTwoPhase.test.ts ttWf short solve", { segments: 2, length: 6, drivingPressure: 0.5169e6, outletPressure: 101325, outletTemperature: 300, initialTemperature: 300, fluidName: "Nitrogen", outletWallCoupling: "upwind", correlationModel: "ttWf", dt: 2.5, endTime: 5, timeStepping: "fixed" }),
  cd2("chilldown2p-n2-l6-ttwf-fluidfront-dt2.5-end5", "chilldownTwoPhase.test.ts fluidFront short solve", { segments: 2, length: 6, drivingPressure: 0.5169e6, outletPressure: 101325, outletTemperature: 300, initialTemperature: 300, fluidName: "Nitrogen", outletWallCoupling: "upwind", correlationModel: "ttWf", fluidFront: true, dt: 2.5, endTime: 5, timeStepping: "fixed" }),
  // NBS wall + flow model rows (chilldownFlowModel.test.ts)
  { id: "chilldown2p-nbs-subLN2-P61.74-flow-n3-end60", builder: "buildChilldownTwoPhase", options: { row: "subLN2-P61.74", wall: "NBS_LINE_WALL_MODEL", flow: "NBS_LINE_FLOW_MODEL", segments: 3, endTime: 60 }, source: "chilldownFlowModel.test.ts", build: () => nbsRow("subLN2-P61.74", NBS_LINE_FLOW_MODEL) },
  { id: "chilldown2p-nbs-satLN2-P86.73-flow-n3-end60", builder: "buildChilldownTwoPhase", options: { row: "satLN2-P86.73", wall: "NBS_LINE_WALL_MODEL", flow: "NBS_LINE_FLOW_MODEL", segments: 3, endTime: 60 }, source: "chilldownFlowModel.test.ts", build: () => nbsRow("satLN2-P86.73", NBS_LINE_FLOW_MODEL) },
  { id: "chilldown2p-nbs-satLN2-P86.73-noinertia-n3-end60", builder: "buildChilldownTwoPhase", options: { row: "satLN2-P86.73", wall: "NBS_LINE_WALL_MODEL", flow: "NBS_LINE_FLOW_MODEL + longitudinalInertia:false", segments: 3, endTime: 60 }, source: "chilldownFlowModel.test.ts", build: () => nbsRow("satLN2-P86.73", { ...NBS_LINE_FLOW_MODEL, longitudinalInertia: false }) },
  { id: "chilldown2p-nbs-subLN2-P74.97-flow-n3-end100", builder: "buildChilldownTwoPhase", options: { row: "subLN2-P74.97", wall: "NBS_LINE_WALL_MODEL", flow: "NBS_LINE_FLOW_MODEL", segments: 3, endTime: 100 }, source: "chilldownFlowModel.test.ts", build: () => nbsRow("subLN2-P74.97", NBS_LINE_FLOW_MODEL, 100) },
];

/**
 * Test-/script-only config exports of examples.ts that are NOT in the
 * Examples menu (sanity*, GFSSP benchmarks, pumpStartup, N2O venturi pair,
 * cryogenicLineChilldownTwoPhase, …). Goldens for these cost little and the
 * Rust ports of sanity-examples / gfssp-benchmarks / cavitatingVenturi tests
 * want them.
 */
const EXTRA_CONFIG_EXPORTS: Record<string, NetworkConfig> = {
  "sanity-hydrostatic-column": ex.sanityHydrostaticColumn,
  "sanity-flow-split": ex.sanityFlowSplit,
  "sanity-equal-t-mixing": ex.sanityEqualTMixing,
  "sanity-tank-equalization": ex.sanityTankEqualization,
  "sanity-conduction-ladder-cooldown": ex.sanityConductionLadderCooldown,
  "pump-startup": ex.pumpStartup,
  "gfssp-ex13-conduction-rod": ex.gfsspEx13ConductionRod,
  "gfssp-n2-n2-counterflow-hx": ex.gfsspN2N2CounterflowHX,
  "gfssp-ex5-water-water-hx": ex.gfsspEx5WaterWaterHX,
  "cryogenic-line-chilldown-two-phase": ex.cryogenicLineChilldownTwoPhase,
  "nitrous-oxide-cavitating-venturi": ex.nitrousOxideCavitatingVenturi,
  "nitrous-oxide-cavitating-venturi-steady": ex.nitrousOxideCavitatingVenturiSteady,
};
for (const [id, config] of Object.entries(EXTRA_CONFIG_EXPORTS)) {
  BUILDER_CASES.push({
    id,
    builder: "(config export of src/ui/examples.ts, not in the Examples menu)",
    options: null,
    source: "sanity-examples / gfssp-benchmarks / cavitatingVenturi tests",
    build: () => config,
  });
}

/* ------------------------------------------------------------------ */
/* Main                                                                */
/* ------------------------------------------------------------------ */

const provenance = tsTreeProvenance();

interface ManifestEntry {
  id: string;
  kind: "example" | "builder";
  mode?: string;
  wallTimeMs?: number;
  bytes?: number;
  samples?: number;
  decimated?: boolean;
  converged?: unknown;
  status: "ok" | "skipped" | "failed";
  reason?: string;
}
const manifest: ManifestEntry[] = [];

async function dump(
  entryKind: "example" | "builder",
  id: string,
  meta: Record<string, unknown>,
  config: NetworkConfig,
  outDirName: string,
) {
  const dir = join(goldenDir, outDirName);
  mkdirSync(dir, { recursive: true });
  const rec: ManifestEntry = { id, kind: entryKind, status: "ok" };
  manifest.push(rec);
  try {
    // .fn next to builder results (examples live in /examples).
    if (entryKind === "builder") {
      const text = serializeText(config);
      writeFileSync(join(dir, `${id}.fn`), text);
      const parsed = parseText(text);
      const norm = (c: unknown) => JSON.parse(JSON.stringify(c));
      if (parsed.errors.length > 0 || !isDeepStrictEqual(norm(parsed.config), norm(config)))
        throw new Error(
          `.fn round trip failed: ${parsed.errors.map((e) => e.message).join("; ") || "config differs"}`,
        );
    }
    const t = performance.now();
    const solved = await solveLikeWorker(config);
    rec.mode = solved.mode;
    rec.wallTimeMs = Math.round(solved.wallTimeMs);
    if (solved.aborted) {
      rec.status = "skipped";
      rec.reason = `solve exceeded ${TIME_LIMIT_S} s time limit (aborted)`;
      console.log(`SKIP ${id}: ${rec.reason}`);
      if (entryKind === "builder") rmSync(join(dir, `${id}.fn`), { force: true });
      return;
    }
    const result = solved.result;
    const decimation = decimate(result);
    rec.converged = result.converged;
    rec.samples = (result.times as unknown[] | undefined)?.length;
    rec.decimated = decimation !== null;
    const doc = {
      format: "openflume-golden/1",
      id,
      kind: entryKind,
      ...meta,
      provenance: { ...provenance, producedBy: "scripts/rust-port/dump-goldens.ts" },
      mode: solved.mode,
      wallTimeMs: solved.wallTimeMs,
      wallTimeNote:
        "Node solve time only (real-fluid init excluded), single run, warm JIT order = dump order; indicative, not a benchmark.",
      decimation,
      result: enc(result),
    };
    const json = JSON.stringify(doc);
    writeFileSync(join(dir, `${id}.json`), json);
    rec.bytes = json.length;
    console.log(
      `ok   ${id} [${solved.mode}] ${(solved.wallTimeMs / 1000).toFixed(2)} s, ${(json.length / 1024).toFixed(0)} KiB, converged=${String(result.converged)}${decimation ? `, decimated ${decimation.originalSamples}→${decimation.keptSamples}` : ""} (+${((performance.now() - t) / 1000).toFixed(1)} s total)`,
    );
  } catch (err) {
    rec.status = "failed";
    rec.reason = err instanceof Error ? err.message : String(err);
    console.log(`FAIL ${id}: ${rec.reason}`);
  }
}

const wanted = (id: string) => !only || only.includes(id);

if (!kind || kind === "examples") {
  for (const e of listExamples()) {
    if (!wanted(e.slug)) continue;
    await dump(
      "example",
      e.slug,
      { name: e.name, group: e.group, configFile: `examples/${e.slug}.fn` },
      e.config,
      "examples",
    );
  }
}
if (!kind || kind === "builders") {
  for (const c of BUILDER_CASES) {
    if (!wanted(c.id)) continue;
    let config: NetworkConfig;
    try {
      config = c.build();
    } catch (err) {
      manifest.push({ id: c.id, kind: "builder", status: "failed", reason: String(err) });
      console.log(`FAIL ${c.id}: build: ${String(err)}`);
      continue;
    }
    await dump(
      "builder",
      c.id,
      { builder: c.builder, options: c.options ?? null, usedBy: c.source, configFile: `builders/${c.id}.fn` },
      config,
      "builders",
    );
  }
}

// Manifest: merge with any previous one when running a subset.
let all = manifest;
if (only || kind) {
  try {
    const prev = JSON.parse(
      (await import("node:fs")).readFileSync(join(goldenDir, "manifest.json"), "utf8"),
    ) as { entries: ManifestEntry[] };
    const ids = new Set(manifest.map((m) => `${m.kind}:${m.id}`));
    all = [...prev.entries.filter((m) => !ids.has(`${m.kind}:${m.id}`)), ...manifest];
  } catch {
    /* no previous manifest */
  }
}
writeFileSync(
  join(goldenDir, "manifest.json"),
  JSON.stringify({ provenance, timeLimitS: TIME_LIMIT_S, entries: all }, null, 2) + "\n",
);

let total = 0;
for (const d of ["examples", "builders"]) {
  try {
    for (const f of readdirSync(join(goldenDir, d)))
      if (f.endsWith(".json")) total += statSync(join(goldenDir, d, f)).size;
  } catch {
    /* absent */
  }
}
console.log(`\nTotal golden JSON: ${(total / 1048576).toFixed(2)} MiB`);
if (manifest.some((m) => m.status === "failed")) process.exitCode = 1;
