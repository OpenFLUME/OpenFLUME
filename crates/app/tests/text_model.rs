//! Ports of `textModelSync.test.ts` and `modelText.test.ts`: line/offset math,
//! selection ⇔ line-map mapping, the two sync policies, and the store's text
//! entry point (apply / draft / revert, one undo step, invariants).

mod common;

use common::*;
use openflume_app::state::selection::Selection;
use openflume_app::state::text_sync::*;
use openflume_core::schema::Param;
use openflume_core::text::{LineMap, LineRange, serialize_text_with_line_map};

#[test]
fn line_and_offset_math() {
    let text = "ab\ncd\n\nef";
    let offs = line_start_offsets(text);
    assert_eq!(offs, [0, 3, 6, 7]);
    assert_eq!(line_start_offsets(""), [0]);
    assert_eq!(
        (
            line_for_offset(&offs, 0),
            line_for_offset(&offs, 2),
            line_for_offset(&offs, 3)
        ),
        (1, 1, 2)
    );
    assert_eq!(
        line_for_offset(&offs, 1_000),
        4,
        "out-of-range offsets clamp"
    );
    assert_eq!(
        (
            offset_for_line(&offs, 1),
            offset_for_line(&offs, 3),
            offset_for_line(&offs, 99),
            offset_for_line(&offs, 0)
        ),
        (0, 6, 7, 0)
    );
    assert_eq!(
        line_end_offset(text, &offs, 1),
        2,
        "exclusive, newline excluded"
    );
    assert_eq!(
        line_end_offset(text, &offs, 3),
        6,
        "an empty line ends where it starts"
    );
    assert_eq!(
        line_end_offset(text, &offs, 4),
        text.len(),
        "the last line runs to the end"
    );
    let trailing = "a\n";
    let t_offs = line_start_offsets(trailing);
    assert_eq!(
        line_end_offset(trailing, &t_offs, 2),
        trailing.len(),
        "trailing newline yields an empty final line"
    );
}

#[test]
fn every_entity_line_of_the_serialized_fixture_resolves_to_its_own_offset_range() {
    let (text, map) = serialize_text_with_line_map(&cfg("Test"));
    let offs = line_start_offsets(&text);
    for (key, range) in &map {
        let start = offset_for_line(&offs, range.start_line);
        let end = line_end_offset(&text, &offs, range.end_line);
        let line = &text[start..end];
        let (prefix, id) = key.split_once(':').unwrap();
        let keyword = if prefix == "solid" { "solid" } else { prefix };
        assert!(
            line.starts_with(keyword) && line.contains(&format!("\"{id}\"")),
            "{key}: {line}"
        );
    }
}

#[test]
fn selection_and_line_map_keys_invert_each_other() {
    let sels = [
        Selection::Node("n".into()),
        Selection::Branch("b".into()),
        Selection::SolidNode("s".into()),
        Selection::Conductor("c".into()),
        Selection::Group("g".into()),
        Selection::Note("t".into()),
    ];
    for sel in &sels {
        let key = line_map_key_for_selection(sel).unwrap();
        assert_eq!(
            selection_for_line_map_key(&key).as_ref(),
            Some(sel),
            "{key}"
        );
    }
    assert_eq!(
        line_map_key_for_selection(&Selection::SolidNode("w".into())).as_deref(),
        Some("solid:w")
    );
    assert_eq!(line_map_key_for_selection(&Selection::None), None);
    assert_eq!(line_map_key_for_selection(&Selection::Multi(vec![])), None);
    for bad in ["", "nocolon", ":id", "wat:x"] {
        assert_eq!(selection_for_line_map_key(bad), None, "{bad:?}");
    }
    assert_eq!(
        selection_for_line_map_key("node:a:b"),
        Some(Selection::Node("a:b".into())),
        "ids may contain colons"
    );
}

fn synthetic_map() -> LineMap {
    let mut m = LineMap::new();
    m.insert(
        "node:A".into(),
        LineRange {
            start_line: 4,
            end_line: 4,
        },
    );
    m.insert(
        "branch:b1".into(),
        LineRange {
            start_line: 5,
            end_line: 6,
        },
    );
    m
}

#[test]
fn entity_at_line_resolves_records_and_leaves_chrome_alone() {
    let (_, map) = serialize_text_with_line_map(&cfg("Test"));
    for (key, range) in &map {
        assert_eq!(
            entity_at_line(&map, range.start_line),
            selection_for_line_map_key(key),
            "{key}"
        );
    }
    assert_eq!(entity_at_line(&map, 1), None, "header");
    assert_eq!(entity_at_line(&map, 2), None, "network line");
    assert_eq!(entity_at_line(&map, 10_000), None);
    let m = synthetic_map();
    assert_eq!(entity_at_line(&m, 5), Some(Selection::Branch("b1".into())));
    assert_eq!(
        entity_at_line(&m, 6),
        Some(Selection::Branch("b1".into())),
        "range ends are inclusive"
    );
    assert_eq!(entity_at_line(&m, 7), None);
    assert_eq!(entity_at_line(&LineMap::new(), 1), None);
}

