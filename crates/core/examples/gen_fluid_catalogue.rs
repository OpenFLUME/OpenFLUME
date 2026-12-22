//! Writes `src/fluids/catalogue_data.rs` from the `openflume-heos`
//! catalogue, then formats it with rustfmt:
//! `cargo run -p openflume-core --example gen_fluid_catalogue`.
use openflume_heos::{TransportFlag, catalogue};
use std::fmt::Write as _;

fn main() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/fluids/catalogue_data.rs");
    let cat = catalogue();
    let mut out = String::from(HEADER);
    writeln!(
        out,
        "\nuse super::catalogue::{{CatalogueEntry, Transport}};\n\npub static FLUID_CATALOGUE: [CatalogueEntry; {}] = [",
        cat.len()
    )
    .unwrap();
    for e in cat {
        let aliases: Vec<String> = e.aliases.iter().map(|a| format!("{a:?}")).collect();
        writeln!(
            out,
            "    CatalogueEntry {{\n        name: {:?},\n        cas: {:?},\n        pure: {},\n        aliases: &[{}],\n        viscosity: {},\n        conductivity: {},\n    }},",
            e.name,
            e.cas,
            e.pure,
            aliases.join(", "),
            flag(&e.name, e.viscosity),
            flag(&e.name, e.conductivity),
        )
        .unwrap();
    }
    out.push_str("];\n");
    std::fs::write(path, out).unwrap();
    let status = std::process::Command::new("rustfmt")
        .args(["--edition", "2024", path])
        .status()
        .unwrap();
    assert!(status.success(), "rustfmt failed on {path}");
    println!("wrote {} fluids to {path}", cat.len());
}

const HEADER: &str = "\
//! GENERATED FILE — do not edit by hand. Regenerate with
//! `cargo run -p openflume-core --example gen_fluid_catalogue`, which writes
//! the catalogue of `openflume-heos`. The test `catalogue_matches_heos` keeps
//! this table in step with it.
";

fn flag(name: &str, f: TransportFlag) -> &'static str {
    match (name, f) {
        // coolprop-wasm flashed no probe state of MethylOleate, so its
        // models were never confirmed in a CoolProp build.
        ("MethylOleate", _) => "Transport::Unknown",
        (_, TransportFlag::Yes) => "Transport::Yes",
        (_, TransportFlag::No) => "Transport::No",
    }
}
