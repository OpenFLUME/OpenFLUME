//! The document store: the one source of truth for the model being edited.
//!
//! It holds the model, the results of its runs (`results`), and the bridge Promote
//! uses.  Sweep jobs are deliberately NOT here: they are session-only and live in
//! [`crate::state::sweep`].  It is plain data with `&mut self` transitions: no
//! egui, no interior mutability beyond the injected [`Storage`], so every rule is
//! unit-tested without a window.
//!
//! # The file, the active variant and the resolved config
//!
//! * `base` is the FILE: the base network plus its `variants` list.  Save,
//!   autosave, undo/redo and the `.fn` text all describe the file.
//! * `active_variant` is `None` for the implicit Base variant.
//! * `config` is the RESOLVED active variant (`variants` stripped): what the
//!   canvas, inspector and (later) solver read and edit.
//!
//! **Invariant:** after every commit, `config == apply_variant(base,
//! active_variant)` and `model_text == serialize_text(base)` (except while an
//! invalid text draft is pending).  [`Store::check_invariants`] asserts it and
//! the test-suite calls it after every action.
//!
//! # Commits
//!
//! Every config mutation goes through `Store::commit_config`, which routes
//! the edit to the base (Base active) or into the active variant's patch via
//! `diff_variant` (the displayed config is then re-derived from the recorded
//! patch, never trusted from the caller), then marks the file dirty, marks any
//! displayed result stale (unless the edit provably cannot change a solver
//! answer: notes, reordering), re-serialises the canonical text and autosaves.

mod clipboard;
mod edit;
mod library;
mod place;
mod recovery;
mod results;
mod session;
mod structural;
mod variants;
mod view;

use std::collections::HashSet;
use std::sync::Arc;

use openflume_core::schema::{
    FluidModelKind, FluidPreset, FluidSpec, Meta, NetworkConfig, NodeId, Settings, SolveMode,
};
use openflume_core::text::{LineMap, ParseError, serialize_text_with_line_map};
use openflume_core::variants::{apply_variant, diff_variant};

pub use clipboard::{CLIP_FORMAT, ClipPayload};
pub use place::{Placement, blank_fluid_node, blank_solid_node};
pub use recovery::{AutosaveRecovery, KEY_CONFIG_UNREADABLE};
pub use results::{ResultsState, RunStatus, RunToFile};
pub use session::{ModelFileError, parse_model_file};
pub use structural::{DuplicateCounts, Reorderable};
pub use view::{CanvasFocusRequest, CanvasView, NewTank, PendingTool, ViewState};

use super::persistence::{KEY_CONFIG, KEY_DOCUMENT, Prefs, Storage, StorageError};
use super::selection::Selection;

/// Undo / redo depth.
pub const HISTORY_CAP: usize = 100;

pub const DEFAULT_NETWORK_NAME: &str = "Untitled network";

/// The empty model every New starts from.
pub fn default_config() -> NetworkConfig {
    NetworkConfig {
        meta: Meta::new(DEFAULT_NETWORK_NAME),
        closure_params: None,
        settings: Settings {
            mode: SolveMode::Steady,
            dt: None,
            end_time: None,
            tolerance: 1e-6,
            max_iterations: 200,
            relaxation: Some(0.9),
            gravity: None,
            momentum_flux: None,
            kinetic_energy: None,
            momentum_flux_scheme: None,
            transonic_admissibility: None,
            time_stepping: None,
            steady_solver: None,
            globalization: None,
            jacobian: None,
            certify_after_coupling: None,
            closure_fluid_state: None,
            max_outer_iterations: None,
            adaptive: None,
        },
        fluid: FluidSpec {
            model: FluidModelKind::Incompressible,
            preset: Some(FluidPreset::Water),
            params: None,
        },
        fluids: None,
        species: None,
        registers: None,
        logic: None,
        controllers: None,
        junctions: None,
        shafts: None,
        component_library: None,
        nodes: Vec::new(),
        solid_nodes: None,
        conductors: None,
        interfaces: None,
        tanks: None,
        groups: None,
        variants: None,
        notes: None,
        branches: Vec::new(),
    }
}

/// Undo/redo entry: the FILE plus which variant was active, so undo restores
/// the view as well.
#[derive(Debug, Clone, PartialEq)]
struct HistoryEntry {
    /// Shared with the store (and with neighbouring entries) until an edit
    /// replaces the store's copy: a snapshot costs a reference count.
    base: Arc<NetworkConfig>,
    active_variant: Option<String>,
}

/// Opaque handle taken when a save starts; see [`Store::mark_saved`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SaveSnapshot(u64);