#[test]
fn reveal_policy_store_to_text() {
    let m = synthetic_map();
    let sel = Selection::Node("A".into());
    assert_eq!(
        reveal_target_for_selection(&sel, &m, true, None),
        Some(LineRange {
            start_line: 4,
            end_line: 4
        })
    );
    assert_eq!(
        reveal_target_for_selection(&sel, &m, false, None),
        None,
        "dirty buffer"
    );
    assert_eq!(
        reveal_target_for_selection(&Selection::None, &m, true, None),
        None
    );
    assert_eq!(
        reveal_target_for_selection(&Selection::Node("ghost".into()), &m, true, None),
        None
    );
    assert_eq!(
        reveal_target_for_selection(&sel, &m, true, Some(&sel)),
        None,
        "echo of our own caret update"
    );
    assert_eq!(
        reveal_target_for_selection(&sel, &m, false, Some(&sel)),
        None,
        "echo never overrides the dirty gate"
    );
    assert_eq!(
        reveal_target_for_selection(&sel, &m, true, Some(&Selection::Node("other".into()))),
        Some(LineRange {
            start_line: 4,
            end_line: 4
        })
    );
}

#[test]
fn caret_policy_text_to_store() {
    let m = synthetic_map();
    let none = Selection::None;
    assert_eq!(
        selection_for_caret_line(4, &m, &none, true),
        Some(Selection::Node("A".into()))
    );
    assert_eq!(
        selection_for_caret_line(4, &m, &none, false),
        None,
        "dirty buffer"
    );
    assert_eq!(
        selection_for_caret_line(1, &m, &Selection::Node("A".into()), true),
        None,
        "chrome keeps the selection"
    );
    assert_eq!(
        selection_for_caret_line(4, &m, &Selection::Node("A".into()), true),
        None,
        "already selected"
    );
}

#[test]
fn the_sync_policy_walk_never_loops() {
    let m = synthetic_map();
    let mut current = Selection::None;
    // A caret move to a record adopts it once…
    let adopted = selection_for_caret_line(5, &m, &current, true).unwrap();
    current = adopted.clone();
    // …and the store → text direction then recognises its own echo.
    assert_eq!(
        reveal_target_for_selection(&current, &m, true, Some(&adopted)),
        None
    );
    assert_eq!(selection_for_caret_line(5, &m, &current, true), None);
}

// ── store text entry point ──────────────────────────────────────────────

#[test]
fn text_projection_stays_in_sync_across_non_text_edits() {
    let mut s = store();
    let initial = s.model_text().to_string();
    assert_eq!(s.text_draft(), initial);
    s.update_node("A", |n| n.pressure = Some(Param::Value(3e5)));
    ok(&s);
    assert_ne!(s.model_text(), initial);
    assert!(s.model_text().contains("300000"));
    assert!(s.text_is_canonical());
}

#[test]
fn a_valid_text_edit_wholesale_replaces_the_file_as_exactly_one_history_entry() {
    let mut s = store();
    let edited = s
        .model_text()
        .replace("\"pressure\":200000", "\"pressure\":250000");
    assert_ne!(edited, s.model_text());
    assert!(s.set_model_text(&edited));
    ok(&s);
    assert_eq!(s.undo_depth(), 1);
    assert_eq!(s.config().nodes[0].pressure, Some(Param::Value(250000.0)));
    assert!(s.dirty() && s.result_stale());
    s.undo();
    ok(&s);
    assert_eq!(s.config().nodes[0].pressure, Some(Param::Value(200000.0)));
    assert!(s.model_text().contains("200000"));
    s.redo();
    assert_eq!(s.config().nodes[0].pressure, Some(Param::Value(250000.0)));
}

#[test]
fn a_text_edit_can_add_an_entity_and_undo_removes_it() {
    let mut s = store();
    let line = s
        .model_text()
        .lines()
        .find(|l| l.starts_with("node \"B\""))
        .unwrap()
        .to_string();
    let added = line.replace("\"B\"", "\"C\"");
    let text = s.model_text().replace(&line, &format!("{line}\n{added}"));
    assert!(s.set_model_text(&text));
    assert_eq!(s.config().nodes.len(), 3);
    s.undo();
    assert_eq!(s.config().nodes.len(), 2);
    s.redo();
    assert_eq!(s.config().nodes.len(), 3);
}

