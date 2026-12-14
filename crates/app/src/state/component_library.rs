//! The local component library (port of `src/ui/componentLibrary.ts`; inventory §12).
//!
//! User components are Rhai scripts (`*.component.rhai`, see `docs/usercode.md`).
//! A *library* is whatever [`Platform::scan_library`](crate::platform::Platform)
//! finds: a directory natively, the bundled components plus the user's stored
//! imports on the web.  This module is pure data: parsing a source into a
//! [`LocalComponent`], the palette tool ids, embedding a component into a
//! model, drift detection and descriptor resolution.  It never touches a
//! file; trust and preflight live in [`super::component_trust`], authoring in
//! [`super::component_authoring`].
//!
//! Discovery reads *metadata only*: [`compile_user_component`] runs the
//! script's top level once (to obtain `metadata`) inside the sandboxed
//! engine, which is deterministic, bounded and cannot reach the file system or
//! network; `pressure_drop` / `heat` are never called.

use std::collections::HashSet;

use indexmap::IndexMap;
use openflume_core::schema::{
    BranchComponent, ComponentSourceFormat, NetworkConfig, Param, UserComponentLibraryEntry,
    UserComponentMetadata,
};
use openflume_core::usercode::sandbox::compile_user_component;

use super::persistence::Storage;
use super::provenance::{fnv1a64_hex, js_str_cmp};

/// Every library file ends in this.
pub const COMPONENT_SUFFIX: &str = ".component.rhai";

/// Storage key of the user's stored component files (web imports; a native
/// build that cannot write a library directory could use it too).
pub const KEY_USER_COMPONENTS: &str = "fluids-network-user-components-v1";
/// Storage key of the native library-directory preference.
pub const KEY_LIBRARY_DIR: &str = "fluids-network-library-dir-v1";

/// Environment variable naming the native library directory.
pub const LIBRARY_DIR_ENV: &str = "LIBRARY_DIR";
/// The native default, relative to the working directory.
pub const DEFAULT_LIBRARY_DIR: &str = "library/components";

/// Largest component source a created or imported file may have (256 KiB, the
/// per-file scan limit and the companion server's request-body cap).
pub const MAX_COMPONENT_SOURCE_BYTES: usize =
    super::library_scan::MAX_COMPONENT_FILE_BYTES as usize;

/// A file as discovered, before its source is parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalComponentSource {
    pub path: String,
    pub source: String,
    /// ISO-8601 modification time when the source has one.
    pub modified_at: Option<String>,
}

/// What a platform's scan returns: sources plus the reasons files were skipped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LibraryScan {
    pub entries: Vec<LocalComponentSource>,
    pub warnings: Vec<String>,
}

/// A parsed library component.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalComponent {
    pub path: String,
    pub source: String,
    pub modified_at: Option<String>,
    /// `metadata.name`: the key network branches reference.
    pub key: String,
    pub metadata: UserComponentMetadata,
    /// FNV-1a/64 of the source: a display identity for drift labels, NOT a
    /// trust decision (see [`super::component_trust`]).
    pub hash: String,
}

impl LocalComponent {
    /// The label shown in menus: `metadata.label`, else the key.
    pub fn display_label(&self) -> &str {
        match self.metadata.label.as_deref() {
            Some(label) if !label.is_empty() => label,
            _ => &self.key,
        }
    }

    /// The entry embedded into a model's `componentLibrary`.
    pub fn library_entry(&self) -> UserComponentLibraryEntry {
        UserComponentLibraryEntry {
            code: self.source.clone(),
            format: Some(ComponentSourceFormat::DefineComponent),
            description: None,
            metadata: Some(self.metadata.clone()),
        }
    }
}

/// Parse one source.  Errors name the file.
pub fn parse_local_component(
    path: &str,
    source: &str,
    modified_at: Option<String>,
) -> Result<LocalComponent, String> {
    let definition =
        compile_user_component(source, path).map_err(|e| format!("{path}: {}", e.message))?;
    let metadata = definition.metadata;
    let key = metadata.name.trim();
    let key = if key.is_empty() { path } else { key }.to_string();
    Ok(LocalComponent {
        path: path.to_string(),
        source: source.to_string(),
        modified_at,
        key,
        metadata,
        hash: component_source_hash(source),
    })
}

/// FNV-1a/64 display identity of a source.
pub fn component_source_hash(source: &str) -> String {
    fnv1a64_hex(source)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibraryStatus {
    /// Not scanned yet.
    #[default]
    Idle,
    Ready,
    /// The scan itself failed (see [`ComponentLibrary::error`]); the last good
    /// listing is retained.
    Unavailable,
}

/// A snapshot of the library the editor offers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ComponentLibrary {
    pub status: LibraryStatus,
    /// Sorted by key, then path; one per key.
    pub components: Vec<LocalComponent>,
    /// Skipped files and shadowed keys, for display.
    pub warnings: Vec<String>,
    pub error: Option<String>,
    /// Where the components come from, for display ("library/components", …).
    pub location: String,
}

