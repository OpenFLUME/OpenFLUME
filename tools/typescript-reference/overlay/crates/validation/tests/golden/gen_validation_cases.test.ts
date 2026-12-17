/**
 * Generates the TypeScript-side goldens of crates/validation:
 *
 *   experimental_data.json   the transcribed `generated/experimentalData.ts` tables + hash
 *   nbs_data.json            `generated/nbsTraceCorpusData.ts` raw runs, the corpus (trace
 *                            arrays stripped; they are in the raw runs), Table 6, rig,
 *                            initial temperatures
 *   pure_cases.json          what the pure functions answer on fixed inputs and on the real
 *                            data: trace objectives/baseline on every corpus run, Anzelius–
 *                            Schumann, MRS readers/metrics, transcription QC of the choked-flow
 *                            tables, Hord / Hasan reference quantities, A-1 sizing
 *   builder_configs.json     the NetworkConfig every builder produces (captured from the solver
 *                            call when the case does not export its builder)
 *
 * Regenerate (only for a deliberate change):
 *   npx vitest run --config crates/validation/tests/golden/vitest.config.ts
 *
 * Non-finite numbers do not occur in the dumped quantities (JSON.stringify
 * would turn them into null).
 */
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { beforeAll, describe, expect, it, vi } from "vitest";

const captured = vi.hoisted(() => ({
  steady: [] as unknown[],
  transient: [] as unknown[],
}));

vi.mock("../../../../src/core", async (importOriginal) => {
  const actual =
    await importOriginal<typeof import("../../../../src/core")>();
  return {
    ...actual,
    solveSteady: (cfg: unknown) => {
      captured.steady.push(JSON.parse(JSON.stringify(cfg)));
      return actual.solveSteady(cfg as never);
    },
    solveTransient: (cfg: unknown) => {
      captured.transient.push(JSON.parse(JSON.stringify(cfg)));
      return actual.solveTransient(cfg as never);
    },
  };
});

import { initRealFluids } from "../../../../src/core";
import * as expData from "../../../../src/validation/generated/experimentalData";
import { NBS9264_TRACE_RUN_DATA } from "../../../../src/validation/generated/nbsTraceCorpusData";
import * as chill from "../../../../src/validation/nbsChilldown";
import * as corpus from "../../../../src/validation/nbsTraceCorpus";
import * as init from "../../../../src/validation/nbsInitialTemperature";
import * as obj from "../../../../src/validation/traceObjectives";
import * as base from "../../../../src/validation/traceBaseline";
import * as metric from "../../../../src/validation/chilldownMetric";
import * as sch from "../../../../src/validation/schumann";
import * as schc from "../../../../src/validation/schumannConjugate";
import * as mrsd from "../../../../src/validation/mrsData";
import * as mrs from "../../../../src/validation/mrsRadiator";
import * as a1 from "../../../../src/validation/a1Engine";
import * as choked from "../../../../src/validation/chokedFlow";
import * as hord from "../../../../src/validation/cavitationHord";
import * as tank from "../../../../src/validation/tankSelfPressurization";
import * as micro from "../../../../src/validation/microfluidics";
import * as ttwf from "../../../../src/validation/ttwfTraceEvaluation";
import * as front from "../../../../src/validation/ttwfFluidFrontTraceEvaluation";
import { compileExpression } from "../../../../src/core/usercode/expression";

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, "..", "..", "..", "..");
const out = (name: string, value: unknown) =>
  writeFileSync(join(HERE, name), JSON.stringify(value) + "\n");

beforeAll(async () => {
  await initRealFluids();
});

