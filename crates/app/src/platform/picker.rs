//! When the web build's file picker has ended.
//!
//! The browser's `<input type=file>` reports a pick with `change` and a
//! dismissal with `cancel`; a browser without the `cancel` event says
//! nothing on dismissal, and the shell would wait for the dialog forever
//! (one dialog at a time).  The standard fallback: the page loses focus
//! while the picker is up and regains it when the picker closes, so a
//! `focus` after a `blur` with no `change` within a short grace period
//! (browsers deliver `change` just after `focus`) is a Cancel.
//!
//! [`PickerWatch`] is that rule as a state machine, so it is tested without
//! a browser.  Exactly one outcome ever leaves it: a late `change` after a
//! fallback Cancel, or a second `cancel`, is ignored, and every picker has
//! its own watch, so nothing reaches a newer request.

/// How long after the page regains focus a `change` may still arrive.
pub const FOCUS_GRACE_MS: f64 = 400.0;

/// What the browser reported, with its time (ms, any monotonic clock).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PickerEvent {
    /// The input's `change`: files were picked.
    Change,
    /// The input's `cancel`.
    Cancel,
    /// The window lost focus (the picker opened).
    Blur,
    /// The window regained focus.
    Focus { at_ms: f64 },
    /// The grace timer fired.
    Timer { at_ms: f64 },
}

/// What to do about an event.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PickerAction {
    Nothing,
    /// Read the picked files and answer with them.
    ReadFiles,
    /// Answer Cancel.
    Cancel,
    /// Fire [`PickerEvent::Timer`] at (or after) this time.
    ArmTimer {
        at_ms: f64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    /// The picker is up; `blurred` once the page has lost focus to it.
    Open { blurred: bool },
    /// The page has its focus back; a `change` may still come until then.
    Closing { deadline_ms: f64 },
    /// Answered (files or Cancel): nothing more happens.
    Settled,
}

/// One picker's watch (see the module docs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PickerWatch {
    state: State,
}

impl Default for PickerWatch {
    fn default() -> Self {
        PickerWatch {
            state: State::Open { blurred: false },
        }
    }
}

impl PickerWatch {
    /// Whether the picker has been answered.
    pub fn is_settled(&self) -> bool {
        self.state == State::Settled
    }

    pub fn on(&mut self, event: PickerEvent) -> PickerAction {
        let (next, action) = match (self.state, event) {
            (State::Settled, _) => (State::Settled, PickerAction::Nothing),
            (_, PickerEvent::Change) => (State::Settled, PickerAction::ReadFiles),
            (_, PickerEvent::Cancel) => (State::Settled, PickerAction::Cancel),
            (State::Open { .. }, PickerEvent::Blur) => {
                (State::Open { blurred: true }, PickerAction::Nothing)
            }
            // A focus the picker did not take away (the page never lost it)
            // says nothing about the picker.
            (State::Open { blurred: true }, PickerEvent::Focus { at_ms }) => {
                let deadline_ms = at_ms + FOCUS_GRACE_MS;
                (
                    State::Closing { deadline_ms },
                    PickerAction::ArmTimer { at_ms: deadline_ms },
                )
            }
            (State::Closing { deadline_ms }, PickerEvent::Timer { at_ms })
                if at_ms >= deadline_ms =>
            {
                (State::Settled, PickerAction::Cancel)
            }
            (state, _) => (state, PickerAction::Nothing),
        };
        self.state = next;
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PickerAction as A;
    use PickerEvent as E;

    fn run(events: &[PickerEvent]) -> Vec<PickerAction> {
        let mut w = PickerWatch::default();
        events.iter().map(|&e| w.on(e)).collect()
    }

    #[test]
    fn a_pick_reads_the_files_once() {
        assert_eq!(
            run(&[E::Blur, E::Change, E::Focus { at_ms: 10.0 }, E::Change]),
            [A::Nothing, A::ReadFiles, A::Nothing, A::Nothing]
        );
    }

    #[test]
    fn the_cancel_event_cancels_once() {
        assert_eq!(
            run(&[E::Blur, E::Cancel, E::Cancel, E::Change]),
            [A::Nothing, A::Cancel, A::Nothing, A::Nothing]
        );
    }

    #[test]
    fn a_change_within_the_grace_after_focus_is_a_pick() {
        let mut w = PickerWatch::default();
        w.on(E::Blur);
        assert_eq!(
            w.on(E::Focus { at_ms: 1000.0 }),
            A::ArmTimer {
                at_ms: 1000.0 + FOCUS_GRACE_MS
            }
        );
        assert_eq!(w.on(E::Change), A::ReadFiles);
        // The timer fires afterwards: already answered.
        assert_eq!(w.on(E::Timer { at_ms: 1500.0 }), A::Nothing);
        assert!(w.is_settled());
    }

    #[test]
    fn focus_without_a_change_is_a_cancel_after_the_grace() {
        let mut w = PickerWatch::default();
        w.on(E::Blur);
        w.on(E::Focus { at_ms: 1000.0 });
        // An early timer (a coarse clock) does not cut the grace short.
        assert_eq!(w.on(E::Timer { at_ms: 1399.0 }), A::Nothing);
        assert_eq!(w.on(E::Timer { at_ms: 1400.0 }), A::Cancel);
        // A late change is not applied: the request was answered.
        assert_eq!(w.on(E::Change), A::Nothing);
        assert_eq!(w.on(E::Cancel), A::Nothing);
    }

    #[test]
    fn a_focus_the_picker_did_not_take_away_is_ignored() {
        let mut w = PickerWatch::default();
        assert_eq!(w.on(E::Focus { at_ms: 5.0 }), A::Nothing);
        assert_eq!(w.on(E::Timer { at_ms: 1e6 }), A::Nothing);
        assert!(!w.is_settled());
        assert_eq!(w.on(E::Change), A::ReadFiles);
    }

    #[test]
    fn a_second_focus_keeps_the_first_deadline() {
        let mut w = PickerWatch::default();
        w.on(E::Blur);
        w.on(E::Focus { at_ms: 0.0 });
        w.on(E::Blur);
        assert_eq!(w.on(E::Focus { at_ms: 300.0 }), A::Nothing);
        assert_eq!(
            w.on(E::Timer {
                at_ms: FOCUS_GRACE_MS
            }),
            A::Cancel
        );
    }
}
