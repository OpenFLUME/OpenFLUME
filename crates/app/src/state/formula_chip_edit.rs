//! Chip semantics of formula fields (the pure parts of
//! `FormulaExpressionEditor.tsx`).
//!
//! The web editor rendered a formula's model references as atomic *chips* in a
//! contenteditable.  The egui field edits the formula source as text, so what
//! carries over is the part that is about the *source*:
//!
//! * which chips are **valid** against the model (an invalid chip warns but
//!   keeps its source untouched), and
//! * **atomic removal**: Backspace next to a reference (or Delete before one)
//!   removes the whole reference, never a stray character of it.
//!
//! Chip *rendering*, selection and "explode to raw source" have no egui
//! counterpart: the text field already shows the raw reference source, so there
//! is nothing to explode.

use openflume_core::usercode::formula_tokens::{
    FormulaAccessor, FormulaChip, FormulaSegment, RemovedSegment, remove_segment_source,
    segment_formula,
};

use super::formula_completion::FormulaCatalog;

/// Is this reference in the model's static scope?  The id must be a known
/// entity of the accessor and the property path one of its leaf paths; a `reg`
/// reference takes no properties.  Invalid chips keep their source; they only
/// render a warning style.
pub fn is_formula_chip_valid(catalog: &FormulaCatalog, chip: &FormulaChip) -> bool {
    let Some(entity) = catalog
        .entities_of(chip.accessor)
        .iter()
        .find(|e| e.id == chip.id)
    else {
        return false;
    };
    if chip.accessor == FormulaAccessor::Reg {
        return chip.properties.is_empty();
    }
    if chip.properties.is_empty() {
        return false;
    }
    let path = chip.properties.join(".");
    entity.properties.iter().any(|p| p.path.join(".") == path)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteKey {
    Backspace,
    Delete,
}

/// The result of an atomic chip removal: the new source, the caret (the removal
/// point) and the removed reference's label, for the "Removed reference …"
/// announcement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChipRemoval {
    pub removed: RemovedSegment,
    pub label: String,
}

/// Atomic chip removal next to the caret (byte offset into `source`).
///
/// Backspace removes the chip that ENDS at the caret, Delete the chip that
/// STARTS at it (the web editor's deterministic rule).  A caret strictly inside
/// a chip removes it with either key: a text field lets the caret land there,
/// and editing half a reference only ever produces a broken one.  Returns
/// `None` when no chip is adjacent, so the key does its ordinary job.
pub fn atomic_chip_delete(source: &str, caret: usize, key: DeleteKey) -> Option<ChipRemoval> {
    let segments = segment_formula(source);
    let chip = segments.iter().find(|s| match s {
        FormulaSegment::Chip { start, end, .. } => {
            let inside = *start < caret && caret < *end;
            inside
                || match key {
                    DeleteKey::Backspace => *end == caret,
                    DeleteKey::Delete => *start == caret,
                }
        }
        FormulaSegment::Text { .. } => false,
    })?;
    Some(ChipRemoval {
        removed: remove_segment_source(source, chip),
        label: chip.chip()?.label.clone(),
    })
}
