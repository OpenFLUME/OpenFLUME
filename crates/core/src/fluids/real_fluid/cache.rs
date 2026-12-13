//! Bounded exact-key maps behind the real-fluid property caches.
//!
//! Several caches are keyed by the EXACT pressure double (deliberately:
//! quantized keys can flip the phase branch across tiny finite-difference
//! steps).  Exact keys never collide across a continuously drifting pressure
//! field, so an unbounded map grows by one entry per (node, step, call-site)
//! on long transients — the 2026-08-07 Darr–Hartwig 161.72 psia run died of
//! exactly that in the TypeScript tool.  Eviction only discards a memoized
//! value that is recomputed identically on the next call (the EOS is
//! deterministic), so results stay bit-exact while memory stays bounded.

use std::collections::{BTreeMap, HashMap};
use std::hash::{BuildHasherDefault, Hash, Hasher};
use std::sync::Mutex;

use super::pool::lock;

/// Capacity of the exact-pressure-keyed property caches.  Sized far above any
/// simultaneous working set (a 50-node network touches ~10² distinct
/// pressures per h-map refresh; each entry is ~150 B) and far below anything
/// that can threaten memory on million-step transients.
pub const PROPERTY_CACHE_CAPACITY: usize = 8192;

/// FxHash-style hasher for the `u64` / `(u64, u64)` bit-pattern keys: the
/// default SipHash costs more than the cache hit it guards.  The keys are
/// IEEE bit patterns of solver state (no adversarial input), so HashDoS
/// resistance is irrelevant.
#[derive(Default, Clone, Copy)]
pub struct BitsHasher(u64);

const FX_SEED: u64 = 0x51_7c_c1_b7_27_22_0a_95;

impl Hasher for BitsHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(u64::from(b));
        }
    }
    #[inline]
    fn write_u64(&mut self, x: u64) {
        self.0 = (self.0.rotate_left(5) ^ x).wrapping_mul(FX_SEED);
    }
}

pub type BitsBuild = BuildHasherDefault<BitsHasher>;

/// Cache key of an `f64`: its IEEE bits with `-0 ≡ +0` and all NaNs equal
/// (the TypeScript string keys print `-0` as `"0"` and every NaN as `"NaN"`).
#[inline]
pub fn key_bits(x: f64) -> u64 {
    if x == 0.0 {
        0
    } else if x.is_nan() {
        f64::NAN.to_bits()
    } else {
        x.to_bits()
    }
}

/// Bounded least-recently-used map (`LruMap`): a hit refreshes recency, and
/// inserting beyond `capacity` evicts the least recently used entry.
#[derive(Debug, Clone)]
pub struct LruMap<K, V> {
    capacity: usize,
    tick: u64,
    map: HashMap<K, (V, u64), BitsBuild>,
    order: BTreeMap<u64, K>,
}

impl<K: Hash + Eq + Clone, V: Clone> LruMap<K, V> {
    /// # Panics
    /// If `capacity < 1` (an invariant of the call sites; TypeScript throws).
    pub fn new(capacity: usize) -> Self {
        assert!(
            capacity >= 1,
            "LruMap capacity must be >= 1, got {capacity}"
        );
        Self {
            capacity,
            tick: 0,
            map: HashMap::default(),
            order: BTreeMap::new(),
        }
    }

    fn next_tick(&mut self) -> u64 {
        self.tick += 1;
        self.tick
    }

    pub fn get(&mut self, key: &K) -> Option<V> {
        let tick = self.next_tick();
        let (value, old_tick) = {
            let entry = self.map.get_mut(key)?;
            let old = entry.1;
            entry.1 = tick;
            (entry.0.clone(), old)
        };
        // Refresh recency: move the key to the newest slot.
        self.order.remove(&old_tick);
        self.order.insert(tick, key.clone());
        Some(value)
    }

