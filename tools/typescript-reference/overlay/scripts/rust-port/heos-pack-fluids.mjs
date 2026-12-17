#!/usr/bin/env node
/**
 * Packs CoolProp's fluid JSON files (dev/fluids/*.json, MIT licensed) into
 * the compact binary blob embedded by the `openflume-heos` crate
 * (crates/heos/data/fluids.bin).
 *
 * Usage:
 *   node scripts/rust-port/heos-pack-fluids.mjs <CoolProp>/dev/fluids [out]
 *
 * The CoolProp checkout must be the revision that coolprop-wasm was built
 * from (see crates/heos/data/README.md).
 *
 * Bit-exact number handling
 * -------------------------
 * CoolProp does not parse dev/fluids/*.json directly.  dev/generate_headers.py
 * loads every file with Python's `json` module and re-serializes it with
 * `json.dumps`, so the text CoolProp sees is Python's `repr` of each float
 * (shortest round-trip digits); integers stay integers.  CoolProp then parses
 * that text with rapidjson's DEFAULT flags, i.e. the "normal precision"
 * strtod, which is not always correctly rounded.  To reproduce CoolProp's
 * coefficients to the last bit, this script
 *   1. parses each source number exactly (JSON.parse is correctly rounded),
 *   2. formats floats the way Python's repr does (integers stay integers),
 *   3. re-parses that text with an emulation of rapidjson's ParseNumber +
 *      StrtodNormalPrecision (reader.h / internal/strtod.h),
 * and stores the resulting IEEE doubles verbatim.  Superancillary data takes
 * a detour through rapidjson's writer and nlohmann::json in CoolProp, which
 * round-trips the rapidjson-parsed doubles unchanged.
 *
 * Binary format (little endian), deliberately trivial so the Rust decoder in
 * crates/heos/src/data.rs stays small:
 *   magic "OFHEOS01"
 *   u32 key count, then keys as (varint len, utf8)
 *   u32 fluid count, then per fluid (varint len, utf8 name, u32 offset, u32 length)
 *   fluid blobs, each one encoded value:
 *     0 null | 1 false | 2 true | 3 f64 | 4 string (varint len, utf8)
 *     5 array (varint n, values) | 6 object (varint n, (varint key index, value)*)
 *     7 f64 array (varint n, n*f64)
 */
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const srcDir = process.argv[2];
const outPath =
  process.argv[3] ??
  path.resolve(SCRIPT_DIR, "../../crates/heos/data/fluids.bin");
if (!srcDir) {
  console.error("usage: heos-pack-fluids.mjs <CoolProp>/dev/fluids [out]");
  process.exit(2);
}

// ---------------------------------------------------------------------------
// Python repr of a double (float_repr_style 'short', format code 'r').
// ---------------------------------------------------------------------------
function shortestDigits(x) {
  // JS Number#toString yields the shortest round-trip digits, like Python.
  const t = Math.abs(x).toString();
  let digits;
  let exp10; // x = 0.d1d2d3... * 10^exp10
  if (t.includes("e")) {
    const [mant, e] = t.split("e");
    const [ip, fp = ""] = mant.split(".");
    digits = ip + fp;
    exp10 = parseInt(e, 10) + ip.length;
  } else {
    const [ip, fp = ""] = t.split(".");
    if (ip === "0") {
      const lead = fp.match(/^0*/)[0].length;
      digits = fp.slice(lead);
      exp10 = -lead;
    } else {
      digits = ip + fp;
      exp10 = ip.length;
    }
  }
  digits = digits.replace(/0+$/, "");
  if (digits === "") digits = "0";
  return { digits, exp10 }; // x = 0.<digits> * 10^exp10
}

function pythonRepr(x) {
  if (x === 0) return Object.is(x, -0) ? "-0.0" : "0.0";
  const sign = x < 0 ? "-" : "";
  const { digits, exp10 } = shortestDigits(x);
  const decpt = exp10; // position of decimal point relative to digits
  const sciExp = decpt - 1;
  if (sciExp < -4 || sciExp >= 16) {
    const mant =
      digits.length === 1 ? digits : digits[0] + "." + digits.slice(1);
    const e = Math.abs(sciExp).toString().padStart(2, "0");
    return `${sign}${mant}e${sciExp < 0 ? "-" : "+"}${e}`;
  }
  if (decpt <= 0) {
    return `${sign}0.${"0".repeat(-decpt)}${digits}`;
  }
  if (decpt >= digits.length) {
    return `${sign}${digits}${"0".repeat(decpt - digits.length)}.0`;
  }
  return `${sign}${digits.slice(0, decpt)}.${digits.slice(decpt)}`;
}

