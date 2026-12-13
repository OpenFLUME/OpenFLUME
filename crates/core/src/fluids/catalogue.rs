//! Hand-written query layer over the generated CoolProp HEOS fluid catalogue
//! ([`catalogue_data`](super::catalogue_data), regenerated with
//! `scripts/rust-port/gen-fluid-catalogue.ts`).
//!
//! Everything here is synchronous, side-effect free and independent of the
//! EOS backend: parsing or validating a config never needs a real-fluid model
//! to be constructed.
//!
//! Canonicalization policy (deliberately conservative — no fuzzy matching):
//!  1. exact match on a canonical name           → that name
//!  2. exact match on a registered alias         → its canonical name,
//!     unless the alias collides with another entry's name or alias
//!     (ambiguous aliases are excluded from the index at first use)
//!  3. case-insensitive match on a canonical name or registered alias → the
//!     canonical name, ONLY when the lower-cased key is globally unique
//!  4. otherwise                                 → `None`
//!
//! Both indexes are built once from the statically sorted catalogue, so the
//! result is deterministic.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

pub use super::catalogue_data::FLUID_CATALOGUE;

/// Transport-model availability probed at catalogue generation time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    /// A model exists and returned a finite positive value.
    Yes,
    /// A state flashed successfully but the model is absent.
    No,
    /// No probe state flashed — treat as absent for validation, but do not
    /// hard-depend on it.
    Unknown,
}

/// One HEOS fluid of the shipped build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogueEntry {
    /// Canonical HEOS name (exactly as it appears in `fluids_list`).
    pub name: &'static str,
    /// CAS registry number, or a pseudo-pure identifier such as `R404A.PPF`.
    pub cas: &'static str,
    /// `true` = pure fluid; `false` = pseudo-pure mixture (Air, R404A, …).
    pub pure: bool,
    /// CoolProp-registered aliases (the canonical name is not repeated).
    pub aliases: &'static [&'static str],
    pub viscosity: Transport,
    pub conductivity: Transport,
}

/// Number of catalogue fluids (124 in the pinned CoolProp build).
pub const FLUID_CATALOGUE_COUNT: usize = FLUID_CATALOGUE.len();

/// Curated, solver-tested favourites — shown first in the UI picker and
/// grandfathered through the no-transport validation gate.  This is the
/// historical 9-fluid allowlist, kept as a backward-compatible export;
/// validation accepts every canonical catalogue name.
///
/// NitrousOxide is the one favourite WITHOUT a CoolProp transport model — it
/// is retained for backward compatibility (existing N₂O networks solve in the
/// inviscid limit) and is the only fluid for which the no-viscosity
/// validation error is waived.
pub const CURATED_REAL_FLUIDS: [&str; 9] = [
    "Nitrogen",
    "Oxygen",
    "Hydrogen",
    "ParaHydrogen",
    "Helium",
    "Methane",
    "CarbonDioxide",
    "Water",
    "NitrousOxide",
];

/// Alias of [`CURATED_REAL_FLUIDS`] (the TypeScript `SUPPORTED_REAL_FLUIDS`).
pub const SUPPORTED_REAL_FLUIDS: [&str; 9] = CURATED_REAL_FLUIDS;

struct Indexes {
    by_name: HashMap<&'static str, &'static CatalogueEntry>,
    /// Exact-match index over canonical names + aliases; ambiguous keys are
    /// absent.
    alias: HashMap<&'static str, &'static str>,
    /// Lower-cased form of `alias`; lower-cased collisions across different
    /// canonical names are excluded (same ambiguity policy).
    case_insensitive: HashMap<String, &'static str>,
}

fn indexes() -> &'static Indexes {
    static INDEXES: OnceLock<Indexes> = OnceLock::new();
    INDEXES.get_or_init(|| {
        let by_name = FLUID_CATALOGUE.iter().map(|e| (e.name, e)).collect();

        // A key that would map to two different canonical names is AMBIGUOUS
        // and excluded entirely (deterministic: the catalogue is statically
        // sorted; we drop rather than first-win so no lookup ever silently
        // resolves to the wrong fluid).
        let mut alias: HashMap<&'static str, &'static str> = HashMap::new();
        let mut ambiguous: HashSet<&'static str> = HashSet::new();
        for entry in FLUID_CATALOGUE.iter() {
            for key in std::iter::once(&entry.name).chain(entry.aliases.iter()) {
                if ambiguous.contains(key) {
                    continue;
                }
                match alias.get(key) {
                    None => {
                        alias.insert(key, entry.name);
                    }
                    Some(existing) if *existing != entry.name => {
                        alias.remove(key);
                        ambiguous.insert(key);
                    }
                    Some(_) => {}
                }
            }
        }

        // Iterate in catalogue order (not HashMap order) so the construction
        // is deterministic.
        let mut case_insensitive: HashMap<String, &'static str> = HashMap::new();
        let mut ambiguous_lower: HashSet<String> = HashSet::new();
        for entry in FLUID_CATALOGUE.iter() {
            for key in std::iter::once(&entry.name).chain(entry.aliases.iter()) {
                let Some(canonical) = alias.get(key) else {
                    continue;
                };
                let lower = key.to_lowercase();
                if ambiguous_lower.contains(&lower) {
                    continue;
                }
                match case_insensitive.get(&lower) {
                    None => {
                        case_insensitive.insert(lower, canonical);
                    }
                    Some(existing) if existing != canonical => {
                        case_insensitive.remove(&lower);
                        ambiguous_lower.insert(lower);
                    }
                    Some(_) => {}
                }
            }
        }

        Indexes {
            by_name,
            alias,
            case_insensitive,
        }
    })
}

/// Resolve a user/config-supplied fluid string to a canonical HEOS name, or
/// `None` when it is not (unambiguously) a catalogue fluid.  Trims leading
/// and trailing whitespace only — no other normalization.
pub fn canonicalize_fluid_name(input: &str) -> Option<&'static str> {
    let name = input.trim();
    if name.is_empty() {
        return None;
    }
    let idx = indexes();
    if let Some(exact) = idx.alias.get(name) {
        return Some(exact);
    }
    idx.case_insensitive.get(&name.to_lowercase()).copied()
}

/// True when `input` resolves (canonically or via alias) to a catalogue fluid.
pub fn is_catalogue_fluid(input: &str) -> bool {
    canonicalize_fluid_name(input).is_some()
}

/// Look up the catalogue entry for a CANONICAL name (no alias resolution).
pub fn get_fluid_catalogue_entry(name: &str) -> Option<&'static CatalogueEntry> {
    indexes().by_name.get(name).copied()
}

/// True when the fluid has a confirmed viscosity model (`Yes`).  `No` and
/// `Unknown` both return false: validation treats unconfirmed transport as
/// absent so the solver never silently runs with zero viscosity.
pub fn fluid_has_viscosity_model(canonical_name: &str) -> bool {
    get_fluid_catalogue_entry(canonical_name).is_some_and(|e| e.viscosity == Transport::Yes)
}

/// True when the fluid has a confirmed thermal-conductivity model.
pub fn fluid_has_conductivity_model(canonical_name: &str) -> bool {
    get_fluid_catalogue_entry(canonical_name).is_some_and(|e| e.conductivity == Transport::Yes)
}

pub fn is_curated_real_fluid(canonical_name: &str) -> bool {
    CURATED_REAL_FLUIDS.contains(&canonical_name)
}
