#!/usr/bin/env node
// Extract the test cases of a TypeScript test tree as JSON (used by test_coverage_audit.py).
//
//   node tools/ts_test_cases.mjs <ts-root> <path-to-typescript-module> file1 file2 ...
//
// Uses the TypeScript compiler API, so titles, `describe` nesting, `it.each` /
// `test.each` expansions and cases generated in loops (`for (const x of [...]) it(...)`,
// `[...].forEach(x => it(...))`) are read from the AST, not from regexes.
// `mult` is the product of the statically resolvable loop multipliers around a call
// site (null: a loop bound could not be resolved); `count` is the `.each` table length
// (null: not resolvable). The audit reports such files as "approximate".
import fs from "node:fs";
import path from "node:path";
import { createRequire } from "node:module";

const [root, tsModule, ...files] = process.argv.slice(2);
const require = createRequire(import.meta.url);
const ts = require(path.resolve(tsModule));

const SUITE = new Set(["describe", "describeSlow", "suite"]);
const CASE = new Set(["it", "test", "itSlow"]);
// Modifiers that keep a call a case/suite; anything else (`test.beforeEach`,
// `test.setTimeout`, `test.use`, `test.describe.configure`, ...) is a hook or option.
const MODS_OK = new Set(["skip", "only", "todo", "concurrent", "sequential", "fails", "skipIf", "runIf", "each", "fixme", "slow", "fail", "describe", "parallel", "serial"]);

// `it`, `it.skip`, `test.describe`, `it.each(table)`, `it.each\`...\``, `it.skipIf(c)` ...
function baseOf(expr) {
  const mods = [];
  let each = false;
  let eachArg = null;
  let e = expr;
  for (;;) {
    if (ts.isPropertyAccessExpression(e)) {
      mods.unshift(e.name.text);
      e = e.expression;
    } else if (ts.isCallExpression(e)) {
      const callee = e.expression;
      if (ts.isPropertyAccessExpression(callee) && callee.name.text === "each") {
        each = true;
        eachArg = e.arguments[0];
        mods.unshift("each");
        e = callee.expression;
      } else if (ts.isPropertyAccessExpression(callee) && (callee.name.text === "skipIf" || callee.name.text === "runIf")) {
        mods.unshift(callee.name.text);
        e = callee.expression;
      } else return null;
    } else if (ts.isTaggedTemplateExpression(e)) {
      const tag = e.tag;
      if (ts.isPropertyAccessExpression(tag) && tag.name.text === "each") {
        each = true;
        eachArg = e.template;
        mods.unshift("each");
        e = tag.expression;
      } else return null;
    } else if (ts.isIdentifier(e)) {
      return { name: e.text, mods, each, eachArg };
    } else return null;
  }
}

function titleOf(arg, sf) {
  if (!arg) return "";
  if (ts.isStringLiteralLike(arg)) return arg.text;
  if (ts.isTemplateExpression(arg)) return arg.getText(sf).slice(1, -1);
  return `<${arg.getText(sf).slice(0, 60)}>`;
}