    pub fn set(&mut self, key: K, value: V) {
        let tick = self.next_tick();
        if let Some((_, old_tick)) = self.map.get(&key) {
            self.order.remove(old_tick);
        }
        self.order.insert(tick, key.clone());
        self.map.insert(key, (value, tick));
        while self.map.len() > self.capacity {
            let Some((_, oldest)) = self.order.pop_first() else {
                break;
            };
            self.map.remove(&oldest);
        }
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
    }
}

/// Bounded two-generation map (segmented FIFO with promotion) — an
/// approximate LRU whose HIT PATH does no bookkeeping for young entries.
/// LruMap's classic delete + re-insert recency refresh measured ~14 % of
/// solver wall on the hot property caches (hundreds of thousands of hits per
/// solve), almost all of it pure bookkeeping; here a young-generation hit
/// does no mutation at all.
///
/// Eviction is BULK: when the young generation reaches `capacity / 2` it
/// becomes the old generation and the previous old generation is dropped.
/// Keys hit while in the old generation are promoted back to young, so hot
/// keys survive swaps.  Total size ≤ capacity.
#[derive(Debug, Clone)]
pub struct GenCacheMap<K, V> {
    young: HashMap<K, V, BitsBuild>,
    old: HashMap<K, V, BitsBuild>,
    half: usize,
}

impl<K: Hash + Eq + Clone, V: Clone> GenCacheMap<K, V> {
    /// # Panics
    /// If `capacity < 2` (an invariant of the call sites; TypeScript throws).
    pub fn new(capacity: usize) -> Self {
        assert!(
            capacity >= 2,
            "GenCacheMap capacity must be >= 2, got {capacity}"
        );
        Self {
            young: HashMap::default(),
            old: HashMap::default(),
            half: capacity / 2,
        }
    }

    pub fn get(&mut self, key: &K) -> Option<V> {
        if let Some(y) = self.young.get(key) {
            return Some(y.clone());
        }
        if let Some(o) = self.old.remove(key) {
            self.set_young(key.clone(), o.clone()); // promote: hot keys outlive generation swaps
            return Some(o);
        }
        None
    }

    /// Read without promoting or touching either generation (diagnostics).
    pub fn peek(&self, key: &K) -> Option<&V> {
        self.young.get(key).or_else(|| self.old.get(key))
    }

    pub fn set(&mut self, key: K, value: V) {
        self.old.remove(&key);
        self.set_young(key, value);
    }

    fn set_young(&mut self, key: K, value: V) {
        self.young.insert(key, value);
        if self.young.len() >= self.half {
            self.old = std::mem::take(&mut self.young);
        }
    }

    pub fn len(&self) -> usize {
        self.young.len() + self.old.len()
    }

    pub fn is_empty(&self) -> bool {
        self.young.is_empty() && self.old.is_empty()
    }

    pub fn clear(&mut self) {
        self.young.clear();
        self.old.clear();
    }
}

/// Number of independently locked shards of a [`ShardedGenCache`].
const SHARDS: usize = 16;

/// A [`GenCacheMap`] split into independently locked shards (by key hash) so
/// threads sharing one [`RealFluid`](super::RealFluid) do not queue on one
/// mutex for the ~20 ns of a cache hit.  Measured on the vapor sweep of
/// `examples/bench_real_fluid.rs`: with a single lock the hit path fell from
/// 56 M calls/s on one thread to 14 M calls/s total on eight; sharded it
/// scales.  The total size stays ≤ `capacity` (each shard holds
/// `capacity / SHARDS`); eviction is per shard, which only changes WHICH
/// memoized values are recomputed, never their value.
#[derive(Debug)]
pub(super) struct ShardedGenCache<K, V> {
    shards: Box<[Mutex<GenCacheMap<K, V>>]>,
}

impl<K: Hash + Eq + Clone, V: Clone> ShardedGenCache<K, V> {
    pub(super) fn new(capacity: usize) -> Self {
        let per_shard = (capacity / SHARDS).max(2);
        Self {
            shards: (0..SHARDS)
                .map(|_| Mutex::new(GenCacheMap::new(per_shard)))
                .collect(),
        }
    }

