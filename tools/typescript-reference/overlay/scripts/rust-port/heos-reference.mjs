#!/usr/bin/env node
/**
 * Generates the CoolProp reference tables that the `openflume-heos` test
 * suite compares against (crates/heos/tests/reference/<fluid>.json.gz).
 *
 * Usage:
 *   node scripts/rust-port/heos-reference.mjs            (all catalogue fluids)
 *   node scripts/rust-port/heos-reference.mjs Nitrogen Water
 *
 * Every fluid is evaluated in a fresh child process (a WASM abort in one
 * fluid must not poison the next; see scripts/build-fluid-catalogue.ts) and
 * every state update uses a fresh AbstractState, so each row is independent
 * of evaluation history.  Output is deterministic: fixed state grids, numbers
 * printed with shortest round-trip formatting, gzip without timestamps.
 *
 * Cell encoding: a finite number, or a string —
 *   "NaN" / "Infinity" / "-Infinity"  non-finite value returned by CoolProp,
 *   "E:<message>"                      CoolProp threw (expected error).
 * A row whose update threw is [pair, v1, v2, "E:<message>"].
 */
import { execFile } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync, writeSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";

const SCRIPT_PATH = fileURLToPath(import.meta.url);
const OUT_DIR = path.resolve(
  path.dirname(SCRIPT_PATH),
  "../../crates/heos/tests/reference",
);

