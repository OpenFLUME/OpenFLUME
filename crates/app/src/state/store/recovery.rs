//! Recovery of an autosave this build cannot read.
//!
//! The browser autosave key is shared with the TypeScript app (0.2–0.4), and
//! the Rust decoder rejects unknown fields, so an old autosave can fail to
//! decode.  Booting the default model and letting the next autosave overwrite
//! the key would destroy the user's work, so instead [`Store::boot`] keeps the
//! raw text under a backup key, tries a lenient decode that drops only the
//! fields the decoder names as unknown, and holds autosave until the user acts
//! on the banner (see [`AutosaveRecovery`]).

use openflume_core::config::{ConfigDecodeError, decode_network_config};
use openflume_core::schema::NetworkConfig;
use serde_json::Value;

use super::super::persistence::{KEY_CONFIG, Storage};

/// Where the unreadable autosave text is kept.  A second failure never
/// overwrites an earlier backup (see [`backup_raw`]).
pub const KEY_CONFIG_UNREADABLE: &str = "fluids-network-config-v1.unreadable";

/// The lenient decode gives up after this many dropped fields: a document that
/// needs more is not "an old autosave with a stray key".
const MAX_DROPPED_FIELDS: usize = 64;

/// What boot found when the autosave did not decode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutosaveRecovery {
    /// The decode error, with its path (`"nodes[2].foo: unknown field …"`).
    pub error: String,
    /// The autosave text exactly as stored.
    pub raw: String,
    /// The key the raw text is kept under, or `None` if keeping it failed.
    pub backup_key: Option<String>,
    /// Why the backup could not be written.
    pub backup_error: Option<String>,
    /// Paths of the unknown fields dropped to load the model; empty when the
    /// autosave could not be recovered and the default model was opened.
    pub dropped_fields: Vec<String>,
    /// True when the model was loaded (with `dropped_fields` removed).
    pub recovered: bool,
}

impl AutosaveRecovery {
    /// The banner text: what happened, where the original is, and whether
    /// autosave is paused (`held`).
    pub fn banner_lines(&self, held: bool) -> Vec<String> {
        let mut lines = Vec::new();
        if self.recovered {
            lines.push(format!(
                "Your previous autosave was written by an older OpenFLUME and contains \
                 fields this version does not recognise. It was opened without them: {}.",
                self.dropped_fields.join(", ")
            ));
        } else {
            lines.push(format!(
                "Your previous autosave could not be read, so a new model was opened. \
                 Reason: {}",
                self.error
            ));
        }
        match (&self.backup_key, &self.backup_error) {
            (Some(key), _) => lines.push(format!(
                "The original text is kept in this browser's storage under \"{key}\"; \
                 download it to keep a copy."
            )),
            (None, Some(e)) => lines.push(format!(
                "The original text could not be backed up ({e}); download it before \
                 dismissing this message."
            )),
            (None, None) => {}
        }
        if held {
            lines.push(if self.backup_key.is_some() {
                "Autosave is paused until you edit the model or dismiss this message.".into()
            } else {
                "Autosave is paused until you dismiss this message.".into()
            });
        }
        lines
    }
}

/// Decode `raw`, dropping fields the decoder reports as unknown.  Returns the
/// model and the dropped paths, or the first error that is not an unknown
/// field the lenient pass can remove.
pub(super) fn decode_lenient(raw: &str) -> Result<(NetworkConfig, Vec<String>), ConfigDecodeError> {
    let mut value: Value = match serde_json::from_str(raw) {
        Ok(v) => v,
        // Reuse the strict decoder's message for syntax errors.
        Err(_) => {
            return openflume_core::config::decode_network_config_str(raw)
                .map(|cfg| (cfg, Vec::new()));
        }
    };
    let mut dropped = Vec::new();
    loop {
        match decode_network_config(&value) {
            Ok(cfg) => return Ok((cfg, dropped)),
            Err(e) => {
                if dropped.len() >= MAX_DROPPED_FIELDS
                    || !is_unknown_field(&e)
                    || !remove_at_path(&mut value, &e.path)
                {
                    return Err(e);
                }
                dropped.push(e.path);
            }
        }
    }
}

fn is_unknown_field(e: &ConfigDecodeError) -> bool {
    let Some(field) = e.path.rsplit('.').next() else {
        return false;
    };
    !field.is_empty() && e.message.ends_with(&format!("unknown field \"{field}\""))
}