// ---------------------------------------------------------------------------
// rapidjson ParseNumber with default flags (normal precision).
// ---------------------------------------------------------------------------
const POW10 = Array.from({ length: 309 }, (_, n) => Number(`1e${n}`));
function fastPath(significand, exp) {
  if (exp < -308) return 0.0;
  if (exp >= 0) return significand * POW10[exp];
  return significand / POW10[-exp];
}
function strtodNormalPrecision(d, p) {
  if (p < -308) {
    d = fastPath(d, -308);
    d = fastPath(d, p + 308);
  } else {
    d = fastPath(d, p);
  }
  return d;
}
const isDigit = (c) => c !== undefined && c >= "0" && c <= "9";

function rapidjsonParseNumber(s) {
  let pos = 0;
  const peek = () => s[pos];
  const take = () => s[pos++];
  let d = 0.0;
  const minus = peek() === "-";
  if (minus) pos++;
  let i = 0; // unsigned 32
  let i64 = 0n;
  let use64bit = false;
  let significandDigit = 0;
  if (peek() === "0") {
    i = 0;
    take();
  } else if (isDigit(peek()) && peek() !== "0") {
    i = take().charCodeAt(0) - 48;
    while (isDigit(peek())) {
      if (minus) {
        if (i >= 214748364 && (i !== 214748364 || peek() > "8")) {
          i64 = BigInt(i);
          use64bit = true;
          break;
        }
      } else if (i >= 429496729 && (i !== 429496729 || peek() > "5")) {
        i64 = BigInt(i);
        use64bit = true;
        break;
      }
      i = i * 10 + (take().charCodeAt(0) - 48);
      significandDigit++;
    }
  } else {
    throw new Error(`bad number ${s}`);
  }
  let useDouble = false;
  if (use64bit) {
    const lim = minus ? 0x0cccccccccccccccn : 0x1999999999999999n;
    const lastDigit = minus ? "8" : "5";
    while (isDigit(peek())) {
      if (i64 >= lim && (i64 !== lim || peek() > lastDigit)) {
        d = Number(i64);
        useDouble = true;
        break;
      }
      i64 = i64 * 10n + BigInt(take().charCodeAt(0) - 48);
      significandDigit++;
    }
  }
  if (useDouble) {
    while (isDigit(peek())) d = d * 10 + (take().charCodeAt(0) - 48);
  }
  let expFrac = 0;
  if (peek() === ".") {
    take();
    if (!isDigit(peek())) throw new Error(`missing fraction ${s}`);
    if (!useDouble) {
      if (!use64bit) i64 = BigInt(i);
      while (isDigit(peek())) {
        if (i64 > 0x1fffffffffffffn) break;
        i64 = i64 * 10n + BigInt(take().charCodeAt(0) - 48);
        --expFrac;
        if (i64 !== 0n) significandDigit++;
      }
      d = Number(i64);
      useDouble = true;
    }
    while (isDigit(peek())) {
      if (significandDigit < 17) {
        d = d * 10.0 + (take().charCodeAt(0) - 48);
        --expFrac;
        if (d > 0.0) significandDigit++;
      } else {
        take();
      }
    }
  }
  let exp = 0;
  if (peek() === "e" || peek() === "E") {
    take();
    if (!useDouble) {
      d = use64bit ? Number(i64) : i;
      useDouble = true;
    }
    let expMinus = false;
    if (peek() === "+") take();
    else if (peek() === "-") {
      take();
      expMinus = true;
    }
    if (!isDigit(peek())) throw new Error(`missing exponent ${s}`);
    exp = take().charCodeAt(0) - 48;
    while (isDigit(peek())) exp = exp * 10 + (take().charCodeAt(0) - 48);
    if (expMinus) exp = -exp;
  }
  if (pos !== s.length) throw new Error(`trailing characters in ${s}`);
  if (useDouble) {
    d = strtodNormalPrecision(d, exp + expFrac);
    return minus ? -d : d;
  }
  if (use64bit) return minus ? -Number(i64) : Number(i64);
  return minus ? -i : i;
}

// ---------------------------------------------------------------------------
// Load one fluid: numbers become CoolProp's in-memory doubles.
// ---------------------------------------------------------------------------
function loadFluid(file) {
  const text = readFileSync(file, "utf8");
  return JSON.parse(text, (key, value, ctx) => {
    if (typeof value !== "number") return value;
    const src = ctx.source;
    const isPythonInt = !/[.eE]/.test(src);
    const pyText = isPythonInt ? BigInt(src).toString() : pythonRepr(value);
    return rapidjsonParseNumber(pyText);
  });
}

// Keep only what the Rust port reads (FluidLibrary.h, Ancillaries.cpp,
// superancillary.h); drop units, notes, descriptions and bibliography.
const DROP_KEY = (k) =>
  k.endsWith("_units") ||
  k.startsWith("_") ||
  k === "description" ||
  k === "BibTeX" ||
  k === "BibTeX_EOS" ||
  k === "BibTeX_CP0" ||
  k === "max_abserror_percentage" ||
  k === "acentric_note";

