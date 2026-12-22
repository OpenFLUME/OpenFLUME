//! Tests of the state the studio shell is built on: live validation, the health
//! pill, error → element matching, the outline hover card, clipboard copy/paste
//! and autosave persistence.

mod common;

use common::*;
use openflume_app::platform::FileStorage;
use openflume_app::state::entity_summary::{GlyphSpec, entity_glyph, summarize_entity};
use openflume_app::state::persistence::{
    KEY_CONFIG, KEY_DOCUMENT, MemoryStorage, Storage, StorageError,
};
use openflume_app::state::selection::{EntityKind, Selection};
use openflume_app::state::store::{ClipPayload, KEY_CONFIG_UNREADABLE, Store};
use openflume_app::state::validation::*;
use serde_json::json;

// ── live validation ────────────────────────────────────────────────────

#[test]
fn an_unauthored_model_is_not_validated() {
    assert!(!is_authored(&Store::in_memory().config().clone()));
    assert!(live_issues(&Store::in_memory().config().clone()).is_empty());
    assert!(is_authored(&cfg("x")));
}

#[test]
fn validation_waits_for_the_debounce_then_runs_once_per_revision() {
    let c = cfg("x");
    let mut v = LiveValidation::default();
    assert_eq!(v.tick(1000.0, 1, &c), Poll::Pending(DEBOUNCE_MS));
    assert_eq!(v.tick(1100.0, 1, &c), Poll::Pending(DEBOUNCE_MS - 100.0));
    assert_eq!(v.tick(1000.0 + DEBOUNCE_MS, 1, &c), Poll::Updated);
    assert_eq!(
        v.tick(2000.0, 1, &c),
        Poll::Idle,
        "same revision is not re-validated"
    );
}

#[test]
fn a_new_revision_restarts_the_debounce() {
    let c = cfg("x");
    let mut v = LiveValidation::default();
    v.tick(0.0, 1, &c);
    // The user keeps typing: revision 2 arrives before revision 1 was due.
    assert_eq!(v.tick(200.0, 2, &c), Poll::Pending(DEBOUNCE_MS));
    assert_eq!(v.tick(300.0, 2, &c), Poll::Pending(DEBOUNCE_MS - 100.0));
    assert_eq!(v.tick(500.0, 2, &c), Poll::Updated);
}

#[test]
fn validate_now_skips_the_debounce() {
    let c = cfg("x");
    let mut v = LiveValidation::default();
    v.validate_now(7, &c);
    assert_eq!(v.tick(0.0, 7, &c), Poll::Idle);
}

// ── error → element ────────────────────────────────────────────────────

#[test]
fn an_error_selects_the_element_it_names() {
    let c = cfg("x");
    assert_eq!(
        match_selection_from_error("Boundary node A missing pressure", &c),
        Some(Selection::Node("A".into()))
    );
    assert_eq!(
        match_selection_from_error("Branch b1 has no length", &c),
        Some(Selection::Branch("b1".into()))
    );
    assert_eq!(match_selection_from_error("something unrelated", &c), None);
}

#[test]
fn ids_match_on_word_boundaries_only() {
    let c = cfg("x");
    // "A" inside "Area" or "AB" must not select node A.
    assert_eq!(match_selection_from_error("Area is zero", &c), None);
    assert_eq!(match_selection_from_error("node AB invalid", &c), None);
    assert_eq!(
        match_selection_from_error("link A-B is open", &c),
        Some(Selection::Node("A".into())),
        "earliest occurrence wins"
    );
}

#[test]
fn errors_win_over_warnings_on_the_same_element() {
    let c = cfg("x");
    let (errors, warns) = flagged_elements(&c, &["Branch b1 has no length".to_string()]);
    assert!(errors.contains_key("b1"));
    assert!(!warns.contains_key("b1"));
    assert_eq!(
        element_status("b1", &errors, &warns),
        (
            RowStatus::Error,
            Some("Branch b1 has no length".to_string())
        )
    );
    assert_eq!(
        element_status("zzz", &errors, &warns),
        (RowStatus::None, None)
    );
}

