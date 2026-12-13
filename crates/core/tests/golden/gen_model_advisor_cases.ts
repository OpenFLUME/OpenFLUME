/**
 * Generates crates/core/tests/golden/model_advisor_cases.json: the exact
 * suggestSolverSettings / assessModelReadiness output of the TypeScript
 * implementation for every shipped example (`examples/*.fn`) and for a few
 * mutated variants (schedules, controllers, flipped modes). Replayed by
 * crates/core/tests/model_advisor.rs.
 *
 * Regenerate (only for a deliberate change): npx tsx crates/core/tests/golden/gen_model_advisor_cases.ts
 */
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { parseText } from "../../../../src/substrate/textProjection";
import {
  assessModelReadiness,
  suggestSolverSettings,
} from "../../../../src/core/modelAdvisor";
import type { NetworkConfig } from "../../../../src/core/schema";

const here = dirname(fileURLToPath(import.meta.url));
const examples = join(here, "../../../../examples");

const cases: unknown[] = [];
for (const file of readdirSync(examples).filter((f) => f.endsWith(".fn")).sort()) {
  const parsed = parseText(readFileSync(join(examples, file), "utf8"));
  const config = (parsed.document ?? parsed.config) as NetworkConfig | undefined;
  if (!config) throw new Error(`${file} did not parse`);
  const variants: Array<[string, NetworkConfig]> = [["as-is", config]];
  const flipped = structuredClone(config);
  flipped.settings.mode = flipped.settings.mode === "steady" ? "transient" : "steady";
  variants.push(["flipped-mode", flipped]);
  const bare = structuredClone(config);
  bare.settings = { mode: "transient", tolerance: 1e-6, maxIterations: 100 };
  variants.push(["bare-transient", bare]);
  const sched = structuredClone(config);
  if (sched.nodes[0]) sched.nodes[0].pressureSchedule = [[0, 1e5], [12.5, 2e5]];
  variants.push(["scheduled", sched]);
  for (const [variant, cfg] of variants) {
    cases.push({
      file,
      variant,
      suggestion: suggestSolverSettings(cfg),
      readiness: assessModelReadiness(cfg),
    });
  }
}
const out = join(here, "model_advisor_cases.json");
writeFileSync(out, JSON.stringify({ cases }) + "\n");
console.log(`${cases.length} cases`);
