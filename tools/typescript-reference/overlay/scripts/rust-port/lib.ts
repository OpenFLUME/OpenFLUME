/**
 * Shared helpers for the TypeScript → Rust port scripts.
 *
 * `listExamples()` enumerates exactly what the app's Examples menu offers, in
 * the menu's order (exampleGroups), under the same slugs as `#example=` links.
 */
import { execSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { examples, exampleGroups } from "../../src/ui/examples";
import { exampleSlug } from "../../src/ui/exampleLink";
import type { NetworkConfig } from "../../src/ui/types";

export const REPO_ROOT = resolve(
  dirname(fileURLToPath(import.meta.url)),
  "../..",
);

export interface ExampleEntry {
  slug: string;
  name: string;
  group: string;
  mode: "steady" | "transient";
  config: NetworkConfig;
}

export function listExamples(): ExampleEntry[] {
  const out: ExampleEntry[] = [];
  const seen = new Set<string>();
  for (const [group, names] of Object.entries(exampleGroups)) {
    for (const name of names) {
      const config = examples[name];
      if (!config) throw new Error(`exampleGroups names unknown example ${name}`);
      const slug = exampleSlug(name);
      if (seen.has(slug)) throw new Error(`duplicate slug ${slug}`);
      seen.add(slug);
      out.push({
        slug,
        name,
        group,
        mode: config.settings.mode as "steady" | "transient",
        config,
      });
    }
  }
  const unlisted = Object.keys(examples).filter((n) => !seen.has(exampleSlug(n)));
  if (unlisted.length > 0)
    throw new Error(`examples missing from exampleGroups: ${unlisted.join(", ")}`);
  return out;
}

export function tsTreeProvenance(): {
  gitCommit: string;
  gitDirty: boolean;
  coolpropWasmVersion: string;
  node: string;
} {
  const sh = (c: string) =>
    execSync(c, { cwd: REPO_ROOT, encoding: "utf8" }).trim();
  const pkg = JSON.parse(
    readFileSync(
      join(REPO_ROOT, "node_modules/coolprop-wasm/package.json"),
      "utf8",
    ),
  ) as { version: string };
  return {
    gitCommit: sh("git rev-parse HEAD"),
    // Only src/ matters for "which TS solver produced this".
    gitDirty: sh("git status --porcelain -- src package.json").length > 0,
    coolpropWasmVersion: pkg.version,
    node: process.version,
  };
}