#[test]
fn a_flagged_row_tooltip_names_the_readiness_check_and_its_detail() {
    // Hydrogen sulfide has a viscosity model and no thermal-conductivity
    // model, so the convection correlation `cv` reads k = 0.
    let mut c = cfg("x");
    c.fluid = serde_json::from_value(
        json!({ "model": "realFluid", "params": { "fluidName": "HydrogenSulfide" } }),
    )
    .unwrap();
    c.nodes.push(
        serde_json::from_value(json!(
            { "id": "C", "type": "internal", "x": 200, "y": 300, "pressure": 1e5, "temperature": 300 }
        ))
        .unwrap(),
    );
    c.solid_nodes = Some(vec![
        serde_json::from_value(json!(
            { "id": "W", "type": "solid", "x": 100, "y": 200, "temperature": 300, "mass": 1, "cp": 500 }
        ))
        .unwrap(),
    ]);
    c.conductors = Some(vec![
        serde_json::from_value(json!(
            { "id": "cv", "from": "A", "to": "W",
              "type": { "kind": "convection", "area": 0.01,
                "correlation": { "model": "dittusBoelter", "diameter": 0.02, "flowArea": 3e-4 } } }
        ))
        .unwrap(),
    ]);
    let (errors, warns) = flagged_elements(&c, &[]);
    let (status, tip) = element_status("cv", &errors, &warns);
    assert_eq!(status, RowStatus::Warn);
    let tip = tip.unwrap();
    assert!(
        tip.starts_with(
            "Check fluid transport properties: Real fluid \"HydrogenSulfide\" has no thermal-conductivity model"
        ),
        "{tip}"
    );
    assert!(tip.contains("on cv"), "{tip}");
    assert_eq!(
        element_status("C", &errors, &warns),
        (
            RowStatus::Warn,
            Some(
                "Connect every node: 1 node not attached to any branch, conductor or interface."
                    .to_string()
            )
        )
    );
    // The pipe and the boundary nodes carry no k-reading closure.
    assert_eq!(element_status("b1", &errors, &warns).0, RowStatus::None);
    assert_eq!(element_status("A", &errors, &warns).0, RowStatus::None);
}

// ── health pill ────────────────────────────────────────────────────────

#[test]
fn the_health_pill_follows_its_priority_order() {
    let issues = vec!["a".to_string(), "b".to_string()];
    let p = health_pill(&issues, RunState::Running, false);
    assert_eq!(
        (p.text.as_str(), p.tone, p.opens_issues),
        ("2 issues to fix", PillTone::Danger, true)
    );
    assert_eq!(
        health_pill(&issues[..1], RunState::Idle, false).text,
        "1 issue to fix"
    );
    assert_eq!(
        health_pill(&[], RunState::LoadingFluids, false).text,
        "Loading fluid properties…"
    );
    assert_eq!(health_pill(&[], RunState::Running, false).text, "Solving…");
    assert_eq!(
        health_pill(&[], RunState::Cancelled, false).tone,
        PillTone::Warn
    );
    assert_eq!(
        health_pill(&[], RunState::Idle, true).text,
        "Ready to solve",
        "stale only decorates a result"
    );
}

#[test]
fn the_health_pill_reports_steady_and_transient_outcomes() {
    let steady = RunState::Done {
        converged: true,
        count: 12,
        residual: Some(3.2e-9),
        transient: false,
    };
    let p = health_pill(&[], steady, true);
    assert_eq!(p.text, "Converged · 12 iter · residual 3.20e-9");
    assert!(p.stale);
    assert_eq!(p.tone, PillTone::Ok);
    let transient = RunState::Done {
        converged: false,
        count: 1,
        residual: None,
        transient: true,
    };
    let p = health_pill(&[], transient, false);
    assert_eq!(p.text, "Not converged · 1 step");
    assert_eq!(p.tone, PillTone::Danger);
}

// ── entitySummary ──────────────────────────────────────────────────────

fn summary_config() -> openflume_core::schema::NetworkConfig {
    decode(json!({
        "meta": { "name": "summary", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 200 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "in", "type": "boundary", "x": 0, "y": 0, "label": "Inlet", "pressure": 2e5, "temperature": 300 },
            { "id": "mid", "type": "internal", "x": 50, "y": 0, "pressure": 1.5e5, "temperature": 300, "volume": 0.01 }
        ],
        "branches": [
            { "id": "p1", "from": "in", "to": "mid",
              "component": { "type": "pipe", "length": 2, "diameter": 0.03, "roughness": 1e-5 } }
        ],
        "solidNodes": [
            { "id": "w1", "type": "solid", "x": 0, "y": 60, "temperature": 350, "mass": 1, "cp": 500 }
        ],
        "conductors": [
            { "id": "c1", "from": "w1", "to": "mid", "type": { "kind": "convection", "h": 1000, "area": 0.1 } }
        ]
    }))
}

