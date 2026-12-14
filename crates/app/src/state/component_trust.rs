//! Executable-code consent and the run preflight (port of the trust half of
//! `componentLibrary.ts` and of `runPreflight.ts`; inventory §6.2, §10.3).
//!
//! Embedded user components execute inside the solver, so every path that
//! reaches the solver (a manual run, a sweep) must refuse embedded source the
//! user has not approved.  Approval is by **SHA-256 of the exact source
//! bytes**, remembered in storage; the FNV hash of
//! [`component_library`](super::component_library) is only a display identity.
//! A hash identifies content; it is not a signature or proof of authorship.
//! Changing the source changes its hash and prompts again.
//!
//! An embedded source is trusted when it
//! * equals the library's copy of the same key, or
//! * ships with the app (a bundled example or a bundled library component), or
//! * was approved by the user (its SHA-256 is in the trusted list).

use std::collections::HashSet;
use std::sync::OnceLock;

use indexmap::IndexMap;
use openflume_core::schema::{NetworkConfig, UserComponentLibraryEntry};
use openflume_core::validate::validate_network;

use super::component_library::{ComponentLibrary, bundled_sources, embed_referenced_components};
use super::examples::examples;
use super::persistence::{KEY_TRUSTED_COMPONENTS, Storage};
use super::provenance::sha256_hex;

