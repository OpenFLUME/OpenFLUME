// Extracts the multi-line template literals (the prose of the validation
// reports and the hand-written SVG schematics) from scripts/*.ts into
// crates/validation/src/reports/templates/<report>/tN.tmpl with `${expr}`
// replaced by `{{k}}` (identical expressions share a slot).  The listing of
// slot expressions goes to <report>/slots.txt.  The Rust report modules render
// the templates with `reports::render` and supply the slot values.
//
//   node scripts/rust-port/extract-report-templates.mjs scripts/<x>.ts [...]
import ts from "typescript";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";

const OUT = "crates/validation/src/reports/templates";
const MIN_NEWLINES = 3;

for (const file of process.argv.slice(2)) {
  const src = readFileSync(file, "utf8");
  const sf = ts.createSourceFile(file, src, ts.ScriptTarget.Latest, true);
  const name = basename(file, ".ts");
  const dir = join(OUT, name);
  mkdirSync(dir, { recursive: true });
  const listing = [];
  const cuts = [];
  let idx = 0;
  const lineOf = (n) => sf.getLineAndCharacterOfPosition(n.getStart()).line + 1;
  const norm = (s) => s.replace(/\s+/g, " ");
  const visit = (node) => {
    if (ts.isNoSubstitutionTemplateLiteral(node) || ts.isTemplateExpression(node)) {
      const pieces = ts.isNoSubstitutionTemplateLiteral(node)
        ? [node.text]
        : [node.head.text, ...node.templateSpans.map((s) => s.literal.text)];
      const nl = pieces.join("").split("\n").length - 1;
      if (nl >= MIN_NEWLINES) {
        const slots = new Map();
        let body = pieces[0];
        if (ts.isTemplateExpression(node)) {
          node.templateSpans.forEach((span, i) => {
            const e = span.expression.getText(sf);
            const key = norm(e);
            if (!slots.has(key)) slots.set(key, { n: slots.size, e });
            body += `{{${slots.get(key).n}}}` + pieces[i + 1];
          });
        }
        if (/\{\{(?!\d+\}\})/.test(body.replace(/\{\{\d+\}\}/g, "")))
          throw new Error(`${file}: literal braces in template at line ${lineOf(node)}`);
        const id = `t${idx++}`;
        cuts.push([node.getStart(), node.getEnd(), `__TEMPLATE_${id}__`]);
        writeFileSync(join(dir, `${id}.tmpl`), body);
        listing.push(`## ${id}  (TS line ${lineOf(node)}, ${nl} lines)`);
        for (const { n, e } of slots.values()) listing.push(`${n}: ${e}`);
        listing.push("");
        return;
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(sf);
  const CHART_FNS = ["niceStep", "fmtTick", "markerSvg", "lineChart", "groupedBarChart"];
  sf.forEachChild((n) => {
    const name = ts.isFunctionDeclaration(n) ? n.name?.text : ts.isInterfaceDeclaration(n) || ts.isTypeAliasDeclaration(n) ? n.name.text : ts.isVariableStatement(n) ? n.declarationList.declarations[0].name.getText(sf) : "";
    if ((ts.isFunctionDeclaration(n) && CHART_FNS.includes(name)) || (ts.isInterfaceDeclaration(n) && name === "Series") || (ts.isTypeAliasDeclaration(n) && name === "MarkerShape"))
      cuts.push([n.getFullStart(), n.getEnd(), `/* chart renderer item ${name} omitted */`]);
  });
  writeFileSync(join(dir, "slots.txt"), listing.join("\n"));
  let code = src;
  for (const [a, b, r] of cuts.sort((x, y) => y[0] - x[0])) code = code.slice(0, a) + r + code.slice(b);
  writeFileSync(join(dir, "code.ts.txt"), code);
  console.log(`${name}: ${idx} templates`);
}