fn row<'a>(
    s: &'a openflume_app::state::entity_summary::EntitySummary,
    label: &str,
) -> Option<&'a str> {
    s.rows
        .iter()
        .find(|r| r.label == label)
        .map(|r| r.value.as_str())
}

#[test]
fn a_boundary_node_is_identified_with_its_state() {
    let s = summarize_entity(&summary_config(), EntityKind::Node, "in", None).unwrap();
    assert_eq!(s.title, "in");
    assert_eq!(s.subtitle, "Boundary node");
    assert_eq!(s.glyph, GlyphSpec::Node { boundary: true });
    assert_eq!(row(&s, "Label"), Some("Inlet"));
    assert!(row(&s, "Pressure").unwrap().contains("200"));
}

#[test]
fn a_branch_is_identified_by_component_endpoints_and_defining_parameters() {
    let s = summarize_entity(&summary_config(), EntityKind::Branch, "p1", None).unwrap();
    assert_eq!(s.subtitle, "Pipe");
    assert_eq!(row(&s, "From → to"), Some("in → mid"));
    for l in ["Length", "Diameter", "Roughness"] {
        assert!(row(&s, l).is_some(), "{l}");
    }
}

#[test]
fn a_formula_binding_shows_as_its_expression() {
    let mut c = summary_config();
    c.branches[0].component = serde_json::from_value(json!({
        "type": "pipe", "length": { "expr": "pipe('p1').diameter * 10" }, "diameter": 0.03, "roughness": 1e-5
    }))
    .unwrap();
    let s = summarize_entity(&c, EntityKind::Branch, "p1", None).unwrap();
    assert_eq!(row(&s, "Length"), Some("= pipe('p1').diameter * 10"));
}

#[test]
fn solid_nodes_and_conductors_are_identified() {
    let c = summary_config();
    let solid = summarize_entity(&c, EntityKind::SolidNode, "w1", None).unwrap();
    assert_eq!(solid.subtitle, "Solid node");
    assert_eq!(row(&solid, "Mass"), Some("1 kg"));
    let cond = summarize_entity(&c, EntityKind::Conductor, "c1", None).unwrap();
    assert_eq!(cond.subtitle, "Convection tie");
    assert_eq!(row(&cond, "Between"), Some("w1 ↔ mid"));
    assert_eq!(row(&cond, "h"), Some("1,000"), "formatSig groups thousands");
}

#[test]
fn an_unknown_id_has_no_summary() {
    assert!(summarize_entity(&summary_config(), EntityKind::Node, "nope", None).is_none());
    assert!(entity_glyph(&summary_config(), EntityKind::Node, "nope").is_none());
}

/// The outline draws `entity_glyph` on every row instead of building the
/// whole card: it must be the card's glyph, for every element of every
/// shipped example.
#[test]
fn the_outline_glyph_is_the_cards_glyph() {
    for ex in openflume_app::state::examples::examples() {
        let cfg = ex.load().unwrap();
        let mut elements: Vec<(EntityKind, String)> = Vec::new();
        elements.extend(
            cfg.nodes
                .iter()
                .map(|n| (EntityKind::Node, n.id.to_string())),
        );
        elements.extend(
            cfg.branches
                .iter()
                .map(|b| (EntityKind::Branch, b.id.to_string())),
        );
        elements.extend(
            cfg.solid_nodes
                .iter()
                .flatten()
                .map(|n| (EntityKind::SolidNode, n.id.to_string())),
        );
        elements.extend(
            cfg.conductors
                .iter()
                .flatten()
                .map(|c| (EntityKind::Conductor, c.id.to_string())),
        );
        elements.extend(
            cfg.groups
                .iter()
                .flatten()
                .map(|g| (EntityKind::Group, g.id.clone())),
        );
        elements.extend(
            cfg.notes
                .iter()
                .flatten()
                .map(|n| (EntityKind::Note, n.id.clone())),
        );
        for (kind, id) in elements {
            let card = summarize_entity(&cfg, kind, &id, None).map(|s| s.glyph);
            assert_eq!(entity_glyph(&cfg, kind, &id), card, "{} {id}", ex.name);
        }
    }
}

// ── clipboard ──────────────────────────────────────────────────────────

#[test]
fn copying_nothing_gives_no_payload() {
    assert!(store().copy_selection().is_none());
}