// ---------------------------------------------------------------------------
// Child: evaluate one fluid.
// ---------------------------------------------------------------------------
async function child(name) {
  const mod = await import("coolprop-wasm");
  const cp = await mod.default();

  const msgOf = (e) =>
    String(e instanceof Error ? e.message : (e?.message ?? e)).replace(
      / \(Operation:.*$/s,
      "",
    );
  // Operations that abort the WASM module (not catchable) are discovered by
  // the parent from the last "@@OP" marker and passed back as a skip list.
  const SKIP = new Set(JSON.parse(process.env.HEOS_REF_SKIP ?? "[]"));
  const ABORT = "E:coolprop-wasm aborted (not reproducible in-process)";
  let opCounter = 0;
  const op = () => {
    const key = String(opCounter++);
    writeSync(2, `@@OP ${key}\n`);
    return SKIP.has(key);
  };
  // An abort surfaces as a catchable WebAssembly.RuntimeError but leaves the
  // module unusable: exit so the parent retries with this op skipped.
  const fatal = (e) => {
    if (e instanceof WebAssembly.RuntimeError || /Aborted\(/.test(String(e?.message ?? e))) {
      process.exit(3);
    }
  };
  const cell = (f) => {
    if (op()) return ABORT;
    try {
      const v = f();
      if (v === NO_MODEL) return v;
      if (typeof v !== "number") return `E:non-number ${String(v)}`;
      return Number.isFinite(v) ? v : String(v);
    } catch (e) {
      fatal(e);
      return `E:${msgOf(e)}`;
    }
  };
  // A fresh WASM instance per state: coolprop-wasm leaks every thrown C++
  // exception and its heap eventually corrupts after a few hundred of them.
  let P = cp.parameters;
  let IP = cp.input_pairs;
  let inst = cp;
  let uses = 0;
  const withState = async (fn) => {
    if (++uses % 25 === 0) inst = await mod.default();
    P = inst.parameters;
    IP = inst.input_pairs;
    const st = inst.factory("HEOS", name);
    try {
      return fn(st);
    } finally {
      st.delete();
    }
  };

  // coolprop-wasm aborts (unrecoverably) when a missing transport model is
  // queried, so consult the generated catalogue flags first.
  const catSrc = readFileSync(
    path.resolve(path.dirname(SCRIPT_PATH), "../../src/core/fluids/generated/fluidCatalogue.ts"),
    "utf8",
  );
  const entry = catSrc.split("name: ").find((e) => e.startsWith(`"${name}"`)) ?? "";
  const hasVisc = /viscosity: "yes"/.test(entry);
  const hasCond = /conductivity: "yes"/.test(entry);
  const NO_MODEL = "E:transport model not available (not queried)";

  const out = { fluid: name };
  out.info = {
    CAS: cp.get_fluid_param_string(name, "CAS"),
    aliases: cp.get_fluid_param_string(name, "aliases"),
    pure: cp.get_fluid_param_string(name, "pure"),
  };

  // Trivial parameters (what realFluid.ts reads through PropsSI keyed outputs).
  const trivialKeys = {
    T_critical: (s) => s.T_critical(),
    p_critical: (s) => s.p_critical(),
    rhomolar_critical: (s) => s.rhomolar_critical(),
    rhomass_critical: (s) => s.rhomass_critical(),
    T_reducing: (s) => s.T_reducing(),
    rhomolar_reducing: (s) => s.rhomolar_reducing(),
    Tmin: (s) => s.trivial_keyed_output(P.iT_min),
    Tmax: (s) => s.trivial_keyed_output(P.iT_max),
    pmax: (s) => s.trivial_keyed_output(P.iP_max),
    Ttriple: (s) => s.trivial_keyed_output(P.iT_triple),
    ptriple: (s) => s.trivial_keyed_output(P.iP_triple),
    molar_mass: (s) => s.molar_mass(),
    gas_constant: (s) => s.gas_constant(),
    acentric: (s) => s.acentric_factor(),
  };
  out.trivial = {};
  for (const [k, f] of Object.entries(trivialKeys)) {
    out.trivial[k] = await withState((s) => cell(() => f(s)));
  }
  const num = (v, fallback) => (typeof v === "number" ? v : fallback);
  const Tc = num(out.trivial.T_critical, NaN);
  const pc = num(out.trivial.p_critical, NaN);
  const Tmin = num(out.trivial.Tmin, NaN);
  const Tmax = num(out.trivial.Tmax, NaN);
  const pmax = num(out.trivial.pmax, NaN);
  const ptriple = num(out.trivial.ptriple, NaN);

  // ---- Output column sets ----
  const STATE_COLS = [
    ["T", (s) => s.T()],
    ["P", (s) => s.p()],
    ["Dmass", (s) => s.rhomass()],
    ["Hmass", (s) => s.hmass()],
    ["Smass", (s) => s.smass()],
    ["Umass", (s) => s.umass()],
    ["Q", (s) => s.Q()],
    ["phase", (s) => s.phase().value],
  ];
  const PROP_COLS = [
    ["Cpmass", (s) => s.cpmass()],
    ["Cvmass", (s) => s.cvmass()],
    ["speed_sound", (s) => s.speed_sound()],
    ["viscosity", (s) => (hasVisc ? s.viscosity() : NO_MODEL)],
    ["conductivity", (s) => (hasCond ? s.conductivity() : NO_MODEL)],
  ];
  const PH_DERIV_COLS = [
    ["dDmass_dP_Hmass", (s) => s.first_partial_deriv(P.iDmass, P.iP, P.iHmass)],
    ["dDmass_dHmass_P", (s) => s.first_partial_deriv(P.iDmass, P.iHmass, P.iP)],
    ["dT_dP_Hmass", (s) => s.first_partial_deriv(P.iT, P.iP, P.iHmass)],
    ["dT_dHmass_P", (s) => s.first_partial_deriv(P.iT, P.iHmass, P.iP)],
    ["dCpmass_dP_Hmass", (s) => s.first_partial_deriv(P.iCpmass, P.iP, P.iHmass)],
    ["dCpmass_dHmass_P", (s) => s.first_partial_deriv(P.iCpmass, P.iHmass, P.iP)],
  ];
  const SAT_COLS = [
    ["dT_dP_sat", (s) => s.first_saturation_deriv(P.iT, P.iP)],
    ["dP_dT_sat", (s) => s.first_saturation_deriv(P.iP, P.iT)],
    ["dHmass_dP_sat", (s) => s.first_saturation_deriv(P.iHmass, P.iP)],
    ["dDmass_dP_sat", (s) => s.first_saturation_deriv(P.iDmass, P.iP)],
    ["dSmass_dP_sat", (s) => s.first_saturation_deriv(P.iSmass, P.iP)],
    ["surface_tension", (s) => s.surface_tension()],
  ];
  const HELM_COLS = [
    ["tau", (s) => s.tau()],
    ["delta", (s) => s.delta()],
    ["alpha0", (s) => s.alpha0()],
    ["dalpha0_dTau", (s) => s.dalpha0_dTau()],
    ["dalpha0_dDelta", (s) => s.dalpha0_dDelta()],
    ["d2alpha0_dTau2", (s) => s.d2alpha0_dTau2()],
    ["d3alpha0_dTau3", (s) => s.d3alpha0_dTau3()],
    ["alphar", (s) => s.alphar()],
    ["dalphar_dDelta", (s) => s.dalphar_dDelta()],
    ["dalphar_dTau", (s) => s.dalphar_dTau()],
    ["d2alphar_dDelta2", (s) => s.d2alphar_dDelta2()],
    ["d2alphar_dDelta_dTau", (s) => s.d2alphar_dDelta_dTau()],
    ["d2alphar_dTau2", (s) => s.d2alphar_dTau2()],
    ["d3alphar_dDelta3", (s) => s.d3alphar_dDelta3()],
    ["d3alphar_dDelta2_dTau", (s) => s.d3alphar_dDelta2_dTau()],
    ["d3alphar_dDelta_dTau2", (s) => s.d3alphar_dDelta_dTau2()],
    ["d3alphar_dTau3", (s) => s.d3alphar_dTau3()],
    ["d4alphar_dDelta4", (s) => s.d4alphar_dDelta4()],
    ["d4alphar_dTau4", (s) => s.d4alphar_dTau4()],
  ];

  const tables = {};
  const table = (key, cols) => {
    tables[key] = { cols: ["pair", "v1", "v2", ...cols.map((c) => c[0])], rows: [] };
    return async (pair, v1, v2) => {
      const row = await withState((s) => {
        if (op()) return [pair, v1, v2, ABORT];
        try {
          s.update(IP[`${pair}_INPUTS`], v1, v2);
        } catch (e) {
          fatal(e);
          return [pair, v1, v2, `E:${msgOf(e)}`];
        }
        return [pair, v1, v2, ...cols.map(([, f]) => cell(() => f(s)))];
      });
      tables[key].rows.push(row);
      return row;
    };
  };
  const colIndex = (key, col) => tables[key].cols.indexOf(col);

  const linspace = (a, b, n) =>
    Array.from({ length: n }, (_, i) => a + ((b - a) * i) / (n - 1));

  // ---- Saturation (QT and PQ) ----
  const sat = table("saturation", [...STATE_COLS, ...PROP_COLS, ...SAT_COLS]);
  const satFracs = [0.0005, 0.05, 0.2, 0.4, 0.6, 0.8, 0.9, 0.97, 0.995, 0.9999];
  const satT = Number.isFinite(Tc) ? satFracs.map((f) => Tmin + f * (Tc - Tmin)) : [];
  const psats = [];
  for (const T of satT) {
    for (const Q of [0, 1, 0.4]) {
      const r = await sat("QT", Q, T);
      if (Q === 0 && typeof r[3 + 1] === "number") psats.push(r[3 + 1]);
    }
  }
  if (Number.isFinite(pc)) psats.push(0.999 * pc);
  for (const p of psats) {
    for (const Q of [0, 1, 0.4]) await sat("PQ", p, Q);
  }

  // ---- Single-phase (T, P) grid ----
  const pt = table("pt", [...STATE_COLS, ...PROP_COLS, ...PH_DERIV_COLS]);
  const Tgrid = [];
  if (Number.isFinite(Tc)) {
    for (const f of [0.02, 0.35, 0.7, 0.93]) Tgrid.push(Tmin + f * (Tc - Tmin));
    for (const f of [1.02, 1.3, 2.0]) if (f * Tc < Tmax) Tgrid.push(f * Tc);
  }
  if (Number.isFinite(Tmax)) Tgrid.push(0.97 * Tmax);
  const pGrid = [];
  if (Number.isFinite(pc)) {
    if (Number.isFinite(ptriple) && ptriple > 0) pGrid.push(3 * ptriple);
    pGrid.push(0.02 * pc, 0.3 * pc, 0.8 * pc, 1.05 * pc, 3 * pc);
    if (Number.isFinite(pmax)) pGrid.push(0.8 * Math.min(pmax, 30 * pc));
  }
  const ptStates = [];
  for (const T of Tgrid) {
    for (const p of pGrid) {
      const r = await pt("PT", p, T);
      if (typeof r[3] === "number") ptStates.push(r);
    }
  }
  // Near-saturation single-phase points (liquid and vapor sides).
  for (const i of [1, 4, 7]) {
    const T = satT[i];
    if (T === undefined) continue;
    const ps = await withState((s) => {
      if (op()) return NaN;
      try {
        s.update(IP.QT_INPUTS, 0, T);
        return s.p();
      } catch (e) {
        fatal(e);
        return NaN;
      }
    });
    if (!Number.isFinite(ps)) continue;
    for (const f of [0.9, 1.1]) {
      const r = await pt("PT", ps * f, T);
      if (typeof r[3] === "number") ptStates.push(r);
    }
  }

  // ---- Round-trip flashes from every PT state ----
  const flash = table("flash", [...STATE_COLS, ...PROP_COLS.slice(0, 1), ...PROP_COLS.slice(3), ...PH_DERIV_COLS]);
  const ci = (col) => colIndex("pt", col);
  const twoPhase = tables.saturation.rows.filter(
    (r) => r[1] === 0.4 && typeof r[3] === "number",
  );
  const sci = (col) => colIndex("saturation", col);
  const sources = [
    ...ptStates.map((r) => ({
      T: r[ci("T")], p: r[ci("P")], D: r[ci("Dmass")], h: r[ci("Hmass")],
      s: r[ci("Smass")], u: r[ci("Umass")],
    })),
    ...twoPhase.map((r) => ({
      T: r[sci("T")], p: r[sci("P")], D: r[sci("Dmass")], h: r[sci("Hmass")],
      s: r[sci("Smass")], u: r[sci("Umass")],
    })),
  ];
  for (const st of sources) {
    if (typeof st.h === "number") await flash("HmassP", st.h, st.p);
    if (typeof st.s === "number") await flash("PSmass", st.p, st.s);
    if (typeof st.u === "number") await flash("PUmass", st.p, st.u);
    if (typeof st.D === "number") await flash("DmassT", st.D, st.T);
    if (typeof st.D === "number" && typeof st.u === "number") await flash("DmassUmass", st.D, st.u);
  }

  // ---- Isobaric HmassP sweeps across the dome (what statePH does) ----
  if (Number.isFinite(pc)) {
    for (const fp of [0.05, 0.4, 0.9, 1.3]) {
      const p = fp * pc;
      let hL = NaN;
      let hV = NaN;
      const hAt = (pair, v1, v2) =>
        withState((s) => {
          if (op()) return NaN;
          try {
            s.update(IP[`${pair}_INPUTS`], v1, v2);
            return s.hmass();
          } catch (e) {
            fatal(e);
            return NaN;
          }
        });
      if (fp < 1) {
        hL = await hAt("PQ", p, 0);
        hV = await hAt("PQ", p, 1);
      } else {
        hL = await hAt("PT", p, 0.7 * Tc);
        hV = await hAt("PT", p, 1.6 * Tc);
      }
      if (!Number.isFinite(hL) || !Number.isFinite(hV)) continue;
      const dh = hV - hL;
      for (const h of linspace(hL - 0.3 * dh, hV + 0.5 * dh, 13)) await flash("HmassP", h, p);
    }
  }

  // ---- Helmholtz-energy derivatives at (rho, T) points ----
  const helm = table("helmholtz", HELM_COLS);
  for (const r of ptStates.filter((_, i) => i % 3 === 0)) {
    await helm("DmassT", r[ci("Dmass")], r[ci("T")]);
  }

  // ---- Melting line ----
  out.melting = await withState((s) => {
    const iT = P.iT.value;
    const iP = P.iP.value;
    const lim = {
      pmin: cell(() => s.melting_line(P.iP_min.value, iT, 0)),
      pmax: cell(() => s.melting_line(P.iP_max.value, iT, 0)),
      Tmin: cell(() => s.melting_line(P.iT_min.value, iT, 0)),
      Tmax: cell(() => s.melting_line(P.iT_max.value, iT, 0)),
    };
    const rows = [];
    if (typeof lim.pmin === "number" && typeof lim.pmax === "number") {
      const ps = [lim.pmin * 1.001, ...linspace(lim.pmin, lim.pmax, 7).slice(1, -1), 1e5, 1e6, 1e7, 1e8];
      for (const p of ps) rows.push(["T(p)", p, cell(() => s.melting_line(iT, iP, p))]);
      const Ts = linspace(lim.Tmin, lim.Tmax, 6);
      for (const T of Ts) rows.push(["p(T)", T, cell(() => s.melting_line(iP, iT, T))]);
    } else {
      rows.push(["T(p)", 1e7, cell(() => s.melting_line(iT, iP, 1e7))]);
    }
    return { limits: lim, rows };
  });

  out.tables = tables;
  process.stdout.write(JSON.stringify(out));
}

// ---------------------------------------------------------------------------
// Parent.
// ---------------------------------------------------------------------------
function runChildOnce(name, skip) {
  return new Promise((resolve) => {
    // coolprop-wasm can spin forever inside one operation (MethylOleate):
    // a child that prints no "@@OP" progress marker for STALL_MS is killed and
    // its last operation is added to the skip list like an abort.
    const STALL_MS = 120_000;
    let lastOp;
    let lastActivity = Date.now();
    let stalled = false;
    const cp = execFile(
      process.execPath,
      [SCRIPT_PATH, "--child", name],
      {
        timeout: 3_600_000,
        maxBuffer: 1 << 28,
        env: { ...process.env, HEOS_REF_SKIP: JSON.stringify(skip) },
      },
      (err, stdout) => {
        clearInterval(timer);
        if (err) {
          resolve({ name, error: stalled ? "stalled" : err.message, lastOp });
          return;
        }
        resolve({ name, json: stdout });
      },
    );
    cp.stderr.on("data", (chunk) => {
      lastActivity = Date.now();
      const ops = [...String(chunk).matchAll(/@@OP (\d+)/g)];
      if (ops.length) lastOp = ops.at(-1)[1];
    });
    const timer = setInterval(() => {
      if (Date.now() - lastActivity > STALL_MS) {
        stalled = true;
        cp.kill("SIGKILL");
      }
    }, 5000);
  });
}

async function runChild(name) {
  const skip = [];
  for (let attempt = 0; attempt < 200; attempt++) {
    const r = await runChildOnce(name, skip);
    if (!r.error) return r;
    if (r.lastOp === undefined || skip.includes(r.lastOp)) return r;
    skip.push(r.lastOp);
  }
  return { name, error: "too many aborts" };
}

async function parent(names) {
  const mod = await import("coolprop-wasm");
  const cp = await mod.default();
  const all = cp.get_global_param_string("fluids_list").split(",").sort();
  const todo = names.length ? names : all;
  mkdirSync(OUT_DIR, { recursive: true });
  const version = `${cp.get_global_param_string("version")} ${cp.get_global_param_string("gitrevision")}`;
  let next = 0;
  const failures = [];
  async function worker() {
    while (next < todo.length) {
      const name = todo[next++];
      const r = await runChild(name);
      if (r.error) {
        failures.push(name);
        console.error(`FAILED ${name}: ${r.error}`);
        continue;
      }
      const doc = JSON.parse(r.json);
      doc.coolprop = version;
      const text = JSON.stringify(doc);
      writeFileSync(
        path.join(OUT_DIR, `${name}.json.gz`),
        gzipSync(Buffer.from(text), { level: 9 }),
      );
      console.log(`${name}: ${text.length} bytes`);
    }
  }
  await Promise.all(Array.from({ length: 8 }, worker));
  if (failures.length) {
    console.error(`failures: ${failures.join(", ")}`);
    process.exit(1);
  }
}

if (process.argv[2] === "--child") {
  await child(process.argv[3]);
} else {
  await parent(process.argv.slice(2));
}
