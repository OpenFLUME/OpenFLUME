/**
 * Generates crates/core/tests/golden/expression_cases.json: the TypeScript
 * expression language's behaviour (parse errors with positions, evaluation
 * values, evaluation error messages) on a fixed hand-written list plus a
 * deterministic fuzz corpus. The Rust test `matches_typescript_golden` in
 * crates/core/tests/usercode_expression.rs replays every case.
 *
 * Regenerate (only for a deliberate change of the language):
 *   npx tsx crates/core/tests/golden/gen_expression_cases.ts
 */
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import {
  compileExpression,
  ExpressionError,
  type ExprScope,
} from "../../../../src/core/usercode/expression";

// The Rust test rebuilds this scope by hand: keep the two in sync.
// (JS function objects expose own props like `f.name`; Rust callables do not,
// so no case reads them.)
const SCOPE: ExprScope = {
  x: 2.5,
  y: -1,
  z: 0,
  s: "str",
  e: "",
  yes: true,
  o: { a: 1, b: 2, n: { c: 3 } },
  f: (a: unknown, b: unknown) =>
    typeof a === "number" && typeof b === "number" ? a * 10 + b : 0,
  big: 1e21,
  tiny: 1.5e-7,
};

const hand = [
  "1 + 2 * 3", "(1 + 2) * 3", "10 % 3", "-7 % 3", "5 % 0", "2 ^ 3 ^ 2",
  "-2 ^ 2", "2 ^ -2", "1.5e-3 * 1000", ".5 + 5.", "1e3", "1E-3", "0x10",
  "1 < 2", "2 <= 2", "3 > 4", "3 >= 3", "3 == 3", "3 != 'a'", "'a' == 'a'",
  "1 && 0", "1 || 0", "!5", "!'x'", "!e", "yes && x", "yes || missing",
  "x > 0 ? 'pos' : 'neg'", "x > 0 ? 1 : 2 ? 3 : 4", "z ? 1 : z ? 2 : 3",
  "min(3, 1, 2)", "max(3, 1, 2)", "min()", "max()", "max(1, 0/0)", "min(0/0, 1)",
  "abs(-4)", "abs()", "abs('a')", "sqrt(16)", "sqrt(-1)", "exp(0)", "exp(1000)",
  "log(0)", "log(-1)", "sin(0)", "cos(0)", "tanh(0)", "tanh(100)",
  "clamp(5, 0, 3)", "clamp(-5, 0, 3)", "clamp(5, 3, 0)", "clamp(1)",
  "smoothstep(0, 1, 0.5)", "smoothstep(0, 1, 2)", "smoothstep(1, 1, 0)",
  "smoothstep(1, 1, 5)", "smoothstep(0, 1, 0.25)", "pi", "pi(1)", "pi * 2",
  "x", "x * y", "x / z", "-x / z", "z / z", "x ^ 0.5", "y ^ 0.5", "z ^ -1",
  "1 ^ (1/0)", "(0-1) ^ (1/0)", "2 ^ 1024", "big", "big * 10", "tiny", "tiny / 10",
  "1e21", "1e-7", "123456789012345680000", "0.1 + 0.2", "1/3", "100/3",
  "s", "s == 'str'", "s + 1", "1 + s", "-s", "+s", "+x", "-y", "--x", "!!x",
  "o.a + o.b", "o.n.c", "o.missing", "o.constructor", "o.__proto__", "o.prototype",
  "o.toString", "x.a", "s.length", "f(1, 2)", "f(1)", "f()", "f.call",
  "o()", "o.a()", "5(1)", "nope", "nope + 1", "0 && nope", "1 || nope", "1 && nope",
  "e.length", "1 +", "1 2", "'unterminated", "\"x", "(1", "1)", "a.", "a.5", "a.(",
  "1 # 2", "= 1", "x = 1", "x & y", "x | y", "?", "x ?", "x ? 1", "x ? 1 :",
  "()", ",", "f(1,)", "f(,1)", "min(1,2", "1e", "1e+", "2e5x", "1..2", "..5",
  "'a\\'b' == \"a'b\"", "'a\\nb'", "'tab\\there'", "'\\q'", "'caf\u00e9' + 1",
  "'caf\u00e9' # 1", "x ? 'caf\u00e9' : ", "  1  +  2  ", "\t1\n+\r\n2", "$a", "_b",
  "x ? y : z == 0", "x == y == z", "1 < 2 < 3", "3 > 2 > 1", "2 * 3 % 4", "2 + 3 - 4 + 5",
  "-x ^ 2", "(-x) ^ 2", "!x == 0", "!(x == 0)", "x > 1 && y < 0 || z",
  "x > 1 || y > 0 && z", "min(x, y) + max(x, y)", "f(min(1, 2), max(3, 4))",
  "f(1, 2) + f(3, 4)", "clamp(x, y, 3) * smoothstep(0, 5, x)",
  "'a' < 'b'", "yes + 1", "yes == 1", "yes == yes", "e == e", "z == -0", "1/-0",
  "1/(-1*0)", "0 * -1", "-0", "-(0)", "9007199254740993", "0.000001", "0.0000001",
  "1e21 + 1", "1e300 * 1e10", "-1e300 * 1e10", "5e-324", "5e-324 / 2",
];