pub struct Store {
    storage: Box<dyn Storage>,
    /// The file: base network + variants.  Shared, never mutated in place:
    /// every commit installs a new `Arc`, so undo entries and the UI's
    /// per-frame snapshots ([`Store::config_arc`]) share one copy.
    base: Arc<NetworkConfig>,
    /// `None` = the implicit Base variant.
    active_variant: Option<String>,
    /// The resolved active variant (shared like `base`).
    config: Arc<NetworkConfig>,
    past: Vec<HistoryEntry>,
    future: Vec<HistoryEntry>,

    selection: Selection,
    /// Node ids (fluid or solid) of the canvas multi-selection (drives
    /// "Create subnetwork", Duplicate and Repeat); separate from the single
    /// inspector `selection`.
    canvas_selection: Vec<NodeId>,

    /// Canonical `.fn` text of the file and its entity line map.
    model_text: String,
    line_map: LineMap,
    /// Text-editor buffer: equals `model_text` except while an INVALID edit is
    /// pending.
    text_draft: String,
    text_diagnostics: Vec<ParseError>,

    dirty: bool,
    /// Bumped on every config change; the save snapshot, validation cache and
    /// canvas caches key on it.
    revision: u64,
    /// A displayed result no longer matches the model.
    result_stale: bool,
    /// Bumped on wholesale replacement (New / Load / Example / variant switch):
    /// the canvas fits the view once per epoch, never on incremental edits.
    config_epoch: u64,
    /// Identity of the model SESSION: minted on wholesale replacement,
    /// unchanged across edits and variant switches.
    document_token: String,
    /// Screen-reader / status line of the last structural action.
    notice: String,
    persist_error: Option<String>,
    /// Set at boot when the stored autosave did not decode (see
    /// [`recovery`]); cleared by [`Store::dismiss_autosave_recovery`].
    autosave_recovery: Option<AutosaveRecovery>,
    /// Autosave is suspended so the unreadable autosave is not overwritten
    /// before the user has acted on the recovery banner.
    autosave_held: bool,

    pub view: ViewState,
    pub prefs: Prefs,
    results: results::ResultsState,
    /// The local component library snapshot (scanned by the platform layer).
    library: super::component_library::ComponentLibrary,
}

impl Store {
    /// Boot from storage: the autosaved model if there is one (boundary-decoded
    /// and layout-normalised), else the empty default.
    pub fn boot(storage: Box<dyn Storage>) -> Store {
        let prefs = Prefs::load(storage.as_ref());
        let (persisted, recovery) = recovery::read_autosave(storage.as_ref(), now_millis());
        let persisted =
            persisted.map(|cfg| super::canvas_layout::normalize_canvas_layout(&cfg).into_owned());
        let had_persisted = persisted.is_some();
        let base = persisted.unwrap_or_else(default_config);
        let token = had_persisted
            .then(|| storage.get(KEY_DOCUMENT))
            .flatten()
            .unwrap_or_else(|| {
                let token = mint_document_token();
                let _ = storage.set(KEY_DOCUMENT, &token);
                token
            });
        let mut store = Store::with_document(storage, prefs, base, token);
        store.autosave_held = recovery.is_some();
        store.autosave_recovery = recovery;
        store
    }

    /// A store holding `base` exactly as given (no layout normalisation, no
    /// autosave read): the constructor tests and `boot` share.
    pub fn with_document(
        storage: Box<dyn Storage>,
        prefs: Prefs,
        base: NetworkConfig,
        token: String,
    ) -> Store {
        let config = Arc::new(resolve_active(&base, None).expect("Base always resolves"));
        let (model_text, line_map) = serialize_text_with_line_map(&base);
        let mut store = Store {
            storage,
            base: Arc::new(base),
            active_variant: None,
            config,
            past: Vec::new(),
            future: Vec::new(),
            selection: Selection::None,
            canvas_selection: Vec::new(),
            text_draft: model_text.clone(),
            model_text,
            line_map,
            text_diagnostics: Vec::new(),
            dirty: false,
            revision: 0,
            result_stale: false,
            config_epoch: 0,
            document_token: token,
            notice: String::new(),
            persist_error: None,
            autosave_recovery: None,
            autosave_held: false,
            view: ViewState::default(),
            prefs,
            results: Default::default(),
            library: Default::default(),
        };
        // A reload lands where the last solve left off.
        store.restore_runs();
        store
    }

    /// A store over throwaway in-memory storage.
    pub fn in_memory() -> Store {
        Store::boot(Box::new(super::persistence::MemoryStorage::default()))
    }

    /// An in-memory store holding `config` as a clean document (tests, tools).
    pub fn in_memory_with(config: NetworkConfig) -> Store {
        Store::with_document(
            Box::new(super::persistence::MemoryStorage::default()),
            Prefs::default(),
            config,
            mint_document_token(),
        )
    }

    // ── read access ──────────────────────────────────────────────────────

