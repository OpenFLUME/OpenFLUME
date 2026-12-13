//! Port of `propertyFallbackCertification.test.ts`.
//!
//! `safe_state_ph`'s final fallback tier returns a physically wrong but finite
//! state so an EOS failure does not kill the solve (`diagnostics`
//! `last_resort`).  A step that consumed such a value anywhere — residual,
//! Jacobian, node update — is built on fiction and must not be certified,
//! whatever residual the iteration then reports.
//!
//! The TypeScript test mocks `safeStatePH` to fabricate the tier on the first
//! call and asserts on `solveStateStep`'s `converged` / `propertyFallbacks`.
//! Those assertions belong to the step solver (pending `solver`); the
//! cascade itself — every tier, the counters, the finite last resort — is
//! covered by `tests/safe_props.rs`.

macro_rules! pending {
    ($($name:ident: $why:literal => $what:literal,)*) => {$(
        #[test]
        #[ignore = $why]
        fn $name() {
            unimplemented!($what);
        }
    )*};
}

pending! {
    control_the_step_certifies_when_every_property_evaluation_is_real:
        "pending: solver port (solveStateStep)" => "last-resort property fallback › control: the step certifies when every property evaluation is real",
    withdraws_a_steady_solves_certification_after_one_fabricated_evaluation:
        "pending: solver port (solveStateStep)" => "last-resort property fallback › withdraws a steady solve's certification after one fabricated evaluation",
    makes_a_transient_retry_cascade_discard_the_tainted_tier_and_re_solve:
        "pending: solver port (solveStateStep)" => "last-resort property fallback › makes a transient retry cascade discard the tainted tier and re-solve",
}
