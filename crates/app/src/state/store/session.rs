//! Wholesale replacement of the model (New / Load / Example), the text-editor
//! entry point, and model-file parsing.

use openflume_core::schema::NetworkConfig;
use openflume_core::text::{ParseError, ParseErrorSeverity, ParseErrorStage, parse_text};

use super::{Store, default_config, resolve_active};
use crate::state::canvas_layout::normalize_canvas_layout;
use crate::state::selection::Selection;
use crate::state::workspace::AppTab;

/// A `.fn` file that could not be opened.  Carries every diagnostic; the
/// message summarises the first few with line numbers where attributed.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelFileError {
    pub diagnostics: Vec<ParseError>,
}

impl std::fmt::Display for ModelFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.diagnostics.len();
        write!(
            f,
            "invalid model file ({n} error{}):",
            if n == 1 { "" } else { "s" }
        )?;
        for d in self.diagnostics.iter().take(8) {
            match d.line {
                Some(line) => write!(f, "\nline {line}: {}", d.message)?,
                None => write!(f, "\n{}", d.message)?,
            }
        }
        if n > 8 {
            write!(f, "\n… and {} more", n - 8)?;
        }
        Ok(())
    }
}

impl std::error::Error for ModelFileError {}

/// Parse a model file (the `.fn` text projection).
///
/// This is the EDITING boundary: a file opens when it decodes to a config the
/// editor can hold (unique ids, every reference resolvable) even when the
/// solver would reject it — no boundary node yet, a transient without volumes.
/// Save never refused to write such a work-in-progress model, and the editor
/// surfaces the remaining issues in the health pill.  (The TypeScript toolbar
/// additionally refused files with solver-validation errors, contradicting its
/// own parser's contract and the manual; the Rust app keeps the contract.)
/// Syntax errors, structural decode failures and dangling references fail.
/// Pure: on failure nothing is consumed, so a rejected file can never replace
/// the open model.
pub fn parse_model_file(text: &str) -> Result<NetworkConfig, ModelFileError> {
    let result = parse_text(text);
    match result.document {
        Some(doc) => Ok(doc),
        None => Err(ModelFileError {
            diagnostics: if result.errors.is_empty() {
                vec![ParseError {
                    line: None,
                    message: "no config produced".into(),
                    severity: ParseErrorSeverity::Error,
                    stage: ParseErrorStage::Decode,
                }]
            } else {
                result.errors
            },
        }),
    }
}

impl Store {
    /// New, Load and Example discard the open model.  The UI asks first when
    /// this is true (the decision recorded in the README: New confirms too).
    pub fn would_discard_work(&self) -> bool {
        self.dirty
    }

    fn replace_document(&mut self, file: NetworkConfig, dirty: bool) {
        self.push_history();
        let file = normalize_canvas_layout(&file).into_owned();
        self.adopt_file(file);
        self.clear_session();
        self.dirty = dirty;
        self.config_epoch += 1;
    }

    /// The blank network.
    pub fn new_network(&mut self) {
        self.replace_document(default_config(), false);
    }

    /// Replace the model with a freshly built template / example config (same
    /// lifecycle as `new_network`).
    pub fn new_network_from(&mut self, config: NetworkConfig) {
        self.replace_document(config, false);
    }

    /// Open an example: a session replacement that starts clean.
    pub fn load_example(&mut self, config: NetworkConfig) {
        self.replace_document(config, false);
    }

    /// Open a loaded file: a session replacement.  The replacement is itself an
    /// undo step (the old model comes back), but run history is a session
    /// matter and does not (decision on the inventory's §16.13: kept).
    pub fn load_file(&mut self, config: NetworkConfig) {
        self.replace_document(config, false);
        self.view.active_tab = AppTab::Editor;
    }

    /// Text-edit entry point.  Always retains `text` as the draft.  When the
    /// text parses AND validates, the parsed config wholesale-replaces the file
    /// as exactly ONE undo step and the canonical text is reserialised from it
    /// (a formatting-only edit is a no-op for config and history).  Otherwise
    /// config and history are untouched and the diagnostics are exposed.
    /// Returns true iff the text was applied (or already matched).
    pub fn set_model_text(&mut self, text: &str) -> bool {
        let result = parse_text(text);
        let Some(parsed) = result.config.filter(|_| result.errors.is_empty()) else {
            // Invalid in-progress text: keep the draft, expose diagnostics,
            // NEVER mutate config or history.
            self.text_draft = text.to_string();
            self.text_diagnostics = result.errors;
            return false;
        };
        let canonical = openflume_core::text::serialize_text(&parsed);
        if canonical == self.model_text {
            // Formatting-only edit: the text already denotes the current file.
            self.text_draft = self.model_text.clone();
            self.text_diagnostics.clear();
            return true;
        }
        self.push_history();
        if !self.selection.exists_in(&parsed) {
            self.selection = Selection::None;
        }
        // The text IS the file: it replaces the base network and its variant
        // list.  Keep the active variant only if the new text still defines it.
        let active = self
            .active_variant
            .clone()
            .filter(|id| parsed.variants.iter().flatten().any(|v| &v.id == id));
        // Wholesale replacement can remove groups with open tabs.
        let groups: Vec<&str> = parsed
            .groups
            .iter()
            .flatten()
            .map(|g| g.id.as_str())
            .collect();
        self.view
            .open_group_tabs
            .retain(|t| groups.contains(&t.as_str()));
        if self
            .view
            .active_group_tab
            .as_deref()
            .is_some_and(|t| !self.view.open_group_tabs.iter().any(|o| o == t))
        {
            self.view.active_group_tab = self.view.open_group_tabs.last().cloned();
        }
        let (active, config) = match resolve_active(&parsed, active.as_deref()) {
            Ok(config) => (active, config),
            Err(_) => (
                None,
                resolve_active(&parsed, None).expect("Base always resolves"),
            ),
        };
        self.config = std::sync::Arc::new(config);
        self.active_variant = active;
        self.base = std::sync::Arc::new(parsed);
        self.result_stale = true;
        self.dirty = true;
        self.revision += 1;
        self.sync_text();
        self.reconcile_selection();
        self.autosave();
        true
    }

    /// Discard any pending invalid draft: back to the canonical text.
    pub fn revert_model_text(&mut self) {
        self.text_draft = self.model_text.clone();
        self.text_diagnostics.clear();
    }
}