    /// The resolved active variant (what the editor shows and edits).
    pub fn config(&self) -> &NetworkConfig {
        &self.config
    }
    /// The resolved active variant as a shared snapshot: a reference count,
    /// not a copy.  It stays valid (and unchanged) across later edits.
    pub fn config_arc(&self) -> Arc<NetworkConfig> {
        Arc::clone(&self.config)
    }
    /// The file: base network + variant list.
    pub fn base(&self) -> &NetworkConfig {
        &self.base
    }
    pub fn active_variant(&self) -> Option<&str> {
        self.active_variant.as_deref()
    }
    pub fn selection(&self) -> &Selection {
        &self.selection
    }
    pub fn canvas_selection(&self) -> &[NodeId] {
        &self.canvas_selection
    }
    pub fn model_text(&self) -> &str {
        &self.model_text
    }
    pub fn line_map(&self) -> &LineMap {
        &self.line_map
    }
    pub fn text_draft(&self) -> &str {
        &self.text_draft
    }
    pub fn text_diagnostics(&self) -> &[ParseError] {
        &self.text_diagnostics
    }
    pub fn dirty(&self) -> bool {
        self.dirty
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn result_stale(&self) -> bool {
        self.result_stale
    }
    pub fn config_epoch(&self) -> u64 {
        self.config_epoch
    }
    pub fn document_token(&self) -> &str {
        &self.document_token
    }
    pub fn notice(&self) -> &str {
        &self.notice
    }
    pub fn set_notice(&mut self, notice: impl Into<String>) {
        self.notice = notice.into();
    }
    pub fn persist_error(&self) -> Option<&str> {
        self.persist_error.as_deref()
    }
    /// The unreadable-autosave record from boot, until dismissed.
    pub fn autosave_recovery(&self) -> Option<&AutosaveRecovery> {
        self.autosave_recovery.as_ref()
    }
    /// True while autosave is suspended to protect an unreadable autosave.
    pub fn autosave_held(&self) -> bool {
        self.autosave_held
    }
    /// The user acted on the recovery banner: forget it and resume autosave
    /// (the next commit overwrites the original key; the backup key stays).
    pub fn dismiss_autosave_recovery(&mut self) {
        self.autosave_recovery = None;
        self.autosave_held = false;
    }
    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }
    pub fn undo_depth(&self) -> usize {
        self.past.len()
    }
    pub fn redo_depth(&self) -> usize {
        self.future.len()
    }
    /// Storage handle, for the platform layer's own persisted values.
    pub fn storage(&self) -> &dyn Storage {
        self.storage.as_ref()
    }

    /// True when the text buffer is the canonical text of the model (no
    /// invalid draft pending, nothing unapplied).
    pub fn text_is_canonical(&self) -> bool {
        self.text_draft == self.model_text && self.text_diagnostics.is_empty()
    }

    /// Assert the store's structural invariants (used by tests after every
    /// action; cheap enough to call in debug builds).
    pub fn check_invariants(&self) -> Result<(), String> {
        let spec = self
            .active_variant
            .as_deref()
            .and_then(|id| self.base.variants.iter().flatten().find(|v| v.id == id));
        if self.active_variant.is_some() && spec.is_none() {
            return Err("active variant does not exist in the file".into());
        }
        let resolved = apply_variant(&self.base, spec).map_err(|e| e.to_string())?;
        if resolved != *self.config {
            return Err("config != apply_variant(base, active)".into());
        }
        if self.text_diagnostics.is_empty()
            && self.model_text != openflume_core::text::serialize_text(&self.base)
        {
            return Err("model_text != serialize_text(base)".into());
        }
        Ok(())
    }

    // ── internals shared by the action modules ───────────────────────────

