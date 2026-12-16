//! Loading and saving models: the `.fn` text format and the JSON config.

use std::io::Read;
use std::path::{Path, PathBuf};

use openflume_core::config::decode_network_config_str;
use openflume_core::schema::NetworkConfig;
use openflume_core::text::{ParseErrorSeverity, ParseErrorStage, parse_text, serialize_text};
use openflume_core::validate::validate_network;

use crate::error::ModelError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// The `.fn` line-oriented text projection.
    Fn,
    /// The persisted `NetworkConfig` JSON.
    Json,
}

impl Format {
    /// `.json` → JSON, `.fn` → text; anything else (stdin, no extension) is
    /// sniffed: a document starting with `{` is JSON.
    pub fn detect(path: Option<&Path>, text: &str) -> Format {
        let ext = path
            .and_then(Path::extension)
            .map(|e| e.to_string_lossy().to_lowercase());
        match ext.as_deref() {
            Some("json") => Format::Json,
            Some("fn") => Format::Fn,
            _ if text.trim_start().starts_with('{') => Format::Json,
            _ => Format::Fn,
        }
    }
}

/// A decoded model plus the semantic validation errors it carries.
///
/// A model with validation errors still loads (so `validate` can list every
/// problem and the editor can reopen a work in progress); solving requires
/// `issues` to be empty.
#[derive(Debug, Clone)]
pub struct LoadedModel {
    pub config: NetworkConfig,
    pub issues: Vec<String>,
}

/// Decode `text` in the given format.
///
/// For `.fn`, the issues are the parser's semantic-stage errors, prefixed with
/// their line number when the parser located them; for JSON they are
/// `validate_network`'s messages.
pub fn load_str(text: &str, format: Format) -> Result<LoadedModel, ModelError> {
    match format {
        Format::Json => {
            let config = decode_network_config_str(text)?;
            let issues = validate_network(&config);
            Ok(LoadedModel { config, issues })
        }
        Format::Fn => {
            let parsed = parse_text(text);
            let errors: Vec<_> = parsed
                .errors
                .into_iter()
                .filter(|e| e.severity == ParseErrorSeverity::Error)
                .collect();
            let Some(document) = parsed.document else {
                return Err(ModelError::Parse(errors));
            };
            // With a document the remaining errors are all semantic: the
            // text decoded but is not (yet) solvable.
            debug_assert!(errors.iter().all(|e| e.stage == ParseErrorStage::Validate));
            let issues = errors
                .into_iter()
                .map(|e| match e.line {
                    Some(line) => format!("line {line}: {}", e.message),
                    None => e.message,
                })
                .collect();
            Ok(LoadedModel {
                config: document,
                issues,
            })
        }
    }
}

/// Read a model from `path` (`-` is stdin; the format is sniffed there).
pub fn load_path(path: &Path) -> Result<LoadedModel, ModelError> {
    let (text, fmt_path) = read_input(path)?;
    load_str(&text, Format::detect(fmt_path, &text))
}

/// Read the text of `path`, or of stdin for `-`.
pub fn read_input(path: &Path) -> Result<(String, Option<&Path>), ModelError> {
    if path == Path::new("-") {
        let mut text = String::new();
        std::io::stdin()
            .read_to_string(&mut text)
            .map_err(|source| ModelError::Io {
                path: PathBuf::from("<stdin>"),
                source,
            })?;
        return Ok((text, None));
    }
    let text = std::fs::read_to_string(path).map_err(|source| ModelError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    Ok((text, Some(path)))
}

/// The `.fn` text of a config.
#[must_use]
pub fn to_fn(config: &NetworkConfig) -> String {
    serialize_text(config)
}

/// The pretty-printed JSON of a config (one trailing newline).
#[must_use]
pub fn to_json(config: &NetworkConfig) -> String {
    let mut text = serde_json::to_string_pretty(config).expect("a NetworkConfig serialises");
    text.push('\n');
    text
}
