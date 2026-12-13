/**
 * Generates crates/core/tests/golden/result_findings_cases.json: assessResult
 * output of the TypeScript implementation on a fixture network with
 * deterministic pseudo-random steady and transient results, including values
 * (NaN histories serialise as null, as in a JSON result) that stress the number formatter (3-significant-digit rounding ties,
 * exponent form, negative values). Replayed by crates/core/tests/result_findings.rs.
 *
 * Regenerate (only for a deliberate change): npx tsx crates/core/tests/golden/gen_result_findings_cases.ts
 */
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { assessResult } from "../../../../src/core/resultFindings";
import type { NetworkConfig } from "../../../../src/core/schema";

let seed = 20240607;
const rnd = (): number => {
  seed = (seed * 1664525 + 1013904223) % 4294967296;
  return seed / 4294967296;
};

const ties = [1245000, 1255000, 12450, 124.5, 12.45, 1.245, 0.1245, 0.01245, 0.001245, 0.0012450001,
  2.5e6, 1.5e6, 999500, 9995, 99.95, 0.9995, 9.995e-4, 1234567, 12345678, 0.00012345, 1e-9, 5e-4, 1e6, 999999.5];
const pick = <T>(a: T[]): T => a[Math.floor(rnd() * a.length)];
const wide = (): number => {
  const mant = 0.1 + rnd() * 9.9;
  return mant * Math.pow(10, Math.floor(rnd() * 14) - 7);
};
const value = (): number => (rnd() < 0.35 ? pick(ties) : wide()) * (rnd() < 0.2 ? -1 : 1);

const nodes = [
  { id: "in", type: "boundary", x: 0, y: 0, pressure: 1e5, temperature: 300 },
  { id: "j1", type: "internal", x: 1, y: 0 },
  { id: "j2", type: "internal", x: 2, y: 0 },
  { id: "j3", type: "internal", x: 3, y: 0 },
  { id: "out", type: "boundary", x: 4, y: 0, pressure: 1e5, temperature: 300 },
];
const pipe = { type: "pipe", length: 1, diameter: 0.02, roughness: 1e-5 };
const branches = [
  { id: "b1", from: "in", to: "j1", label: "Feed", component: pipe },
  { id: "b2", from: "j1", to: "j2", component: pipe },
  { id: "b3", from: "j2", to: "j3", label: "", component: pipe },
  { id: "b4", from: "j3", to: "out", label: "Valve", component: pipe },
  { id: "b5", from: "j1", to: "j3", component: pipe },
  { id: "b6", from: "j2", to: "out", component: pipe },
];
const config = {
  meta: { name: "f", version: 2 },
  settings: { mode: "steady", tolerance: 1e-6, maxIterations: 100 },
  fluid: { model: "incompressible", preset: "water" },
  nodes,
  branches,
} as unknown as NetworkConfig;

const cases: unknown[] = [];
for (let i = 0; i < 300; i++) {
  const steady = i % 3 !== 2;
  const flow = (v: () => number) => (steady ? v() : [v(), v(), v(), rnd() < 0.3 ? NaN : v()]);
  const res: Record<string, any> = { converged: true, nodes: {}, branches: {} };
  const balanced = rnd() < 0.3;
  for (const b of branches) {
    const rec: Record<string, any> = {};
    rec.mdot = flow(() => (balanced ? 1 : rnd() < 0.5 ? value() : rnd() * 2 - 0.5));
    rec.dP = flow(() => (rnd() < 0.5 ? value() : Math.abs(value())));
    if (rnd() < 0.6) rec.mach = flow(() => (rnd() < 0.4 ? rnd() * 1.6 : value() / 1e3));
    res.branches[b.id] = rec;
  }
  if (steady) {
    Object.assign(res, { iterations: 3, residual: 1e-9 });
    if (rnd() < 0.2) res.warnings = ["Second-law audit: b2 violates", "second"];
  } else {
    res.times = [0, 1, 2, 3];
  }
  cases.push({ steady, result: res, findings: assessResult(config, res as never) });
}
writeFileSync(
  join(dirname(fileURLToPath(import.meta.url)), "result_findings_cases.json"),
  JSON.stringify({ config, cases }) + "\n",
);
console.log(`${cases.length} cases`);