impl ComponentLibrary {
    /// Build a snapshot from a scan.  A malformed file never hides the rest of
    /// the library: it is skipped and reported as a warning.  When two files
    /// declare one key the first by path wins and the other is reported.
    pub fn from_scan(scan: LibraryScan, location: impl Into<String>) -> ComponentLibrary {
        let mut warnings = scan.warnings;
        let mut parsed = Vec::new();
        for entry in scan.entries {
            match parse_local_component(&entry.path, &entry.source, entry.modified_at) {
                Ok(component) => parsed.push(component),
                Err(e) => warnings.push(format!("Skipped {e}")),
            }
        }
        parsed.sort_by(|a, b| {
            js_str_cmp(&a.key.to_lowercase(), &b.key.to_lowercase())
                .then_with(|| js_str_cmp(&a.key, &b.key))
                .then_with(|| js_str_cmp(&a.path, &b.path))
        });
        let mut components: Vec<LocalComponent> = Vec::new();
        for component in parsed {
            match components.last() {
                Some(prev) if prev.key == component.key => warnings.push(format!(
                    "{} declares the key \"{}\" already used by {}; skipped.",
                    component.path, component.key, prev.path
                )),
                _ => components.push(component),
            }
        }
        ComponentLibrary {
            status: LibraryStatus::Ready,
            components,
            warnings,
            error: None,
            location: location.into(),
        }
    }

    /// A failed scan keeps the previous listing, like the web client did when
    /// the companion server went away.
    pub fn unavailable(&self, error: impl Into<String>) -> ComponentLibrary {
        ComponentLibrary {
            status: LibraryStatus::Unavailable,
            error: Some(error.into()),
            ..self.clone()
        }
    }

    pub fn find(&self, key: &str) -> Option<&LocalComponent> {
        self.components.iter().find(|c| c.key == key)
    }

    pub fn has_key(&self, key: &str) -> bool {
        self.find(key).is_some()
    }

    pub fn has_path(&self, path: &str) -> bool {
        self.components.iter().any(|c| c.path == path)
    }
}

// ── palette tools ─────────────────────────────────────────────────────────

const LOCAL_TOOL_PREFIX: &str = "userComponent:";

/// `encodeURIComponent`.
fn encode_uri_component(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            )
        {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// `decodeURIComponent`; `None` for malformed escapes or invalid UTF-8.
fn decode_uri_component(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = text.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The armed-tool id of a library component (`userComponent:<encoded key>`).
pub fn local_component_tool_id(key: &str) -> String {
    format!("{LOCAL_TOOL_PREFIX}{}", encode_uri_component(key))
}

pub fn local_component_key_from_tool(tool: &str) -> Option<String> {
    decode_uri_component(tool.strip_prefix(LOCAL_TOOL_PREFIX)?)
}

pub fn local_component_for_tool<'a>(
    tool: Option<&str>,
    components: &'a [LocalComponent],
) -> Option<&'a LocalComponent> {
    let key = local_component_key_from_tool(tool?)?;
    components.iter().find(|c| c.key == key)
}

#[derive(Debug, Clone, PartialEq)]
pub enum ResolvedTool<'a> {
    None,
    Builtin(&'a str),
    Local(&'a LocalComponent),
    /// A library tool whose component is no longer in the library.
    StaleLocal(Option<String>),
}

pub fn resolve_branch_tool<'a>(
    tool: Option<&'a str>,
    components: &'a [LocalComponent],
) -> ResolvedTool<'a> {
    let Some(tool) = tool.filter(|t| !t.is_empty()) else {
        return ResolvedTool::None;
    };
    if !tool.starts_with(LOCAL_TOOL_PREFIX) {
        return ResolvedTool::Builtin(tool);
    }
    let key = local_component_key_from_tool(tool);
    match key
        .as_deref()
        .and_then(|k| components.iter().find(|c| c.key == k))
    {
        Some(component) => ResolvedTool::Local(component),
        None => ResolvedTool::StaleLocal(key),
    }
}

/// A new instance of a library component: the declared parameter defaults and
/// an `area` of 0.001 m², as the TypeScript chooser created them.
pub fn component_instance_defaults(component: &LocalComponent) -> BranchComponent {
    BranchComponent::UserComponent {
        component: component.key.clone(),
        params: Some(declared_defaults(&component.metadata, None)),
        area: Some(Param::Value(0.001)),
    }
}