    fn spec_of<'a>(
        base: &'a NetworkConfig,
        id: Option<&str>,
    ) -> Option<&'a openflume_core::schema::VariantSpec> {
        id.and_then(|id| base.variants.iter().flatten().find(|v| v.id == id))
    }

    /// Snapshot the pre-mutation FILE onto the undo stack.
    fn push_history(&mut self) {
        self.past.push(HistoryEntry {
            base: self.base.clone(),
            active_variant: self.active_variant.clone(),
        });
        if self.past.len() > HISTORY_CAP {
            self.past.remove(0);
        }
        self.future.clear();
    }

    /// Derived-text sync, applied by EVERY successful config-mutation path.
    fn sync_text(&mut self) {
        let (text, line_map) = serialize_text_with_line_map(&self.base);
        self.model_text = text.clone();
        self.line_map = line_map;
        self.text_draft = text;
        self.text_diagnostics.clear();
    }

    /// Write the file through the injected storage (see the autosave policy in
    /// [`super::persistence`]).
    fn autosave(&mut self) {
        self.release_autosave_hold_on_user_action();
        if self.autosave_held {
            return;
        }
        let result = serde_json::to_string(&self.base)
            .map_err(|e| StorageError(e.to_string()))
            .and_then(|json| self.storage.set(KEY_CONFIG, &json));
        self.persist_error = result.err().map(|e| e.0);
    }

    /// Persist the current file now (explicit; every commit already does).
    pub fn persist(&mut self) {
        self.autosave();
    }

    /// Every autosave follows a user action (an edit, undo, New, Load, …): the
    /// user choosing to work on the open model.  Once the unreadable autosave is safe under its backup
    /// key, that choice resumes autosave; without a backup only an explicit
    /// dismissal of the banner does (the original key is then the only copy).
    fn release_autosave_hold_on_user_action(&mut self) {
        if self.autosave_held
            && self
                .autosave_recovery
                .as_ref()
                .is_some_and(|r| r.backup_key.is_some())
        {
            self.autosave_held = false;
        }
    }

    /// Common tail for every config mutation (see the module docs).  `cfg` is
    /// the RESOLVED network being edited.  Returns false — leaving everything
    /// untouched — when the edit cannot be recorded in the active variant's
    /// patch (never expected; a notice explains it if it happens).
    ///
    /// `stale: false` is reserved for edits that provably cannot change a solver
    /// answer (notes and pure reordering, both excluded from the provenance
    /// hash); marking results stale for those would train users to ignore the
    /// staleness signal.
    fn commit_config(&mut self, cfg: NetworkConfig, stale: bool) -> bool {
        let (next_base, next_config) = match self.active_variant.clone() {
            None => {
                // Editing Base: the edited network IS the new file body; carry
                // the variant list across (it is not part of the resolved
                // config).
                let mut next_base = cfg.clone();
                next_base.variants = self.base.variants.clone();
                (Arc::new(next_base), Arc::new(cfg))
            }
            Some(active) => {
                // Editing a variant: re-record its patch against the unchanged
                // base.  `meta` identifies the file rather than the network,
                // so it is the one edit that lands in the base even while a
                // variant is active.
                let Ok(base_only) = apply_variant(&self.base, None) else {
                    return false;
                };
                let patch = diff_variant(&base_only, &cfg);
                let mut next_base = NetworkConfig::clone(&self.base);
                next_base.meta = cfg.meta.clone();
                for v in next_base.variants.iter_mut().flatten() {
                    if v.id == active {
                        v.patch = patch.clone();
                    }
                }
                // Invariant: what is displayed is what the file can reproduce.
                // Deriving the resolved config from the recorded patch (rather
                // than trusting `cfg`) guarantees an edit the patch cannot
                // express is never shown as though it had been saved.
                match resolve_active(&next_base, Some(&active)) {
                    Ok(resolved) => (Arc::new(next_base), Arc::new(resolved)),
                    Err(e) => {
                        self.notice = format!("Edit could not be recorded in the variant: {e}");
                        return false;
                    }
                }
            }
        };
        self.base = next_base;
        self.config = next_config;
        self.dirty = true;
        self.revision += 1;
        if stale {
            self.result_stale = true;
        }
        self.sync_text();
        self.autosave();
        true
    }

    /// Replace the whole session: a new file becomes the base, Base the active
    /// variant, and derived text / persistence follow.  Used by every
    /// wholesale replacement (new / load / example / template).
    fn adopt_file(&mut self, file: NetworkConfig) {
        self.config = Arc::new(resolve_active(&file, None).expect("Base always resolves"));
        self.base = Arc::new(file);
        self.active_variant = None;
        self.revision += 1;
        self.sync_text();
        self.autosave();
    }

    /// Everything a new model must forget.
    fn clear_session(&mut self) {
        self.document_token = mint_document_token();
        let _ = self.storage.set(KEY_DOCUMENT, &self.document_token);
        self.selection = Selection::None;
        self.canvas_selection.clear();
        self.view.reset_for_new_document();
        self.dirty = false;
        self.clear_results_session();
    }

    /// All fluid- and solid-node ids (one id namespace).
    fn node_id_set(&self) -> HashSet<NodeId> {
        self.config
            .nodes
            .iter()
            .map(|n| n.id.clone())
            .chain(
                self.config
                    .solid_nodes
                    .iter()
                    .flatten()
                    .map(|n| n.id.clone()),
            )
            .collect()
    }
}

/// The network the UI should be editing for a given file + variant.
fn resolve_active(
    base: &NetworkConfig,
    id: Option<&str>,
) -> Result<NetworkConfig, openflume_core::variants::VariantError> {
    apply_variant(base, Store::spec_of(base, id))
}

fn now_millis() -> u64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn mint_document_token() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let millis = now_millis();
    // Two tokens minted in the same millisecond still differ.
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    super::ids::new_document_token(
        millis,
        millis.rotate_left(17) ^ seq.wrapping_mul(0x9E37_79B9_7F4A_7C15),
    )
}
