import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { defineConfig } from "vitest/config";

// Runs the golden generators of crates/validation/tests/golden (they are
// vitest files only so they can `vi.mock` the solver to capture the networks
// the TypeScript cases build):
//   npx vitest run --config crates/validation/tests/golden/vitest.config.ts
export default defineConfig({
  root: join(dirname(fileURLToPath(import.meta.url)), "..", "..", "..", ".."),
  test: {
    include: ["crates/validation/tests/golden/gen_*.test.ts"],
    testTimeout: 900_000,
    hookTimeout: 900_000,
  },
});
