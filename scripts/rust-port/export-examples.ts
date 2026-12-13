/**
 * Export every built-in example to `examples/<slug>.fn` plus
 * `examples/index.json` (slug, display name, group, mode, in menu order), and
 * verify each file parses back to a config deep-equal to the original.
 *
 *   npx tsx scripts/rust-port/export-examples.ts
 *
 * Slugs are `exampleSlug(name)` — the same as `#example=<slug>` links. The
 * New-model problem templates (`src/ui/problemTemplates.ts`) are clones of
 * registry examples with a renamed `meta.name`, so they add no model files;
 * `index.json` records the template → example-slug mapping instead.
 */
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { isDeepStrictEqual } from "node:util";
import { serializeText, parseText } from "../../src/substrate/textProjection";
import { PROBLEM_TEMPLATES } from "../../src/ui/problemTemplates";
import { exampleSlug } from "../../src/ui/exampleLink";
import { listExamples, REPO_ROOT } from "./lib";

const outDir = join(REPO_ROOT, "examples");
mkdirSync(outDir, { recursive: true });

const entries = listExamples();
const failures: string[] = [];
const index: unknown[] = [];

for (const e of entries) {
  const text = serializeText(e.config);
  writeFileSync(join(outDir, `${e.slug}.fn`), text);
  const parsed = parseText(text);
  const ok =
    parsed.errors.length === 0 &&
    parsed.config !== undefined &&
    isDeepStrictEqual(parsed.config, e.config);
  if (!ok) {
    failures.push(
      `${e.slug}: ${parsed.errors.map((x) => x.message).join("; ") || "config differs after round trip"}`,
    );
  }
  index.push({
    slug: e.slug,
    name: e.name,
    group: e.group,
    mode: e.mode,
    file: `${e.slug}.fn`,
  });
  console.log(`${ok ? "ok  " : "FAIL"} ${e.slug} (${e.mode}, ${text.length} B)`);
}

const templates = PROBLEM_TEMPLATES.map((t) => ({
  id: t.id,
  label: t.label,
  exampleSlug: exampleSlug(t.exampleName),
}));

writeFileSync(
  join(outDir, "index.json"),
  JSON.stringify({ examples: index, problemTemplates: templates }, null, 2) +
    "\n",
);

if (failures.length > 0) {
  console.error("\nRound-trip failures:\n" + failures.join("\n"));
  process.exit(1);
}
console.log(`\nExported ${entries.length} examples to examples/`);