/// SHA-256 over the exact source bytes: the identity executable-code trust is
/// decided on.
pub fn component_source_trust_hash(source: &str) -> String {
    sha256_hex(source)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustStatus {
    /// Identical to the library's copy.
    Match,
    /// The library has this key with different source.
    Mismatch,
    MissingLocal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentTrustComparison {
    pub key: String,
    pub status: TrustStatus,
    pub embedded_hash: String,
    pub local_hash: Option<String>,
}

pub fn compare_embedded_components(
    library: Option<&IndexMap<String, UserComponentLibraryEntry>>,
    components: &ComponentLibrary,
) -> Vec<ComponentTrustComparison> {
    library
        .into_iter()
        .flatten()
        .map(|(key, entry)| {
            let embedded_hash = component_source_trust_hash(&entry.code);
            match components.find(key) {
                None => ComponentTrustComparison {
                    key: key.clone(),
                    status: TrustStatus::MissingLocal,
                    embedded_hash,
                    local_hash: None,
                },
                Some(local) => {
                    let local_hash = component_source_trust_hash(&local.source);
                    ComponentTrustComparison {
                        key: key.clone(),
                        status: if local_hash == embedded_hash {
                            TrustStatus::Match
                        } else {
                            TrustStatus::Mismatch
                        },
                        embedded_hash,
                        local_hash: Some(local_hash),
                    }
                }
            }
        })
        .collect()
}

/// The remembered approvals.  Malformed or unreadable storage means nothing is
/// trusted (never an error).
pub fn trusted_source_hashes(storage: &dyn Storage) -> HashSet<String> {
    storage
        .get(KEY_TRUSTED_COMPONENTS)
        .and_then(|raw| serde_json::from_str::<Vec<serde_json::Value>>(&raw).ok())
        .map(|list| {
            list.into_iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

pub fn is_component_source_trusted(storage: &dyn Storage, hash: &str) -> bool {
    trusted_source_hashes(storage).contains(hash)
}

/// Remember approvals.  Persistence is a convenience: a failed write still lets
/// the current load proceed (the user is asked again next time).
pub fn remember_component_source_trust<I, S>(storage: &dyn Storage, hashes: I)
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut trusted = trusted_source_hashes(storage);
    trusted.extend(hashes.into_iter().map(|h| h.as_ref().to_string()));
    let mut sorted: Vec<String> = trusted.into_iter().collect();
    sorted.sort();
    if let Ok(json) = serde_json::to_string(&sorted) {
        let _ = storage.set(KEY_TRUSTED_COMPONENTS, &json);
    }
}

/// Component sources shipped with the app are implicitly trusted: the user got
/// them from this app, not from an untrusted file.
fn bundled_component_sources() -> &'static HashSet<String> {
    static SOURCES: OnceLock<HashSet<String>> = OnceLock::new();
    SOURCES.get_or_init(|| {
        let mut set: HashSet<String> = bundled_sources()
            .into_iter()
            .map(|(_, source)| source.to_string())
            .collect();
        for example in examples() {
            if let Ok(config) = example.load() {
                set.extend(
                    config
                        .component_library
                        .into_iter()
                        .flatten()
                        .map(|(_, entry)| entry.code),
                );
            }
        }
        set
    })
}

/// Is this exact source one the app ships?
pub fn is_bundled_component_source(source: &str) -> bool {
    bundled_component_sources().contains(source)
}

/// Embedded components that would run without the user's approval: source that
/// differs from the library copy and is neither bundled nor approved.
pub fn untrusted_embedded_components(
    config: &NetworkConfig,
    library: &ComponentLibrary,
    storage: &dyn Storage,
) -> Vec<ComponentTrustComparison> {
    let trusted = trusted_source_hashes(storage);
    compare_embedded_components(config.component_library.as_ref(), library)
        .into_iter()
        .filter(|entry| {
            let source = config
                .component_library
                .as_ref()
                .and_then(|l| l.get(&entry.key))
                .map(|e| e.code.as_str());
            entry.status != TrustStatus::Match
                && !trusted.contains(&entry.embedded_hash)
                && !source.is_some_and(is_bundled_component_source)
        })
        .collect()
}

/// The consent prompt shown when loading a file with untrusted embedded code.
pub fn trust_prompt_message(untrusted: &[ComponentTrustComparison]) -> String {
    let details = untrusted
        .iter()
        .map(|entry| {
            format!(
                "\"{}\" ({})",
                entry.key,
                if entry.status == TrustStatus::Mismatch {
                    "differs from local code"
                } else {
                    "not in the local library"
                }
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "This file contains component code that can execute during a solve: {details}. Only \
         load code from a source you trust."
    )
}

#[derive(Debug, Clone, Default)]
pub struct PreflightOptions {
    /// Embed referenced library components into the returned clone (manual runs).
    /// When `false` (sweep jobs, whose config is hash-pinned) they are reported
    /// as an error instead.
    pub embed_local: bool,
}

impl PreflightOptions {
    pub fn manual_run() -> Self {
        PreflightOptions { embed_local: true }
    }
    pub fn sweep() -> Self {
        PreflightOptions { embed_local: false }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PreflightResult {
    Ok(Box<NetworkConfig>),
    Errors(Vec<String>),
}

fn referenced_but_not_embedded(config: &NetworkConfig) -> Vec<String> {
    super::component_library::referenced_component_keys(config)
        .into_iter()
        .filter(|key| {
            !config
                .component_library
                .as_ref()
                .is_some_and(|l| l.contains_key(key))
        })
        .collect()
}

/// The one gate every solve passes through before a config reaches the solver.
///
/// 1. Trust: every embedded component whose source differs from the library
///    copy must be user-approved (or bundled).
/// 2. Referenced library components that are not embedded are embedded into the
///    returned clone (`embed_local`) or reported (sweeps).
/// 3. Semantic validation of the clone.
///
/// The input is never mutated; the result is a clone.  The caller supplies the
/// freshly scanned `library` (the TypeScript refreshed it here).
pub fn prepare_run_config(
    config: &NetworkConfig,
    library: &ComponentLibrary,
    storage: &dyn Storage,
    options: &PreflightOptions,
) -> PreflightResult {
    let mut cloned = config.clone();
    let untrusted = untrusted_embedded_components(&cloned, library, storage);
    if !untrusted.is_empty() {
        let keys: Vec<&str> = untrusted.iter().map(|e| e.key.as_str()).collect();
        return PreflightResult::Errors(vec![format!(
            "Run blocked: embedded component code is not trusted ({}). Load the model file and \
             approve its component code before running.",
            keys.join(", ")
        )]);
    }

    if options.embed_local {
        let unavailable = embed_referenced_components(&mut cloned, &library.components);
        if !unavailable.is_empty() {
            return PreflightResult::Errors(
                unavailable
                    .into_iter()
                    .map(|key| {
                        format!(
                            "User component \"{key}\" is not embedded and is unavailable from the \
                             local component library."
                        )
                    })
                    .collect(),
            );
        }
    } else {
        let missing = referenced_but_not_embedded(&cloned);
        if !missing.is_empty() {
            return PreflightResult::Errors(
                missing
                    .into_iter()
                    .map(|key| {
                        format!(
                            "User component \"{key}\" is not embedded in the model. Embed it from \
                             the component library before sweeping."
                        )
                    })
                    .collect(),
            );
        }
    }

    let errors = validate_network(&cloned);
    if errors.is_empty() {
        PreflightResult::Ok(Box::new(cloned))
    } else {
        PreflightResult::Errors(errors)
    }
}
