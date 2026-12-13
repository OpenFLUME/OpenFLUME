//! Pool of mutable [`HeosState`]s shared by the operations of one
//! [`RealFluid`](super::RealFluid).
//!
//! The TypeScript model keeps ONE cached `AbstractState` per fluid and
//! repositions it for every call; that is fast but only valid single-threaded
//! (and forces `getSatProps` to re-flash the state it clobbered).  Here every
//! operation checks a state out for its duration and returns it afterwards,
//! so concurrent callers never serialize on a flash — the pool lock is held
//! only for the push/pop — and an operation's state can never be repositioned
//! under it.  A [`HeosState`] carries no result from one `update` to the next
//! (`update` clears it first; verified bit-for-bit by
//! `tests/real_fluid_threads.rs`), so a pooled state is interchangeable with a
//! fresh one and results are independent of the pool's history.

use std::sync::{Arc, Mutex, MutexGuard};

use openflume_heos::{Fluid, HeosState};

/// States kept for reuse.  More than the number of concurrent callers only
/// costs memory; fewer only costs an allocation per surplus caller.
const POOL_CAPACITY: usize = 32;

#[derive(Debug)]
pub(super) struct StatePool {
    fluid: Arc<Fluid>,
    free: Mutex<Vec<HeosState>>,
}

pub(super) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic while a cache lock was held can only have left a consistent map
    // (every critical section is a single insert/lookup); keep serving.
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl StatePool {
    pub(super) fn new(fluid: Arc<Fluid>) -> Self {
        Self {
            fluid,
            free: Mutex::new(Vec::new()),
        }
    }

    pub(super) fn fluid(&self) -> &Arc<Fluid> {
        &self.fluid
    }

    pub(super) fn take(&self) -> PooledState<'_> {
        let state = lock(&self.free)
            .pop()
            .unwrap_or_else(|| HeosState::new(self.fluid.clone()));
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
pub(super) struct PooledState<'a> {
    pool: &'a StatePool,
    state: Option<HeosState>,
}

impl PooledState<'_> {
    /// Replace the state with a brand-new one (`getFreshState`): the recovery
    /// for a state an unrecoverable EOS failure may have left corrupted.  The
    /// old state is dropped, never returned to the pool.
    pub(super) fn replace_fresh(&mut self) {
        self.state = Some(HeosState::new(self.pool.fluid.clone()));
    }
}

impl std::ops::Deref for PooledState<'_> {
    type Target = HeosState;
    fn deref(&self) -> &HeosState {
        self.state.as_ref().expect("state present until drop")
    }
}

impl std::ops::DerefMut for PooledState<'_> {
    fn deref_mut(&mut self) -> &mut HeosState {
        self.state.as_mut().expect("state present until drop")
    }
}

impl Drop for PooledState<'_> {
    fn drop(&mut self) {
        if let Some(state) = self.state.take() {
            let mut free = lock(&self.pool.free);
            if free.len() < POOL_CAPACITY {
                free.push(state);
            }
        }
    }
}
