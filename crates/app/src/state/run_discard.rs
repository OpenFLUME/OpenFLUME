//! Confirmation copy for discarding results (port of `runDiscard.ts`).
//!
//! Discarding is permanent: it is outside the undo history and it clears the
//! storage mirror, so a reload will not bring the runs back.  Both places that
//! offer it (the outline's Results section and the Results tab's run history)
//! ask first, with the same words.

/// `(title, message, accept label)`.
pub type DiscardCopy = (String, String, &'static str);

pub fn confirm_discard_run(name: &str) -> DiscardCopy {
    (
        "Discard this run?".into(),
        format!(
            "\"{name}\" and its results will be deleted. This cannot be undone. The model itself is untouched."
        ),
        "Discard run",
    )
}

pub fn confirm_discard_all_runs(count: usize) -> DiscardCopy {
    (
        "Discard all results?".into(),
        format!(
            "This deletes all {count} recorded run{} and cannot be undone. The model itself is untouched. Use Save first if you want to keep the results.",
            if count == 1 { "" } else { "s" }
        ),
        "Discard all",
    )
}