#[test]
fn copy_and_paste_clones_nodes_and_the_branch_between_them_under_fresh_ids() {
    let mut s = store();
    s.set_canvas_selection(vec!["A".into(), "B".into()]);
    let clip = s.copy_selection().unwrap();
    assert_eq!((clip.nodes.len(), clip.branches.len()), (2, 1));
    let counts = s.paste_clip(&clip).unwrap();
    assert_eq!((counts.nodes, counts.branches), (2, 1));
    let c = s.config();
    assert_eq!(c.nodes.len(), 4);
    assert_eq!(c.branches.len(), 2);
    let ids: std::collections::HashSet<_> = c.nodes.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(ids.len(), 4, "ids are unique");
    let pasted = &c.branches[1];
    assert!(ids.contains(pasted.from.as_str()) && ids.contains(pasted.to.as_str()));
    assert!(
        pasted.from != "A" && pasted.to != "B",
        "the pasted branch joins the pasted nodes"
    );
    ok(&s);
}

#[test]
fn a_paste_is_one_undo_step_and_is_offset_from_the_original() {
    let mut s = store();
    s.set_canvas_selection(vec!["A".into()]);
    let clip = s.copy_selection().unwrap();
    let before = s.undo_depth();
    s.paste_clip(&clip).unwrap();
    assert_eq!(s.undo_depth(), before + 1);
    let new = &s.config().nodes[2];
    let a = &s.config().nodes[0];
    assert!(
        (new.x - a.x).abs() > 1.0 || (new.y - a.y).abs() > 1.0,
        "pasted over the original"
    );
    s.undo();
    assert_eq!(s.config().nodes.len(), 2);
    ok(&s);
}

