//! Crash-proof real-fluid property access (`solver/safeProps.ts`).
//!
//! The EOS can fail on states near the saturation dome or outside its valid
//! range, and a single unhandled failure would kill the whole solve.  These
//! wrappers clamp the inputs to the fluid's valid P–h box and then walk a
//! fallback cascade, recording every fallback in
//! [`diagnostics`](crate::diagnostics) so silent corruption is impossible to
//! miss.
//!
//! # The cascade and how it maps to `openflume-heos`
//!
//! 1. `fresh_factory` — only when the failure text signals an unrecoverable
//!    EOS abort (a corrupted cached WASM `AbstractState`): re-flash on a
//!    brand-new state ([`FluidModel::fresh_state_ph`]).  `openflume-heos`
//!    cannot abort, so this rung is reached only by a backend that reports
//!    such text.
//! 2. `props_si` — direct, uncached property calls
//!    ([`FluidModel::direct_state_ph`]).  This rung recovers states whose
//!    cached/saturation machinery failed but whose plain `(P, h)` flash is
//!    fine (e.g. a degenerate near-critical dome the saturation solver
//!    refuses).
//! 3. `saturation_dome` — analytic saturation-dome reconstruction from the
//!    saturation bundle (physically correct).
//! 4. `last_resort` — a physically wrong but finite placeholder so the solver
//!    survives instead of dying; counted, and the step solver refuses to
//!    certify any attempt during which it fired.
//!
//! Deviation from the TypeScript (documented, intentional): coolprop-wasm's
//! `PropsSI` never throws, it returns `Infinity`, so the TypeScript `propsSI`
//! rung "succeeded" with an all-`Infinity` state whenever the direct calls
//! failed too (non-finite input, a flash the EOS rejects), and the dome and
//! last-resort rungs below it were unreachable except through a WASM abort.
//! That contradicts the cascade's stated purpose (a FINITE state so the solve
//! survives).  Here the rung accepts a result only when `T` and `ρ` are
//! finite, and non-finite `μ`/`k`/`cp` take the "fluid lacks the model"
//! defaults (`0` / `None` / `None`) the TypeScript `catch` blocks intended.

use crate::diagnostics::{StatePhFallbackTier, record_state_ph_fallback};
use crate::fluids::real_fluid::{js_to_exponential, js_to_fixed};
use crate::fluids::{FluidError, FluidModel, FluidPhase, FluidResult, PHState, clamp_to_valid_ph};

/// EOS-agnostic P–h clamp (`clampToValidPHFor`): real fluids get their
/// tabulated valid box, the analytic models are defined everywhere and pass
/// through unclamped.
pub fn clamp_to_valid_ph_for(fluid: &dyn FluidModel, p: f64, h: f64) -> (f64, f64) {
    clamp_to_valid_ph(fluid, p, h)
}

fn is_abort_message(msg: &str) -> bool {
    msg.contains("abort") || msg.contains("Abort") || msg.contains("out of bounds")
}

/// Safe wrapper for `state_ph` with clamping and the recovery cascade above.
/// Unbounded models (`capabilities().bounded == false`: the analytic
/// closures) evaluate directly — their `state_ph` is closed-form and total.
/// For bounded models this never fails: the last tier is a finite
/// placeholder.
pub fn safe_state_ph(
    fluid: &dyn FluidModel,
    p: f64,
    h: f64,
    _context: Option<&str>,
) -> FluidResult<PHState> {
    if !fluid.capabilities().bounded {
        return fluid.state_ph(p, h);
    }
    let (cp_, ch) = fluid.clamp_to_valid_ph(p, h);
    let err = match fluid.state_ph(cp_, ch) {
        Ok(state) => return Ok(state),
        Err(e) => e,
    };
    // Corrupted cached-state recovery: try a fresh state.
    if is_abort_message(&err.to_string())
        && let Ok(state) = fluid.fresh_state_ph(cp_, ch)
    {
        record_state_ph_fallback(StatePhFallbackTier::FreshFactory);
        return Ok(state);
    }
    // Direct-property fallback (slower but avoids any cached-state issues)
    if let Some(state) = fluid.direct_state_ph(cp_, ch) {
        record_state_ph_fallback(StatePhFallbackTier::PropsSi);
        return Ok(state);
    }
    // Saturation-dome fallback
    if let Ok(sat) = fluid.saturation(cp_)
        && ch >= sat.hf
        && ch <= sat.hg
    {
        let x = (ch - sat.hf) / (sat.hg - sat.hf);
        let rho = 1.0 / (x / sat.rhog + (1.0 - x) / sat.rhof);
        let mu = 1.0 / (x / sat.mug + (1.0 - x) / sat.muf);
        record_state_ph_fallback(StatePhFallbackTier::SaturationDome);
        return Ok(PHState {
            t: sat.tsat,
            rho,
            quality: Some(x),
            mu,
            k: None,
            cp: None,
            phase: FluidPhase::TwoPhase,
        });
    }
    // Nothing worked — return a physically-wrong but finite fallback so the
    // solver survives.  Counted: the step solver refuses to certify any
    // attempt during which this fired (see `diagnostics`), so the value can
    // keep an iteration alive but never reaches a state reported as
    // converged.
    record_state_ph_fallback(StatePhFallbackTier::LastResort);
    Ok(PHState {
        t: 300.0,
        rho: 100.0,
        quality: None,
        mu: 1e-5,
        k: None,
        cp: Some(1000.0),
        phase: FluidPhase::Supercritical,
    })
}

/// Safe wrapper for `internal_energy_ph`: clamps, then recovers from a failed
/// single-phase flash through the exact identity `u = h − P/ρ`.
///
/// CoolProp's single-phase H–P flash can misroute near the saturation-dome
/// edge (e.g. N₂O at high P: "Hmolar below the minimum value").  The identity
/// holds for any equilibrium state, so this is not a fabricated value; it uses
/// the robust [`safe_state_ph`] cascade, which already handles the dome and
/// near-edge states.  Only if that also fails is an error returned.
pub fn safe_internal_energy_ph(
    fluid: &dyn FluidModel,
    p: f64,
    h: f64,
    context: Option<&str>,
) -> FluidResult<f64> {
    if !fluid.capabilities().bounded {
        return fluid.internal_energy_ph(p, h);
    }
    let (cp_, ch) = fluid.clamp_to_valid_ph(p, h);
    let err = match fluid.internal_energy_ph(cp_, ch) {
        Ok(u) => return Ok(u),
        Err(e) => e,
    };
    let inner = context.map_or_else(
        || "u=h−P/ρ fallback".to_string(),
        |c| format!("{c} (u=h−P/ρ)"),
    );
    match safe_state_ph(fluid, cp_, ch, Some(&inner)) {
        Ok(ph) => Ok(ch - cp_ / ph.rho),
        Err(_) => {
            let ctx = context.map_or_else(String::new, |c| format!("{c} — "));
            Err(FluidError::Property(format!(
                "{ctx}Internal-energy failure for {} at P={} Pa, h={} J/kg: {err}",
                fluid.metadata().name.unwrap_or_default(),
                js_to_exponential(p, 3),
                js_to_fixed(h, 2),
            )))
        }
    }
}
