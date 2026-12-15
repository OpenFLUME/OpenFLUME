//! Pool of mutable EOS states ([`EosState`]) shared by the operations of one
//! [`EosFluid`](super::EosFluid).
//!
//! The TypeScript model keeps ONE cached `AbstractState` per fluid and
//! repositions it for every call; that is fast but only valid single-threaded
//! (and forces `getSatProps` to re-flash the state it clobbered).  Here every
//! operation checks a state out for its duration and returns it afterwards,
//! so concurrent callers never serialize on a flash — the pool lock is held
//! only for the push/pop — and an operation's state can never be repositioned
//! under it.  An [`EosState`] carries no result from one `update` to the next
//! (`update` clears it first; verified bit-for-bit by
//! `tests/real_fluid_threads.rs`), so a pooled state is interchangeable with a
//! fresh one and results are independent of the pool's history.

use std::sync::{Arc, Mutex, MutexGuard};

use super::eos_state::EosState;

/// States kept for reuse.  More than the number of concurrent callers only
/// costs memory; fewer only costs an allocation per surplus caller.
const POOL_CAPACITY: usize = 32;

pub(super) struct StatePool<S: EosState> {
    fluid: Arc<S::Source>,
    free: Mutex<Vec<S>>,
}

impl<S: EosState> std::fmt::Debug for StatePool<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StatePool")
            .field("fluid", &self.fluid)
            .finish_non_exhaustive()
    }
}

pub(super) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic while a cache lock was held can only have left a consistent map
    // (every critical section is a single insert/lookup); keep serving.
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl<S: EosState> StatePool<S> {
    pub(super) fn new(fluid: Arc<S::Source>) -> Self {
        Self {
            fluid,
            free: Mutex::new(Vec::new()),
        }
    }

    pub(super) fn fluid(&self) -> &Arc<S::Source> {
        &self.fluid
    }

    pub(super) fn take(&self) -> PooledState<'_, S> {
        let state = lock(&self.free)
            .pop()
            .unwrap_or_else(|| S::new(self.fluid.clone()));
        PooledState {
            pool: self,
            state: Some(state),
        }
    }

    pub(super) fn idle(&self) -> usize {
        lock(&self.free).len()
    }
}

/// A checked-out state; returned to the pool on drop.
pub(super) struct PooledState<'a, S: EosState> {
    pool: &'a StatePool<S>,
    state: Option<S>,
}

impl<S: EosState> PooledState<'_, S> {
    /// Replace the state with a brand-new one (`getFreshState`): the recovery
    /// for a state an unrecoverable EOS failure may have left corrupted.  The
    /// old state is dropped, never returned to the pool.
    pub(super) fn replace_fresh(&mut self) {
        self.state = Some(S::new(self.pool.fluid.clone()));
    }
}

impl<S: EosState> std::ops::Deref for PooledState<'_, S> {
    type Target = S;
    fn deref(&self) -> &S {
        self.state.as_ref().expect("state present until drop")
    }
}

impl<S: EosState> std::ops::DerefMut for PooledState<'_, S> {
    fn deref_mut(&mut self) -> &mut S {
        self.state.as_mut().expect("state present until drop")
    }
}

impl<S: EosState> Drop for PooledState<'_, S> {
    fn drop(&mut self) {
        if let Some(state) = self.state.take() {
            let mut free = lock(&self.pool.free);
            if free.len() < POOL_CAPACITY {
                free.push(state);
            }
        }
    }
}
