/**
 * Generates crates/core/tests/golden/numeric_cases.json: JavaScript's number
 * formatting (String(x)), Math.max/min/round/pow/sign, and every dual.ts
 * operation on special and random operands. Replayed by
 * crates/core/tests/js_semantics.rs.
 *
 * Doubles are stored as 16-digit hex IEEE bit patterns (JSON cannot carry
 * NaN, ±Infinity or -0).
 *
 * Regenerate (only for a deliberate change): npx tsx crates/core/tests/golden/gen_numeric_cases.ts
 */
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import * as D from "../../../../src/core/dual";

const buf = new DataView(new ArrayBuffer(8));
const hex = (x: number): string => {
  buf.setFloat64(0, x);
  return buf.getBigUint64(0).toString(16).padStart(16, "0");
};

let seed = 20240607;
const rnd = (): number => {
  seed = (seed * 1664525 + 1013904223) % 4294967296;
  return seed / 4294967296;
};

const special = [
  0, -0, 1, -1, 2, -2, 0.5, -0.5, 1.5, -1.5, 2.5, -2.5, 3, 10, 0.1, -0.1,
  1e-7, 1e-6, 123456789, 1e20, 1e21, 1.5e21, 1e300, -1e300, 5e-324, 1.7976931348623157e308,
  0.49999999999999994, 4503599627370495.5, 9007199254740993,
  Infinity, -Infinity, NaN, Math.PI, Math.E, 0.30000000000000004, 100, 1e-300,
];
const nums: number[] = [...special];
for (let i = 0; i < 250; i++) {
  // random magnitude over ~40 decades, either sign
  const x = (rnd() < 0.5 ? -1 : 1) * Math.pow(10, rnd() * 40 - 20) * (rnd() + 0.001);
  nums.push(x);
}
for (let i = 0; i < 60; i++) {
  buf.setUint32(0, Math.floor(rnd() * 4294967296));
  buf.setUint32(4, Math.floor(rnd() * 4294967296));
  nums.push(buf.getFloat64(0)); // arbitrary bit patterns (incl. subnormals, NaNs)
}

const strings = nums.map((x) => ({ x: hex(x), s: String(x) }));

// Binary Math helpers on special x special.
const binary: Array<{ op: string; a: string; b: string; r: string }> = [];
const bnums = [
  0, -0, 1, -1, 2, -2, 0.5, -0.5, 1.5, 2.5, 3, 10, 0.49999999999999994, Infinity, -Infinity, NaN,
  1e300, 5e-324, -1e300, 1e-7,
];
for (const a of bnums)
  for (const b of bnums) {
    binary.push({ op: "max", a: hex(a), b: hex(b), r: hex(Math.max(a, b)) });
    binary.push({ op: "min", a: hex(a), b: hex(b), r: hex(Math.min(a, b)) });
    binary.push({ op: "pow", a: hex(a), b: hex(b), r: hex(Math.pow(a, b)) });
  }
const unary: Array<{ op: string; a: string; r: string }> = [];
for (const a of nums.slice(0, 200)) {
  unary.push({ op: "round", a: hex(a), r: hex(Math.round(a)) });
  unary.push({ op: "sign", a: hex(a), r: hex(Math.sign(a)) });
}

// dual.ts operations on (v, d) operands.
type Dl = { v: number; d: number };
const duals: Dl[] = [];
const vs = [0, -0, 1, -1, 2, -2, 0.5, 3, -4.5, 1e-8, -1e-8, 100, 1e10, Infinity, -Infinity, NaN];
for (const v of vs) for (const d of [0, 1, -2.5]) duals.push({ v, d });
for (let i = 0; i < 60; i++)
  duals.push({ v: (rnd() - 0.5) * Math.pow(10, rnd() * 6 - 3), d: (rnd() - 0.5) * 10 });
const dual1 = { neg: D.neg, sqrt: D.sqrt, abs: D.abs, exp: D.exp, log: D.log, log10: D.log10, tanh: D.tanh, sqr: D.sqr };
const dual2 = { add: D.add, sub: D.sub, mul: D.mul, div: D.div, pow: D.pow, min: D.min, max: D.max };
const dualCases: Array<{ op: string; a: [string, string]; b?: [string, string]; r: [string, string] }> = [];
const enc = (x: Dl): [string, string] => [hex(x.v), hex(x.d)];
for (const a of duals)
  for (const [op, f] of Object.entries(dual1))
    dualCases.push({ op, a: enc(a), r: enc((f as (a: Dl) => Dl)(a)) });
for (let i = 0; i < 350; i++) {
  const a = duals[Math.floor(rnd() * duals.length)];
  const b = rnd() < 0.15 ? a : duals[Math.floor(rnd() * duals.length)];
  for (const [op, f] of Object.entries(dual2))
    dualCases.push({ op, a: enc(a), b: enc(b), r: enc((f as (a: Dl, b: Dl) => Dl)(a, b)) });
}
// Plain-number operand promotion.
dualCases.push({ op: "add", a: enc({ v: 2, d: 0 }), b: enc(D.mul(3, D.variable(4))), r: enc(D.add(2, D.mul(3, D.variable(4)))) });

const out = join(dirname(fileURLToPath(import.meta.url)), "numeric_cases.json");
writeFileSync(out, JSON.stringify({ strings, binary, unary, dual: dualCases }) + "\n");
console.log(`strings ${strings.length}, binary ${binary.length}, unary ${unary.length}, dual ${dualCases.length}`);
