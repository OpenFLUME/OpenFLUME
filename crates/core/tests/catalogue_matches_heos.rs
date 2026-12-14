//! The core catalogue (static data used for validation and the UI) must agree
//! with the catalogue of the HEOS crate that actually evaluates the fluids.

use openflume_core::fluids::catalogue::{FLUID_CATALOGUE, Transport};
use openflume_heos::{TransportFlag, catalogue};

fn flag(t: TransportFlag) -> &'static str {
    match t {
        TransportFlag::Yes => "yes",
        TransportFlag::No => "no",
    }
}

fn tflag(t: Transport) -> &'static str {
    match t {
        Transport::Yes => "yes",
        Transport::No => "no",
        // HEOS has no probe: an unprobed model (`unknown`) is reported as absent.
        Transport::Unknown => "no",
    }
}

#[test]
fn core_catalogue_matches_the_heos_catalogue() {
    let heos = catalogue();
    assert_eq!(FLUID_CATALOGUE.len(), heos.len());
    let mut diffs = Vec::new();
    for (c, h) in FLUID_CATALOGUE.iter().zip(heos) {
        if c.name != h.name || c.cas != h.cas || c.pure != h.pure {
            diffs.push(format!("{}: identity differs from {}", c.name, h.name));
        }
        let ca: Vec<&str> = c.aliases.to_vec();
        let ha: Vec<&str> = h.aliases.iter().map(String::as_str).collect();
        if ca != ha {
            diffs.push(format!("{}: aliases {ca:?} vs {ha:?}", c.name));
        }
        if tflag(c.viscosity) != flag(h.viscosity) || tflag(c.conductivity) != flag(h.conductivity)
        {
            diffs.push(format!(
                "{}: transport {}/{} vs {}/{}",
                c.name,
                tflag(c.viscosity),
                tflag(c.conductivity),
                flag(h.viscosity),
                flag(h.conductivity)
            ));
        }
    }
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
}
