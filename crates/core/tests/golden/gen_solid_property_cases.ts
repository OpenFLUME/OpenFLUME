/**
 * Generates crates/core/tests/golden/solid_property_cases.json: the sampled
 * material tables of the TypeScript registry, sampled expression curves and
 * the exact messages of validateSolidPropertySpec / resolveSolidProperty.
 * Replayed by crates/core/tests/solid_properties.rs.
 *
 * Regenerate (only for a deliberate change): npx tsx crates/core/tests/golden/gen_solid_property_cases.ts
 */
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import {
  SOLID_MATERIALS,
  resolveSolidProperty,
  resolveSolidTimeProperty,
  sampleExpressionProperty,
  validateSolidPropertySpec,
} from "../../../../src/core/solidProperties";
import type { SolidPropertySpec } from "../../../../src/core/schema";

const materials: Record<string, unknown> = {};
for (const [name, m] of Object.entries(SOLID_MATERIALS)) {
  materials[name] = { cp: m.cpTable, k: m.kTable, provenance: m.provenance };
}

const exprSpecs: Array<{ expression: string; tRange: [number, number] }> = [
  { expression: "100 + 2*T", tRange: [10, 300] },
  { expression: "385", tRange: [4, 300] },
  { expression: "T^2 / 100 + 5", tRange: [20, 400] },
  { expression: "sqrt(T) * 3", tRange: [1, 1000] },
  { expression: "exp(T / 100)", tRange: [10, 500] },
  { expression: "0.5 + 10 * smoothstep(100, 200, T)", tRange: [50, 300] },
  { expression: "1 / (T - 100)", tRange: [50, 150] },
  { expression: "T - 100", tRange: [50, 150] },
  { expression: "T + foo", tRange: [50, 150] },
  { expression: "1 +", tRange: [50, 150] },
  { expression: "  ", tRange: [50, 150] },
  { expression: "T", tRange: [0, 150] },
  { expression: "T", tRange: [-5, 150] },
  { expression: "T", tRange: [150, 150] },
  { expression: "T", tRange: [150, 50] },
  { expression: "T", tRange: [50, Infinity] },
  { expression: "T", tRange: [NaN, 5] },
  { expression: "min(T, 1e308) * 1e308", tRange: [50, 150] },
  { expression: "1 + 1e-9 * (T > 100 ? 1 : 0) + abs(sin(T / 7))", tRange: [50, 150] },
  { expression: "(T > 100 ? 1000 : 1)", tRange: [50, 150] },
];
const expressions = exprSpecs.map((spec) => {
  try {
    const c = sampleExpressionProperty(spec, "cp", "Solid node s1");
    return { spec, ok: true, knots: c.knots };
  } catch (e) {
    return { spec, ok: false, error: (e as Error).message };
  }
});

const specs: Array<[SolidPropertySpec | undefined, "cp" | "k"]> = [
  [undefined, "cp"], [385, "cp"], [-3, "cp"], [0, "k"], [NaN as number, "cp"], [Infinity as number, "k"],
  [{ table: [[10, 100]] }, "cp"],
  [{ table: [[20, 100], [10, 300]] }, "cp"],
  [{ table: [[10, -5], [20, 300]] }, "cp"],
  [{ table: [[0, 5], [20, 300]] }, "k"],
  [{ table: [[10, 5], [20, 0]] }, "k"],
  [{ table: [[10, 5], [10, 7]] }, "k"],
  [{ table: [[10, 5], [20, 7]] }, "k"],
  [{ material: "ofhc-copper" }, "cp"], [{ material: "nope" }, "k"],
  [{ expression: "T", tRange: [50, 150] }, "k"],
  [{ expression: "T - 100", tRange: [50, 150] }, "k"],
  [{ timeTable: [[0, 1]] }, "cp"],
  [{ timeTable: [[0, 1], [1, 2]] }, "cp"],
  [{ timeTable: [[-1, 1], [1, 2]] }, "cp"],
  [{ timeTable: [[0, 1], [0, 2]] }, "k"],
  [{ timeTable: [[0, 1], [1, 0]] }, "k"],
];
const validation = specs.map(([spec, property]) => {
  const messages = validateSolidPropertySpec(spec, property, "Solid node s1");
  let resolve: unknown;
  if (spec !== undefined) {
    try {
      const r = resolveSolidProperty(spec, property, "Solid node s1");
      resolve = { ok: true, constant: typeof r === "number" ? r : undefined, knots: typeof r === "number" ? undefined : r.knots };
    } catch (e) {
      resolve = { ok: false, error: (e as Error).message };
    }
    try {
      const t = resolveSolidTimeProperty(spec, property, "Solid node s1");
      (resolve as any).time = t ? { knots: t.knots } : null;
    } catch (e) {
      (resolve as any).time = { error: (e as Error).message };
    }
  }
  return { spec: spec ?? null, property, messages, resolve };
});

const out = join(dirname(fileURLToPath(import.meta.url)), "solid_property_cases.json");
const encode = (_k: string, v: unknown): unknown =>
  typeof v === "number" && !Number.isFinite(v) ? String(v) : v;
writeFileSync(out, JSON.stringify({ materials, expressions, validation }, encode) + "\n");
console.log(`${Object.keys(materials).length} materials, ${expressions.length} expressions, ${validation.length} specs`);