#[test]
fn a_formatting_only_text_edit_is_a_no_op_for_config_and_history() {
    let mut s = store();
    let spaced = format!("{}\n\n", s.model_text().replace(": {", ":   {"));
    let before = s.config().clone();
    assert!(s.set_model_text(&spaced));
    assert_eq!(s.config(), &before);
    assert_eq!(s.undo_depth(), 0);
    assert!(!s.dirty());
    assert_eq!(
        s.text_draft(),
        s.model_text(),
        "the draft snaps back to the canonical text"
    );
}

#[test]
fn an_invalid_draft_never_touches_config_or_history_and_exposes_diagnostics() {
    let mut s = store();
    let before = s.config().clone();
    let bad = s.model_text().replace("node \"A\"", "nod \"A\"");
    assert!(!s.set_model_text(&bad));
    assert_eq!(s.config(), &before);
    assert_eq!(s.undo_depth(), 0);
    assert_eq!(s.text_draft(), bad);
    assert!(!s.text_diagnostics().is_empty());
    assert!(
        s.text_diagnostics().iter().any(|d| d.line.is_some()),
        "line-attributed"
    );
    assert!(!s.text_is_canonical());
    s.revert_model_text();
    assert_eq!(s.text_draft(), s.model_text());
    assert!(s.text_diagnostics().is_empty());
}

#[test]
fn a_subsequent_non_text_edit_drops_a_stale_invalid_draft() {
    let mut s = store();
    s.set_model_text("garbage");
    assert!(!s.text_diagnostics().is_empty());
    s.update_meta_name("Renamed");
    assert!(s.text_diagnostics().is_empty());
    assert_eq!(s.text_draft(), s.model_text());
    s.set_model_text("garbage");
    s.undo();
    assert!(
        s.text_diagnostics().is_empty(),
        "undo drops a stale draft as well"
    );
}

#[test]
fn selection_survives_a_text_replacement_that_keeps_the_entity_and_clears_otherwise() {
    let mut s = store();
    s.set_selection(Selection::Node("A".into()));
    let edited = s
        .model_text()
        .replace("\"pressure\":100000", "\"pressure\":110000");
    s.set_model_text(&edited);
    assert_eq!(s.selection(), &Selection::Node("A".into()));
    // Renaming A to C (and its branch's endpoint) removes the selected entity
    // while keeping a network the full validator accepts.
    let removed: String = s
        .model_text()
        .lines()
        .map(|l| {
            if l.starts_with("node \"A\"") {
                l.replacen("node \"A\"", "node \"C\"", 1)
            } else if l.starts_with("branch \"b1\"") {
                l.replace("\"A\"", "\"C\"")
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(s.set_model_text(&removed), "{:?}", s.text_diagnostics());
    assert_eq!(s.selection(), &Selection::None);
}

#[test]
fn open_group_tabs_are_reconciled_when_a_text_edit_removes_the_group() {
    let mut s = store();
    s.set_canvas_selection(vec!["A".into(), "B".into()]);
    let gid = s.create_subnetwork().unwrap();
    s.open_group_tab(&gid);
    let without: String = s
        .model_text()
        .lines()
        .filter(|l| !l.starts_with("group "))
        .collect::<Vec<_>>()
        .join("\n");
    let ungrouped = without.replace(&format!("\"group\":\"{gid}\","), "");
    assert!(s.set_model_text(&ungrouped), "{:?}", s.text_diagnostics());
    assert!(s.view.open_group_tabs.is_empty());
    assert_eq!(s.view.active_group_tab, None);
}

#[test]
fn new_and_load_refresh_the_canonical_text_and_clear_stale_drafts() {
    let mut s = store();
    s.set_model_text("garbage");
    s.new_network();
    ok(&s);
    assert!(s.text_is_canonical());
    assert!(s.model_text().contains("Untitled network"));
    s.load_file(cfg("Other"));
    assert!(s.model_text().contains("\"Other\""));
    assert!(!s.dirty());
}

#[test]
fn model_file_parsing_is_atomic() {
    use openflume_app::state::store::parse_model_file;
    let mut s = store();
    let before = s.config().clone();
    let err = parse_model_file("not a model").unwrap_err();
    assert!(!err.diagnostics.is_empty());
    assert!(err.to_string().starts_with("invalid model file ("));
    assert_eq!(
        s.config(),
        &before,
        "a failing file never replaces the current config"
    );
    let text = s.model_text().to_string();
    let parsed = parse_model_file(&text).unwrap();
    s.load_file(parsed);
    // Loading re-centres elements on the grid (presentation only).
    let laid_out =
        openflume_app::state::canvas_layout::normalize_canvas_layout(&before).into_owned();
    assert_eq!(s.config(), &laid_out);
}