/// `{ name: current[name] ?? default }` for every declared parameter, in
/// declaration order.
pub fn declared_defaults(
    metadata: &UserComponentMetadata,
    current: Option<&IndexMap<String, f64>>,
) -> IndexMap<String, f64> {
    metadata
        .params
        .iter()
        .flatten()
        .map(|p| {
            (
                p.name.clone(),
                current
                    .and_then(|c| c.get(&p.name))
                    .copied()
                    .unwrap_or(p.default),
            )
        })
        .collect()
}

// ── embedding and drift ──────────────────────────────────────────────────

/// Keys of the library components the branches reference, sorted.
pub fn referenced_component_keys(config: &NetworkConfig) -> Vec<String> {
    let mut keys: Vec<String> = config
        .branches
        .iter()
        .filter_map(|b| match &b.component {
            BranchComponent::UserComponent { component, .. } => Some(component.clone()),
            _ => None,
        })
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    keys.sort_by(|a, b| js_str_cmp(a, b));
    keys
}

/// Add only local definitions that are referenced and not already embedded
/// (existing embedded source is retained, never silently replaced).  Returns
/// the referenced keys that are neither embedded nor in the library.
pub fn embed_referenced_components(
    config: &mut NetworkConfig,
    components: &[LocalComponent],
) -> Vec<String> {
    let mut missing = Vec::new();
    for key in referenced_component_keys(config) {
        if config
            .component_library
            .as_ref()
            .is_some_and(|l| l.contains_key(&key))
        {
            continue;
        }
        match components.iter().find(|c| c.key == key) {
            Some(local) => {
                config
                    .component_library
                    .get_or_insert_with(Default::default)
                    .insert(key, local.library_entry());
            }
            None => missing.push(key),
        }
    }
    missing
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DescriptorSource {
    Embedded,
    Local,
    Missing,
}

/// What the property editor knows about a referenced component.
#[derive(Debug, Clone, PartialEq)]
pub struct UserComponentDescriptor {
    pub key: String,
    pub metadata: Option<UserComponentMetadata>,
    pub source: DescriptorSource,
    /// The embedded copy differs from the library's.
    pub drift: bool,
    pub local: Option<LocalComponent>,
    pub error: Option<String>,
}

/// Resolve editor metadata without letting mutable local code redefine an
/// embedded branch.  Property editors read the descriptor and never execute
/// embedded source while rendering.
pub fn resolve_user_component_descriptor(
    key: &str,
    library: Option<&IndexMap<String, UserComponentLibraryEntry>>,
    components: &[LocalComponent],
) -> UserComponentDescriptor {
    let local = components.iter().find(|c| c.key == key);
    if let Some(embedded) = library.and_then(|l| l.get(key)) {
        return UserComponentDescriptor {
            key: key.to_string(),
            metadata: embedded.metadata.clone(),
            source: DescriptorSource::Embedded,
            drift: local.is_some_and(|l| l.source != embedded.code),
            local: local.cloned(),
            error: embedded.metadata.is_none().then(|| {
                "Embedded component has no stored metadata; update explicitly from the local \
                 library to edit parameters."
                    .to_string()
            }),
        };
    }
    match local {
        Some(l) => UserComponentDescriptor {
            key: key.to_string(),
            metadata: Some(l.metadata.clone()),
            source: DescriptorSource::Local,
            drift: false,
            local: Some(l.clone()),
            error: None,
        },
        None => UserComponentDescriptor {
            key: key.to_string(),
            metadata: None,
            source: DescriptorSource::Missing,
            drift: false,
            local: None,
            error: None,
        },
    }
}

// ── bundled and stored sources (web library; shared with native imports) ──

/// The components shipped with the app (`library/components/*.component.rhai`),
/// embedded so the web build has a library without a companion server.
pub fn bundled_sources() -> Vec<(&'static str, &'static str)> {
    vec![
        (
            "dome-regulator.component.rhai",
            include_str!("../../../../library/components/dome-regulator.component.rhai"),
        ),
        (
            "example-resistance.component.rhai",
            include_str!("../../../../library/components/example-resistance.component.rhai"),
        ),
        (
            "heated-resistance.component.rhai",
            include_str!("../../../../library/components/heated-resistance.component.rhai"),
        ),
        (
            "re-k-factor.component.rhai",
            include_str!("../../../../library/components/re-k-factor.component.rhai"),
        ),
    ]
}

/// A library file name could not be created.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LibraryCreateError {
    #[error("Invalid component file name \"{0}\".")]
    InvalidName(String),
    /// A file or key with this name exists; nothing was overwritten.
    #[error("{0}")]
    Duplicate(String),
    #[error("The component source is {0} bytes, over the {MAX_COMPONENT_SOURCE_BYTES}-byte limit.")]
    TooLarge(usize),
    #[error("Saving components is unavailable here: {0}")]
    Unavailable(String),
    #[error("Could not save the component: {0}")]
    Io(String),
}

