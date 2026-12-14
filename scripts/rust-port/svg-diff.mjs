// Compare SVG figures structurally (everything but numbers identical) and
// report the largest numeric deviation (pixels / relative).
//   node scripts/rust-port/svg-diff.mjs dirA dirB
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
const [a, b] = process.argv.slice(2);
const re = /-?\d+(?:\.\d+)?(?:e[+-]?\d+)?/g;
let worst = 0, bad = 0, files = 0;
for (const f of readdirSync(a).filter((x) => x.endsWith(".svg"))) {
  files++;
  const ta = readFileSync(join(a, f), "utf8"), tb = readFileSync(join(b, f), "utf8");
  if (ta === tb) continue;
  const sa = ta.replace(re, "#"), sb = tb.replace(re, "#");
  const na = ta.match(re) ?? [], nb = tb.match(re) ?? [];
  if (sa !== sb || na.length !== nb.length) { console.log(`STRUCT ${f}`); bad++; continue; }
  let w = 0;
  for (let i = 0; i < na.length; i++) { if (na[i] === nb[i]) continue; const d = Math.abs(+na[i] - +nb[i]); if (Number.isNaN(d)) { console.log("NaN", na[i], nb[i]); break; } w = Math.max(w, d); }
  worst = Math.max(worst, w);
  if (w > 0.06) { console.log(`${f}: max numeric deviation ${w}`); bad++; }
}
console.log(`${files} figures, ${bad} differing structurally/beyond 0.06 px, worst numeric deviation ${worst}`);