const out = {};
for (const rel of files) {
  const abs = path.join(root, rel);
  const text = fs.readFileSync(abs, "utf8");
  const sf = ts.createSourceFile(abs, text, ts.ScriptTarget.Latest, true, rel.endsWith("x") ? ts.ScriptKind.TSX : ts.ScriptKind.TS);

  const consts = new Map();
  const strip = (n) => {
    while (ts.isAsExpression(n) || ts.isParenthesizedExpression(n) || (ts.isSatisfiesExpression && ts.isSatisfiesExpression(n))) n = n.expression;
    return n;
  };
  const arrLen = (init) => {
    if (!init) return null;
    const n = strip(init);
    if (!ts.isArrayLiteralExpression(n)) return null;
    let c = 0;
    for (const el of n.elements) {
      if (ts.isSpreadElement(el)) {
        const l = resolveLen(el.expression);
        if (l == null) return null;
        c += l;
      } else c++;
    }
    return c;
  };
  const resolveLen = (expr) => {
    const n = strip(expr);
    if (ts.isIdentifier(n) && consts.has(n.text)) return consts.get(n.text);
    if (ts.isCallExpression(n) && ts.isPropertyAccessExpression(n.expression) && n.expression.expression.getText(sf) === "Object") {
      const a = n.arguments[0];
      if (a && ts.isIdentifier(a) && consts.has("{}" + a.text)) return consts.get("{}" + a.text);
    }
    if (ts.isNewExpression(n) && n.expression.getText(sf) === "Set") return arrLen(n.arguments?.[0]);
    return arrLen(n);
  };
  ts.forEachChild(sf, (c) => {
    if (!ts.isVariableStatement(c)) return;
    for (const d of c.declarationList.declarations) {
      if (!ts.isIdentifier(d.name) || !d.initializer) continue;
      const l = arrLen(d.initializer);
      if (l != null) consts.set(d.name.text, l);
      const n = strip(d.initializer);
      if (ts.isObjectLiteralExpression(n)) consts.set("{}" + d.name.text, n.properties.length);
    }
  });

  const cases = [];
  const suites = [];
  const lineOf = (n) => sf.getLineAndCharacterOfPosition(n.getStart(sf)).line + 1;
  const times = (m, l) => (m == null || l == null ? null : m * l);

  function walk(node, ctx) {
    let next = ctx;
    if (ts.isForOfStatement(node)) {
      next = { ...ctx, mult: times(ctx.mult, resolveLen(node.expression)), loop: true, loopDesc: "for-of " + node.expression.getText(sf).slice(0, 50) };
    } else if (ts.isForInStatement(node)) {
      next = { ...ctx, mult: null, loop: true, loopDesc: "for-in " + node.expression.getText(sf).slice(0, 50) };
    } else if (ts.isForStatement(node)) {
      let l = null;
      const c = node.condition;
      if (c && ts.isBinaryExpression(c) && ts.isNumericLiteral(c.right) && node.initializer && ts.isVariableDeclarationList(node.initializer)) {
        const init = node.initializer.declarations[0]?.initializer;
        if (init && ts.isNumericLiteral(init)) {
          const hi = Number(c.right.text) + (c.operatorToken.kind === ts.SyntaxKind.LessThanEqualsToken ? 1 : 0);
          l = Math.max(0, hi - Number(init.text));
        }
      }
      next = { ...ctx, mult: times(ctx.mult, l), loop: true, loopDesc: "for(;;)" };
    } else if (ts.isCallExpression(node) && ts.isPropertyAccessExpression(node.expression) && ["forEach", "map"].includes(node.expression.name.text)) {
      next = { ...ctx, mult: times(ctx.mult, resolveLen(node.expression.expression)), loop: true, loopDesc: node.expression.expression.getText(sf).slice(0, 50) + "." + node.expression.name.text };
    }

    if (ts.isCallExpression(node)) {
      const b = baseOf(node.expression);
      if (b && b.mods.every((m) => MODS_OK.has(m)) && (SUITE.has(b.name) || CASE.has(b.name) || (b.name === "test" && b.mods[0] === "describe"))) {
        const mods = b.mods.filter((m) => m !== "each");
        const isDescribe = SUITE.has(b.name) || (b.name === "test" && mods[0] === "describe");
        const args = node.arguments;
        const title = titleOf(args[0], sf);
        const skipped = mods.includes("skip") || mods.includes("todo") || mods.includes("skipIf") || b.name === "describeSlow";
        let count = 1;
        if (b.each) {
          const a = b.eachArg;
          count = a && !ts.isTemplateLiteral(a) ? resolveLen(a) : null;
        }
        const entry = {
          title,
          line: lineOf(node),
          path: ctx.path.slice(),
          kind: isDescribe ? "describe" : "case",
          name: b.name,
          mods,
          skipped: skipped || !!ctx.skipped,
          slow: b.name === "describeSlow" || ctx.slow,
          each: b.each,
          loop: !!ctx.loop,
          loopDesc: ctx.loopDesc ?? null,
          mult: ctx.mult,
          count,
          body: isDescribe ? "" : (args.filter((a) => ts.isFunctionLike(a)).map((a) => a.getText(sf)).join("\n")).slice(0, 8000),
        };
        if (isDescribe) {
          suites.push(entry);
          const inner = { ...next, path: ctx.path.concat(title), slow: next.slow || b.name === "describeSlow", skipped: next.skipped || skipped };
          for (const a of args) if (ts.isFunctionLike(a)) ts.forEachChild(a, (c) => walk(c, inner));
        } else {
          cases.push(entry);
        }
        return;
      }
    }
    ts.forEachChild(node, (c) => walk(c, next));
  }
  walk(sf, { path: [], mult: 1, loop: false, slow: false, skipped: false });
  out[rel] = { cases, suites };
}
process.stdout.write(JSON.stringify(out));