#[test]
fn clip_text_round_trips_and_rejects_foreign_text() {
    let mut s = store();
    s.set_canvas_selection(vec!["A".into()]);
    let clip = s.copy_selection().unwrap();
    assert_eq!(ClipPayload::from_text(&clip.to_text()), Some(clip));
    assert!(ClipPayload::from_text("hello").is_none());
    assert!(ClipPayload::from_text(r#"{"format":"other","nodes":[]}"#).is_none());
    let empty = ClipPayload {
        format: "openflume.clip/1".into(),
        nodes: vec![],
        solid_nodes: vec![],
        branches: vec![],
        conductors: vec![],
        interfaces: vec![],
        shafts: vec![],
        tanks: vec![],
        notes: vec![],
    };
    assert!(
        ClipPayload::from_text(&empty.to_text()).is_none(),
        "an empty clip is not a clip"
    );
    assert!(s.paste_clip(&empty).is_none());
}

// ── autosave / boot ────────────────────────────────────────────────────

#[test]
fn every_edit_is_written_through_to_storage() {
    let storage = MemoryStorage::default();
    let mut s = Store::boot(Box::new(storage.clone()));
    assert!(s.update_meta_name("First"));
    let saved: serde_json::Value = serde_json::from_str(&storage.get(KEY_CONFIG).unwrap()).unwrap();
    assert_eq!(saved["meta"]["name"], "First");
    assert!(s.update_meta_name("Second"));
    let saved: serde_json::Value = serde_json::from_str(&storage.get(KEY_CONFIG).unwrap()).unwrap();
    assert_eq!(
        saved["meta"]["name"], "Second",
        "write-through, no debounce window to lose"
    );
    assert_eq!(s.persist_error(), None);
}

#[test]
fn booting_restores_the_autosaved_model_and_the_document_token() {
    let storage = MemoryStorage::default();
    let (name, token) = {
        let mut s = Store::boot(Box::new(storage.clone()));
        let mut seed = cfg("Restored");
        seed.nodes.truncate(2);
        s.load_file(seed);
        (s.config().meta.name.clone(), s.document_token().to_string())
    };
    let again = Store::boot(Box::new(storage.clone()));
    assert_eq!(again.config().meta.name, name);
    assert_eq!(again.config().nodes.len(), 2);
    assert_eq!(again.document_token(), token);
    assert!(!again.dirty(), "a restored document starts clean");
}

#[test]
fn booting_from_empty_or_corrupt_storage_gives_the_default_model() {
    let storage = MemoryStorage::default();
    storage.set(KEY_CONFIG, "{ not json").unwrap();
    let s = Store::boot(Box::new(storage.clone()));
    assert!(s.config().nodes.is_empty());
    assert!(
        storage.get(KEY_DOCUMENT).is_some(),
        "a fresh token is minted"
    );
    assert!(s.autosave_recovery().is_some_and(|r| !r.recovered));
    assert!(Store::in_memory().autosave_recovery().is_none());
}

/// A 0.2–0.4 autosave of `cfg("Legacy")` with keys this build does not know, at
/// the top level and inside a node.
fn legacy_autosave_with_stray_keys() -> String {
    let mut v = serde_json::to_value(cfg("Legacy")).unwrap();
    v["uiScratch"] = json!({ "zoom": 2 });
    v["nodes"][1]["legacyColor"] = json!("#ff0");
    serde_json::to_string(&v).unwrap()
}

#[test]
fn an_autosave_with_unknown_fields_opens_without_them_and_keeps_the_original() {
    let storage = MemoryStorage::default();
    let raw = legacy_autosave_with_stray_keys();
    storage.set(KEY_CONFIG, &raw).unwrap();
    let mut s = Store::boot(Box::new(storage.clone()));
    assert_eq!(s.config().meta.name, "Legacy", "the user's model is open");
    assert_eq!(s.config().nodes.len(), cfg("Legacy").nodes.len());
    let r = s.autosave_recovery().expect("the banner is raised").clone();
    assert!(r.recovered);
    let mut dropped = r.dropped_fields.clone();
    dropped.sort();
    assert_eq!(dropped, vec!["nodes[1].legacyColor", "uiScratch"]);
    assert_eq!(r.raw, raw);
    assert_eq!(r.backup_key.as_deref(), Some(KEY_CONFIG_UNREADABLE));
    assert_eq!(storage.get(KEY_CONFIG_UNREADABLE).as_deref(), Some(&*raw));
    assert!(s.autosave_held());
    assert!(
        r.banner_lines(true).iter().any(|l| l.contains("uiScratch")),
        "the banner names the dropped fields"
    );
    // The first edit is the user choosing the recovered model: autosave
    // resumes, and the backup survives it.
    assert!(s.update_meta_name("Edited"));
    assert!(!s.autosave_held());
    assert!(storage.get(KEY_CONFIG).unwrap().contains("Edited"));
    assert_eq!(storage.get(KEY_CONFIG_UNREADABLE).as_deref(), Some(&*raw));
}

#[test]
fn an_unreadable_autosave_is_backed_up_and_never_silently_overwritten() {
    let storage = MemoryStorage::default();
    // Not recoverable by dropping fields: a wrong type.
    let mut v = serde_json::to_value(cfg("Broken")).unwrap();
    v["settings"]["tolerance"] = json!("tight");
    let raw = serde_json::to_string(&v).unwrap();
    storage.set(KEY_CONFIG, &raw).unwrap();
    let s = Store::boot(Box::new(storage.clone()));
    assert!(s.config().nodes.is_empty(), "the default model is opened");
    let r = s.autosave_recovery().expect("the banner is raised");
    assert!(!r.recovered);
    assert!(r.error.contains("settings.tolerance"), "{}", r.error);
    assert_eq!(storage.get(KEY_CONFIG_UNREADABLE).as_deref(), Some(&*raw));
    assert!(s.autosave_held());
    assert_eq!(
        storage.get(KEY_CONFIG).as_deref(),
        Some(&*raw),
        "booting writes nothing over the original"
    );
}

#[test]
fn a_second_unreadable_boot_keeps_the_first_backup() {
    let storage = MemoryStorage::default();
    storage.set(KEY_CONFIG_UNREADABLE, "older").unwrap();
    storage.set(KEY_CONFIG, "{ not json").unwrap();
    let s = Store::boot(Box::new(storage.clone()));
    let key = s
        .autosave_recovery()
        .and_then(|r| r.backup_key.clone())
        .unwrap();
    assert!(
        key.starts_with(&format!("{KEY_CONFIG_UNREADABLE}.")),
        "{key}"
    );
    assert_eq!(storage.get(&key).as_deref(), Some("{ not json"));
    assert_eq!(storage.get(KEY_CONFIG_UNREADABLE).as_deref(), Some("older"));
    // The same text again does not pile up copies.
    let again = Store::boot(Box::new(storage.clone()));
    assert!(again.autosave_recovery().is_some());
}

/// Storage whose backup writes fail (a full `localStorage`).
#[derive(Clone, Default)]
struct BackupFails(MemoryStorage);

impl Storage for BackupFails {
    fn get(&self, key: &str) -> Option<String> {
        self.0.get(key)
    }
    fn set(&self, key: &str, value: &str) -> Result<(), StorageError> {
        if key.starts_with(KEY_CONFIG_UNREADABLE) {
            return Err(StorageError("quota exceeded".into()));
        }
        self.0.set(key, value)
    }
    fn remove(&self, key: &str) {
        self.0.remove(key)
    }
}

#[test]
fn without_a_backup_only_dismissal_resumes_autosave() {
    let storage = BackupFails::default();
    let raw = legacy_autosave_with_stray_keys();
    storage.set(KEY_CONFIG, &raw).unwrap();
    let mut s = Store::boot(Box::new(storage.clone()));
    let r = s.autosave_recovery().unwrap();
    assert_eq!(r.backup_key, None);
    assert_eq!(r.backup_error.as_deref(), Some("quota exceeded"));
    assert!(s.update_meta_name("Edited"));
    assert!(s.autosave_held(), "the original is the only copy");
    assert_eq!(storage.get(KEY_CONFIG).as_deref(), Some(&*raw));
    s.dismiss_autosave_recovery();
    assert!(s.autosave_recovery().is_none());
    assert!(s.update_meta_name("Edited again"));
    assert!(storage.get(KEY_CONFIG).unwrap().contains("Edited again"));
}

#[test]
fn file_storage_round_trips_through_the_filesystem() {
    let dir = tempfile::tempdir().unwrap();
    let fs = FileStorage::new(dir.path().join("nested"));
    assert_eq!(fs.get("fluids-network-config-v1"), None);
    fs.set("fluids-network-config-v1", "{\"a\":1}").unwrap();
    assert_eq!(
        fs.get("fluids-network-config-v1").as_deref(),
        Some("{\"a\":1}")
    );
    fs.set("fluids-network-config-v1", "{\"a\":2}").unwrap();
    assert_eq!(
        fs.get("fluids-network-config-v1").as_deref(),
        Some("{\"a\":2}")
    );
    fs.remove("fluids-network-config-v1");
    assert_eq!(fs.get("fluids-network-config-v1"), None);
    let leftovers: Vec<_> = std::fs::read_dir(fs.dir()).unwrap().collect();
    assert!(leftovers.is_empty(), "the temp file is renamed away");
}

#[test]
fn a_hostile_key_cannot_escape_the_config_directory() {
    let dir = tempfile::tempdir().unwrap();
    let fs = FileStorage::new(dir.path().join("cfg"));
    fs.set("../../escape", "x").unwrap();
    assert!(!dir.path().join("escape.json").exists());
    assert_eq!(fs.get("../../escape").as_deref(), Some("x"));
}

#[test]
fn a_store_over_an_unwritable_directory_reports_the_autosave_failure() {
    let dir = tempfile::tempdir().unwrap();
    let blocker = dir.path().join("file");
    std::fs::write(&blocker, "x").unwrap();
    // The "directory" is a regular file, so every write must fail.
    let mut s = Store::boot(Box::new(FileStorage::new(blocker.join("sub"))));
    s.update_meta_name("Edited");
    assert!(s.persist_error().is_some());
    assert_eq!(
        s.config().meta.name,
        "Edited",
        "the edit itself still succeeds"
    );
}

#[test]
fn startup_arguments_parse_example_in_both_forms() {
    use openflume_app::platform::parse_startup_args;
    let a = |v: &[&str]| parse_startup_args(v.iter().map(|s| s.to_string()));
    assert_eq!(a(&[]).example, None);
    assert_eq!(
        a(&["--example", "tank-blowdown"]).example.as_deref(),
        Some("tank-blowdown")
    );
    assert_eq!(
        a(&["--example=tank-blowdown"]).example.as_deref(),
        Some("tank-blowdown")
    );
    assert_eq!(a(&["--example"]).example, None);
}

#[test]
fn startup_arguments_take_the_first_plain_argument_as_a_model_file() {
    use openflume_app::platform::parse_startup_args;
    let a = |v: &[&str]| parse_startup_args(v.iter().map(|s| s.to_string()));
    assert_eq!(a(&[]).file, None);
    assert_eq!(
        a(&["C:\\Models\\tank.fn"]).file.as_deref(),
        Some("C:\\Models\\tank.fn")
    );
    let both = a(&["--example", "tank-blowdown", "/m/a.fn", "/m/b.fn"]);
    assert_eq!(both.example.as_deref(), Some("tank-blowdown"));
    assert_eq!(
        both.file.as_deref(),
        Some("/m/a.fn"),
        "the slug is not a file"
    );
    assert_eq!(a(&["-psn_0_12345", "--specimen"]).file, None);
}
