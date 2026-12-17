//! Persistence seam.  The state layer only knows a string key/value
//! [`Storage`]; `platform` supplies the native (files in the config dir) and
//! web (`localStorage`) implementations, tests use [`MemoryStorage`].
//!
//! # Autosave policy
//!
//! "Every edit is saved": every config commit, undo, redo, New, Load and
//! Example writes the whole FILE (`base` network including its variants)
//! through [`Storage::set`] synchronously, un-debounced, exactly as the web
//! build always has.  Commits happen once per gesture (a drag end, a field
//! commit), never per frame, so the write rate is bounded by user actions.
//! Native storage writes atomically (temp file + rename) so a crash mid-write
//! cannot corrupt the autosave.  A failed write is not fatal: it is recorded
//! (`Store::persist_error`) and surfaced by the UI, and the in-memory model is
//! unaffected.  An autosave that does not decode at boot is backed up and
//! never silently overwritten (see `store::recovery`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use super::units::UnitPreferences;

/// Key names are the ones the web build used, so a browser profile keeps its
/// autosave across the TypeScript → Rust switch.
pub const KEY_CONFIG: &str = "fluids-network-config-v1";
pub const KEY_DOCUMENT: &str = "fluids-network-document-v1";
pub const KEY_UNITS: &str = "fluids-network-units-v1";
pub const KEY_SIGFIGS: &str = "fluids-network-sigfigs-v1";
pub const KEY_SHOW_LABELS: &str = "fluids-network-show-labels-v1";
pub const KEY_CANVAS_VISIBILITY: &str = "fluids-network-canvas-visibility-v1";
pub const KEY_GLOBAL_MAP: &str = "fluids-network-global-map-v1";
/// The canvas background grid (2D) and ground grid (3D), shown or hidden.
pub const KEY_SHOW_GRID: &str = "fluids-network-show-grid-v1";
/// The component type a port drag creates (the last one used).
pub const KEY_LAST_COMPONENT: &str = "fluids-network-last-component-v1";
/// Results mirror (`openflume.runs/1`); written by the results phase.
pub const KEY_RUNS: &str = "fluids-network-runs-v1";
/// Trusted embedded-component source hashes; written by the run phase.
pub const KEY_TRUSTED_COMPONENTS: &str = "fluids-network-trusted-component-sources-v1";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct StorageError(pub String);

pub trait Storage {
    fn get(&self, key: &str) -> Option<String>;
    fn set(&self, key: &str, value: &str) -> Result<(), StorageError>;
    fn remove(&self, key: &str);
}

/// In-memory storage: tests, and the fallback when no platform storage exists.
/// Clones share one backing map, as handles onto one disk or `localStorage`
/// would (the [`Storage`] trait takes `&self` for that reason).  Every borrow
/// of the map lasts one map operation, so none can overlap.
#[derive(Debug, Clone, Default)]
pub struct MemoryStorage {
    map: Rc<RefCell<HashMap<String, String>>>,
}

impl Storage for MemoryStorage {
    fn get(&self, key: &str) -> Option<String> {
        self.map.borrow().get(key).cloned()
    }
    fn set(&self, key: &str, value: &str) -> Result<(), StorageError> {
        self.map
            .borrow_mut()
            .insert(key.to_string(), value.to_string());
        Ok(())
    }
    fn remove(&self, key: &str) {
        self.map.borrow_mut().remove(key);
    }
}

/// Which element / connection kinds the canvas draws: a pure viewing filter,
/// never part of the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CanvasVisibility {
    pub fluid_nodes: bool,
    pub thermal_nodes: bool,
    pub fluid_branches: bool,
    pub conduction: bool,
    pub convection: bool,
    pub radiation: bool,
}

/// Default: everything shown (the toggle is opt-out).  `serde(default)` makes a
/// preference persisted by an older build keep a later-added kind shown.
impl Default for CanvasVisibility {
    fn default() -> Self {
        CanvasVisibility {
            fluid_nodes: true,
            thermal_nodes: true,
            fluid_branches: true,
            conduction: true,
            convection: true,
            radiation: true,
        }
    }
}

impl CanvasVisibility {
    pub fn all_shown(&self) -> bool {
        *self == CanvasVisibility::default()
    }
}

/// Persisted UI preferences (never part of the model).
#[derive(Debug, Clone, PartialEq)]
pub struct Prefs {
    pub units: UnitPreferences,
    pub sig_figs: usize,
    pub show_labels: bool,
    pub canvas_visibility: CanvasVisibility,
    pub global_map_open: bool,
    /// The canvas grid: the 2D background grid and the 3D ground grid.
    pub show_grid: bool,
    /// The branch type the last connection created or was changed to: what a
    /// port drag creates next (`None`: a pipe).
    pub last_component: Option<String>,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            units: UnitPreferences::default(),
            sig_figs: 4,
            show_labels: true,
            canvas_visibility: CanvasVisibility::default(),
            global_map_open: false,
            show_grid: true,
            last_component: None,
        }
    }
}

impl Prefs {
    /// Missing or unreadable values fall back to the defaults.
    pub fn load(storage: &dyn Storage) -> Prefs {
        let mut prefs = Prefs::default();
        if let Some(stored) = storage
            .get(KEY_UNITS)
            .and_then(|raw| serde_json::from_str::<UnitPreferences>(&raw).ok())
        {
            prefs.units = UnitPreferences::merged_over_si(stored);
        }
        if let Some(n) = storage
            .get(KEY_SIGFIGS)
            .and_then(|raw| raw.trim().parse::<usize>().ok())
            && (3..=6).contains(&n)
        {
            prefs.sig_figs = n;
        }
        prefs.show_labels = storage.get(KEY_SHOW_LABELS).as_deref() != Some("0");
        if let Some(v) = storage
            .get(KEY_CANVAS_VISIBILITY)
            .and_then(|raw| serde_json::from_str::<CanvasVisibility>(&raw).ok())
        {
            prefs.canvas_visibility = v;
        }
        prefs.global_map_open = storage.get(KEY_GLOBAL_MAP).as_deref() == Some("1");
        prefs.show_grid = storage.get(KEY_SHOW_GRID).as_deref() != Some("0");
        prefs.last_component = storage
            .get(KEY_LAST_COMPONENT)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        prefs
    }

    pub fn save_units(&self, storage: &dyn Storage) {
        if let Ok(json) = serde_json::to_string(&self.units) {
            let _ = storage.set(KEY_UNITS, &json);
        }
    }
    pub fn save_sig_figs(&self, storage: &dyn Storage) {
        let _ = storage.set(KEY_SIGFIGS, &self.sig_figs.to_string());
    }
    pub fn save_show_labels(&self, storage: &dyn Storage) {
        let _ = storage.set(KEY_SHOW_LABELS, if self.show_labels { "1" } else { "0" });
    }
    pub fn save_canvas_visibility(&self, storage: &dyn Storage) {
        if let Ok(json) = serde_json::to_string(&self.canvas_visibility) {
            let _ = storage.set(KEY_CANVAS_VISIBILITY, &json);
        }
    }
    pub fn save_global_map(&self, storage: &dyn Storage) {
        let _ = storage.set(KEY_GLOBAL_MAP, if self.global_map_open { "1" } else { "0" });
    }
    pub fn save_show_grid(&self, storage: &dyn Storage) {
        let _ = storage.set(KEY_SHOW_GRID, if self.show_grid { "1" } else { "0" });
    }
    pub fn save_last_component(&self, storage: &dyn Storage) {
        let _ = storage.set(
            KEY_LAST_COMPONENT,
            self.last_component.as_deref().unwrap_or(""),
        );
    }
}