/// `^[a-z0-9]+(-[a-z0-9]+)*$`, at most 64 characters: a slug that can never
/// escape the library root.
pub fn is_valid_component_file_name(stem: &str) -> bool {
    !stem.is_empty()
        && stem.len() <= 64
        && stem.split('-').all(|segment| {
            !segment.is_empty()
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// Common pre-checks of every create path.
pub fn check_new_component(stem: &str, source: &str) -> Result<(), LibraryCreateError> {
    if !is_valid_component_file_name(stem) {
        return Err(LibraryCreateError::InvalidName(stem.to_string()));
    }
    if source.len() > MAX_COMPONENT_SOURCE_BYTES {
        return Err(LibraryCreateError::TooLarge(source.len()));
    }
    Ok(())
}

fn duplicate(path: &str) -> LibraryCreateError {
    LibraryCreateError::Duplicate(format!("Component \"{path}\" already exists."))
}

fn read_stored(storage: &dyn Storage) -> IndexMap<String, String> {
    storage
        .get(KEY_USER_COMPONENTS)
        .and_then(|raw| serde_json::from_str::<IndexMap<String, String>>(&raw).ok())
        .unwrap_or_default()
}

/// Bundled components plus the user's stored imports, bounded like a directory
/// scan.
pub fn scan_bundled_and_stored(storage: &dyn Storage) -> LibraryScan {
    use super::library_scan::{Candidate, CandidateSet, ScanLimits};
    let mut set = CandidateSet::new(ScanLimits::default());
    for (name, source) in bundled_sources() {
        set.push(Candidate {
            rel: name.to_string(),
            size: source.len() as u64,
            payload: source.to_string(),
        });
    }
    for (name, source) in read_stored(storage) {
        set.push(Candidate {
            rel: name,
            size: source.len() as u64,
            payload: source,
        });
    }
    set.finish(|c| Some((c.payload.clone(), None)))
}

/// Store a new component under `<stem>.component.rhai`, refusing to replace a
/// bundled or stored one.
pub fn create_stored_component(
    storage: &dyn Storage,
    stem: &str,
    source: &str,
) -> Result<LocalComponentSource, LibraryCreateError> {
    check_new_component(stem, source)?;
    let path = format!("{stem}{COMPONENT_SUFFIX}");
    let mut stored = read_stored(storage);
    if stored.contains_key(&path) || bundled_sources().iter().any(|(n, _)| *n == path) {
        return Err(duplicate(&path));
    }
    stored.insert(path.clone(), source.to_string());
    let json = serde_json::to_string(&stored).map_err(|e| LibraryCreateError::Io(e.to_string()))?;
    storage
        .set(KEY_USER_COMPONENTS, &json)
        .map_err(|e| LibraryCreateError::Io(e.0))?;
    Ok(LocalComponentSource {
        path,
        source: source.to_string(),
        modified_at: None,
    })
}

/// Remove a stored component (bundled ones cannot be removed).
pub fn remove_stored_component(storage: &dyn Storage, path: &str) -> bool {
    let mut stored = read_stored(storage);
    if stored.shift_remove(path).is_none() {
        return false;
    }
    match serde_json::to_string(&stored) {
        Ok(json) => storage.set(KEY_USER_COMPONENTS, &json).is_ok(),
        Err(_) => false,
    }
}

/// Is this path one of the app's bundled components?
pub fn is_bundled_path(path: &str) -> bool {
    bundled_sources().iter().any(|(n, _)| *n == path)
}

/// Check a file the user picked for import and choose its library file stem.
/// The source must parse as a component (so a broken file never enters the
/// library) and its key must not be taken: an import never replaces a
/// component.  Returns the stem to create.
pub fn prepare_import(
    file_name: &str,
    source: &str,
    library: &ComponentLibrary,
) -> Result<String, String> {
    let base = file_name
        .strip_suffix(COMPONENT_SUFFIX)
        .or_else(|| file_name.strip_suffix(".rhai"))
        .ok_or_else(|| format!("{file_name}: a component file ends in {COMPONENT_SUFFIX}"))?;
    let stem = super::component_authoring::suggested_component_file_stem(base);
    check_new_component(&stem, source).map_err(|e| format!("{file_name}: {e}"))?;
    let component = parse_local_component(file_name, source, None)?;
    if let Some(existing) = library.find(&component.key) {
        return Err(format!(
            "{file_name}: the key \"{}\" is already used by {}.",
            component.key, existing.path
        ));
    }
    if library.has_path(&format!("{stem}{COMPONENT_SUFFIX}")) {
        return Err(format!(
            "{file_name}: \"{stem}{COMPONENT_SUFFIX}\" already exists in the library."
        ));
    }
    Ok(stem)
}
