//! The results sidecar (port of `runsFile.ts`): `<model>.runs.json`.
//!
//! The `.fn` file carries the model and its variants; results are bulky and
//! regenerable, so they live beside it.  The same payload is mirrored into
//! storage on every change to run history, so a reload keeps the session's
//! results without the user having to think about saving them.
//!
//! Attaching a sidecar to a model it does not match is allowed — the records
//! carry their own config hash and simply show as stale — because refusing would
//! be worse than showing clearly-labelled history.

use openflume_core::schema::NetworkConfig;
use serde::{Deserialize, Serialize};

use super::ids::safe_filename;
use super::persistence::{KEY_RUNS, Storage};
use super::provenance::{config_hash, iso_now};
use super::run_history::RunRecord;

pub const RUNS_FILE_SUFFIX: &str = ".runs.json";
pub const RUNS_FORMAT: &str = "openflume.runs/1";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunsFile {
    pub format: String,
    /// Model name at save time, for the human reading the file.
    #[serde(default)]
    pub model_name: String,
    /// Hash of the base network, so a mismatch can be reported on load.
    #[serde(default)]
    pub base_model_hash: String,
    /// Session identity of the document these runs belong to; written by the
    /// storage mirror only (meaningless outside the browser that minted it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_token: Option<String>,
    #[serde(default)]
    pub saved_at: String,
    pub runs: Vec<RunRecord>,
}

pub fn runs_file_name(config: &NetworkConfig) -> String {
    format!("{}{RUNS_FILE_SUFFIX}", safe_filename(&config.meta.name))
}

pub fn serialize_runs_file(
    base_config: &NetworkConfig,
    runs: &[RunRecord],
    document_token: Option<&str>,
) -> String {
    let payload = RunsFile {
        format: RUNS_FORMAT.into(),
        model_name: base_config.meta.name.clone(),
        base_model_hash: config_hash(base_config),
        document_token: document_token.map(str::to_string),
        saved_at: iso_now(),
        runs: runs.to_vec(),
    };
    serde_json::to_string_pretty(&payload).unwrap_or_default()
}

/// True when `text` looks like a runs sidecar rather than something else.
pub fn is_runs_file_text(text: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .is_some_and(|v| v.get("format").and_then(|f| f.as_str()) == Some(RUNS_FORMAT))
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct RunsFileParseError(pub String);

fn bad(msg: impl Into<String>) -> RunsFileParseError {
    RunsFileParseError(msg.into())
}

/// Structural parse with user-facing messages.
pub fn parse_runs_file(text: &str) -> Result<RunsFile, RunsFileParseError> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|_| bad("Not valid JSON."))?;
    let obj = value
        .as_object()
        .ok_or_else(|| bad("Expected a results object."))?;
    match obj.get("format") {
        Some(serde_json::Value::String(f)) if f == RUNS_FORMAT => {}
        other => {
            return Err(bad(format!(
                "Unrecognized results format {}.",
                other.map_or("undefined".to_string(), |v| v.to_string())
            )));
        }
    }
    let runs = obj
        .get("runs")
        .and_then(|r| r.as_array())
        .ok_or_else(|| bad("Missing the runs array."))?;
    for (i, run) in runs.iter().enumerate() {
        let ok = run.get("id").is_some_and(|v| v.is_string())
            && run.get("config").is_some_and(|v| v.is_object())
            && run.get("result").is_some_and(|v| v.is_object());
        if !ok {
            return Err(bad(format!("Run {} is malformed.", i + 1)));
        }
    }
    serde_json::from_value(value).map_err(|e| bad(format!("Run data is malformed: {e}")))
}

/// Mirror the session's runs so a reload does not lose them.  Transient results
/// are large, so a storage failure drops the oldest runs and retries rather than
/// giving up (and ultimately gives up quietly — losing the mirror is never worth
/// breaking a solve).
pub fn save_runs_to_storage(
    storage: &dyn Storage,
    base_config: &NetworkConfig,
    runs: &[RunRecord],
    document_token: &str,
) {
    let mut start = 0;
    loop {
        let text = serialize_runs_file(base_config, &runs[start..], Some(document_token));
        if storage.set(KEY_RUNS, &text).is_ok() {
            return;
        }
        if start >= runs.len() {
            return;
        }
        start += 1;
    }
}

/// Restore the mirrored runs when they belong to the current document.
///
/// Identity is the document token, not the config hash: the mirror is written
/// when runs change, the autosave when the model changes, and a model edited
/// after its last run must still find its history on reload (each record
/// carries its own hash and shows as stale).  Mirrors written before tokens
/// existed fall back to the hash comparison.
pub fn load_runs_from_storage(
    storage: &dyn Storage,
    base_config: &NetworkConfig,
    document_token: &str,
) -> Vec<RunRecord> {
    let Some(raw) = storage.get(KEY_RUNS) else {
        return Vec::new();
    };
    let Ok(file) = parse_runs_file(&raw) else {
        return Vec::new();
    };
    let same = match &file.document_token {
        Some(t) => t == document_token,
        None => file.base_model_hash == config_hash(base_config),
    };
    if same { file.runs } else { Vec::new() }
}

pub fn clear_runs_storage(storage: &dyn Storage) {
    storage.remove(KEY_RUNS);
}