function prune(v) {
  if (Array.isArray(v)) return v.map(prune);
  if (v && typeof v === "object") {
    const out = {};
    for (const [k, x] of Object.entries(v)) {
      if (DROP_KEY(k)) continue;
      out[k] = prune(x);
    }
    return out;
  }
  return v;
}

function pruneFluid(f) {
  const info = f.INFO;
  const eos = { ...f.EOS[0] };
  if (eos.SUPERANCILLARY) {
    const sa = eos.SUPERANCILLARY;
    eos.SUPERANCILLARY = {
      jexpansions_rhoL: sa.jexpansions_rhoL,
      jexpansions_rhoV: sa.jexpansions_rhoV,
      jexpansions_p: sa.jexpansions_p,
      meta: {
        "Tcrittrue / K": sa.meta["Tcrittrue / K"],
        "rhocrittrue / mol/m^3": sa.meta["rhocrittrue / mol/m^3"],
      },
    };
  }
  const out = {
    INFO: {
      NAME: info.NAME,
      CAS: info.CAS,
      ALIASES: info.ALIASES,
      REFPROP_NAME: info.REFPROP_NAME,
    },
    STATES: f.STATES,
    EOS: [eos],
    ANCILLARIES: f.ANCILLARIES,
  };
  if (f.TRANSPORT) out.TRANSPORT = f.TRANSPORT;
  // Keep the SUPERANCILLARY meta keys (they contain " / ") intact.
  const pruned = prune(out);
  if (eos.SUPERANCILLARY) pruned.EOS[0].SUPERANCILLARY = eos.SUPERANCILLARY;
  return pruned;
}

// ---------------------------------------------------------------------------
// Binary encoder.
// ---------------------------------------------------------------------------
const keys = new Map();
const keyIndex = (k) => {
  if (!keys.has(k)) keys.set(k, keys.size);
  return keys.get(k);
};
class Writer {
  constructor() {
    this.chunks = [];
    this.len = 0;
  }
  bytes(b) {
    this.chunks.push(b);
    this.len += b.length;
  }
  u8(x) {
    this.bytes(Uint8Array.of(x));
  }
  u32(x) {
    const b = Buffer.alloc(4);
    b.writeUInt32LE(x);
    this.bytes(b);
  }
  varint(x) {
    const out = [];
    do {
      let byte = x & 0x7f;
      x = Math.floor(x / 128);
      if (x > 0) byte |= 0x80;
      out.push(byte);
    } while (x > 0);
    this.bytes(Uint8Array.from(out));
  }
  f64(x) {
    const b = Buffer.alloc(8);
    b.writeDoubleLE(x);
    this.bytes(b);
  }
  str(s) {
    const b = Buffer.from(s, "utf8");
    this.varint(b.length);
    this.bytes(b);
  }
  concat() {
    return Buffer.concat(this.chunks, this.len);
  }
}
function encode(w, v) {
  if (v === null) return w.u8(0);
  if (v === false) return w.u8(1);
  if (v === true) return w.u8(2);
  if (typeof v === "number") {
    w.u8(3);
    return w.f64(v);
  }
  if (typeof v === "string") {
    w.u8(4);
    return w.str(v);
  }
  if (Array.isArray(v)) {
    if (v.length > 0 && v.every((x) => typeof x === "number")) {
      w.u8(7);
      w.varint(v.length);
      for (const x of v) w.f64(x);
      return;
    }
    w.u8(5);
    w.varint(v.length);
    for (const x of v) encode(w, x);
    return;
  }
  const entries = Object.entries(v);
  w.u8(6);
  w.varint(entries.length);
  for (const [k, x] of entries) {
    w.varint(keyIndex(k));
    encode(w, x);
  }
}

const files = readdirSync(srcDir)
  .filter((f) => f.endsWith(".json"))
  .map((f) => path.join(srcDir, f));
const fluids = files.map((f) => pruneFluid(loadFluid(f)));
fluids.sort((a, b) => (a.INFO.NAME < b.INFO.NAME ? -1 : a.INFO.NAME > b.INFO.NAME ? 1 : 0));

const blobs = fluids.map((f) => {
  const w = new Writer();
  encode(w, f);
  return { name: f.INFO.NAME, data: w.concat() };
});

const header = new Writer();
header.bytes(Buffer.from("OFHEOS01", "ascii"));
header.u32(keys.size);
for (const k of keys.keys()) header.str(k);
header.u32(blobs.length);
// Offsets are relative to the start of the blob section.
let off = 0;
for (const b of blobs) {
  header.str(b.name);
  header.u32(off);
  header.u32(b.data.length);
  off += b.data.length;
}
const out = Buffer.concat([header.concat(), ...blobs.map((b) => b.data)]);
writeFileSync(outPath, out);
console.log(
  `packed ${blobs.length} fluids, ${keys.size} keys, ${out.length} bytes -> ${outPath}`,
);
