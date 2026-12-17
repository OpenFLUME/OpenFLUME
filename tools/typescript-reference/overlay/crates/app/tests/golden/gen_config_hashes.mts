// Regenerates config_hashes.json from the TypeScript app.  Run from the repo
// root (node_modules present):
//   cp crates/app/tests/golden/gen_config_hashes.mts scripts/_gen.mts && npx tsx scripts/_gen.mts; rm scripts/_gen.mts
import fs from "node:fs";
import { parseModelFile } from "../src/ui/utils";
import {
  configHash,
  configSha256,
  settingsSummary,
} from "../src/ui/provenance";

const dir = "examples";
const out: Record<string, unknown> = {};
for (const f of fs
  .readdirSync(dir)
  .filter((f) => f.endsWith(".fn"))
  .sort()) {
  const cfg = parseModelFile(fs.readFileSync(`${dir}/${f}`, "utf8"));
  out[f] = {
    hash: configHash(cfg),
    sha256: await configSha256(cfg),
    summary: settingsSummary(cfg),
  };
}
fs.writeFileSync(
  "crates/app/tests/golden/config_hashes.json",
  JSON.stringify(out, null, 2) + "\n",
);