/// Remove the object key `path` (`a.b[2].c`) names.  False when the path does
/// not resolve in `value` exactly (e.g. the decoder reported a path in its
/// migrated copy that the stored text does not have), so nothing unexpected is
/// ever removed.
fn remove_at_path(value: &mut Value, path: &str) -> bool {
    let (parent, key) = path.rsplit_once('.').unwrap_or(("", path));
    let mut cur = value;
    for seg in parent.split('.').filter(|s| !s.is_empty()) {
        let (name, indices) = match seg.find('[') {
            Some(i) => (&seg[..i], &seg[i..]),
            None => (seg, ""),
        };
        if !name.is_empty() {
            match cur.get_mut(name) {
                Some(next) => cur = next,
                None => return false,
            }
        }
        let mut rest = indices;
        while let Some(stripped) = rest.strip_prefix('[') {
            let Some(end) = stripped.find(']') else {
                return false;
            };
            let Ok(idx) = stripped[..end].parse::<usize>() else {
                return false;
            };
            match cur.get_mut(idx) {
                Some(next) => cur = next,
                None => return false,
            }
            rest = &stripped[end + 1..];
        }
        if !rest.is_empty() {
            return false;
        }
    }
    cur.as_object_mut()
        .and_then(|map| map.remove(key))
        .is_some()
}

/// Keep `raw` under [`KEY_CONFIG_UNREADABLE`].  An existing backup with other
/// content is the older (and so more valuable) one: it is kept and this copy
/// goes under a timestamped key instead.
pub(super) fn backup_raw(storage: &dyn Storage, raw: &str, millis: u64) -> AutosaveBackup {
    let key = match storage.get(KEY_CONFIG_UNREADABLE) {
        None => KEY_CONFIG_UNREADABLE.to_string(),
        Some(existing) if existing == raw => {
            return AutosaveBackup::Kept(KEY_CONFIG_UNREADABLE.to_string());
        }
        Some(_) => format!("{KEY_CONFIG_UNREADABLE}.{millis}"),
    };
    match storage.set(&key, raw) {
        Ok(()) => AutosaveBackup::Kept(key),
        Err(e) => AutosaveBackup::Failed(e.0),
    }
}

pub(super) enum AutosaveBackup {
    Kept(String),
    Failed(String),
}

/// Boot-time read of [`KEY_CONFIG`]: the model to open (if any) and the
/// recovery record when the stored text did not decode strictly.
pub(super) fn read_autosave(
    storage: &dyn Storage,
    millis: u64,
) -> (Option<NetworkConfig>, Option<AutosaveRecovery>) {
    let Some(raw) = storage.get(KEY_CONFIG) else {
        return (None, None);
    };
    let strict_error = match openflume_core::config::decode_network_config_str(&raw) {
        Ok(cfg) => return (Some(cfg), None),
        Err(e) => e,
    };
    let (backup_key, backup_error) = match backup_raw(storage, &raw, millis) {
        AutosaveBackup::Kept(k) => (Some(k), None),
        AutosaveBackup::Failed(e) => (None, Some(e)),
    };
    let (model, error, dropped_fields) = match decode_lenient(&raw) {
        Ok((cfg, dropped)) => (Some(cfg), strict_error.message, dropped),
        Err(e) => (None, e.message, Vec::new()),
    };
    let recovery = AutosaveRecovery {
        error,
        raw,
        backup_key,
        backup_error,
        dropped_fields,
        recovered: model.is_some(),
    };
    (model, Some(recovery))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_resolve_through_arrays_and_objects() {
        let mut v = serde_json::json!({ "nodes": [{ "a": 1 }, { "a": 2, "x": 3 }] });
        assert!(remove_at_path(&mut v, "nodes[1].x"));
        assert_eq!(v, serde_json::json!({ "nodes": [{ "a": 1 }, { "a": 2 }] }));
        assert!(!remove_at_path(&mut v, "nodes[1].x"), "already gone");
        assert!(!remove_at_path(&mut v, "nodes[7].a"));
        assert!(!remove_at_path(&mut v, "nodes.a"), "not an object");
        let mut top = serde_json::json!({ "stray": true, "keep": 1 });
        assert!(remove_at_path(&mut top, "stray"));
        assert_eq!(top, serde_json::json!({ "keep": 1 }));
    }
}
