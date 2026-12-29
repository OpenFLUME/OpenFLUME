//! The canvas's result colouring and the values written under element names,
//! kept between frames: resolving them walks every element of the result and
//! formats a number for each, so they are rebuilt only when something they
//! read changes (the model, the result on display, the time step, the colour
//! choice, the display units).

use std::sync::{Arc, Weak};

use crate::state::canvas_readouts::{Readouts, build_readouts};
use crate::state::color_data::{
    ColorBy, ColorData, ColorInputs, resolve_color_data, resolve_snapshot,
};
use crate::state::solve::SolveOutput;
use crate::state::store::Store;
use crate::state::units::UnitPreferences;

/// What the painter reads.
#[derive(Debug, Default)]
pub(super) struct ResultPaint {
    pub colors: Option<ColorData>,
    pub readouts: Option<Readouts>,
}

/// Everything [`ResultPaint`] is derived from.  Results are compared by
/// identity; the weak references keep their addresses from being reused by
/// another result while the key exists, without keeping a discarded result
/// alive.
struct Key {
    revision: u64,
    result: Option<Weak<SolveOutput>>,
    live: Option<Weak<SolveOutput>>,
    running: bool,
    color_by: ColorBy,
    time_index: Option<usize>,
    stale: bool,
    domain_override: Option<(f64, f64)>,
    units: UnitPreferences,
    sig_figs: usize,
}

fn same(a: Option<&Weak<SolveOutput>>, b: Option<&Arc<SolveOutput>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(w), Some(a)) => std::ptr::eq(w.as_ptr(), Arc::as_ptr(a)),
        _ => false,
    }
}

impl Key {
    fn matches(&self, store: &Store) -> bool {
        let r = store.results();
        self.revision == store.revision()
            && same(self.result.as_ref(), r.result.as_ref())
            && same(self.live.as_ref(), r.live_result.as_ref())
            && self.running == r.is_running()
            && self.color_by == r.color_by
            && self.time_index == r.time_index
            && self.stale == store.result_stale()
            && self.domain_override
                == r.color_by
                    .as_ref()
                    .and_then(|q| r.color_domain_overrides.get(q).copied())
            && self.units == store.prefs.units
            && self.sig_figs == store.prefs.sig_figs
    }

    fn of(store: &Store) -> Key {
        let r = store.results();
        Key {
            revision: store.revision(),
            result: r.result.as_ref().map(Arc::downgrade),
            live: r.live_result.as_ref().map(Arc::downgrade),
            running: r.is_running(),
            color_by: r.color_by.clone(),
            time_index: r.time_index,
            stale: store.result_stale(),
            domain_override: r
                .color_by
                .as_ref()
                .and_then(|q| r.color_domain_overrides.get(q).copied()),
            units: store.prefs.units.clone(),
            sig_figs: store.prefs.sig_figs,
        }
    }
}

#[derive(Default)]
pub(super) struct ResultPaintMemo {
    key: Option<Key>,
    value: Arc<ResultPaint>,
}

impl ResultPaintMemo {
    /// The colouring and readouts for the store as it is now.
    pub fn get(&mut self, store: &Store) -> Arc<ResultPaint> {
        if !self.key.as_ref().is_some_and(|k| k.matches(store)) {
            self.value = Arc::new(resolve(store));
            self.key = Some(Key::of(store));
        }
        Arc::clone(&self.value)
    }
}

/// Result colouring and readouts (editing values until a fresh result exists).
fn resolve(store: &Store) -> ResultPaint {
    let r = store.results();
    let colors = r.color_by.as_ref().map(|q| {
        resolve_color_data(&ColorInputs {
            config: store.config(),
            result: r.result.as_deref(),
            live_result: r.live_result.as_deref(),
            running: r.is_running(),
            color_by: Some(q.clone()),
            time_index: r.time_index,
            result_stale: store.result_stale(),
            domain_override: r.color_domain_overrides.get(q).copied(),
        })
    });
    let fresh = (r.result.is_some() || (r.is_running() && r.live_result.is_some()))
        && !store.result_stale();
    let readouts = fresh.then(|| {
        let snap = resolve_snapshot(
            store.config(),
            r.result.as_deref(),
            r.live_result.as_deref(),
            r.is_running(),
            r.time_index,
        );
        build_readouts(
            store.config(),
            &snap,
            &store.prefs.units,
            store.prefs.sig_figs,
        )
    });
    ResultPaint {
        colors,
        readouts: readouts.filter(|r| !r.is_empty()),
    }
}
