/**
 * Generates crates/core/tests/golden/validate_cases.json: the exact issue list
 * of the TypeScript `validateNetwork` for
 *
 *   - every shipped model, as is (`examples/*.fn`, `tests/fixtures/examples/*.fn`,
 *     `tests/golden/builders/*.fn`),
 *   - a few hundred seeded random mutations of those models (delete/alter
 *     fields, dangling references, duplicate ids, out-of-range values, flipped
 *     enums, reversed schedules, removed elements), and
 *   - a table of targeted cases over small hand-built bases, one or more per
 *     validation rule.
 *
 * A case is `{ name, base, ops, errors }`: `base` is a model file (path
 * relative to crates/core) or an inline base `@name` from `bases`; `ops` is
 * the mutation list (`set` / `delete` / `push` on a JSON path) that
 * crates/core/tests/validate_golden.rs replays on the Rust side before
 * decoding and validating; `errors` is what TypeScript returned.  Only
 * mutations that TypeScript's `decodeNetworkConfig` accepts are recorded (the
 * rest never reach `validateNetwork`).
 *
 * Regenerate (only for a deliberate change): npx tsx crates/core/tests/golden/gen_validate_cases.ts
 */
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { parseText } from "../../../../src/substrate/textProjection";
import { decodeNetworkConfig } from "../../../../src/core/config";
import { validateNetwork } from "../../../../src/core/validate";

type Json = null | boolean | number | string | Json[] | { [k: string]: Json };
type Path = Array<string | number>;
type Op =
  | { op: "set"; path: Path; value: Json }
  | { op: "delete"; path: Path }
  | { op: "push"; path: Path; value: Json };

const here = dirname(fileURLToPath(import.meta.url));
const crate = join(here, "../..");

/* ------------------------------------------------------------------ */
/* JSON path helpers                                                   */
/* ------------------------------------------------------------------ */

function applyOp(root: Json, op: Op): void {
  let cur: any = root;
  const parent = op.path.slice(0, -1);
  const key = op.path[op.path.length - 1];
  for (const k of parent) {
    if (cur === undefined || cur === null) return;
    cur = cur[k as any];
  }
  if (cur === undefined || cur === null) return;
  if (op.op === "set") cur[key as any] = op.value;
  else if (op.op === "delete") {
    if (Array.isArray(cur)) cur.splice(key as number, 1);
    else delete cur[key as any];
  } else {
    const arr = op.path.reduce((c: any, k) => c?.[k as any], root as any);
    if (Array.isArray(arr)) arr.push(op.value);
  }
}

function clone<T extends Json>(v: T): T {
  return JSON.parse(JSON.stringify(v));
}

/** Evaluate a case in TypeScript; `undefined` when the mutated document does not decode. */
function evaluate(base: Json, ops: Op[]): string[] | undefined {
  const doc = clone(base);
  for (const op of ops) applyOp(doc, op);
  let config;
  try {
    config = decodeNetworkConfig(JSON.parse(JSON.stringify(doc)));
  } catch {
    return undefined;
  }
  return validateNetwork(config);
}

/* ------------------------------------------------------------------ */
/* Deterministic PRNG (mulberry32)                                     */
/* ------------------------------------------------------------------ */

