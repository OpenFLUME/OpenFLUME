/**
 * Generates crates/core/tests/golden/physics_cases.json: reference outputs of
 * the TypeScript combustion tables, chemistry rates, Darr–Hartwig, TT-WF and
 * fluid-front modules on fixed input grids. Replayed by
 * crates/core/tests/physics_golden.rs, which checks the Rust ports against the
 * TypeScript numbers (relative 1e-12: the only differences allowed are
 * last-ulp libm differences in exp/ln/pow).
 *
 * Darr–Hartwig / TT-WF cases use the tabulated LH2 vapor lookup of
 * lh2_properties.json (see gen_lh2_properties.ts), interpolated exactly as
 * crates/core/tests/support/lh2.rs does.
 *
 * Regenerate (only for a deliberate change): npx tsx crates/core/tests/golden/gen_physics_cases.ts
 */
import { execSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import {
  lookupCombustionGas,
  lookupChamberT0Dual,
} from "../../../../src/core/combustion/combustionGas";
import { createCombustionModel } from "../../../../src/core/combustion/model";
import { constant } from "../../../../src/core/dual";
import {
  computeChemistryRates,
  makeChemistryRHS,
} from "../../../../src/core/chemistry";
import { integrateBDF1 } from "../../../../src/core/stiffOde";
import {
  evaluateDarrHartwig,
  type DHSatState,
  type DHVaporProps,
} from "../../../../src/core/darrHartwig";
import { evaluateTtWf } from "../../../../src/core/ttWf";
import { advectFluidFrontUpwindBE } from "../../../../src/core/fluidFront";

const DIR = dirname(fileURLToPath(import.meta.url));

/* ---- combustion ---------------------------------------------------------- */
const combustion: unknown[] = [];
for (const prop of ["lox-rp1", "lox-ch4"] as const) {
  const model = createCombustionModel({ type: "ceaTable", propellants: prop });
  const pcs = [1e5, 2e5, 3.3e5, 1e6, 2.5e6, 7.7e6, 3e7, 5e7];
  const ofs = [0.5, 1, 1.07, 2.55, 2.6, 3.4, 4.99, 5, 6];
  for (const pc of pcs)
    for (const of of ofs) {
      const r = lookupCombustionGas(prop, pc, of);
      const ev = model.evaluate(
        pc,
        new Map([
          ["oxidizer", of * 0.7],
          ["fuel", 0.7],
        ]),
      );
      const d = lookupChamberT0Dual(
        prop,
        { v: pc, d: 1 },
        { v: of, d: 0 },
      );
      const d2 = lookupChamberT0Dual(prop, constant(pc), { v: of, d: 1 });
      const md = model.chamberT0Dual(
        { v: pc, d: 1 },
        new Map([
          ["oxidizer", { v: of * 0.7, d: 1 }],
          ["fuel", { v: 0.7, d: 0.5 }],
        ]),
      );
      combustion.push({
        prop,
        pc,
        of,
        state: r.state,
        clampedPc: r.clampedPc,
        clampedOf: r.clampedOf,
        evalOf: ev.of,
        evalT0: ev.gas.T0,
        dT0dPc: d.d,
        dT0dOf: d2.d,
        modelDual: { v: md.v, d: md.d },
      });
    }
}

/* ---- chemistry ----------------------------------------------------------- */
const mechs = [
  {
    names: ["A", "B"],
    reactions: [
      { reactants: { A: 1 }, products: { B: 1 }, A: 10, b: 0, Ea: 0 },
    ],
    heat: false,
  },
  {
    names: ["F", "O", "P"],
    reactions: [
      {
        reactants: { F: 1, O: 2 },
        products: { P: 3 },
        A: 3.5e6,
        b: 0.5,
        Ea: 6e4,
        heatOfReaction: 2.2e6,
      },
      { reactants: { P: 1 }, products: { F: 1, O: 2 }, A: 1e3, b: 0, Ea: 9e4 },
    ],
    heat: true,
  },
];
const chemistry: unknown[] = [];
for (const m of mechs) {
  const cond = [
    [0.5, 0.3, 0.2, 300, 2e5],
    [0.2, 0.7, 0.1, 1200, 1e6],
    [0.0, 0.5, 0.5, 2500, 5e5],
  ];
  for (const [y0, y1, y2, T, P] of cond) {
    const ys = m.names.length === 2 ? [y0 + y1, y2 + 0.5] : [y0, y1, y2];
    const Y: Record<string, number> = {};
    m.names.forEach((n, i) => (Y[n] = ys[i]));
    const r = computeChemistryRates(
      Y,
      T,
      P,
      m.reactions as never,
      m.names,
      296.8,
      1040,
    );
    const rhs = makeChemistryRHS(P, m.reactions as never, m.names, 296.8, 1040);
    const y = [...ys, T];
    const dy = rhs(0, y);
    chemistry.push({
      mech: m === mechs[0] ? 0 : 1,
      Y,
      T,
      P,
      omega: r.omega,
      dTdt: r.dTdt,
      rhs: dy,
    });
  }
}
// Well-mixed A→B reactor with heat release (the model-level core of
// reactingFlow.test.ts), integrated by the production BDF1 stepper.
const integMech = {
  names: ["A", "B"],
  reactions: [
    {
      reactants: { A: 1 },
      products: { B: 1 },
      A: 10,
      b: 0,
      Ea: 0,
      heatOfReaction: 1e5,
    },
  ],
};
const integ = (() => {
  const rhs = makeChemistryRHS(2e5, integMech.reactions as never, integMech.names, 287, 1000);
  const y0 = [1, 0, 300];
  const out = integrateBDF1(rhs, y0, 0, 0.5);
  return { y0, tf: 0.5, y: out.y, nSteps: out.nSteps };
})();

/* ---- Darr–Hartwig / TT-WF ------------------------------------------------ */
const lh2 = JSON.parse(readFileSync(join(DIR, "lh2_properties.json"), "utf8"));
function makeVap(c: { sat: DHSatState; vapor: Record<string, number[]> }) {
  const sat = c.sat;
  const T = c.vapor.T;
  const tLo = sat.Tsat + 0.25;
  const tHi = Math.max(sat.TvapMax, tLo);
  return (t: number): DHVaporProps => {
    t = Math.min(Math.max(t, tLo), tHi);
    let i = 0;
    while (i < T.length && T[i] <= t) i++;
    const n = T.length;
    const [i0, i1] = i === 0 ? [0, 0] : i >= n ? [n - 1, n - 1] : [i - 1, i];
    const w = i0 === i1 ? 0 : (t - T[i0]) / (T[i1] - T[i0]);
    const lerp = (a: number[]) => a[i0] + (a[i1] - a[i0]) * w;
    return {
      rho: lerp(c.vapor.rho),
      mu: lerp(c.vapor.mu),
      cp: lerp(c.vapor.cp),
      k: lerp(c.vapor.k),
    };
  };
}
const dh: unknown[] = [];
const ttwf: unknown[] = [];
for (const [key, D, G0] of [
  ["2bar", 0.0102, 38],
  ["5.169bar", 0.015875, 75],
] as const) {
  const c = lh2.pressures[key];
  const sat: DHSatState = c.sat;
  const vap = makeVap(c);
  const tfe = c.tempFromEnthalpy as Record<string, number>;
  for (const G of [G0, 20, 81, 500])
    for (const xe of [-0.2, 0.05, 0.3, 0.9, 1.5, 8]) {
      const Tnode = xe > 1 ? (tfe[String(xe)] ?? sat.Tsat + 10) : sat.Tsat;
      for (const Tw of [20, 23, 24, 25, 28, 31, 33, 60, 150, 300])
        for (const latched of [false, true]) {
          const ReLin = (G * D) / sat.muf;
          const r = evaluateDarrHartwig({
            sat,
            vaporProps: vap,
            Tw,
            Tnode,
            G,
            xe,
            D,
            L: 0.5,
            ReLin,
            latched,
          });
          dh.push({ key, D, G, xe, Tnode, Tw, latched, ReLin, r });
        }
      // TT-WF at the same states (wall cp 385, 0.5 kg/m)
      for (const Tw of [20, 23.5, 25, 28, 31, 150])
        for (const [f, lat] of [
          [0, false],
          [0.3, true],
          [1, true],
        ] as const)
          for (const dt of [0, 0.5]) {
            const ReLin = (G * D) / sat.muf;
            const out = evaluateTtWf({
              sat,
              vaporProps: vap,
              Tw,
              Tnode,
              hNode: sat.hf + xe * sat.hfg,
              G,
              D,
              L: 0.5,
              ReLin,
              segmentLength: 0.5,
              dt,
              state: { fWet: f, rewetLatched: lat },
              wall: { massPerLength: 0.5, enthalpy: (T: number) => 385 * T },
            });
            ttwf.push({ key, D, G, xe, Tnode, Tw, f, lat, dt, ReLin, out });
          }
    }
}

/* ---- fluid front --------------------------------------------------------- */
const ids = ["n1", "n2", "n3", "n4"];
const branches = [
  { from: "IN", to: "n1" },
  { from: "n1", to: "n2" },
  { from: "n1", to: "n3" },
  { from: "n2", to: "n4" },
  { from: "n3", to: "n4" },
  { from: "n4", to: "OUT" },
];
const fluidFront: unknown[] = [];
for (const mdots of [
  [2, 0.5, 1.5, 0.5, 1.5, 2],
  [-2, -0.5, -1.5, -0.5, -1.5, -2],
  [0.3, 0.2, 0.1, 0.2, 0.1, 0.3],
  [0.3, 0, 0, 0, 0, -0.3],
]) {
  for (const dt of [0.1, 2.5]) {
    const mass = new Map(ids.map((id, i) => [id, 0.5 + 0.25 * i]));
    const prevMass = new Map(ids.map((id, i) => [id, 0.45 + 0.25 * i]));
    const aPrev = new Map(ids.map((id, i) => [id, [0, 0.2, 0.9, 1][i]]));
    const boundary = new Map([
      ["IN", 1],
      ["OUT", 0.1],
    ]);
    const r = advectFluidFrontUpwindBE({
      nodeIds: ids,
      branches,
      mdots,
      mass,
      prevMass,
      aPrev,
      boundary,
      dt,
    });
    fluidFront.push({
      mdots,
      dt,
      mass: Object.fromEntries(mass),
      prevMass: Object.fromEntries(prevMass),
      aPrev: Object.fromEntries(aPrev),
      boundary: Object.fromEntries(boundary),
      aNext: Object.fromEntries(r.aNext),
      boundsClampCorrections: r.boundsClampCorrections,
    });
  }
}

writeFileSync(
  join(DIR, "physics_cases.json"),
  JSON.stringify({
    format: "openflume-physics-cases/1",
    provenance: {
      gitCommit: execSync("git rev-parse HEAD").toString().trim(),
      generator: "crates/core/tests/golden/gen_physics_cases.ts",
    },
    combustion,
    chemistry,
    chemistryIntegration: integ,
    chemistryMechs: mechs,
    chemistryIntegrationMech: integMech,
    darrHartwig: dh,
    ttWf: ttwf,
    fluidFront: { ids, branches, cases: fluidFront },
  }) + "\n",
);
console.log(
  `combustion ${combustion.length}, chemistry ${chemistry.length}, dh ${dh.length}, ttwf ${ttwf.length}, front ${fluidFront.length}`,
);
