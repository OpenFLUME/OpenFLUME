//! Exact-input memo of the real-fluid isentrope laws within one Newton
//! kernel: the nozzle and injector mass flows and the isentropic enthalpy
//! change of a turbomachine.
//!
//! Each law flashes along an isentrope, and a choked real-fluid nozzle runs a
//! golden-section search of about 45 (P, s) flashes.  The Jacobian builders
//! evaluate the residual once per finite-difference column and once per dual
//! seed, and most of those evaluations leave a given law's inputs untouched.
//! A law is a pure function of its inputs (every flash starts from a cleared
//! EOS state), so a value looked up by the exact bits of the inputs is the
//! value the evaluation would return.  The kernel clears the memo whenever its
//! frozen state maps change.

use crate::fluids::FluidResult;
use crate::scalar::Scalar;

/// Entries kept per law: the base point of a Jacobian build and the
/// perturbed points of the columns that move the law's own inputs (a
/// central-difference pressure column visits two).
const WAYS: usize = 4;

/// Inputs of a law, as bits: the scalar inputs, then the composition of a
/// mixture state, one entry per component.
type Key = Vec<u64>;

/// A law's value and, once a dual evaluation asked for them, its partials
/// with respect to its three scalar inputs.
#[derive(Debug, Clone)]
struct Entry {
    key: Key,
    value: f64,
    partials: Option<[f64; 3]>,
}

/// One memo slot per branch, most recent entry first.
#[derive(Debug, Default)]
pub(crate) struct LawMemo {
    slots: Vec<Vec<Entry>>,
}

fn key(inputs: &[f64]) -> Key {
    inputs.iter().map(|v| v.to_bits()).collect()
}

impl LawMemo {
    pub(crate) fn new(n_branch: usize) -> Self {
        Self {
            slots: vec![Vec::new(); n_branch],
        }
    }

    pub(crate) fn clear(&mut self) {
        for s in &mut self.slots {
            s.clear();
        }
    }

    /// The value and partials held for `k`, moved to the front of the slot.
    fn find(&mut self, j: usize, k: &Key) -> Option<(f64, Option<[f64; 3]>)> {
        let slot = &mut self.slots[j];
        let i = slot.iter().position(|e| &e.key == k)?;
        let e = slot.remove(i);
        let found = (e.value, e.partials);
        slot.insert(0, e);
        Some(found)
    }

    fn put(&mut self, j: usize, e: Entry) {
        let slot = &mut self.slots[j];
        if let Some(i) = slot.iter().position(|x| x.key == e.key) {
            slot.remove(i);
        }
        slot.insert(0, e);
        slot.truncate(WAYS);
    }

    /// The value of branch `j`'s law at `inputs`, evaluating `value` on a
    /// miss.
    pub(crate) fn value(
        &mut self,
        j: usize,
        inputs: &[f64],
        value: impl FnOnce() -> FluidResult<f64>,
    ) -> FluidResult<f64> {
        let k = key(inputs);
        if let Some((value, _)) = self.find(j, &k) {
            return Ok(value);
        }
        let v = value()?;
        self.put(
            j,
            Entry {
                key: k,
                value: v,
                partials: None,
            },
        );
        Ok(v)
    }

    /// The value of branch `j`'s law at `inputs` and its partials,
    /// evaluating `with_partials` on a miss or when only the value is held.
    pub(crate) fn value_with_partials(
        &mut self,
        j: usize,
        inputs: &[f64],
        with_partials: impl FnOnce() -> FluidResult<(f64, [f64; 3])>,
    ) -> FluidResult<(f64, [f64; 3])> {
        let k = key(inputs);
        if let Some((value, Some(p))) = self.find(j, &k) {
            return Ok((value, p));
        }
        let (v, p) = with_partials()?;
        self.put(
            j,
            Entry {
                key: k,
                value: v,
                partials: Some(p),
            },
        );
        Ok((v, p))
    }
}

/// `v` with the first-order dependence `Σ ∂v/∂xᵢ · dxᵢ` on the evaluation
/// scalars `x` (a dual number's derivative; on `f64` exactly `v`).
pub(crate) fn lift<S: Scalar>(v: f64, partials: [f64; 3], x: [S; 3]) -> S {
    let mut out = S::constant(v);
    if S::HAS_DERIVATIVE {
        for (g, xi) in partials.into_iter().zip(x) {
            out += (xi - xi.value()) * g;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inputs_that_differ_past_the_fifth_entry_are_distinct_keys() {
        // A three-component mixture's law: (P, h, P_out, Y_1, Y_2, Y_3).
        let mut memo = LawMemo::new(1);
        let a = [1e5, 2e4, 5e4, 0.2, 0.3, 0.5];
        let b = [1e5, 2e4, 5e4, 0.2, 0.3, 0.4];
        assert_eq!(memo.value(0, &a, || Ok(1.0)).unwrap(), 1.0);
        assert_eq!(memo.value(0, &b, || Ok(2.0)).unwrap(), 2.0);
        assert_eq!(memo.value(0, &a, || Ok(3.0)).unwrap(), 1.0);
    }
}