function rng(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/* ------------------------------------------------------------------ */
/* Random mutations over a model                                       */
/* ------------------------------------------------------------------ */

const REF_KEYS = new Set([
  "from",
  "to",
  "group",
  "fluid",
  "node",
  "branch",
  "productFluid",
  "register",
  "component",
]);
const ID_COLLECTIONS = [
  "nodes",
  "solidNodes",
  "branches",
  "conductors",
  "groups",
  "notes",
  "logic",
  "controllers",
  "junctions",
];
const ENUMS: Record<string, string[]> = {
  type: ["boundary", "internal", "solid", "ambient", "pipe", "valve", "orifice"],
  model: [
    "incompressible",
    "idealGas",
    "expandableLiquid",
    "realFluid",
    "dittusBoelter",
    "miropolskii",
    "darrHartwig",
    "ttWf",
    "custom",
  ],
  mode: ["steady", "transient"],
  timeStepping: ["fixed", "adaptive"],
  on: ["init", "stepStart", "stepAccepted", "stepRejected", "converged", "solveEnd"],
  kind: ["conduction", "convection", "radiation", "node", "branch"],
  quantity: ["pressure", "temperature", "density", "massFlow"],
  initialFillFrom: ["from", "to"],
};
const NUMBERS = [0, -1, -1e-9, 1e9, 1e-12, 0.5, 2, 1, 180.5, 361, 1e-3];
const CANVAS_KEYS = new Set(["x", "y"]);

interface Leaf {
  path: Path;
  value: Json;
}

function leaves(v: Json, path: Path, out: Leaf[]): void {
  if (Array.isArray(v)) {
    v.forEach((x, i) => leaves(x, [...path, i], out));
  } else if (v !== null && typeof v === "object") {
    for (const [k, x] of Object.entries(v)) leaves(x, [...path, k], out);
  } else {
    out.push({ path, value: v });
  }
}

function isRef(path: Path): boolean {
  const last = path[path.length - 1];
  if (typeof last !== "string") return false;
  if (REF_KEYS.has(last)) return true;
  return last === "id" && (path.includes("sense") || path.includes("output"));
}

function mutate(base: Json, rand: () => number): Op[] {
  const pick = <T>(xs: T[]): T => xs[Math.floor(rand() * xs.length)];
  const doc = base as any;
  const all: Leaf[] = [];
  leaves(base, [], all);
  const notMeta = (l: Leaf) => !l.path.includes("variants") && !l.path.includes("meta");
  const numeric = all.filter(
    (l) =>
      typeof l.value === "number" &&
      !CANVAS_KEYS.has(String(l.path[l.path.length - 1])) &&
      notMeta(l),
  );
  const refs = all.filter((l) => typeof l.value === "string" && isRef(l.path) && notMeta(l));
  const bools = all.filter((l) => typeof l.value === "boolean" && notMeta(l));
  const enums = all.filter(
    (l) =>
      typeof l.value === "string" &&
      ENUMS[String(l.path[l.path.length - 1])] !== undefined &&
      notMeta(l),
  );
  const keyed = all.filter(
    (l) => l.path.length > 1 && typeof l.path[l.path.length - 1] === "string" && notMeta(l),
  );
  const schedules: Path[] = [];
  const walk = (v: any, path: Path) => {
    if (Array.isArray(v)) {
      const last = String(path[path.length - 1]);
      if (/schedule$/i.test(last) || ["curve", "points", "table", "kTable"].includes(last))
        schedules.push(path);
      v.forEach((x, i) => walk(x, [...path, i]));
    } else if (v && typeof v === "object") {
      for (const [k, x] of Object.entries(v)) walk(x, [...path, k]);
    }
  };
  walk(base, []);
  const collections = ID_COLLECTIONS.filter((c) => Array.isArray(doc[c]) && doc[c].length > 0);

  const ops: Op[] = [];
  const count = 1 + Math.floor(rand() * 3);
  for (let n = 0; n < count; n++) {
    const kind = Math.floor(rand() * 11);
    switch (kind) {
      case 0:
      case 1:
        if (numeric.length) ops.push({ op: "set", path: pick(numeric).path, value: pick(NUMBERS) });
        break;
      case 2:
        if (keyed.length) ops.push({ op: "delete", path: pick(keyed).path });
        break;
      case 3:
      case 4:
        if (refs.length) ops.push({ op: "set", path: pick(refs).path, value: "ghost" });
        break;
      case 5:
        if (collections.length) {
          const c = pick(collections);
          const arr = doc[c] as any[];
          if (arr.length > 1) {
            const i = Math.floor(rand() * arr.length);
            const j = (i + 1 + Math.floor(rand() * (arr.length - 1))) % arr.length;
            ops.push({ op: "set", path: [c, i, "id"], value: arr[j].id });
          }
        }
        break;
      case 6:
        ops.push({
          op: "set",
          path: ["settings", "mode"],
          value: doc.settings.mode === "steady" ? "transient" : "steady",
        });
        break;
      case 7:
        if (collections.length) {
          const c = pick(collections);
          ops.push({ op: "delete", path: [c, Math.floor(rand() * (doc[c] as any[]).length)] });
        }
        break;
      case 8:
        if (enums.length) {
          const l = pick(enums);
          ops.push({ op: "set", path: l.path, value: pick(ENUMS[String(l.path[l.path.length - 1])]) });
        }
        break;
      case 9:
        if (bools.length) {
          const l = pick(bools);
          ops.push({ op: "set", path: l.path, value: !l.value });
        }
        break;
      case 10:
        if (schedules.length) {
          const p = pick(schedules);
          const arr = p.reduce((c: any, k) => c[k as any], doc) as Json[];
          ops.push({ op: "set", path: p, value: [...arr].reverse() });
        }
        break;
    }
  }
  return ops;
}

/* ------------------------------------------------------------------ */
/* Targeted cases                                                      */
/* ------------------------------------------------------------------ */

const bases: Record<string, Json> = {
  steady: {
    meta: { name: "base", version: 2 },
    settings: { mode: "steady", tolerance: 1e-6, maxIterations: 100 },
    fluid: { model: "incompressible", preset: "water" },
    nodes: [
      { id: "a", type: "boundary", x: 0, y: 0, pressure: 2e5, temperature: 300 },
      { id: "n1", type: "internal", x: 50, y: 0, volume: 0.01 },
      { id: "b", type: "boundary", x: 100, y: 0, pressure: 1e5, temperature: 300 },
    ],
    solidNodes: [
      { id: "s1", type: "solid", x: 50, y: 50, temperature: 300, mass: 1, cp: 500 },
      { id: "amb", type: "ambient", x: 80, y: 50, temperature: 290 },
    ],
    conductors: [
      { id: "k1", from: "s1", to: "amb", type: { kind: "conduction", k: 10, area: 0.1, length: 0.1 } },
      { id: "h1", from: "n1", to: "s1", type: { kind: "convection", h: 100, area: 0.1 } },
    ],
    branches: [
      { id: "p1", from: "a", to: "n1", component: { type: "pipe", length: 1, diameter: 0.02, roughness: 1e-5 } },
      { id: "v1", from: "n1", to: "b", component: { type: "valve", area: 1e-4, cd: 0.6, position: 0.5 } },
    ],
  },
};
// Transient flavour: every transient requirement satisfied.
bases.transient = (() => {
  const t = clone(bases.steady) as any;
  t.settings = { mode: "transient", tolerance: 1e-6, maxIterations: 100, dt: 0.1, endTime: 1 };
  t.nodes[1].pressure = 1.5e5;
  t.nodes[1].temperature = 300;
  return t as Json;
})();
// Ideal-gas flavour with a species block.
bases.gas = (() => {
  const g = clone(bases.steady) as any;
  g.fluid = { model: "idealGas", preset: "air" };
  g.species = {
    names: ["A", "B"],
    molecularWeights: [0.028, 0.032],
    cp: [1000, 900],
    reactions: [{ reactants: { A: 1 }, products: { B: 1 }, A: 1e3, b: 0, Ea: 5e4 }],
  };
  g.nodes[0].massFractions = { A: 0.5, B: 0.5 };
  g.nodes[2].massFractions = { A: 1 };
  delete g.solidNodes;
  delete g.conductors;
  g.branches = [
    { id: "p1", from: "a", to: "n1", component: { type: "pipe", length: 1, diameter: 0.02, roughness: 1e-5 } },
    { id: "p2", from: "n1", to: "b", component: { type: "pipe", length: 1, diameter: 0.02, roughness: 1e-5 } },
  ];
  return g as Json;
})();
// Multi-fluid flavour with a reacting junction (valid as is).
bases.junction = {
  meta: { name: "junction", version: 2 },
  settings: { mode: "steady", tolerance: 1e-6, maxIterations: 100, kineticEnergy: true },
  fluid: { model: "idealGas", preset: "air" },
  fluids: {
    lox: { model: "incompressible", preset: "water" },
    rp1: { model: "incompressible", preset: "water" },
    gas: { model: "idealGas", preset: "air" },
  },
  nodes: [
    { id: "ox", type: "boundary", x: 0, y: 0, pressure: 3e6, temperature: 90, fluid: "lox" },
    { id: "fu", type: "boundary", x: 0, y: 50, pressure: 3e6, temperature: 290, fluid: "rp1" },
    { id: "ch", type: "internal", x: 50, y: 25, fluid: "gas" },
    { id: "out", type: "boundary", x: 100, y: 25, pressure: 1e5, temperature: 300, fluid: "gas" },
  ],
  junctions: [
    {
      id: "j1",
      node: "ch",
      productFluid: "gas",
      inlets: [
        { branch: "bo", role: "oxidizer" },
        { branch: "bf", role: "fuel" },
      ],
      model: { type: "ceaTable", propellants: "lox-rp1" },
    },
  ],
  branches: [
    { id: "bo", from: "ox", to: "ch", component: { type: "orifice", area: 1e-4, cd: 0.8 } },
    { id: "bf", from: "fu", to: "ch", component: { type: "orifice", area: 1e-4, cd: 0.8 } },
    { id: "bn", from: "ch", to: "out", component: { type: "orifice", area: 1e-4, cd: 0.9 } },
  ],
};
// Capillary flavour.
bases.capillary = {
  meta: { name: "cap", version: 2 },
  settings: { mode: "transient", tolerance: 1e-6, maxIterations: 100, dt: 0.01, endTime: 1 },
  fluid: { model: "incompressible", preset: "water" },
  nodes: [
    { id: "in", type: "boundary", x: 0, y: 0, pressure: 1e5, temperature: 300, initiallyWet: true },
    { id: "out", type: "boundary", x: 100, y: 0, pressure: 1e5, temperature: 300, initiallyWet: false },
  ],
  branches: [
    {
      id: "c1",
      from: "in",
      to: "out",
      component: {
        type: "capillaryChannel",
        width: 1e-4,
        height: 5e-5,
        length: 0.01,
        contactAngle: 40,
        initialFill: 0.5,
      },
    },
  ],
};

interface Target {
  name: string;
  base: string;
  ops: Op[];
}
const targets: Target[] = [];
function seg(p: string): Path {
  return p.split(".").map((s) => (/^\d+$/.test(s) ? Number(s) : s));
}
const set = (path: string, value: Json): Op => ({ op: "set", path: seg(path), value });
const del = (path: string): Op => ({ op: "delete", path: seg(path) });
const push = (path: string, value: Json): Op => ({ op: "push", path: seg(path), value });
const t = (name: string, base: string, ...ops: Op[]) => targets.push({ name, base, ops });

const real = (name: string, extra: object = {}): Json => ({
  model: "realFluid",
  params: { fluidName: name, ...extra },
});
const dittus: Json = {
  kind: "convection",
  area: 0.1,
  correlation: { model: "dittusBoelter", diameter: 0.02 },
};
const NONE: Json = { type: "orifice", area: 1e-4, cd: 0.6 };
const FLOW: Json = { type: "flowSource", massFlow: 0.1 };

// -- baseline
t("steady base", "steady");
t("transient base", "transient");
t("gas base", "gas");
t("junction base", "junction");
t("capillary base", "capillary");
t("empty nodes", "steady", set("nodes", []));
t("empty branches", "steady", set("branches", []));
t("no boundary", "steady", set("nodes.0.type", "internal"), set("nodes.2.type", "internal"));

// -- fluids
t("real fluid without name", "steady", set("fluid", { model: "realFluid" }));
t("real fluid empty name", "steady", set("fluid", real("")));
t("real fluid numeric name", "steady", set("fluid", { model: "realFluid", params: { fluidName: 5 } }));
t("real fluid unknown", "steady", set("fluid", real("banana")));
t("real fluid alias", "steady", set("fluid", real("N2")));
t("real fluid nitrogen", "steady", set("fluid", real("Nitrogen")));
t("real fluid padded name", "steady", set("fluid", real("  nitrogen ")));
t("real fluid no transport", "steady", set("fluid", real("R21")));
t("real fluid no transport, external", "steady", set("fluid", real("R21", { transport: "external" })));
t("real fluid bad transport", "steady", set("fluid", real("Nitrogen", { transport: "bogus" })));
t("real fluid numeric transport", "steady", set("fluid", real("Nitrogen", { transport: 5 })));
t("real fluid quoted transport", "steady", set("fluid", real("R21", { transport: 'a"b\n' })));
t("named fluid empty key", "steady", set("fluids", { "": { model: "incompressible", preset: "water" } }));
t("named fluid real without name", "steady", set("fluids", { x: { model: "realFluid" } }));
t("named fluid unknown real", "steady", set("fluids", { x: real("banana") }));
t("named fluid no transport", "steady", set("fluids", { x: real("R21") }));
t("named fluid bad transport", "steady", set("fluids", { x: real("Water", { transport: "x" }) }));
t("node unknown fluid", "steady", set("nodes.0.fluid", "ghost"));
t("node empty fluid", "steady", set("nodes.0.fluid", ""));
t("node named fluid, branch mix", "steady", set("fluids", { gas: { model: "idealGas", preset: "air" } }), set("nodes.0.fluid", "gas"));
t("node named fluid, both ends same", "steady", set("fluids", { gas: { model: "idealGas", preset: "air" } }), set("nodes.0.fluid", "gas"), set("nodes.1.fluid", "gas"), set("nodes.2.fluid", "gas"));

// -- nodes
t("duplicate group", "steady", push("groups", { id: "g", label: "G", x: 0, y: 0 }), push("groups", { id: "g", label: "G2", x: 1, y: 1 }));
t("note unknown group", "steady", push("notes", { id: "n", text: "hi", x: 0, y: 0, group: "ghost" }));
t("duplicate note", "steady", push("notes", { id: "n", text: "a", x: 0, y: 0 }), push("notes", { id: "n", text: "b", x: 0, y: 0 }));
t("node unknown group", "steady", set("nodes.1.group", "ghost"));
t("solid unknown group", "steady", set("solidNodes.0.group", "ghost"));
t("duplicate node", "steady", set("nodes.1.id", "a"));
t("solid duplicates fluid node id", "steady", set("solidNodes.0.id", "a"));
t("duplicate solid id", "steady", set("solidNodes.1.id", "s1"));
t("boundary missing pressure", "steady", del("nodes.0.pressure"));
t("boundary missing temperature", "steady", del("nodes.0.temperature"));
t("boundary temperature and quality", "steady", set("nodes.0.quality", 0.5));
t("boundary quality on incompressible", "steady", del("nodes.0.temperature"), set("nodes.0.quality", 0.5));
t("boundary quality real fluid", "steady", set("fluid", real("Water")), del("nodes.0.temperature"), set("nodes.0.quality", 0.5), del("nodes.2.temperature"), set("nodes.2.quality", 0));
t("boundary schedule disordered", "steady", set("nodes.0.pressureSchedule", [[0, 1], [5, 2], [3, 3]]));
t("boundary schedule ordered", "steady", set("nodes.0.pressureSchedule", [[0, 1], [5, 2], [5, 3]]));
t("boundary temperature schedule disordered", "steady", set("nodes.0.temperatureSchedule", [[2, 300], [1, 310]]));
t("fluidFrontInlet in range", "steady", set("nodes.0.fluidFrontInlet", 0.5));
t("fluidFrontInlet out of range", "steady", set("nodes.0.fluidFrontInlet", 1.5));
t("fluidFrontInlet negative", "steady", set("nodes.0.fluidFrontInlet", -0.25));
t("fluidFrontInlet on internal", "steady", set("nodes.1.fluidFrontInlet", 1));
t("internal quality on incompressible", "steady", set("nodes.1.quality", 0.3));
t("internal temperature and quality", "steady", set("fluid", real("Water")), set("nodes.1.temperature", 300), set("nodes.1.quality", 0.3));
t("transient internal no volume", "transient", del("nodes.1.volume"));
t("transient internal zero volume", "transient", set("nodes.1.volume", 0));
t("transient internal no pressure", "transient", del("nodes.1.pressure"));
t("transient internal no temperature", "transient", del("nodes.1.temperature"));
t("transient internal quality only", "transient", set("fluid", real("Water")), del("nodes.1.temperature"), set("nodes.1.quality", 0.2));
t("gas cushion steady", "steady", set("nodes.1.gasCushion", { initialGasVolume: 0.001, polytropicIndex: 1.4 }));
t("gas cushion transient", "transient", set("nodes.1.gasCushion", { initialGasVolume: 0.001, polytropicIndex: 1.4 }));
t("gas cushion ideal gas", "transient", set("fluid", { model: "idealGas", preset: "air" }), set("nodes.1.gasCushion", { initialGasVolume: 0.001, polytropicIndex: 1.4 }));
t("gas cushion zero volume", "transient", set("nodes.1.gasCushion", { initialGasVolume: 0, polytropicIndex: 1.4 }));
t("gas cushion exceeds node volume", "transient", set("nodes.1.gasCushion", { initialGasVolume: 0.02, polytropicIndex: 1.4 }));
t("gas cushion expandable", "transient", set("fluid", { model: "expandableLiquid", preset: "waterExpandable" }), set("nodes.1.gasCushion", { initialGasVolume: 0.001, polytropicIndex: 1.4 }));

// -- solid nodes
t("ambient schedule disordered", "steady", set("solidNodes.1.temperatureSchedule", [[1, 290], [0, 300]]));
t("transient solid no mass", "transient", del("solidNodes.0.mass"));
t("transient solid negative mass", "transient", set("solidNodes.0.mass", -1));
t("transient solid no cp", "transient", del("solidNodes.0.cp"));
t("transient solid zero cp", "transient", set("solidNodes.0.cp", 0));
t("transient solid table cp", "transient", set("solidNodes.0.cp", { table: [[100, 300], [300, 500]] }));
t("transient solid bad table cp", "transient", set("solidNodes.0.cp", { table: [[300, 300], [100, 500]] }));
t("transient solid short table cp", "transient", set("solidNodes.0.cp", { table: [[300, 300]] }));
t("transient solid negative table cp", "transient", set("solidNodes.0.cp", { table: [[100, 300], [300, -5]] }));
t("transient solid material cp", "transient", set("solidNodes.0.cp", { material: "copper" }));
t("transient solid unknown material", "transient", set("solidNodes.0.cp", { material: "unobtainium" }));
t("transient solid expression cp", "transient", set("solidNodes.0.cp", { expression: "100 + T", tRange: [100, 400] }));
t("transient solid bad expression cp", "transient", set("solidNodes.0.cp", { expression: "100 +", tRange: [100, 400] }));
t("transient solid time table cp", "transient", set("solidNodes.0.cp", { timeTable: [[0, 400], [1, 500]] }));
t("steady solid time table cp", "steady", set("solidNodes.0.cp", { timeTable: [[0, 400], [1, 500]] }));
t("steady solid unknown material cp", "steady", set("solidNodes.0.cp", { material: "unobtainium" }));
t("steady solid negative cp number", "steady", set("solidNodes.0.cp", -4));

// -- species
t("species wrong fluid", "gas", set("fluid", { model: "incompressible", preset: "water" }));
t("species named fluids", "gas", set("fluids", { x: { model: "idealGas", preset: "air" } }));
t("species node fluid", "gas", set("fluids", { x: { model: "idealGas", preset: "air" } }), set("nodes.0.fluid", "x"));
t("species empty names", "gas", set("species.names", []));
t("species empty weights", "gas", set("species.molecularWeights", []));
t("species length mismatch", "gas", set("species.molecularWeights", [0.028]));
t("species cp length", "gas", set("species.cp", [1]));
t("species formation length", "gas", set("species.formationEnthalpy", [1]));
t("species viscosity length", "gas", set("species.viscosity", [1, 2, 3]));
t("species negative weight", "gas", set("species.molecularWeights", [0.028, -1]));
t("species reaction unknown", "gas", set("species.reactions.0.products", { Q: 1 }));
t("species reaction bad stoich", "gas", set("species.reactions.0.reactants", { A: 0 }), set("species.reactions.0.products", { B: -2.5 }));
t("species reaction negative A", "gas", set("species.reactions.0.A", -1));
t("species mass fraction unknown", "gas", set("nodes.0.massFractions", { Z: 1 }));
t("species mass fraction range", "gas", set("nodes.0.massFractions", { A: 1.5, B: -0.5 }));
t("species mass fraction sum", "gas", set("nodes.0.massFractions", { A: 0.3, B: 0.3 }));
t("species mass fraction tiny error", "gas", set("nodes.0.massFractions", { A: 0.5, B: 0.5000001 }));

// -- transient settings
t("max outer iterations zero", "steady", set("settings.maxOuterIterations", 0));
t("max outer iterations ok", "steady", set("settings.maxOuterIterations", 5));
t("transient no dt", "steady", set("settings.mode", "transient"), set("settings.endTime", 1));
t("transient no endTime", "steady", set("settings.mode", "transient"), set("settings.dt", 0.1));
t("transient negative dt", "transient", set("settings.dt", -1));
t("transient zero endTime", "transient", set("settings.endTime", 0));
t("adaptive without block", "transient", set("settings.timeStepping", "adaptive"));
t("adaptive ok", "transient", set("settings.timeStepping", "adaptive"), set("settings.adaptive", { dtMin: 1e-6, dtMax: 0.1, relTol: 1e-3 }));
t("adaptive bad block", "transient", set("settings.timeStepping", "adaptive"), set("settings.adaptive", { dtMin: 0, dtMax: -1, relTol: 0, dtInitial: 0 }));
t("adaptive min above max", "transient", set("settings.timeStepping", "adaptive"), set("settings.adaptive", { dtMin: 1, dtMax: 0.1, relTol: 1e-3 }));
t("adaptive no endTime", "transient", set("settings.timeStepping", "adaptive"), set("settings.adaptive", { dtMin: 1e-6, dtMax: 0.1, relTol: 1e-3 }), del("settings.endTime"));
t("closureFluidState lagged", "steady", set("settings.closureFluidState", "lagged"));

// -- branches
t("branch missing from", "steady", set("branches.0.from", "ghost"));
t("branch missing both", "steady", set("branches.0.from", "ghost"), set("branches.0.to", "phantom"));
t("branch self loop", "steady", set("branches.0.to", "a"));
t("branch to solid node", "steady", set("branches.0.to", "s1"));
t("duplicate branch", "steady", set("branches.1.id", "p1"));
t("pipe bad ranges", "steady", set("branches.0.component.length", 0), set("branches.0.component.diameter", -1), set("branches.0.component.roughness", -1));
t("pipe friction factor", "steady", set("branches.0.component.frictionFactor", -0.1));
t("pipe friction factor ok", "steady", set("branches.0.component.frictionFactor", 0.02));
t("pipe diameterOut", "steady", set("branches.0.component.diameterOut", 0));
t("branch initialMdot", "steady", set("branches.0.initialMdot", 0.2));
t("orifice bad", "steady", set("branches.0.component", { type: "orifice", area: 0, cd: -1 }));
t("orifice ok", "steady", set("branches.0.component", NONE));
t("legacy orificeCompressible", "steady", set("branches.0.component", { type: "orificeCompressible", area: 1e-4, cd: 0.6 }));
t("cavitating venturi incompressible", "steady", set("branches.0.component", { type: "cavitatingVenturi", throatArea: 1e-5, cd: 0.9 }));
t("cavitating venturi bad", "steady", set("fluid", real("N2O")), set("branches.0.component", { type: "cavitatingVenturi", throatArea: 0, cd: 0 }));
t("cavitating venturi real", "steady", set("fluid", real("Water")), set("branches.0.component", { type: "cavitatingVenturi", throatArea: 1e-5, cd: 0.9 }));
t("resistance bad", "steady", set("branches.0.component", { type: "resistance", k: -1, area: 0 }));
t("valve bad", "steady", set("branches.1.component", { type: "valve", area: 0, cd: 0, position: 1.5 }));
t("valve schedule disordered", "steady", set("branches.1.component.positionSchedule", [[0, 0.5], [2, 0.7], [1, 0.9]]));
t("valve schedule range", "steady", set("branches.1.component.positionSchedule", [[0, 0.5], [1, 1.7]]));
t("valve schedule both", "steady", set("branches.1.component.positionSchedule", [[2, -0.5], [1, 0.7]]));
t("check valve bad", "steady", set("branches.0.component", { type: "checkValve", area: -1, cd: 0 }));
t("dynamic check valve ok", "transient", set("branches.0.component", { type: "dynamicCheckValve", area: 1e-4, cd: 0.6, mass: 0.01, springRate: 1000, preload: 1, damping: 0.1, stroke: 0.005 }));
t("dynamic check valve bad", "transient", set("branches.0.component", { type: "dynamicCheckValve", area: 0, cd: 0, mass: 0, springRate: 0, preload: -1, damping: -1, stroke: 0, discArea: 0, initialPosition: 2 }));
t("relief valve bad", "steady", set("branches.0.component", { type: "reliefValve", crackPressure: -1, fullOpenPressure: -2, area: 0, cd: 0 }));
t("relief valve ok", "steady", set("branches.0.component", { type: "reliefValve", crackPressure: 1e5, fullOpenPressure: 2e5, area: 1e-4, cd: 0.6 }));
t("pump empty curve", "steady", set("branches.0.component", { type: "pump", curve: [] }));
t("pump rising curve", "steady", set("branches.0.component", { type: "pump", curve: [[0, 1], [1, 2]] }));
t("pump unsorted flow", "steady", set("branches.0.component", { type: "pump", curve: [[1, 2], [1, 1]] }));
t("pump ok", "steady", set("branches.0.component", { type: "pump", curve: [[0, 2e5], [1, 1e5]] }));
t("bend bad", "steady", set("branches.0.component", { type: "bend", diameter: 0, angle: 0, rOverD: -1, roughness: -1 }));
t("bend angle high", "steady", set("branches.0.component", { type: "bend", diameter: 0.02, angle: 181, rOverD: 1 }));
t("bend ok", "steady", set("branches.0.component", { type: "bend", diameter: 0.02, angle: 90, rOverD: 1.5, roughness: 1e-5 }));
t("area change bad", "steady", set("branches.0.component", { type: "areaChange", areaIn: 0, areaOut: -1 }));
t("flow source schedule disordered", "steady", set("branches.0.component", { type: "flowSource", massFlow: 1, massFlowSchedule: [[1, 1], [0, 2]] }));
t("flow source ok", "steady", set("branches.0.component", { type: "flowSource", massFlow: 1 }));
t("regulator bad", "steady", set("branches.0.component", { type: "regulator", setPressure: 0, maxCdA: -1 }));
t("heated pipe bad", "steady", set("branches.0.component", { type: "heatedPipe", length: 0, diameter: 0, roughness: -1, ua: -1, wallTemperature: 300 }));
t("heated pipe ok", "steady", set("branches.0.component", { type: "heatedPipe", length: 1, diameter: 0.02, roughness: 1e-5, ua: 5, wallTemperature: 350 }));
t("dpTable short", "steady", set("branches.0.component", { type: "dpTable", points: [[0, 0]] }));
t("dpTable unsorted", "steady", set("branches.0.component", { type: "dpTable", points: [[1, 0], [0, 1]] }));
t("dpTable ok", "steady", set("branches.0.component", { type: "dpTable", points: [[0, 0], [1, 1e4]], extrapolate: "linear" }));
t("custom resistance bad", "steady", set("branches.0.component", { type: "customResistance", k: -1, area: 0 }));
t("custom resistance table", "steady", set("branches.0.component", { type: "customResistance", k: { kTable: [[100, 5], [1000, 2]] }, area: 1e-4, diameter: 0.01 }));
t("custom resistance table no diameter", "steady", set("branches.0.component", { type: "customResistance", k: { kTable: [[100, 5], [1000, 2]] }, area: 1e-4 }));
t("custom resistance table bad", "steady", set("branches.0.component", { type: "customResistance", k: { kTable: [[100, 5], [50, -2]] }, area: 1e-4, diameter: -1 }));
t("custom resistance short table", "steady", set("branches.0.component", { type: "customResistance", k: { kTable: [[100, 5]] }, area: 1e-4, diameter: 0.01 }));
t("custom resistance diameter bad", "steady", set("branches.0.component", { type: "customResistance", k: 3, area: 1e-4, diameter: 0 }));
t("rect channel bad", "steady", set("branches.0.component", { type: "rectChannel", width: 0, height: -1, length: 0, roughness: -1 }));
t("rect channel ok", "steady", set("branches.0.component", { type: "rectChannel", width: 1e-4, height: 5e-5, length: 0.01, roughness: 0, elevationChange: 0.01 }));
t("user component missing library", "steady", set("branches.0.component", { type: "userComponent", component: "ghost" }));
t("user component empty name", "steady", set("branches.0.component", { type: "userComponent", component: "" }));
t("user component area", "steady", set("componentLibrary", { k: { code: "let x = 1;" } }), set("branches.0.component", { type: "userComponent", component: "k", area: 0, params: { K: 1 } }));
t("user component proto key", "steady", set("branches.0.component", { type: "userComponent", component: "toString" }));
t("component library bad code", "steady", set("componentLibrary", { empty: { code: "  " } }));
t("capillary on compressible", "capillary", set("fluid", { model: "idealGas", preset: "air" }));

// -- capillary
t("capillary bad geometry", "capillary", set("branches.0.component.width", 0), set("branches.0.component.height", -1), set("branches.0.component.length", 0));
t("capillary bad angles", "capillary", set("branches.0.component.contactAngle", 200), set("branches.0.component.contactAngleTop", -1), set("branches.0.component.contactAngleBottom", 181), set("branches.0.component.contactAngleSides", 999));
t("capillary bad misc", "capillary", set("branches.0.component.surfaceTension", -1), set("branches.0.component.gasViscosity", 0), set("branches.0.component.initialFill", 2), set("branches.0.component.capillaryPressure", 5), set("branches.0.component.elevationChange", 1));
t("capillary stop valve", "capillary", set("branches.0.component.stopValve", { end: "to", expansionAngle: 90 }));
t("capillary stop valve explicit burst", "capillary", set("branches.0.component.stopValve", { burstPressure: 500 }));
t("capillary stop valve bad", "capillary", set("branches.0.component.stopValve", { expansionAngle: 270, burstPressure: -1 }));
t("capillary stop valve cannot hold", "capillary", set("branches.0.component.contactAngle", 20), set("branches.0.component.stopValve", { expansionAngle: 0 }));
t("capillary stop valve cannot hold, deep", "capillary", set("branches.0.component.height", 5e-4), set("branches.0.component.contactAngle", 10), set("branches.0.component.stopValve", {}));
t("capillary stop valve cannot hold, tie", "capillary", set("branches.0.component.width", 1), set("branches.0.component.height", 1), set("branches.0.component.surfaceTension", 0.5), set("branches.0.component.contactAngle", 0), set("branches.0.component.contactAngleSides", 0), set("branches.0.component.stopValve", { expansionAngle: 0 }));
t("capillary dry node ordinary branch", "capillary", push("branches", { id: "p2", from: "in", to: "out", component: { type: "pipe", length: 1, diameter: 0.01, roughness: 0 } }));
t("capillary dry node ordinary branch (dry from)", "capillary", set("nodes.0.initiallyWet", false), push("branches", { id: "p2", from: "in", to: "out", component: { type: "pipe", length: 1, diameter: 0.01, roughness: 0 } }));
t("capillary fill from dry node", "capillary", set("nodes.0.initiallyWet", false));
t("capillary both wet partial", "capillary", set("nodes.1.initiallyWet", true));
t("capillary both wet empty", "capillary", set("nodes.1.initiallyWet", true), set("branches.0.component.initialFill", 0));
t("capillary both wet full", "capillary", set("nodes.1.initiallyWet", true), set("branches.0.component.initialFill", 1));
t("capillary fill from end", "capillary", set("branches.0.component.initialFillFrom", "to"));
t("capillary fill rounding", "capillary", set("branches.0.component.initialFillFrom", "to"), set("branches.0.component.initialFill", 0.125));

// -- conductors
t("conductor missing node", "steady", set("conductors.0.to", "ghost"));
t("conductor missing both", "steady", set("conductors.0.from", "x"), set("conductors.0.to", "y"));
t("conductor self loop", "steady", set("conductors.0.to", "s1"));
t("duplicate conductor", "steady", set("conductors.1.id", "k1"));
t("conduction bad", "steady", set("conductors.0.type", { kind: "conduction", k: 0, area: -1, length: 0 }));
t("conduction to fluid", "steady", set("conductors.0.to", "n1"));
t("conduction table k", "steady", set("conductors.0.type.k", { table: [[100, 5], [300, 10]] }));
t("conduction bad table k", "steady", set("conductors.0.type.k", { table: [[300, 5], [100, 10]] }));
t("conduction material k", "steady", set("conductors.0.type.k", { material: "copper" }));
t("conduction expression k", "steady", set("conductors.0.type.k", { expression: "0.5 + T / 100", tRange: [100, 400] }));
t("conduction time table k steady", "steady", set("conductors.0.type.k", { timeTable: [[0, 5], [1, 6]] }));
t("conduction time table k transient", "transient", set("conductors.0.type.k", { timeTable: [[0, 5], [1, 6]] }));
t("convection bad h", "steady", set("conductors.1.type.h", 0));
t("convection no h", "steady", del("conductors.1.type.h"));
t("convection area", "steady", set("conductors.1.type.area", 0));
t("convection two fluids", "steady", set("conductors.1.to", "a"));
t("convection no fluid", "steady", set("conductors.1.from", "s1"), set("conductors.1.to", "amb"));
t("convection correlation incompressible", "steady", set("conductors.1.type", dittus));
t("convection correlation real", "steady", set("fluid", real("Water")), set("conductors.1.type", dittus));
t("convection correlation no diameter", "steady", set("fluid", real("Water")), set("conductors.1.type", { kind: "convection", area: 0.1, correlation: { model: "dittusBoelter", flowArea: -1, expression: "1", params: { a: 1 } }, h: -1 }));
t("convection correlation fallback h", "steady", set("fluid", real("Water")), set("conductors.1.type", { kind: "convection", area: 0.1, h: 20, correlation: { model: "miropolskii", diameter: 0.02 } }));
t("convection custom ok", "steady", set("conductors.1.type", { kind: "convection", area: 0.1, correlation: { model: "custom", expression: "100 + G * a", params: { a: 2 } } }));
t("convection custom no expression", "steady", set("conductors.1.type", { kind: "convection", area: 0.1, correlation: { model: "custom" } }));
t("convection custom blank expression", "steady", set("conductors.1.type", { kind: "convection", area: 0.1, correlation: { model: "custom", expression: "   " } }));
t("convection custom bad expression", "steady", set("conductors.1.type", { kind: "convection", area: 0.1, correlation: { model: "custom", expression: "1 +", diameter: 0, flowArea: -1 } }));
t("convection custom unknown character", "steady", set("conductors.1.type", { kind: "convection", area: 0.1, correlation: { model: "custom", expression: "1 + ¤" } }));
t("convection darrHartwig", "steady", set("fluid", real("Hydrogen")), set("conductors.1.type", { kind: "convection", area: 0.1, correlation: { model: "darrHartwig", diameter: 0.02 } }));
t("convection darrHartwig ok", "steady", set("fluid", real("Hydrogen")), set("conductors.1.type", { kind: "convection", area: 0.1, correlation: { model: "darrHartwig", diameter: 0.02, axialPosition: 0.5, inletLiquidReynolds: 1e4 } }));
t("convection darrHartwig bad", "steady", set("fluid", real("Hydrogen")), set("conductors.1.type", { kind: "convection", area: 0.1, correlation: { model: "darrHartwig", diameter: 0.02, axialPosition: -1, inletLiquidReynolds: 0 } }));
t("convection ttWf steady", "steady", set("fluid", real("Hydrogen")), set("conductors.1.type", { kind: "convection", area: 0.1, correlation: { model: "ttWf", diameter: 0.02, axialPosition: 0.5, segmentLength: 0.1 } }));
t("convection ttWf ok", "transient", set("fluid", real("Hydrogen")), set("conductors.1.type", { kind: "convection", area: 0.1, correlation: { model: "ttWf", diameter: 0.02, axialPosition: 0.5, segmentLength: 0.1, fluidFront: true } }));
t("convection ttWf bad", "transient", set("fluid", real("Hydrogen")), set("conductors.1.type", { kind: "convection", area: 0.1, correlation: { model: "ttWf", diameter: 0.02, segmentLength: 0, inletLiquidReynolds: -1, frontEnergyFactor: 10, rewetHysteresisOffsetK: 9 } }));
t("convection ttWf ambient wall", "transient", set("fluid", real("Hydrogen")), set("conductors.1.to", "amb"), set("conductors.1.type", { kind: "convection", area: 0.1, correlation: { model: "ttWf", diameter: 0.02, axialPosition: 0.5, segmentLength: 0.1, frontEnergyFactor: 0.1, rewetHysteresisOffsetK: -1 } }));
t("convection fluidFront on dittus", "steady", set("fluid", real("Water")), set("conductors.1.type", { kind: "convection", area: 0.1, correlation: { model: "dittusBoelter", diameter: 0.02, fluidFront: false } }));
t("radiation bad", "steady", set("conductors.0.type", { kind: "radiation", emissivity: 0, area: 0, viewFactor: 2 }));
t("radiation emissivity high", "steady", set("conductors.0.type", { kind: "radiation", emissivity: 1.5, area: 0.1, viewFactor: 0.5 }));
t("radiation ok", "steady", set("conductors.0.type", { kind: "radiation", emissivity: 0.9, area: 0.1, viewFactor: 0.5 }));
t("radiation to fluid", "steady", set("conductors.0.type", { kind: "radiation", emissivity: 0.9, area: 0.1, viewFactor: 0.5 }), set("conductors.0.from", "n1"));

// -- logic and registers
t("registers ok", "steady", set("registers", { x: 1, y: 2 }));
t("logic ok", "steady", set("registers", { x: 1 }), set("logic", [{ id: "r1", on: "stepAccepted", when: "x > 0", set: { x: "x + 1" } }]));
t("logic duplicate", "steady", set("logic", [{ id: "r1", when: "1" }, { id: "r1", when: "2" }]));
t("logic bad expressions", "steady", set("logic", [{ id: "r1", when: "1 +", set: { a: "((", b: "1" } }, { id: "r2", when: "" }]));
t("logic stop", "steady", set("logic", [{ id: "r1", when: "t > 1", stop: true, reason: "done" }]));
t("logic blank set", "steady", set("logic", [{ id: "r1", when: "1", set: { a: "  " } }]));

// -- controllers
const pid = (over: object = {}): Json => ({
  id: "c1",
  type: "pid",
  sense: { kind: "node", id: "n1", quantity: "pressure" },
  setpoint: 1.5e5,
  gains: { kp: 1e-9, ki: 1e-9, kd: 0 },
  output: { kind: "valvePosition", id: "v1" },
  ...over,
});
const out = (kind: string, id: string) => ({ output: { kind, id } });
t("controller ok", "transient", set("controllers", [pid()]));
t("controller steady", "steady", set("controllers", [pid()]));
t("controller empty steady", "steady", set("controllers", []));
t("controller duplicate", "transient", set("controllers", [pid(), pid()]));
t("controller sense missing node", "transient", set("controllers", [pid({ sense: { kind: "node", id: "ghost", quantity: "pressure" } })]));
t("controller sense missing branch", "transient", set("controllers", [pid({ sense: { kind: "branch", id: "ghost", quantity: "massFlow" } })]));
t("controller sense branch ok", "transient", set("controllers", [pid({ sense: { kind: "branch", id: "p1", quantity: "massFlow" } })]));
t("controller sense solid node", "transient", set("controllers", [pid({ sense: { kind: "node", id: "s1", quantity: "temperature" } })]));
t("controller output missing branch", "transient", set("controllers", [pid(out("valvePosition", "ghost"))]));
t("controller output wrong branch type", "transient", set("controllers", [pid(out("valvePosition", "p1"))]));
t("controller flow rate missing", "transient", set("controllers", [pid(out("flowRate", "ghost"))]));
t("controller flow rate wrong type", "transient", set("controllers", [pid(out("flowRate", "p1"))]));
t("controller boundary pressure ok", "transient", set("controllers", [pid(out("boundaryPressure", "a"))]));
t("controller boundary pressure missing", "transient", set("controllers", [pid(out("boundaryPressure", "ghost"))]));
t("controller boundary temperature internal", "transient", set("controllers", [pid(out("boundaryTemperature", "n1"))]));
t("controller heat input ok", "transient", set("controllers", [pid(out("heatInput", "n1"))]));
t("controller heat input boundary", "transient", set("controllers", [pid(out("heatInput", "a"))]));
t("controller heat input solid", "transient", set("controllers", [pid(out("heatInput", "s1"))]));
t("controller heat input ambient", "transient", set("controllers", [pid(out("heatInput", "amb"))]));
t("controller heat input missing", "transient", set("controllers", [pid(out("heatInput", "ghost"))]));
t("controller target collision", "transient", set("controllers", [pid(), pid({ id: "c2" })]));
t("controller limits ok", "transient", set("controllers", [pid({ limits: { min: 0, max: 1 } })]));
t("controller limits reversed", "transient", set("controllers", [pid({ limits: { min: 1, max: 0 } })]));
t("controller valve limits", "transient", set("controllers", [pid({ limits: { min: -1, max: 2 } })]));
t("controller pressure limits", "transient", set("controllers", [pid({ ...out("boundaryPressure", "a"), limits: { min: 0, max: 1e6 } })]));
t("controller initialOutput", "transient", set("controllers", [pid({ initialOutput: 0.5 })]));
t("register controller ok", "transient", set("registers", { pos: 0.5 }), set("controllers", [{ id: "r1", type: "register", register: "pos", output: { kind: "valvePosition", id: "v1" } }]));
t("register controller empty", "transient", set("controllers", [{ id: "r1", type: "register", register: "", output: { kind: "valvePosition", id: "v1" } }]));
t("register controller collision", "transient", set("controllers", [pid(), { id: "r1", type: "register", register: "pos", output: { kind: "valvePosition", id: "v1" } }]));

// -- junctions
const junction2 = (id: string): Json => ({
  id,
  node: "ch",
  productFluid: "gas",
  inlets: [
    { branch: "bo", role: "oxidizer" },
    { branch: "bf", role: "fuel" },
  ],
  model: { type: "ceaTable", propellants: "lox-ch4" },
});
t("junction missing kinetic energy", "junction", set("settings.kineticEnergy", false));
t("junction species", "junction", set("species", { names: ["A"], molecularWeights: [0.03] }));
t("junction duplicate", "junction", push("junctions", junction2("j1")));
t("junction missing node", "junction", set("junctions.0.node", "ghost"));
t("junction boundary node", "junction", set("junctions.0.node", "out"));
t("junction two on a node", "junction", push("junctions", junction2("j2")));
t("junction empty product", "junction", set("junctions.0.productFluid", ""));
t("junction unknown product", "junction", set("junctions.0.productFluid", "ghost"));
t("junction non-ideal product", "junction", set("junctions.0.productFluid", "lox"));
t("junction node fluid mismatch", "junction", set("nodes.2.fluid", "rp1"));
t("junction node default fluid", "junction", del("nodes.2.fluid"));
t("junction no inlets", "junction", set("junctions.0.inlets", []));
t("junction empty role", "junction", set("junctions.0.inlets.0.role", ""));
t("junction missing inlet branch", "junction", set("junctions.0.inlets.0.branch", "ghost"));
t("junction inlet claimed twice", "junction", set("junctions.0.inlets.1.branch", "bo"));
t("junction inlet wrong end", "junction", set("branches.0.to", "out"));
t("junction missing role", "junction", set("junctions.0.inlets.1.role", "oxidizer"));
t("junction extra role", "junction", set("junctions.0.inlets.1.role", "catalyst"));
t("junction efficiency", "junction", set("junctions.0.model.efficiency", 0.95));
t("junction efficiency bad", "junction", set("junctions.0.model.efficiency", 1.5));
t("junction efficiency zero", "junction", set("junctions.0.model.efficiency", 0));
t("junction no outflow", "junction", del("branches.2"));
t("junction non-inlet unlike fluids", "junction", set("nodes.3.fluid", "rp1"));

// -- external transport
const ext = real("R21", { transport: "external" });
const extNet = [set("fluid", ext), set("branches.0.component", FLOW), set("branches.1.component", NONE)];
t("external transport pipe", "steady", set("fluid", ext));
t("external transport flow source", "steady", ...extNet);
t("external transport dittus", "steady", ...extNet, set("conductors.1.type", dittus));
t("external transport custom ok", "steady", ...extNet, set("conductors.1.type", { kind: "convection", area: 0.1, correlation: { model: "custom", expression: "50 + Tf / 10" } }));
t("external transport custom reads mu", "steady", ...extNet, set("conductors.1.type", { kind: "convection", area: 0.1, correlation: { model: "custom", expression: "k / mu * max(Re, Pr) + abs(1)" } }));
t("external transport custom nested", "steady", ...extNet, set("conductors.1.type", { kind: "convection", area: 0.1, correlation: { model: "custom", expression: "Re > 1 ? -Pr : (Tf > 3 ? 1 : 2)" } }));
t("external transport custom unparseable", "steady", ...extNet, set("conductors.1.type", { kind: "convection", area: 0.1, correlation: { model: "custom", expression: "k +" } }));
t("external transport named fluid", "steady", set("fluids", { ext }), set("nodes.0.fluid", "ext"), set("nodes.1.fluid", "ext"), set("nodes.2.fluid", "ext"));
t("external transport check valve", "steady", set("fluid", ext), set("branches.0.component", { type: "checkValve", area: 1e-4, cd: 0.6 }), set("branches.1.component", { type: "dpTable", points: [[0, 0], [1, 1]] }));

// -- closure params
t("closure params ok", "steady", set("closureParams", { solidCpScale: 1.1 }));
t("closure params bad", "steady", set("closureParams", { solidCpScale: -1, dittusBoelter: { leadingCoefficient: 0 }, swameeJain: { reynoldsExponent: 0 } }));

// -- formula bindings
t("formula bound diameter", "steady", set("branches.0.component.diameter", { expr: "0.02" }));
t("formula bad", "steady", set("branches.0.component.diameter", { expr: "ghost(" }));
t("formula unknown entity", "steady", set("branches.0.component.diameter", { expr: "pipe('ghost').length" }));
t("formula range error after resolve", "steady", set("branches.0.component.diameter", { expr: "0 - 1" }));
t("formula blocks other checks", "steady", set("branches.0.component.diameter", { expr: "ghost(" }), del("nodes.0.pressure"));
t("formula conduction k", "steady", set("conductors.0.type.k", { expr: "5" }));

/* ------------------------------------------------------------------ */
/* Collect                                                             */
/* ------------------------------------------------------------------ */

interface Case {
  name: string;
  base: string;
  ops: Op[];
  errors: string[];
}
const cases: Case[] = [];
const files: string[] = [];

function addFiles(dir: string): void {
  for (const f of readdirSync(dir).filter((x) => x.endsWith(".fn")).sort()) {
    files.push(relative(crate, join(dir, f)));
  }
}
addFiles(join(crate, "../../examples"));
addFiles(join(crate, "tests/fixtures/examples"));
addFiles(join(crate, "tests/golden/builders"));

let skippedTargets = 0;
for (const tc of targets) {
  const errors = evaluate(bases[tc.base], tc.ops);
  if (errors === undefined) {
    skippedTargets++;
    console.warn(`target not decodable by TypeScript: ${tc.name}`);
    continue;
  }
  cases.push({ name: tc.name, base: `@${tc.base}`, ops: tc.ops, errors });
}

const MUTATIONS_PER_FILE = 9;
let skippedMutations = 0;
let seed = 20260101;
for (const file of files) {
  const text = readFileSync(join(crate, file), "utf8");
  const parsed = parseText(text);
  const model = (parsed.document ?? parsed.config) as unknown as Json | undefined;
  if (!model) throw new Error(`${file} did not parse: ${JSON.stringify(parsed.errors)}`);
  const base = JSON.parse(JSON.stringify(model)) as Json;
  const asIs = evaluate(base, []);
  if (asIs === undefined) throw new Error(`${file} does not decode`);
  cases.push({ name: `${file} as is`, base: file, ops: [], errors: asIs });
  const rand = rng(seed++);
  for (let i = 0; i < MUTATIONS_PER_FILE; i++) {
    const ops = mutate(base, rand);
    if (ops.length === 0) continue;
    const errors = evaluate(base, ops);
    if (errors === undefined) {
      skippedMutations++;
      continue;
    }
    cases.push({ name: `${file} mutation ${i}`, base: file, ops, errors });
  }
}

writeFileSync(join(here, "validate_cases.json"), JSON.stringify({ bases, cases }) + "\n");
const shapes = new Set(cases.flatMap((c) => c.errors.map((e) => e.replace(/[A-Za-z0-9_.-]+/g, "·"))));
console.log(
  `${cases.length} cases (${targets.length - skippedTargets} targeted, ${skippedTargets} targets and ${skippedMutations} mutations rejected by decode), ${shapes.size} distinct message shapes`,
);
