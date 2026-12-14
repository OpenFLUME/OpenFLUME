/**
 * Generates crates/core/tests/golden/correlation_cases.json: TypeScript
 * reference results for the convection-correlation layer (src/core/
 * correlations.ts) together with the real-fluid property calls those results
 * consumed, so the Rust port of the layer is verified before the Rust
 * real-fluid adapter exists.
 *
 * Mechanism ("recorded fluid").  Each fluid below is a RealFluid subclass that
 * logs every property call the correlation layer makes (method, arguments,
 * result or error).  The scenarios mirror the TypeScript tests that exercise
 * the layer (correlations.test.ts, customCorrelation.test.ts,
 * closureParams.test.ts, diagnostics.test.ts, darrHartwig.test.ts,
 * ttWf.test.ts, fluidFrontTransport.test.ts, externalTransport.test.ts); the
 * results of each scenario are stored as `cases.<name>`.  The Rust tests
 * (crates/core/tests/support/recorded.rs) rebuild a `RealFluidApi` from the
 * logs by exact-argument lookup (with a ~1e-9 relative tolerance on arguments
 * that are recomputed inside the correlation, e.g. the vapor-temperature
 * clamp), run the SAME scenarios through the Rust layer, and compare with the
 * stored TypeScript results.
 *
 * `clampPH` entries are `clampToValidPH(name, P, h)` (a module function, not a
 * fluid method) recorded for every (P, h) a scenario hands the correlations.
 *
 * Regenerate (only for a deliberate change): npx tsx crates/core/tests/golden/gen_correlation_cases.ts
 */
import { execSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { initRealFluids, RealFluid } from "../../../../src/core";
import {
  clampToValidPH,
  getFluidLimits,
} from "../../../../src/core/fluids/realFluid";
import {
  evaluateConvectionH,
  updateDarrHartwigLatches,
  updateTtWfStates,
  darrHartwigHeatFlux,
  ttWfHeatFlux,
  miropolskiiPipeH,
} from "../../../../src/core/correlations";
import type {
  CorrelationConductor,
  CorrelationCtx,
  CorrelationState,
} from "../../../../src/core/correlations";
import {
  DEFAULT_CLOSURE_PARAMS,
  resolveClosureParams,
} from "../../../../src/core/closureParams";
import { HeatedPipe } from "../../../../src/core/components";
import { getSolverDiagnostics, resetSolverDiagnostics } from "../../../../src/core/diagnostics";
import { darrHartwigWetTemperature } from "../../../../src/core/darrHartwig";
import { compileExpression } from "../../../../src/core/usercode/expression";

const OUT = join(dirname(fileURLToPath(import.meta.url)), "correlation_cases.json");

await initRealFluids();

/* ------------------------------------------------------------------ */
/* Recording fluid                                                     */
/* ------------------------------------------------------------------ */

interface Call {
  m: string;
  a: number[];
  r?: unknown;
  e?: string;
}

class LogFluid extends RealFluid {
  readonly calls = new Map<string, Call>();

  private rec<T>(m: string, a: number[], f: () => T): T {
    const key = `${m}|${a.map((x) => String(x)).join(",")}`;
    try {
      const r = f();
      if (!this.calls.has(key)) this.calls.set(key, { m, a, r });
      return r;
    } catch (e) {
      if (!this.calls.has(key))
        this.calls.set(key, {
          m,
          a,
          e: e instanceof Error ? e.message : String(e),
        });
      throw e;
    }
  }

  statePH(P: number, h: number) {
    return this.rec("statePH", [P, h], () => super.statePH(P, h));
  }
  viscosity(P: number, T: number) {
    return this.rec("viscosity", [P, T], () => super.viscosity(P, T));
  }
  cp(P: number, T: number) {
    return this.rec("cp", [P, T], () => super.cp(P, T));
  }
  density(P: number, T: number) {
    return this.rec("density", [P, T], () => super.density(P, T));
  }
  enthalpyPT(P: number, T: number) {
    return this.rec("enthalpyPT", [P, T], () => super.enthalpyPT(P, T));
  }
  saturationProperties(P: number) {
    return this.rec("saturationProperties", [P], () =>
      super.saturationProperties(P),
    );
  }
  saturationTemperature(P: number) {
    return this.rec("saturationTemperature", [P], () =>
      super.saturationTemperature(P),
    );
  }
  surfaceTension(P: number) {
    return this.rec("surfaceTension", [P], () => super.surfaceTension(P));
  }
  transportPropsPT(P: number, T: number) {
    return this.rec("transportPropsPT", [P, T], () =>
      super.transportPropsPT(P, T),
    );
  }

  /** Record clampToValidPH(name, P, h) for a (P, h) handed to the layer. */
  primeClamp(P: number, h: number) {
    const key = `clampPH|${P},${h}`;
    if (!this.calls.has(key)) {
      const r = clampToValidPH(this.fluidName, P, h);
      this.calls.set(key, { m: "clampPH", a: [P, h], r });
    }
  }

  /** Prime the clamp for every (P, h) the correlation layer can derive. */
  primeAll(state?: CorrelationState) {
    if (state?.nodeH) {
      for (const [id, h] of state.nodeH) {
        const P = state.nodeP.get(id);
        if (P !== undefined) this.primeClamp(P, h);
      }
    }
    for (const c of [...this.calls.values()]) {
      if (c.m === "enthalpyPT") this.primeClamp(c.a[0], c.r as number);
    }
  }

  fluidRecord() {
    this.primeAll();
    const lim = getFluidLimits(this.fluidName);
    return {
      name: this.fluidName,
      criticalTemperature: this.criticalTemperature(),
      criticalPressure: this.criticalPressure(),
      limits: {
        pmin: lim.Pmin,
        pmax: lim.Pmax,
        hmin: lim.hmin,
        hmax: lim.hmax,
        tmin: lim.Tmin,
        tmax: lim.Tmax,
      },
      calls: [...this.calls.values()],
    };
  }
}

/* ------------------------------------------------------------------ */
/* Helpers                                                             */
/* ------------------------------------------------------------------ */

const fluids: Record<string, LogFluid> = {
  water: new LogFluid("Water"),
  nitrogen: new LogFluid("Nitrogen"),
  paraH2: new LogFluid("ParaHydrogen"),
  r21: new LogFluid("R21"),
};
const cases: Record<string, unknown> = {};

type Ctx = CorrelationCtx;

function simpleCtx(
  fluid: RealFluid,
  extra: Partial<Ctx> = {},
  branches: Ctx["branches"] = [{ id: "b1", from: "A", to: "B" }],
): Ctx {
  return {
    fluid,
    isRealFluid: true,
    branches,
    nBranch: branches.length,
    nodeMap: new Map([
      ["A", { id: "A", type: "internal" }],
      ["B", { id: "B", type: "boundary" }],
      ["WALL", { id: "WALL", type: "boundary" }],
    ]),
    ...extra,
  };
}

function conv(
  correlation: Record<string, unknown>,
  opts: { id?: string; from?: string; to?: string; h?: number; area?: number } = {},
): CorrelationConductor {
  return {
    id: opts.id ?? "conv0",
    from: opts.from ?? "A",
    to: opts.to ?? "WALL",
    type: {
      kind: "convection",
      ...(opts.h !== undefined ? { h: opts.h } : {}),
      area: opts.area ?? 1,
      correlation: correlation as never,
    },
  };
}

function run(
  lf: LogFluid,
  cond: CorrelationConductor,
  ctx: Ctx,
  state: CorrelationState,
  prevH?: number,
  t?: number,
): number {
  lf.primeAll(state);
  const h = evaluateConvectionH(cond, ctx, state, prevH, t);
  lf.primeAll(state);
  return h;
}

const sweepState = (
  id: string,
  P: number,
  T: number,
  h: number | undefined,
  mdots: number[],
  solidT?: Record<string, number>,
): CorrelationState => ({
  nodeP: new Map([[id, P]]),
  nodeT: new Map([[id, T]]),
  ...(h !== undefined ? { nodeH: new Map([[id, h]]) } : {}),
  mdots,
  ...(solidT ? { solidT: new Map(Object.entries(solidT)) } : {}),
});

/* ------------------------------------------------------------------ */
/* Water                                                               */
/* ------------------------------------------------------------------ */
{
  const lf = fluids.water;

  // closureParams.test.ts — DB explicit defaults vs omitted
  {
    const P = 1e5;
    const T = 300;
    const hN = lf.enthalpyPT(P, T);
    const cond = conv({ model: "dittusBoelter", diameter: 0.1 });
    const mdots = [0.5, 5, 50];
    const h: number[] = [];
    const hDefaulted: number[] = [];
    const hT: number[] = [];
    for (const m of mdots) {
      const st = sweepState("A", P, T, hN, [m]);
      h.push(run(lf, cond, simpleCtx(lf), st));
      hDefaulted.push(
        run(lf, cond, simpleCtx(lf, { closureParams: DEFAULT_CLOSURE_PARAMS }), st),
      );
      hT.push(run(lf, cond, simpleCtx(lf), sweepState("A", P, T, undefined, [m])));
    }
    cases["water.dittusBoelter.closure"] = { P, T, hNode: hN, mdots, h, hDefaulted, hT };
  }

  // correlations.test.ts — custom expression ≈ built-in DB across flow rates
  {
    const DB_EXPR = "0.023 * (G * D / mu)^0.8 * (cp * mu / k)^0.4 * k / D";
    const P = 2e5;
    const T = 350;
    const D = 0.03;
    const Aflow = (Math.PI / 4) * D * D;
    const hN = lf.enthalpyPT(P, T);
    const builtin = conv({ model: "dittusBoelter", diameter: D, flowArea: Aflow }, { area: 0.01 });
    const custom = conv(
      { model: "custom", expression: DB_EXPR, diameter: D, flowArea: Aflow },
      { area: 0.01 },
    );
    const mdots = [0.5, 5, 50];
    const out = { P, T, D, hNode: hN, mdots, DB_EXPR, builtin: [] as number[], custom: [] as number[], builtinT: [] as number[], customT: [] as number[] };
    for (const m of mdots) {
      const st = sweepState("A", P, T, hN, [m]);
      const stT = sweepState("A", P, T, undefined, [m]);
      out.builtin.push(run(lf, builtin, simpleCtx(lf), st));
      out.custom.push(run(lf, custom, simpleCtx(lf), st));
      out.builtinT.push(run(lf, builtin, simpleCtx(lf), stT));
      out.customT.push(run(lf, custom, simpleCtx(lf), stT));
    }
    cases["water.customVsDittusBoelter"] = out;
  }

  // diagnostics.test.ts — h-floor clamp binds at zero flow
  {
    const P = 1e5;
    const T = 300;
    const hN = lf.enthalpyPT(P, T);
    const cond = conv({ model: "dittusBoelter", diameter: 1 });
    const h0 = run(lf, cond, simpleCtx(lf), sweepState("A", P, T, hN, [0]));
    const hFlow = run(lf, cond, simpleCtx(lf), sweepState("A", P, T, hN, [5]));
    cases["water.hFloorClamp"] = { P, T, hNode: hN, hZeroFlow: h0, hFlow };
  }

  // custom-scope identifiers on a real fluid (subcooled liquid)
  {
    const P = 2e5;
    const T = 350;
    const D = 0.03;
    const Aflow = (Math.PI / 4) * D * D;
    const hN = lf.enthalpyPT(P, T);
    const exprs = [
      "rho",
      "mu * 1e7",
      "cp",
      "k * 1e4",
      "Pr * 100",
      "Re * 1e-3",
      "G",
      "D * 1e3",
      "flowArea * 1e6",
      "Tf",
      "Tw",
      "P * 1e-3",
      "quality",
      "area * 1e4",
      "t + 7",
      "param('a') + params.b",
    ];
    const rows: Array<Record<string, unknown>> = [];
    for (const expr of exprs) {
      const cond = conv(
        {
          model: "custom",
          expression: expr,
          diameter: D,
          flowArea: Aflow,
          params: { a: 3, b: 4 },
        },
        { area: 0.01 },
      );
      const withH = run(lf, cond, simpleCtx(lf), sweepState("A", P, T, hN, [5], { WALL: 400 }), undefined, 2.5);
      const noH = run(lf, cond, simpleCtx(lf), sweepState("A", P, T, undefined, [5], { WALL: 400 }), undefined, 2.5);
      rows.push({ expr, withH, noH });
    }
    cases["water.customScope"] = { P, T, D, hNode: hN, mdot: 5, rows };
  }

  // custom scope on a two-phase state (quality present)
  {
    const P = 1e5;
    const sat = lf.saturationProperties(P);
    const hMix = 0.5 * (sat.hf + sat.hg);
    const cond = conv({ model: "custom", expression: "quality * 1000", diameter: 0.03 });
    const h = run(lf, cond, simpleCtx(lf), sweepState("A", P, sat.Tsat, hMix, [1]));
    cases["water.customQuality"] = { P, hNode: hMix, h };
  }
}

/* ------------------------------------------------------------------ */
/* Nitrogen                                                            */
/* ------------------------------------------------------------------ */
{
  const lf = fluids.nitrogen;

  // closureParams.test.ts — Miropolskii two-phase (explicit defaults == omitted)
  {
    const P = 5e5;
    const sat = lf.saturationProperties(P);
    const hMix = 0.5 * (sat.hf + sat.hg);
    const cond = conv({ model: "miropolskii", diameter: 0.015875 });
    const branches = [
      { id: "b1", from: "F0", to: "A" },
      { id: "b2", from: "A", to: "F2" },
    ];
    const mkCtx = (extra: Partial<Ctx> = {}): Ctx => ({
      fluid: lf,
      isRealFluid: true,
      branches,
      nBranch: 2,
      nodeMap: new Map([
        ["F0", { id: "F0", type: "boundary" }],
        ["A", { id: "A", type: "internal" }],
        ["F2", { id: "F2", type: "boundary" }],
        ["WALL", { id: "WALL", type: "boundary" }],
      ]),
      ...extra,
    });
    const mdots = [0.02, 0.2, 2];
    const h: number[] = [];
    const hDefaulted: number[] = [];
    for (const m of mdots) {
      const st: CorrelationState = {
        nodeP: new Map([["A", P]]),
        nodeT: new Map([["A", sat.Tsat]]),
        nodeH: new Map([["A", hMix]]),
        mdots: [m, m],
      };
      h.push(run(lf, cond, mkCtx(), st));
      hDefaulted.push(run(lf, cond, mkCtx({ closureParams: DEFAULT_CLOSURE_PARAMS }), st));
    }
    cases["nitrogen.miropolskii.twoPhase"] = { P, hNode: hMix, Tsat: sat.Tsat, mdots, h, hDefaulted };

    // closure constants REACH the convection h
    const ctx1: Ctx = {
      fluid: lf,
      isRealFluid: true,
      branches: [{ id: "b1", from: "F0", to: "A" }],
      nBranch: 1,
      nodeMap: new Map([
        ["F0", { id: "F0", type: "boundary" }],
        ["A", { id: "A", type: "internal" }],
        ["WALL", { id: "WALL", type: "boundary" }],
      ]),
      closureParams: DEFAULT_CLOSURE_PARAMS,
    };
    const st: CorrelationState = {
      nodeP: new Map([["A", P]]),
      nodeT: new Map([["A", sat.Tsat]]),
      nodeH: new Map([["A", hMix]]),
      mdots: [0.2],
    };
    const h0 = run(lf, cond, ctx1, st);
    const h1 = run(lf, cond, { ...ctx1, closureParams: resolveClosureParams({ miropolskii: { leadingCoefficient: 2 * 0.023 } }) }, st);
    const h2 = run(lf, cond, { ...ctx1, closureParams: resolveClosureParams({ miropolskii: { yCoefficient: 0 } }) }, st);
    cases["nitrogen.miropolskii.closureReach"] = { P, hNode: hMix, mdot: 0.2, h0, h1, h2 };

    // HeatedPipe branch heat honouring the threaded closure params
    const mk = (closure?: typeof DEFAULT_CLOSURE_PARAMS) =>
      new HeatedPipe(10, 0.015875, 1.5e-6, 0, 50, 300, "miropolskii", closure);
    const q0 = mk().getBranchHeat(0.2, 90, 1000, lf, P, hMix);
    const q1 = mk(DEFAULT_CLOSURE_PARAMS).getBranchHeat(0.2, 90, 1000, lf, P, hMix);
    const q2 = mk(resolveClosureParams({ miropolskii: { leadingCoefficient: 2 * 0.023 } })).getBranchHeat(0.2, 90, 1000, lf, P, hMix);
    const hPipe = miropolskiiPipeH(0.2, 0.015875, lf, P, hMix);
    lf.primeClamp(P, hMix);
    cases["nitrogen.heatedPipe"] = { P, hNode: hMix, q0, q1, q2, hPipe, mdot: 0.2, tUp: 90, cp: 1000 };
  }

  // correlations.test.ts — Miropolskii hand-calc (two-phase) + single-phase fallback
  {
    const P = 101325;
    const D = 0.05;
    const Aflow = (Math.PI / 4) * D * D;
    const sat = lf.saturationProperties(P);
    const out: Array<Record<string, unknown>> = [];
    for (const [mdot, quality] of [[0.2, 0.5], [0.1, 0.2], [0.4, 0.5], [0.2, 0.001], [0.2, 0.999]]) {
      const hNode = sat.hf + quality * (sat.hg - sat.hf);
      const cond = conv({ model: "miropolskii", diameter: D, flowArea: Aflow }, { area: 0.01 });
      const branches = [
        { id: "b1", from: "in", to: "A" },
        { id: "b2", from: "A", to: "out" },
      ];
      const ctx = simpleCtx(lf, {}, branches);
      const st: CorrelationState = {
        nodeP: new Map([["A", P]]),
        nodeT: new Map([["A", sat.Tsat]]),
        nodeH: new Map([["A", hNode]]),
        mdots: [mdot, mdot],
      };
      const h = run(lf, cond, ctx, st);
      const x = Math.max(0.01, Math.min(0.99, quality));
      const G = (0.5 * (Math.abs(mdot) + Math.abs(mdot))) / Aflow;
      const Re_g = (G * D) / sat.mug;
      const Pr_g = (sat.cpg * sat.mug) / sat.kg;
      const Y = 1 - 0.1 * Math.pow(sat.rhof / sat.rhog - 1, 0.4) * Math.pow(1 - x, 0.4);
      const Nu = 0.023 * Math.pow(Re_g * (x + (sat.rhog / sat.rhof) * (1 - x)), 0.8) * Math.pow(Pr_g, 0.4) * Y;
      out.push({ mdot, quality, hNode, h, hand: (Nu * sat.kg) / D });
    }
    cases["nitrogen.miropolskii.handCalc"] = { P, D, Aflow, rows: out };
  }
  {
    // single-phase node: miropolskii falls back to Dittus–Boelter
    const D = 0.03;
    const Aflow = (Math.PI / 4) * D * D;
    const rows: Array<Record<string, unknown>> = [];
    for (const [P, T] of [[5e5, 80], [5e5, 150], [2e5, 300]]) {
      const hN = lf.enthalpyPT(P, T);
      const miro = conv({ model: "miropolskii", diameter: D, flowArea: Aflow }, { area: 0.01 });
      const db = conv({ model: "dittusBoelter", diameter: D, flowArea: Aflow }, { area: 0.01 });
      const st = sweepState("A", P, T, hN, [0.5]);
      const stT = sweepState("A", P, T, undefined, [0.5]);
      rows.push({
        P,
        T,
        hNode: hN,
        miro: run(lf, miro, simpleCtx(lf), st),
        db: run(lf, db, simpleCtx(lf), st),
        miroT: run(lf, miro, simpleCtx(lf), stT),
        dbT: run(lf, db, simpleCtx(lf), stT),
      });
    }
    cases["nitrogen.miropolskii.singlePhase"] = { D, rows };
  }
}

/* ------------------------------------------------------------------ */
/* Para-hydrogen: Darr–Hartwig, TT-WF, fluid-front gate                */
/* ------------------------------------------------------------------ */
{
  const lf = fluids.paraH2;
  const P = 2e5;
  const D = 0.0102;
  const G = 38;
  const Afl = (Math.PI / 4) * D * D;
  const mdot = G * Afl;
  const sat = lf.saturationProperties(P);
  const hfg = sat.hg - sat.hf;

  // ---- darrHartwig plumbing (darrHartwig.test.ts §4, §7) ----
  {
    const mkCtx = (shared: CorrelationCtx["darrHartwig"]): Ctx => ({
      fluid: lf,
      isRealFluid: true,
      branches: [
        { id: "b0", from: "in", to: "f1" },
        { id: "b1", from: "f1", to: "out" },
      ],
      nBranch: 2,
      nodeMap: new Map([
        ["in", { id: "in", type: "boundary" }],
        ["f1", { id: "f1", type: "internal" }],
        ["out", { id: "out", type: "boundary" }],
      ]),
      darrHartwig: shared,
    });
    const cond: CorrelationConductor = {
      id: "c1",
      from: "f1",
      to: "w1",
      type: {
        kind: "convection",
        area: Math.PI * D * 0.5,
        correlation: { model: "darrHartwig", diameter: D, flowArea: Afl, axialPosition: 0.5 },
      },
    };
    const makeState = (Tw: number, xe = 0.3): CorrelationState => ({
      nodeP: new Map([["f1", P]]),
      nodeT: new Map([["f1", sat.Tsat]]),
      nodeH: new Map([["f1", sat.hf + xe * hfg]]),
      mdots: [mdot, mdot],
      solidT: new Map([["w1", Tw]]),
    });
    const fresh = () => mkCtx({ latch: new Map(), axialPosition: new Map([["c1", 0.5]]) });
    const direct = (extra: Record<string, unknown>) => {
      const r = darrHartwigHeatFlux(lf, {
        P,
        hNode: sat.hf + 0.3 * hfg,
        Tnode: sat.Tsat,
        Tw: 100,
        G,
        D,
        L: 0.5,
        latched: false,
        ...extra,
      } as never);
      return r.ok ? r.result.hEff : undefined;
    };

    const plumbing = {
      h: run(lf, cond, fresh(), makeState(100)),
      direct: direct({}),
      hRe: run(
        lf,
        { ...cond, type: { ...cond.type, correlation: { ...cond.type.correlation!, inletLiquidReynolds: 1e5 } } },
        fresh(),
        makeState(100),
      ),
      directRe: direct({ inletLiquidReynolds: 1e5 }),
      hNoWall: run(lf, cond, fresh(), { ...makeState(100), solidT: new Map() }),
      G,
      D,
      mdot,
    };
    cases["paraH2.darrHartwig.plumbing"] = plumbing;

    // latch state machine
    const shared = { latch: new Map<string, { rewetLatched: boolean }>(), axialPosition: new Map([["c1", 0.5]]) };
    const ctx = mkCtx(shared);
    const { Twet } = darrHartwigWetTemperature(G, D, sat.rhof, lf.surfaceTension(P), lf.criticalTemperature());
    const steps: Array<{ Tw: number; latched: boolean }> = [];
    const stepTo = (Tw: number) => {
      const st = makeState(Tw);
      lf.primeAll(st);
      updateDarrHartwigLatches(ctx, [cond], st);
      steps.push({ Tw, latched: shared.latch.get("c1")!.rewetLatched });
    };
    stepTo(100);
    stepTo(Twet - 0.5);
    stepTo(Twet + 1.5);
    stepTo(Twet + 2 + 0.5);
    stepTo(Twet - 0.5);
    const hLatched = run(lf, cond, ctx, makeState(Twet + 1.5));
    const directLatched = darrHartwigHeatFlux(lf, {
      P,
      hNode: sat.hf + 0.3 * hfg,
      Tnode: sat.Tsat,
      Tw: Twet + 1.5,
      G,
      D,
      L: 0.05,
      latched: true,
    });
    cases["paraH2.darrHartwig.latch"] = {
      Twet,
      steps,
      hLatched,
      directLatched: directLatched.ok ? directLatched.result.hEff : undefined,
    };
  }

  // ---- ttWf plumbing (ttWf.test.ts) ----
  {
    const wall = { massPerLength: 0.5, enthalpy: (T: number) => 385 * T };
    const cond: CorrelationConductor = {
      id: "conv-ttwf",
      from: "A",
      to: "WALL",
      type: {
        kind: "convection",
        area: 0.1,
        correlation: { model: "ttWf", diameter: D, axialPosition: 0.5, segmentLength: 1 },
      },
    };
    const accepted = { fWet: 0.3, rewetLatched: true };
    const mkCtx = (withState: boolean): Ctx => ({
      fluid: lf,
      isRealFluid: true,
      branches: [{ id: "b1", from: "A", to: "B" }],
      nBranch: 1,
      nodeMap: new Map([
        ["A", { id: "A", type: "internal" }],
        ["B", { id: "B", type: "boundary" }],
        ["WALL", { id: "WALL", type: "boundary" }],
      ]),
      ...(withState
        ? {
            ttWf: {
              state: new Map([["conv-ttwf", accepted]]),
              axialPosition: new Map([["conv-ttwf", 0.5]]),
              wall: new Map([["conv-ttwf", wall]]),
              lastSnapshot: new Map(),
            },
          }
        : {}),
    });
    const state: CorrelationState = {
      nodeP: new Map([["A", P]]),
      nodeT: new Map([["A", sat.Tsat]]),
      nodeH: new Map([["A", sat.hf + 0.5 * hfg]]),
      mdots: [0.01],
      solidT: new Map([["WALL", 40]]),
    };
    const h = run(lf, cond, mkCtx(true), state);
    const hNoState = run(lf, cond, mkCtx(false), state);
    const Gexp = (0.5 * 0.01) / ((Math.PI / 4) * D * D);
    const direct = ttWfHeatFlux(lf, {
      P,
      hNode: sat.hf + 0.5 * hfg,
      Tnode: sat.Tsat,
      Tw: 40,
      G: Gexp,
      D,
      L: 0,
      segmentLength: 1,
      wall,
      state: accepted,
      dt: 0,
    });
    cases["paraH2.ttWf.plumbing"] = {
      h,
      hNoState,
      hDirect: direct.ok ? direct.result.hEff : undefined,
      Gexp,
    };

    // lifecycle: t = 0 init, then accepted-step commits
    const wallState = (Tw: number): CorrelationState => ({ ...state, solidT: new Map([["WALL", Tw]]) });
    type Snap = Map<string, { fWet: number; rewetLatched: boolean; regime: string }> | undefined;
    const lifecycle = (seq: Array<{ Tw: number; dt?: number }>) => {
      const ctxL = mkCtx(true);
      ctxL.ttWf!.state.clear();
      resetSolverDiagnostics();
      const log: Array<Record<string, unknown>> = [];
      for (const { Tw, dt } of seq) {
        lf.primeAll(wallState(Tw));
        const s: Snap = updateTtWfStates(ctxL, [cond], wallState(Tw), dt);
        // after a commit the h-map evaluates the same accepted state
        const h = run(lf, cond, ctxL, wallState(Tw));
        log.push({
          Tw,
          dt: dt ?? null,
          snapshot: s?.get("conv-ttwf") ?? null,
          state: ctxL.ttWf!.state.get("conv-ttwf") ?? null,
          h,
        });
      }
      return { log, diagnostics: getSolverDiagnostics().ttWf };
    };
    const wet = darrHartwigWetTemperature(Gexp, D, sat.rhof, lf.surfaceTension(P), lf.criticalTemperature()).Twet;
    cases["paraH2.ttWf.lifecycle"] = {
      Twet: wet,
      // wall already below T_wet: starts wetted + latched
      wetStart: lifecycle([{ Tw: 30 }, { Tw: 30, dt: 0.5 }]),
      // hot start, then cooled below T_wet: latch sets, front advances
      quench: lifecycle([{ Tw: 100 }, { Tw: 25, dt: 0.5 }, { Tw: 25, dt: 0.5 }, { Tw: 100, dt: 0.5 }]),
    };
  }

  // ---- fluid-front gate (fluidFrontTransport.test.ts §C) ----
  {
    const Tnode = 100;
    const Tw = 300;
    const hNode = lf.enthalpyPT(P, Tnode);
    const mdotG = G * Afl;
    const mkAll = (a: number | undefined, flagged: boolean, fWet = 0) => {
      const cond: CorrelationConductor = {
        id: "conv0",
        from: "A",
        to: "WALL",
        type: {
          kind: "convection",
          area: Math.PI * D,
          correlation: {
            model: "ttWf",
            diameter: D,
            axialPosition: 0.5,
            segmentLength: 1,
            ...(flagged ? { fluidFront: true } : {}),
          } as never,
        },
      };
      const ctx: Ctx = {
        fluid: lf,
        isRealFluid: true,
        branches: [
          { id: "b1", from: "F0", to: "A" },
          { id: "b2", from: "A", to: "F2" },
        ],
        nBranch: 2,
        nodeMap: new Map([
          ["F0", { id: "F0", type: "boundary" }],
          ["A", { id: "A", type: "internal" }],
          ["F2", { id: "F2", type: "boundary" }],
          ["WALL", { id: "WALL", type: "boundary" }],
        ]),
        ttWf: {
          state: new Map([["conv0", { fWet, rewetLatched: fWet > 0 }]]),
          axialPosition: new Map([["conv0", 0.5]]),
          wall: new Map([["conv0", { massPerLength: 0.1, enthalpy: (T: number) => 385 * T }]]),
          lastSnapshot: new Map(),
        },
        fluidFront:
          a === undefined
            ? undefined
            : { a: new Map([["A", a]]), boundary: new Map(), nodeIds: ["A"], prevMass: new Map([["A", 1]]) },
      };
      const state: CorrelationState = {
        nodeP: new Map([["A", P]]),
        nodeT: new Map([["A", Tnode]]),
        nodeH: new Map([["A", hNode]]),
        nodeMu: new Map([["A", 1e-5]]),
        mdots: [mdotG, mdotG],
        solidT: new Map([["WALL", Tw]]),
      };
      return { cond, ctx, state };
    };
    const ev = (a: number | undefined, flagged: boolean, fWet = 0) => {
      const { cond, ctx, state } = mkAll(a, flagged, fWet);
      return run(lf, cond, ctx, state);
    };
    const hUngated = ev(undefined, false);
    const sweep: Array<[number, number]> = [];
    for (const a of [0, 1e-3, 0.1, 0.25, 0.5, 0.75, 0.9, 0.999, 1]) sweep.push([a, ev(a, true)]);
    // boundary-attached conductor
    const condB = (flagged: boolean): CorrelationConductor => {
      const { cond } = mkAll(undefined, false);
      return {
        ...cond,
        from: "F0",
        to: "WALL",
        type: { ...cond.type, correlation: { ...(cond.type.correlation as object), ...(flagged ? { fluidFront: true } : {}) } as never },
      };
    };
    const stateF0: CorrelationState = {
      nodeP: new Map([["F0", P]]),
      nodeT: new Map([["F0", Tnode]]),
      nodeH: new Map([["F0", hNode]]),
      nodeMu: new Map([["F0", 1e-5]]),
      mdots: [mdotG, mdotG],
      solidT: new Map([["WALL", Tw]]),
    };
    const baseCtx = mkAll(undefined, false).ctx;
    const mkFF = (bnd?: number) => ({
      a: new Map([["A", 0.5]]),
      boundary: bnd === undefined ? new Map() : new Map([["F0", bnd]]),
      nodeIds: ["A"],
      prevMass: new Map([["A", 1]]),
    });
    const bUngated = run(lf, condB(false), baseCtx, stateF0);
    const bOpen = run(lf, condB(true), { ...baseCtx, fluidFront: mkFF(1) }, stateF0);
    const bWarm = run(lf, condB(true), { ...baseCtx, fluidFront: mkFF(0) }, stateF0);
    const bAbsent = run(lf, condB(true), { ...baseCtx, fluidFront: mkFF(undefined) }, stateF0);
    // partially-open gate with under-relaxation (prevH)
    const hGatedRelaxed = (() => {
      const { cond, ctx, state } = mkAll(0.5, true);
      return run(lf, cond, ctx, state, 100);
    })();
    cases["paraH2.fluidFront.gate"] = {
      P, Tnode, Tw, hNode, D, G, mdot: mdotG,
      hUngated,
      sweep,
      fWet1: [0, 0.5, 1].map((a) => ev(a, true, 1)),
      flagOffAZero: ev(0, false),
      boundary: { ungated: bUngated, open: bOpen, warm: bWarm, absent: bAbsent },
      hGatedRelaxed,
    };
  }
}

/* ------------------------------------------------------------------ */
/* R21 (external transport): custom h that carries its own transport   */
/* ------------------------------------------------------------------ */
{
  const lf = fluids.r21;
  const P0 = 1.5e6;
  const T = 300;
  const rows: Array<Record<string, unknown>> = [];
  for (const [expr, withH] of [["params.h0", false], ["params.h0", true], ["mu * 0 + 500", true], ["k / D", true]] as const) {
    const cond = conv(
      { model: "custom", diameter: 0.01, expression: expr, params: { h0: 500 } },
      { area: 0.1 / 4 },
    );
    const hN = withH ? lf.enthalpyPT(P0, T) : undefined;
    const st = sweepState("A", P0, T, hN, [0.02]);
    rows.push({ expr, withH, hNode: hN ?? null, h: run(lf, cond, simpleCtx(lf), st) });
  }
  cases["r21.externalTransport"] = { P: P0, T, rows };
}

/* ------------------------------------------------------------------ */

const result = {
  format: "openflume-correlation-cases/1",
  provenance: {
    gitCommit: execSync("git rev-parse HEAD").toString().trim(),
    generator: "crates/core/tests/golden/gen_correlation_cases.ts",
    note: "full-precision numbers; non-finite values are the strings NaN/Infinity/-Infinity",
  },
  fluids: Object.fromEntries(Object.entries(fluids).map(([k, f]) => [k, f.fluidRecord()])),
  cases,
};
void compileExpression;
writeFileSync(
  OUT,
  JSON.stringify(result, (_k, v) =>
    typeof v === "number" && !Number.isFinite(v) ? String(v) : v,
  ) + "\n",
);
console.log("wrote", OUT);
