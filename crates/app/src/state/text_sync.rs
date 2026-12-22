//! Text-model selection-sync helpers.
//!
//! Pure, UI-free policy for the Model text view: line / offset math over the
//! serialised text, and the two directional selection-sync decisions:
//!
//! * diagram selection → text reveal ([`reveal_target_for_selection`]): which
//!   line range to highlight for an external selection change, or `None` when
//!   the view must stay put (dirty buffer, caret echo, non-entity selection);
//! * text caret → diagram selection ([`selection_for_caret_line`]): which
//!   entity the caret line denotes, or `None` when the selection must not
//!   change (dirty buffer, chrome line, already-selected entity).
//!
//! Both are no-ops while the buffer differs from the canonical model text: the
//! line map is only valid against canonical text.  Offsets are BYTE offsets.

use openflume_core::text::{LineMap, LineRange};

use super::selection::Selection;

/// Byte offset of each line start; `offsets[0]` is line 1's start.
pub fn line_start_offsets(text: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(
            text.bytes()
                .enumerate()
                .filter(|(_, b)| *b == b'\n')
                .map(|(i, _)| i + 1),
        )
        .collect()
}

/// 1-based line number containing byte `offset` (clamped into range).
pub fn line_for_offset(offsets: &[usize], offset: usize) -> usize {
    offsets.partition_point(|&start| start <= offset).max(1)
}

/// Byte offset of the first character of 1-based `line` (clamped).
pub fn offset_for_line(offsets: &[usize], line: usize) -> usize {
    offsets[line.clamp(1, offsets.len()) - 1]
}

/// End offset (exclusive, before the newline) of 1-based `line`.
pub fn line_end_offset(text: &str, offsets: &[usize], line: usize) -> usize {
    let idx = line.clamp(1, offsets.len()) - 1;
    if idx + 1 < offsets.len() {
        offsets[idx + 1] - 1
    } else {
        text.len()
    }
}

/// LineMap key for a selection (`SolidNode` maps to the `solid:` prefix); `None`
/// for the empty and multi selections.
pub fn line_map_key_for_selection(sel: &Selection) -> Option<String> {
    let (prefix, id) = match sel {
        Selection::Node(id) => ("node", id.as_str()),
        Selection::Branch(id) => ("branch", id.as_str()),
        Selection::SolidNode(id) => ("solid", id.as_str()),
        Selection::Conductor(id) => ("conductor", id.as_str()),
        Selection::Interface(id) => ("interface", id.as_str()),
        Selection::Tank(id) => ("tank", id.as_str()),
        Selection::Group(id) => ("group", id.as_str()),
        Selection::Note(id) => ("note", id.as_str()),
        // Shafts share one `shafts:` field line: no record of their own.
        Selection::Shaft(_) | Selection::Multi(_) | Selection::None => return None,
    };
    Some(format!("{prefix}:{id}"))
}

/// Inverse of [`line_map_key_for_selection`]; `None` for unknown prefixes.
pub fn selection_for_line_map_key(key: &str) -> Option<Selection> {
    let (prefix, id) = key.split_once(':').filter(|(p, _)| !p.is_empty())?;
    let id = id.to_string();
    Some(match prefix {
        "node" => Selection::Node(id.into()),
        "branch" => Selection::Branch(id.into()),
        "solid" => Selection::SolidNode(id.into()),
        "conductor" => Selection::Conductor(id.into()),
        "interface" => Selection::Interface(id.into()),
        "tank" => Selection::Tank(id.into()),
        "group" => Selection::Group(id),
        "note" => Selection::Note(id),
        _ => return None,
    })
}

/// Entity whose range contains 1-based `line`; `None` on chrome lines (header,
/// network line, singleton fields, empty markers, closing brace).
pub fn entity_at_line(line_map: &LineMap, line: usize) -> Option<Selection> {
    line_map
        .iter()
        .find(|(_, r)| line >= r.start_line && line <= r.end_line)
        .and_then(|(key, _)| selection_for_line_map_key(key))
}

/// Store → text policy: the line range the text view should reveal for an
/// external selection change.  `None` when the view must NOT move: the buffer
/// is non-canonical, the selection is empty / has no record, or the selection is
/// the echo of our own caret-driven update.
pub fn reveal_target_for_selection(
    selection: &Selection,
    line_map: &LineMap,
    canonical: bool,
    caret_echo: Option<&Selection>,
) -> Option<LineRange> {
    if !canonical || selection.is_none() {
        return None;
    }
    if caret_echo == Some(selection) {
        return None;
    }
    line_map
        .get(&line_map_key_for_selection(selection)?)
        .copied()
}

/// Text → store policy: the selection the store should adopt for a caret on
/// 1-based `line`.  `None` when the store must NOT be updated: non-canonical
/// buffer, chrome line (the current selection is left alone rather than
/// cleared), or the entity is already selected.
pub fn selection_for_caret_line(
    line: usize,
    line_map: &LineMap,
    current: &Selection,
    canonical: bool,
) -> Option<Selection> {
    if !canonical {
        return None;
    }
    let entity = entity_at_line(line_map, line)?;
    (&entity != current).then_some(entity)
}