describe("goldens", () => {
  it("experimental_data.json", () => {
    const tables: Record<string, unknown> = {};
    for (const [k, v] of Object.entries(expData)) {
      if (typeof v === "object" && v !== null && "rows" in v && "file" in v)
        tables[k] = v;
    }
    out("experimental_data.json", {
      version: expData.EXPERIMENTAL_DATASET_VERSION,
      sourceHash: expData.EXPERIMENTAL_SOURCE_HASH_SHA256,
      sourceFiles: expData.EXPERIMENTAL_SOURCE_FILES,
      tables,
    });
  });

  it("nbs_data.json", () => {
    const strip = (run: corpus.TraceRun) => ({
      ...run,
      traces: run.traces.map((t) => {
        const { timesS: _t, wallTempsK: _w, ...rest } = t;
        return rest;
      }),
    });
    out("nbs_data.json", {
      version: corpus.NBS_TRACE_DATASET.version,
      sourceHash: corpus.NBS_TRACE_DATASET.sourceHashSha256,
      sourceFiles: corpus.NBS_TRACE_DATASET.sourceFiles,
      totalSamples: corpus.NBS_TRACE_DATASET.totalSamples,
      rawRuns: NBS9264_TRACE_RUN_DATA,
      corpus: corpus.NBS_TRACE_RUNS.map(strip),
      table6: chill.NBS_CHILLDOWN_DATA,
      rig: chill.NBS_CHILLDOWN_RIG,
      uncertaintyNotes: chill.NBS_CHILLDOWN_UNCERTAINTY_NOTES,
      constants: {
        paPerPsi: chill.PA_PER_PSI,
        wallModel: chill.NBS_LINE_WALL_MODEL,
        wallModelLegacy: chill.NBS_LINE_WALL_MODEL_LEGACY,
        flowModel: chill.NBS_LINE_FLOW_MODEL,
        timeStep: chill.NBS_TIME_STEP_S,
        inletK: chill.NBS_INLET_RESTRICTION_K,
        inletKSens: chill.NBS_INLET_RESTRICTION_K_SENSITIVITY,
        outletPa: chill.NBS_OUTLET_PRESSURE_PA,
        documentedOutletPa: chill.NBS_DOCUMENTED_OUTLET_PRESSURE_PA,
        defaultDefinition: chill.DEFAULT_CHILLDOWN_TIME_DEFINITION,
        horizons: [1, 30, 68, 100, 129.5, 222].map((t) => [
          t,
          chill.chilldownHorizonS(t),
        ]),
      },
      initialTemperatures: {
        perRun: corpus.NBS_TRACE_RUNS.map((r) => ({
          runId: r.runId,
          ...init.runInitialWallTemperature(r),
        })),
        corpus: init.CORPUS_INITIAL_WALL_TEMPERATURE,
        perPoint: chill.NBS_CHILLDOWN_DATA.map((p) => ({
          id: p.id,
          ...init.initialWallTemperatureForPoint(p),
        })),
      },
    });
  });

  it("pure_cases.json", () => {
    const cases: Record<string, unknown> = {};

    // ---- trace objectives / baseline on every corpus run -------------------
    const features = corpus.NBS_TRACE_RUNS.flatMap((run) =>
      run.traces.map((tr) => ({
        runId: run.runId,
        station: tr.station,
        default: obj.extractTraceFeatures({
          timesS: tr.timesS,
          valuesK: tr.wallTempsK,
        }),
        withKnee: obj.extractTraceFeatures(
          { timesS: tr.timesS, valuesK: tr.wallTempsK },
          {
            kneeThresholdK: run.inletLiquidTempK + 15,
            coldTailUsable: tr.qc.coldTailUsable,
            onset: { mode: "dropFromStart", dropK: 7 },
            rateHalfWindowS: 3,
          },
        ),
        adaptiveHalfWindowS: obj.adaptiveHalfWindowS(tr.timesS),
      })),
    );
    cases.features = features;

    // synthetic models for compareRunTraces (the traceBaseline.test.ts one,
    // and a variant with pressures + a linear Tsat)
    const model = (run: corpus.TraceRun, pressures: boolean) => {
      const timesS: number[] = [];
      for (let t = 0; t <= run.timeSpanS + 1e-9; t += 1) timesS.push(t);
      const m: base.ModelWallHistory = {
        timesS,
        wallXM: run.traces.map((t) => t.stationExactM),
        wallTracesK: run.traces.map((t) =>
          timesS.map((tt) =>
            tt <= t.timesS[0]
              ? t.wallTempsK[0]
              : tt >= t.timesS[t.timesS.length - 1]
                ? t.wallTempsK[t.wallTempsK.length - 1]
                : t.wallTempsK[
                    Math.max(0, t.timesS.findIndex((x) => x >= tt) - 1)
                  ],
          ),
        ),
      };
      if (pressures) {
        m.fluidXM = [0, 30.48, 60.96];
        m.pressureTracesPa = m.fluidXM.map((x) =>
          timesS.map((_, k) => 4e5 - ((4e5 - 1.1e5) * x) / 60.96 + 100 * k),
        );
      }
      return m;
    };
    cases.compareRun = corpus.NBS_TRACE_RUNS.map((run) => ({
      runId: run.runId,
      dataNative: base.compareRunTraces(run, model(run, false)),
      local: base.compareRunTraces(run, model(run, true), {
        saturationTemperatureK: (p: number) => 60 + 2e-4 * p,
        kneeMarginK: 12,
      }),
    }));
    cases.solvePlan = base.TRACE_BASELINE_SOLVE_PLAN;
    cases.metric = (() => {
      const run = corpus.getTraceRun("nbs9264-fig12");
      const m = model(run, true);
      const input = {
        timesS: m.timesS,
        wallXM: m.wallXM,
        wallTracesK: m.wallTracesK,
        fluidXM: m.fluidXM!,
        pressureTracesPa: m.pressureTracesPa!,
        inletLiquidTempK: run.inletLiquidTempK,
        saturationTemperatureK: (p: number) => 60 + 2e-4 * p,
      };
      const defs: chill.ChilldownTimeDefinition[] = [
        chill.DEFAULT_CHILLDOWN_TIME_DEFINITION,
        { station: 3, threshold: { mode: "aboveInletLiquid", marginK: 10 } },
        { station: 2, threshold: { mode: "fixed", valueK: 100 } },
      ];
      return {
        results: metric.predictedChilldownTimeSweep(input, defs),
        local: metric.localSaturationThreshold(input, 4, 15),
      };
    })();

    // ---- Anzelius–Schumann --------------------------------------------------
    const jArgs: [number, number][] = [];
    for (const a of [0, 1e-6, 0.01, 0.3, 2, 5.7, 20, 100, 250, 700])
      for (const b of [0, 0.01, 0.5, 3, 15, 90, 380, 650])
        jArgs.push([a, b]);
    cases.schumannJ = jArgs.map(([a, b]) => ({ a, b, j: sch.schumannJ(a, b) }));
    cases.lnGamma = [0.5, 1, 1.5, 3.7, 14.9, 15, 100.5, 1001, 50000.5].map(
      (x) => ({ x, v: sch.lnGamma(x) }),
    );
    const sp = { a: 0.038, b: 0.94, u: 4, Tf0: 33.15, Tw0: 300 };
    cases.schumannTemps = [0.1, 0.5, 1, 60].flatMap((z) =>
      [0, 0.05, 0.2, 5, 40, 150].map((t) => ({
        z,
        t,
        wall: sch.schumannWallTemperature(sp, z, t),
        fluid: sch.schumannFluidTemperature(sp, z, t),
      })),
    );
    cases.schumannParameters = [
      { N: 10, dt: 1, b: 0.94 },
      { N: 20, dt: 0.25, b: 4, a: 0.05 },
    ].map((s) => ({ spec: s, ...schc.schumannParameters(s) }));
    cases.observedOrders = schc.observedOrders([
      { h: 0.1, error: 1.72e-2 },
      { h: 0.05, error: 8.74e-3 },
      { h: 0.025, error: 4.41e-3 },
    ]);

    // ---- MRS ---------------------------------------------------------------
    const mrsDir = join(ROOT, "validation", "data", "digitized", "mrs");
    const read = (f: string) => readFileSync(join(mrsDir, f), "utf8");
    cases.mrsRegistry = mrsd.readRegistry(read("mrs_test_point_registry.csv"));
    cases.mrsOutlets = mrsd.readPanelOutlets(
      read("mrs_panel_outlets_figs15_33.csv"),
    );
    cases.mrsSystem = mrsd.readSystemOutlets(
      read("mrs_system_outlets_figs15_33.csv"),
    );
    cases.mrsCsv = mrsd.parseCsv('a,"b,c",d\n1,2,3\r\n"x ""q"" y",,\n\n5');
    cases.errorStats = [mrsd.errorStats([3, -4]), mrsd.errorStats([])];
    {
      const registry = cases.mrsRegistry as mrsd.MrsRegistryEntry[];
      const outlets = cases.mrsOutlets as Record<
        string,
        Record<number, mrsd.MrsPanelOutlet>
      >;
      const system = cases.mrsSystem as Record<string, mrsd.MrsSystemOutlet>;
      // enthalpy stand-in: h = 2000 T (J/kg, T in F) — monotone, invertible.
      const h = (tF: number) => 2000 * tF + 0.5 * tF * tF;
      const hInv = (j: number) => (-2000 + Math.sqrt(2000 * 2000 + 2 * j)) / 1;
      const points = registry
        .filter((e) => e.set !== "excluded" && e.legs.length > 0)
        .map((e) => {
          const calc: mrsd.MrsPointResult = {};
          for (const p of e.legs.flat())
            calc[p] = (outlets[e.testPoint]?.[p]?.testF ?? e.tinF) + 1.5;
          return mrsd.pointMetrics(
            e,
            calc,
            outlets[e.testPoint] ?? {},
            system[e.testPoint],
            h,
            hInv,
          );
        });
      cases.mrsPoints = points;
      cases.mrsSummary = mrsd.summarize(points);
    }
    cases.mrsExpression = mrs.mrsConvectionExpression();
    cases.mrsTubeFractions = [0, 1, 0.5].map((p) => ({
      p,
      f: mrs.tubeFractions(p),
      sub: mrs.tubeFractions(p, [0, 5, 10]),
    }));
    cases.mrsVariants = mrs.MRS_VARIANTS;
    cases.mrsMisc = {
      f2k: [-280, 0, 150, 178.3].map((f) => mrs.f2k(f)),
      k2f: [100, 273.15, 400].map((k) => mrs.k2f(k)),
    };
    // convection expression evaluated at a grid
    {
      const expr = compileExpression(mrs.mrsConvectionExpression());
      const { c, d } = mrs.MRS_R21_TRANSPORT;
      const params: Record<string, number> = {
        muScale: 1,
        kScale: 1,
        nuLam: 3.66,
        hScale: 1,
      };
      c.forEach((v, i) => (params[`c${i}`] = v));
      d.forEach((v, i) => (params[`d${i}`] = v));
      cases.mrsH = [230, 270, 310, 350].flatMap((Tf) =>
        [1500, 2300, 3100, 4000, 9000].map((re) => {
          const D = mrs.MRS_GEOMETRY.ID;
          const G = (re * 1e-4) / D;
          return {
            Tf,
            re,
            h: expr.evaluateNumber({ Tf, G, D, cp: 1000, params }),
          };
        }),
      );
    }

    // ---- A-1 sizing ---------------------------------------------------------
    cases.a1 = {
      turbineArea: [a1.A1.turbineR, 300, 450].map((R) => ({
        R,
        area: a1.turbineArea(R),
      })),
      pumpCurve: a1.pumpCurve(0.9, 1e7, 1.07, 1.2),
      turbinePower: [
        a1.turbinePowerHp(92 * a1.LB, 640 / 27),
        a1.turbinePowerHp(80 * a1.LB, 20, 1.2),
      ],
      data: a1.A1,
    };

    // ---- choked flow transcription QC ----------------------------------------
    const nozzle = choked.nozzlePoints();
    const orifice = choked.orificePoints();
    cases.chokedPoints = { nozzle, orifice };
    cases.regimes = [...nozzle, ...orifice]
      .filter((p) => p.usable)
      .map((p) => choked.inletRegime(p));
    cases.hem = [
      ["Nitrogen", 5e5, 300],
      ["Nitrogen", 3e6, 80],
      ["Nitrogen", 1e7, 120],
      ["Methane", 2e6, 150],
    ].map(([f, P0, T0]) => ({
      f,
      P0,
      T0,
      ...choked.hemCriticalFlux(f as string, P0 as number, T0 as number),
    }));
    cases.ratioStats = [
      choked.ratioStats([1.2, 0.9, 1.05, 0.7]),
      choked.ratioStats([1, 2, 3]),
      choked.ratioStats([]) ?? null,
    ];

    // ---- Hord / Hasan reference quantities ------------------------------------
    cases.hordRuns = hord.hordRuns();
    cases.hasan = {
      tank: tank.HASAN_TANK,
      area: tank.hasanWallArea(),
      cases: tank.hasanCases(),
      analytic: tank.hasanCases().map((c) => tank.analyticHomogeneousRate(c)),
    };

    // ---- microfluidics pure parts ------------------------------------------------
    cases.olanrewaju = micro.olanrewaju2016();
    cases.vasilakisData = micro.VASILAKIS_2019;
    cases.leeData = micro.LEE_2012;

    // ---- ttwf plumbing ---------------------------------------------------------------
    const times = [0, 1, 2, 3, 4];
    cases.ttwf = {
      summary: ttwf.summarizeTtWfConductorHistory("conv1", 10.16, times, {
        fWet: [0, 0.2, 0.6, 1, 1],
        rewetLatched: [false, false, true, true, false],
        regime: ["FB", "FB", "NB", "NB", "DB"],
      }),
      stations: ttwf.ttwfStationFrontArrivals(
        [0, 1, 2, 3],
        [
          { axialPositionM: 0, fWet: [0, 0, 1, 1] },
          { axialPositionM: 2 * chill.stationXM(1), fWet: [0, 0, 0, 1] },
        ],
      ),
      pool: ttwf.poolCampaign(
        "ttWf",
        [
          { runId: "A", status: "ok", rmseK: 10, maeK: 5 },
          { runId: "B", status: "ok", rmseK: 20, maeK: 8 },
          { runId: "C", status: "timeout" },
          { runId: "D", status: "ok", rmseK: 30, maeK: 12 },
        ],
        ["A", "B", "D"],
      ),
      params: ttwf.TTWF_PREREGISTERED_PARAMS,
      frontParams: front.TTWF_FLUID_FRONT_PREREGISTERED,
      nodeSummary: front.summarizeFluidFrontNodeHistory("f1", 10.16, times, [
        0, 0.2, 0.6, 1, 1,
      ]),
      frontStations: front.fluidFrontStationArrivals(
        [0, 1, 2, 3],
        [
          { axialPositionM: 10.16, fraction: [0, 1, 1, 1] },
          { axialPositionM: 50.8, fraction: [0, 0, 0.6, 1] },
        ],
        { inletXM: 0, inletA: 1, outletXM: 60.96 },
      ),
      audit: front.fluidFrontTracerAudit({
        timesS: [0, 1, 2, 3],
        nodes: [
          { id: "f1", volumeM3: 1, density: [2, 2, 2, 2] },
          { id: "f2", volumeM3: 1, density: [2, 2, 2, 2] },
        ],
        fraction: {
          f1: [0, 1 / 3, 5 / 9, 19 / 27],
          f2: [0, 1 / 9, 7 / 27, 33 / 81],
        },
        inletMdot: [1, 1, 1, 1],
        outletMdot: [1, 1, 1, 1],
        outletUpwindNodeId: "f2",
        inletBoundaryA: 1,
      }),
    };

    out("pure_cases.json", cases);
    expect(Object.keys(cases).length).toBeGreaterThan(10);
  });

  it("builder_configs.json", async () => {
    const cfgs: Record<string, unknown> = {};

    cfgs.schumann = [
      { N: 10, dt: 1, b: 0.94 },
      { N: 5, dt: 0.5, b: 4, a: 0.05, tEnd: 20, kAxial: 3 },
    ].map((spec) => ({ spec, config: schc.buildSchumannNetwork(spec) }));

    const mrsPanel = (
      spec: mrs.MrsPanelSpec,
      opts: Partial<mrs.MrsOptions>,
    ) => {
      const { config, index } = mrs.buildMrsPanelNetwork(spec, opts);
      return { spec, opts, config, index };
    };
    cfgs.mrs = [
      mrsPanel(
        { panel: 1, mdot: 0.1, tinF: 150, flux: 100, sides: 1 },
        { segments: 2, finNodes: 2 },
      ),
      mrsPanel(
        { panel: 3, mdot: 0.05, tinF: 178.3, flux: 135, sides: 2, tubes: [0, 5] },
        { segments: 3, finNodes: 2, wallConduction: false, splitExponent: 1 },
      ),
      mrsPanel(
        { panel: 8, mdot: 0.02, tinF: 120, flux: 11.1, sides: 1, tubes: [10] },
        { segments: 2, finNodes: 1, fluxScale: 1.05, muScale: 1.25, kScale: 0.85, hScale: 1.1, nuLaminar: 4.36, twoSidedExtra: 0.5, kAl: 230, emissivity: 0.92, tolerance: 3e-10, maxIterations: 50 },
      ),
    ];

    cfgs.a1 = [
      { pGg: a1.A1.ggInjectorEndP, options: {}, flow: undefined },
      { pGg: 5.1e6, options: { speedRatio: 1.02 }, flow: undefined },
      { pGg: 4.9e6, options: { ggOrificeScale: 1.1, shutoff: 1.3, turbineR: 300 }, flow: undefined },
      { pGg: 4.9e6, options: { scaleCombustorDrop: true }, flow: 80 * a1.LB },
    ].map((c) => ({
      ...c,
      config: a1.buildA1Network(c.pGg, c.options, c.flow),
    }));

    // ---- configs captured from the solver calls of the cases ------------------
    const capture = <T>(fn: () => T): { result: T; steady: unknown[]; transient: unknown[] } => {
      captured.steady.length = 0;
      captured.transient.length = 0;
      const result = fn();
      return {
        result,
        steady: [...captured.steady],
        transient: [...captured.transient],
      };
    };

    const microOut: Record<string, unknown> = {};
    const v = capture(() => micro.vasilakis2019());
    microOut.vasilakis = { config: v.result.config, steady: v.steady };
    const tt = capture(() => micro.tanTakeuchi2007());
    microOut.tanTakeuchi = { steady: tt.steady };
    microOut.ladder = [
      [20, 0.43],
      [20, 0.0043],
      [6, 0.1],
    ].map(([n, ratio]) => {
      const c = capture(() => micro.guermonprezLadder(n, ratio));
      return {
        n,
        ratio,
        steady: c.steady,
        reference: c.result.reference,
        fractions: c.result.fractions,
      };
    });
    microOut.reis = [0.69, 0.571].map((hOverL) => {
      const c = capture(() => micro.reis2021Flow(hOverL));
      return { hOverL, steady: c.steady, hagenPoiseuille: c.result.hagenPoiseuille };
    });
    microOut.lee = [2, 10].map((bubble) => {
      const c = capture(() => micro.lee2012(bubble, 1e-9, 50));
      return { bubble, transient: c.transient, t0: c.result.t0, tStep: c.result.tStep };
    });
    cfgs.micro = microOut;

    const usableN = choked.nozzlePoints().filter((p) => p.usable);
    const usableO = choked.orificePoints().filter((p) => p.usable);
    const pick = (pts: choked.ChokedFlowPoint[], pred: (p: choked.ChokedFlowPoint) => boolean) =>
      pts.find(pred);
    const chokedPicks: { point: choked.ChokedFlowPoint; closure?: choked.ClosureName }[] = [];
    const tc = (p: choked.ChokedFlowPoint) => p;
    for (const p of [
      pick(usableN, (p) => choked.inletRegime(tc(p)) === choked.INLET_REGIMES[0]),
      pick(usableN, (p) => choked.inletRegime(tc(p)) === choked.INLET_REGIMES[1]),
      pick(usableN, (p) => choked.inletRegime(tc(p)) === choked.INLET_REGIMES[2]),
      pick(usableN, (p) => choked.inletRegime(tc(p)) === choked.INLET_REGIMES[3]),
    ])
      if (p) chokedPicks.push({ point: p });
    if (usableO[0]) {
      chokedPicks.push({ point: usableO[0] });
      chokedPicks.push({ point: usableO[0], closure: "orifice at measured Pb" });
    }
    cfgs.choked = chokedPicks.map(({ point, closure }) => {
      const c = capture(() => choked.predict(point, closure));
      return {
        point,
        closure: c.result.closure,
        cd: c.result.cd,
        regime: c.result.regime,
        hemPressureRatio: c.result.hemPressureRatio,
        Ghem: c.result.Ghem,
        steady: c.steady,
      };
    });

    const runs = hord.hordRuns();
    cfgs.hord = [0, 15, 31].map((i) => {
      const c = capture(() => hord.evaluateHord(runs[i]));
      const { run, ...rest } = c.result;
      return { index: i, result: rest, steady: c.steady };
    });
    // All 32 runs: the solve-free reference quantities.
    cfgs.hordAll = runs.map((r) => {
      const { run, Gclosure, GatPc, converged, ...rest } = hord.evaluateHord(r);
      return { run: run.run, ...rest, converged, Gclosure, GatPc };
    });

    cfgs.tank = tank.hasanCases().map((c) => {
      const t = capture(() => tank.solveHasan(c));
      const { case: _c, ...rest } = t.result;
      return { case: c, result: rest, transient: t.transient };
    });

    out("builder_configs.json", cfgs);
    expect(Object.keys(cfgs).length).toBeGreaterThan(5);
  });
});
