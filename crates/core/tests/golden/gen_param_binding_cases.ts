/**
 * Generates crates/core/tests/golden/param_binding_cases.json: the exact
 * outcome (resolved map in evaluation order, or error strings) of the
 * TypeScript resolveNetworkParameters / evaluateStaticExpression on a battery
 * of single-binding configs. Replayed by crates/core/tests/param_bindings.rs.
 *
 * Regenerate (only for a deliberate change): npx tsx crates/core/tests/golden/gen_param_binding_cases.ts
 */
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import {
  evaluateStaticExpression,
  resolveNetworkParameters,
} from "../../../../src/core/paramBindings";
import type { NetworkConfig } from "../../../../src/core/schema";

function base(): NetworkConfig {
  return {
    meta: { name: "golden", version: 2 },
    settings: { mode: "steady", tolerance: 1e-8, maxIterations: 100 },
    fluid: { model: "incompressible", preset: "water" },
    registers: { gain: 2.5, big: 1e300 },
    nodes: [
      { id: "a", type: "boundary", x: 0, y: 0, pressure: 2e5, temperature: 300, position: { x: 0, z: 3 } },
      { id: "n1", type: "internal", x: 1, y: 0, volume: 1e-3 },
      { id: "b", type: "boundary", x: 2, y: 0, pressure: 1e5, temperature: 300 },
    ],
    solidNodes: [
      { id: "wall", type: "solid", x: 1, y: 1, temperature: 350, mass: 2, cp: 385, position: { y: 1.5 } },
      { id: "amb", type: "ambient", x: 0, y: 1, temperature: 290 },
    ],
    conductors: [
      { id: "c1", from: "wall", to: "amb", type: { kind: "conduction", k: 200, area: 0.01, length: 0.05 } },
      { id: "c2", from: "wall", to: "amb", type: { kind: "conduction", k: { table: [[100, 1], [300, 2]] }, area: 0.01, length: 0.05 } },
      { id: "cv", from: "a", to: "wall", type: { kind: "convection", h: 50, area: 0.02, correlation: { model: "dittusBoelter", diameter: 0.05 } } },
      { id: "cv2", from: "a", to: "wall", type: { kind: "convection", area: 0.02 } },
      { id: "rad", from: "wall", to: "amb", type: { kind: "radiation", emissivity: 0.8, area: 0.1, viewFactor: 1 } },
    ],
    branches: [
      { id: "seg1", from: "a", to: "n1", component: { type: "pipe", length: 1, diameter: 0.05, roughness: 1e-5 } },
      { id: "seg2", from: "n1", to: "b", component: { type: "heatedPipe", length: 1.5, diameter: 0.04, roughness: 1e-5, ua: 40, wallTemperature: 350, elevationChange: 0.25 } },
      { id: "elbow", from: "a", to: "b", component: { type: "bend", diameter: 0.02, angle: 90, rOverD: 1.5, roughness: 1e-5 } },
      { id: "orf", from: "a", to: "b", component: { type: "orifice", area: 1e-4, cd: 0.6 } },
      { id: "cr", from: "a", to: "b", component: { type: "customResistance", k: 4, area: 1e-4 } },
    ],
  } as NetworkConfig;
}

type Target =
  | { node: string; field: string }
  | { branch: string; field: string }
  | { conductor: string; field: string };

const exprs: Array<[Target, string]> = [];
const volume = { node: "n1", field: "volume" } as const;
const length = { branch: "seg1", field: "length" } as const;
for (const e of [
  "pipe('seg1').volume", "pipe('seg1').surfaceArea", "pipe('seg1').area", "pipe('seg1').elevationChange",
  "pipe('seg2').length", "heatedPipe('seg2').ua", "heatedPipe('seg2').elevationChange * 2",
  "heatedPipe('seg2').surfaceArea", "heatedPipe('seg1').ua", "pipe('seg2').ua", "pipe('seg2').wallTemperature",
  "bend('elbow').area", "bend('elbow').angle", "bend('elbow').roughness", "bend('elbow').length", "bend('seg1').area",
  "branch('seg2').diameter", "branch('seg2').ua", "branch('orf').cd", "branch('orf').type", "branch('orf').nope",
  "branch('cr').k", "branch('seg1').diameter.x", "branch('ghost').x", "branch('seg1')", "branch('seg2').elevationChange",
  "node('a').z", "node('a').position.x", "node('a').position.z", "node('a').position.y", "node('a').position",
  "node('a').position.w", "node('a').position.x.y", "node('a').pressure", "node('b').z", "node('b').P",
  "node('ghost').volume", "node('n1')", "node('n1').volume.x",
  "solid('wall').mass", "solid('wall').position.y", "solid('wall').position.x", "solid('wall').temperature",
  "solid('wall').cp", "solid('wall').heatInput", "solid('ghost').mass", "solid('amb').mass",
  "conductor('c1').k", "conductor('c1').area", "conductor('c2').k", "conductor('c1').h", "conductor('c1').correlation.diameter",
  "conductor('cv').h", "conductor('cv').area", "conductor('cv').correlation.diameter", "conductor('cv').correlation.flowArea",
  "conductor('cv').correlation.nope", "conductor('cv').correlation.diameter.x", "conductor('cv2').correlation.diameter",
  "conductor('cv2').h", "conductor('rad').emissivity", "conductor('rad').viewFactor", "conductor('rad').k",
  "conductor('ghost').area", "conductor('c1').length.x",
  "reg('gain')", "reg('gain') * 2", "reg('missing')", "reg('big') * reg('big')", "reg(1)", "reg('a', 'b')", "reg()",
  "circleArea(0.1)", "circleArea('x')", "circleArea()", "circleDiameter(-1)", "cylinderVolume(1)", "cylinderArea(1, 2)",
  "circleArea(1/0)", "sqrt(-1)", "1/0", "0/0", "-1/0", "t", "dt", "P", "pipe", "pipe(1)", "pipe('a', 'b')", "pipe()",
  "pipe('seg' + '1').volume", "foo('x')", "node", "min(1, node('a').z)", "1 +* 2", "", "   ", "'str'", "1 < 2", "node('a').z > 2 ? 1 : 2",
  "node('a').z > 2 && pipe('ghost').length", "x.y", "pipe('seg1').volume.x", "pipe('seg1').volume()",
]) {
  exprs.push([volume, e]);
  exprs.push([length, e]);
}
exprs.push([{ conductor: "c1", field: "area" }, "node('n1').volume * 10"]);
exprs.push([{ conductor: "c1", field: "k" }, "reg('gain') * 100"]);
exprs.push([{ conductor: "cv", field: "area" }, "conductor('cv').correlation.diameter * 2"]);
exprs.push([{ conductor: "cv", field: "h" }, "conductor('cv').h"]);