    fn shard(&self, key: &K) -> &Mutex<GenCacheMap<K, V>> {
        let mut h = BitsHasher::default();
        key.hash(&mut h);
        // Multiplicative hashing: the high bits are the well-mixed ones.
        &self.shards[(h.finish() >> 40) as usize % SHARDS]
    }

    pub(super) fn get(&self, key: &K) -> Option<V> {
        lock(self.shard(key)).get(key)
    }

    pub(super) fn set(&self, key: K, value: V) {
        lock(self.shard(&key)).set(key, value);
    }

    /// Read-modify-write of one entry (`Default` when absent) under the shard
    /// lock, so concurrent writers of different fields of the same key merge
    /// instead of overwriting each other.
    pub(super) fn update(&self, key: K, f: impl FnOnce(&mut V))
    where
        V: Default,
    {
        let mut shard = lock(self.shard(&key));
        let mut value = shard.get(&key).unwrap_or_default();
        f(&mut value);
        shard.set(key, value);
    }

    pub(super) fn len(&self) -> usize {
        self.shards.iter().map(|s| lock(s).len()).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lru_evicts_least_recently_used_beyond_capacity_and_refreshes_recency_on_get() {
        let mut m = LruMap::new(3);
        m.set("a", 1);
        m.set("b", 2);
        m.set("c", 3);
        assert_eq!(m.get(&"a"), Some(1)); // a now most-recent
        m.set("d", 4); // evicts b (oldest untouched)
        assert_eq!(m.get(&"b"), None);
        assert_eq!(m.get(&"a"), Some(1));
        assert_eq!(m.get(&"c"), Some(3));
        assert_eq!(m.get(&"d"), Some(4));
        m.set("e", 5); // evicts a
        assert_eq!(m.get(&"a"), None);
        assert_eq!(m.len(), 3);
        // re-set of an existing key must not grow the map
        m.set("c", 30);
        assert_eq!(m.len(), 3);
        assert_eq!(m.get(&"c"), Some(30));
    }

    #[test]
    #[should_panic(expected = "capacity")]
    fn lru_rejects_non_positive_capacity() {
        let _ = LruMap::<u64, u64>::new(0);
    }

    #[test]
    fn gen_cache_stays_bounded_promotes_hot_keys_and_bulk_evicts_cold_ones() {
        let mut m = GenCacheMap::new(8); // generations of 4
        for i in 0..100u64 {
            m.set(i, i * 10);
            m.get(&0); // key 0 stays hot: promoted back to young on every access
            assert!(m.len() <= 8);
        }
        assert_eq!(m.get(&0), Some(0)); // hot key survived 100 inserts
        assert_eq!(m.get(&1), None); // cold key was bulk-evicted
        assert_eq!(m.get(&99), Some(990)); // recent keys still present
    }

    #[test]
    #[should_panic(expected = "capacity")]
    fn gen_cache_rejects_capacity_below_two() {
        let _ = GenCacheMap::<u64, u64>::new(1);
    }

    #[test]
    fn sharded_cache_stays_bounded_and_merges_updates() {
        let c = ShardedGenCache::<(u64, u64), (Option<u64>, Option<u64>)>::new(256);
        for i in 0..5000u64 {
            c.update((i, i ^ 0xdead), |e| e.0 = Some(i));
            assert!(c.len() <= 256);
        }
        c.update((4999, 4999 ^ 0xdead), |e| e.1 = Some(7));
        let e = c.get(&(4999, 4999 ^ 0xdead)).unwrap();
        assert_eq!(e, (Some(4999), Some(7)));
        // The shards are used evenly enough that a small working set survives.
        let c = ShardedGenCache::<u64, u64>::new(8192);
        for i in 0..400u64 {
            c.set(f64::to_bits(1e6 + i as f64 * 0.37), i);
        }
        assert_eq!(c.len(), 400);
    }

    #[test]
    fn key_bits_follows_js_string_keys() {
        assert_eq!(key_bits(-0.0), key_bits(0.0));
        assert_eq!(key_bits(f64::NAN), key_bits(-f64::NAN));
        assert_ne!(key_bits(1.0), key_bits(1.0 + f64::EPSILON));
    }
}
