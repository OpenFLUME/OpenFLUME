#!/usr/bin/env node
/**
 * Reference cases at a pressure bit-equal to CoolProp's p_critical() for
 * every pure fluid with a superancillary (the numerical critical point), from
 * coolprop-wasm.  Output: crates/heos/tests/reference/critical_edge.json.gz
 *
 * Per fluid: PT at (pc, f·Tc) for f ∈ {0.95, 0.999, 1, 1.001, 1.05, 1.5, 3}
 * (f·Tc < Tmax); from every successful PT state, HmassP / PSmass / PUmass at
 * exactly pc (round trips) and PQ at pc for Q ∈ {0, 0.5, 1}.  Recorded
 * columns: T, P, Dmass, Hmass, Smass, phase, or "E:<message>".
 *
 * Usage: node scripts/rust-port/heos-critical-edge.mjs [fluid ...]
 * Each fluid runs in a child process with a fresh WASM instance per state
 * (coolprop-wasm leaks thrown exceptions).
 */
import { execFile } from "node:child_process";
import { writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";

const SCRIPT_PATH = fileURLToPath(import.meta.url);
const OUT = path.resolve(path.dirname(SCRIPT_PATH), "../../crates/heos/tests/reference/critical_edge.json.gz");

async function child(name) {
  const mod = await import("coolprop-wasm");
  let inst = await mod.default();
  let uses = 0;
  const msgOf = (e) => String(e instanceof Error ? e.message : (e?.message ?? e)).replace(/ \(Operation:.*$/s, "");
  const withState = async (fn) => {
    if (++uses % 20 === 0) inst = await mod.default();
    const st = inst.factory("HEOS", name);
    try {
      return fn(st, inst);
    } finally {
      st.delete();
    }
  };
  const num = (v) => (Number.isFinite(v) ? v : String(v));
  const run = (pair, v1, v2) =>
    withState((s, cp) => {
      try {
        s.update(cp.input_pairs[`${pair}_INPUTS`], v1, v2);
      } catch (e) {
        return [pair, v1, v2, `E:${msgOf(e)}`];
      }
      const cell = (f) => {
        try {
          return num(f());
        } catch (e) {
          return `E:${msgOf(e)}`;
        }
      };
      return [pair, v1, v2, cell(() => s.T()), cell(() => s.p()), cell(() => s.rhomass()), cell(() => s.hmass()),
        cell(() => s.smass()), cell(() => s.umass()), cell(() => s.phase().value)];
    });
  const [pc, Tc, Tmax] = await withState((s, cp) => [s.p_critical(), s.T_critical(), s.trivial_keyed_output(cp.parameters.iT_max)]);
  const rows = [];
  for (const f of [0.95, 0.999, 1, 1.001, 1.05, 1.5, 3]) {
    const T = f * Tc;
    if (T >= Tmax) continue;
    const r = await run("PT", pc, T);
    rows.push(r);
    if (typeof r[3] !== "number") continue;
    const [h, s, u] = [r[6], r[7], r[8]];
    if (typeof h === "number") rows.push(await run("HmassP", h, pc));
    if (typeof s === "number") rows.push(await run("PSmass", pc, s));
    if (typeof u === "number") rows.push(await run("PUmass", pc, u));
  }
  for (const Q of [0, 0.5, 1]) rows.push(await run("PQ", pc, Q));
  process.stdout.write(JSON.stringify({ p_critical: pc, T_critical: Tc, rows }));
}

function runChild(name) {
  return new Promise((resolve) => {
    execFile(process.execPath, [SCRIPT_PATH, "--child", name], { timeout: 300_000, maxBuffer: 1 << 26 }, (err, stdout) =>
      resolve(err ? { name, error: err.message.split("\n")[0] } : { name, json: stdout }),
    );
  });
}

async function parent(names) {
  const mod = await import("coolprop-wasm");
  const cp = await mod.default();
  const all = cp.get_global_param_string("fluids_list").split(",").sort();
  const pure = all.filter((n) => cp.get_fluid_param_string(n, "pure") === "true");
  const todo = names.length ? names : pure;
  const out = { cols: ["pair", "v1", "v2", "T", "P", "Dmass", "Hmass", "Smass", "Umass", "phase"], fluids: {} };
  let next = 0;
  const failures = [];
  const worker = async () => {
    while (next < todo.length) {
      const name = todo[next++];
      const r = await runChild(name);
      if (r.error) {
        failures.push(name);
        console.error(`FAILED ${name}: ${r.error}`);
      } else {
        out.fluids[name] = JSON.parse(r.json);
        console.log(`${name}: ${out.fluids[name].rows.length} rows`);
      }
    }
  };
  await Promise.all(Array.from({ length: 8 }, worker));
  out.coolprop = `${cp.get_global_param_string("version")} ${cp.get_global_param_string("gitrevision")}`;
  const sorted = Object.fromEntries(Object.keys(out.fluids).sort().map((k) => [k, out.fluids[k]]));
  out.fluids = sorted;
  writeFileSync(OUT, gzipSync(Buffer.from(JSON.stringify(out)), { level: 9 }));
  if (failures.length) console.error(`failures: ${failures.join(", ")}`);
}

if (process.argv[2] === "--child") {
  await child(process.argv[3]);
} else {
  await parent(process.argv.slice(2));
}