function apply(cfg: NetworkConfig, t: Target, expr: string): void {
  if ("node" in t) (cfg.nodes.find((n) => n.id === t.node) as any)[t.field] = { expr };
  else if ("branch" in t) (cfg.branches.find((b) => b.id === t.branch)!.component as any)[t.field] = { expr };
  else (cfg.conductors!.find((c) => c.id === t.conductor)!.type as any)[t.field] = { expr };
}

const cases: unknown[] = [];
for (const [target, expr] of exprs) {
  const cfg = base();
  apply(cfg, target, expr);
  const r = resolveNetworkParameters(cfg);
  cases.push({
    bindings: [{ target, expr }],
    outcome: r.ok ? { ok: true, resolved: Object.entries(r.resolved) } : { ok: false, errors: r.errors },
  });
}
// Multi-binding graphs: dependency order, secondary-error suppression, cycles.
const multi: Array<Array<[Target, string]>> = [
  [[{ branch: "seg1", field: "diameter" }, "0.04 + 0.01"], [volume, "pipe('seg1').volume"], [{ conductor: "c1", field: "area" }, "node('n1').volume * 10"]],
  [[{ branch: "seg1", field: "diameter" }, "node('n1').volume"], [volume, "pipe('seg1').volume"]],
  [[{ branch: "seg1", field: "diameter" }, "1/0"], [volume, "pipe('seg1').volume"]],
  [[{ branch: "seg1", field: "length" }, "pipe('seg1').length + 1"]],
  [[{ branch: "seg1", field: "length" }, "node('n1').volume"], [volume, "conductor('c1').area"], [{ conductor: "c1", field: "area" }, "pipe('seg1').length"]],
  [[{ branch: "seg1", field: "length" }, "2"], [{ branch: "seg1", field: "diameter" }, "pipe('seg1').length / 40"], [volume, "pipe('seg1').volume + pipe('seg1').surfaceArea"]],
  [[{ conductor: "cv", field: "area" }, "conductor('cv').correlation.flowArea * 2"], [{ conductor: "cv", field: "correlation.flowArea" } as any, "circleArea(conductor('cv').correlation.diameter)"]],
];
for (const group of multi) {
  const cfg = base();
  for (const [t, e] of group) {
    if ("conductor" in t && t.field.startsWith("correlation.")) {
      (cfg.conductors!.find((c) => c.id === t.conductor)!.type as any).correlation[t.field.slice(12)] = { expr: e };
    } else apply(cfg, t, e);
  }
  const r = resolveNetworkParameters(cfg);
  cases.push({
    bindings: group.map(([target, expr]) => ({ target, expr })),
    outcome: r.ok ? { ok: true, resolved: Object.entries(r.resolved) } : { ok: false, errors: r.errors },
  });
}
// evaluateStaticExpression on the literal base config.
const evals: unknown[] = [];
for (const e of ["pipe('seg1').volume", "reg('gain') * 2", "node('a').z", "pipe('ghost').volume", "1/0", "t", "1 +*", "pipe('seg1')", "conductor('cv').correlation.diameter"]) {
  const r = evaluateStaticExpression(base(), e);
  evals.push({ expr: e, outcome: r.ok ? { ok: true, value: r.value } : { ok: false, errors: r.errors } });
}

const out = join(dirname(fileURLToPath(import.meta.url)), "param_binding_cases.json");
const encode = (_k: string, v: unknown): unknown =>
  typeof v === "number" && !Number.isFinite(v) ? String(v) : v;
writeFileSync(out, JSON.stringify({ cases, evals, base: base() }, encode) + "\n");
console.log(`${cases.length} cases, ${evals.length} evals`);