// Deterministic fuzz corpus.
let seed = 987654321;
const rnd = (): number => {
  seed = (seed * 1664525 + 1013904223) % 4294967296;
  return seed / 4294967296;
};
const pick = <T>(a: readonly T[]): T => a[Math.floor(rnd() * a.length)];
const atoms = [
  "x", "y", "z", "1", "2", "0.5", "3.25", "1e-3", "100", "pi", "s", "yes", "'a'",
  "o.a", "o.n.c", "big", "tiny",
];
const bin = ["+", "-", "*", "/", "%", "^", "<", "<=", ">", ">=", "==", "!=", "&&", "||"];
const fns1 = ["abs", "sqrt", "exp", "log", "sin", "cos", "tanh"];
function gen(depth: number): string {
  if (depth <= 0 || rnd() < 0.2) return pick(atoms);
  const r = rnd();
  if (r < 0.45) return `${gen(depth - 1)} ${pick(bin)} ${gen(depth - 1)}`;
  if (r < 0.55) return `(${gen(depth - 1)})`;
  if (r < 0.62) return `${pick(["-", "+", "!"])}${gen(depth - 1)}`;
  if (r < 0.72) return `${gen(depth - 1)} ? ${gen(depth - 1)} : ${gen(depth - 1)}`;
  if (r < 0.82) return `${pick(fns1)}(${gen(depth - 1)})`;
  if (r < 0.9)
    return `${pick(["min", "max"])}(${gen(depth - 1)}, ${gen(depth - 1)}, ${gen(depth - 1)})`;
  if (r < 0.95) return `clamp(${gen(depth - 1)}, ${gen(depth - 1)}, ${gen(depth - 1)})`;
  return `smoothstep(${gen(depth - 1)}, ${gen(depth - 1)}, ${gen(depth - 1)})`;
}
const fuzz: string[] = [];
for (let i = 0; i < 600; i++) fuzz.push(gen(1 + Math.floor(rnd() * 4)));
// Garbage corpus for the parser's error paths.
const junk = ["(", ")", "+", "*", "?", ":", ".", ",", "x", "1", "'a'", "&&", "!", "-", "f(", "=", "#"];
for (let i = 0; i < 300; i++) {
  const n = 1 + Math.floor(rnd() * 6);
  fuzz.push(Array.from({ length: n }, () => pick(junk)).join(rnd() < 0.5 ? " " : ""));
}

interface Case {
  src: string;
  /** "number" | "string" | "boolean" | "error" */
  kind: string;
  value?: string | boolean;
  phase?: string;
  message?: string;
  pos?: number | null;
}

function run(src: string): Case {
  let ce;
  try {
    ce = compileExpression(src);
  } catch (e) {
    if (e instanceof ExpressionError)
      return { src, kind: "error", phase: e.phase, message: e.message, pos: e.pos ?? null };
    throw e;
  }
  try {
    const v = ce.evaluate(SCOPE);
    if (typeof v === "number") return { src, kind: "number", value: String(v) };
    if (typeof v === "string") return { src, kind: "string", value: v };
    return { src, kind: "boolean", value: v };
  } catch (e) {
    if (e instanceof ExpressionError)
      return { src, kind: "error", phase: e.phase, message: e.message, pos: e.pos ?? null };
    throw e;
  }
}

const cases = [...hand, ...fuzz].map(run);
const out = join(dirname(fileURLToPath(import.meta.url)), "expression_cases.json");
writeFileSync(out, JSON.stringify(cases, null, 1) + "\n");
console.log(`wrote ${cases.length} cases to ${out}`);
