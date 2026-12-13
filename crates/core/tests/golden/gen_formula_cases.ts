/**
 * Generates crates/core/tests/golden/formula_cases.json: tokenizeFormula,
 * segmentFormula and rewriteExpressionIds results of the TypeScript
 * implementation on a deterministic fuzz corpus of formula-like (ASCII)
 * strings. Replayed by crates/core/tests/formula_tokens.rs.
 *
 * Regenerate (only for a deliberate change): npx tsx crates/core/tests/golden/gen_formula_cases.ts
 */
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { segmentFormula, tokenizeFormula } from "../../../../src/core/usercode/formulaTokens";
import { rewriteExpressionIds } from "../../../../src/core/usercode/rewriteIds";

let seed = 424242;
const rnd = (): number => {
  seed = (seed * 1664525 + 1013904223) % 4294967296;
  return seed / 4294967296;
};
const pick = <T>(a: readonly T[]): T => a[Math.floor(rnd() * a.length)];

const frags = [
  "pipe", "heatedPipe", "bend", "branch", "node", "conductor", "solid", "reg", "piper", "x1",
  "('a')", "(\"b c\")", "('it\\'s')", "('a\\\\b')", "('n1')", "(", ")", "('", "(\"", "'", "\"",
  "\\", ".diameter", ".length", ".correlation.flowArea", ".", ".5", " ", "  ", "\t", "\n", "\r",
  "+", "-", "*", "/", "%", "^", "&&", "||", "==", "!=", "<=", ">=", "<", ">", "!", "?", ":", "=",
  ",", "1", "2.5", "1e-3", "1e", "1e+", "0.", "#", "@", "~", "'str'", "\"s\"", "'a\\'",
];

const map = new Map([["a", "A"], ["b c", "b'c"], ["it's", "it\"s"], ["a\\b", "z"], ["n1", "n2"], ["seg1", "x"]]);

interface Tok { kind: string; start: number; end: number; value: string }
const cases: Array<{ src: string; tokens: Tok[]; segments: unknown[]; rewritten: string }> = [];
const accessors = frags.slice(0, 9);
const args = ["('a')", "(\"b c\")", "('it\\'s')", "('a\\\\b')", "('n1')", "( 'a' )", "('seg1')", "('a'", "()", "(1)"];
const props = [".diameter", ".length", ".correlation.flowArea", " . x", ".", ""];
for (let i = 0; i < 350; i++) {
  const n = 1 + Math.floor(rnd() * 10);
  let src = "";
  for (let j = 0; j < n; j++)
    src += rnd() < 0.4 ? pick(accessors) + pick(args) + pick(props) : pick(frags);
  cases.push({
    src,
    tokens: tokenizeFormula(src),
    segments: segmentFormula(src),
    rewritten: rewriteExpressionIds(src, map),
  });
}
const out = join(dirname(fileURLToPath(import.meta.url)), "formula_cases.json");
writeFileSync(out, JSON.stringify({ map: [...map], cases }) + "\n");
console.log(`wrote ${cases.length} cases`);
