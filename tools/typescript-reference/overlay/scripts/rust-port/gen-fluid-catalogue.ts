/**
 * Emits crates/core/src/fluids/catalogue_data.rs from the generated TS
 * catalogue.  Run: npx tsx scripts/rust-port/gen-fluid-catalogue.ts
 * (The catalogue itself is regenerated from CoolProp by
 * scripts/build-fluid-catalogue.ts; later it is cross-checked against the
 * openflume-heos catalogue.)
 */
import { writeFileSync } from "node:fs";
import { FLUID_CATALOGUE } from "../../src/core/fluids/generated/fluidCatalogue";

const q = (s: string) => JSON.stringify(s);
const flag = (f: string) =>
  f === "yes" ? "Transport::Yes" : f === "no" ? "Transport::No" : "Transport::Unknown";

let out = `//! GENERATED FILE — do not edit by hand.
//! Regenerate with \`npx tsx scripts/rust-port/gen-fluid-catalogue.ts\`
//! (source: src/core/fluids/generated/fluidCatalogue.ts, CoolProp 7.2.1dev
//! \`fluids_list\` of the shipped coolprop-wasm build).

use super::catalogue::{CatalogueEntry, Transport};

pub static FLUID_CATALOGUE: [CatalogueEntry; ${FLUID_CATALOGUE.length}] = [
`;
for (const e of FLUID_CATALOGUE) {
  out += `    CatalogueEntry {
        name: ${q(e.name)},
        cas: ${q(e.cas)},
        pure: ${e.pure},
        aliases: &[${e.aliases.map(q).join(", ")}],
        viscosity: ${flag(e.transport.viscosity)},
        conductivity: ${flag(e.transport.conductivity)},
    },
`;
}
out += "];\n";
writeFileSync("crates/core/src/fluids/catalogue_data.rs", out);
console.log("wrote", FLUID_CATALOGUE.length);
