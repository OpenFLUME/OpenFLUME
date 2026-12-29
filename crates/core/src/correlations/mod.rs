//! Convection-correlation models — public entry point.
//!
//! The implementation is split by concern:
//!
//! | module                | role |
//! | --------------------- | ---- |
//! | [`dispatcher`]        | [`evaluate_convection_h`] — picks the configured model, applies the shared fallback-floor clamp + under-relaxation.  The "how h is computed" file. |
//! | [`types`]             | [`ConvectionCorrelation`] / [`CorrelationCtx`] / [`CorrelationState`] / shared-state shapes, [`FALLBACK_H_FLOOR`], [`H_RELAX`]. |
//! | [`dittus_boelter`]    | Dittus–Boelter Nu correlation. |
//! | [`miropolskii`]       | Miropolskii film-boiling correlation (+ the public [`miropolskii_pipe_h`] helper). |
//! | [`dh_sat_bundle`]     | Saturation-property bundle assembly shared by the darrHartwig/ttWf wrappers. |
//! | [`darr_hartwig_wrapper`] | Fluid-bound Darr–Hartwig wrapper + step-level rewet-latch update (the pure algebra lives in [`crate::dar_hartwig`]). |
//! | [`tt_wf_wrapper`]     | Fluid-bound TT-WF wrapper + the accepted-step wetted-fraction state lifecycle (pure model in [`crate::tt_wf`]). |
//! | [`custom_correlation`]| User h-expression evaluation (the `custom` model) and its documented scope. |
//! | [`horizontal_surface`] | Natural convection at a horizontal surface (the liquid surface of a two-zone tank). |
//! | [`mass_flux`]         | [`mass_flux_at_node`] / [`conductor_fluid`] — tiny helpers shared by every model path. |
//!
//! [`evaluate_convection_h`], [`update_darr_hartwig_latches`] and
//! [`update_tt_wf_states`] are the three functions the solver calls;
//! everything else is either a building block for those or a narrower public
//! API ([`miropolskii_pipe_h`], [`CUSTOM_H_SCOPE_IDENTIFIERS`] for the UI).
//!
//! All fluid access goes through `FluidModel`; a conductor whose fluid node
//! is served by a model without the capability a correlation needs (a
//! saturation curve for the boiling models, an enthalpy state carrying `k`
//! for Dittus–Boelter) takes the documented fallback-h path of each model.

pub mod custom_correlation;
pub mod darr_hartwig_wrapper;
pub mod dh_sat_bundle;
pub mod dispatcher;
pub mod dittus_boelter;
pub mod horizontal_surface;
pub mod mass_flux;
pub mod miropolskii;
pub mod tt_wf_wrapper;
pub mod types;

pub use custom_correlation::{CUSTOM_H_SCOPE_IDENTIFIERS, evaluate_custom_correlation_h};
pub use darr_hartwig_wrapper::{
    DarrHartwigHeatFluxArgs, DarrHartwigHeatFluxFailure, DarrHartwigHeatFluxOutcome,
    darr_hartwig_heat_flux, update_darr_hartwig_latches,
};
pub use dh_sat_bundle::{DhSatBundle, VaporLookup, assemble_dh_sat_bundle};
pub use dispatcher::evaluate_convection_h;
pub use dittus_boelter::{dittus_boelter_h, dittus_boelter_h_default};
pub use mass_flux::{conductor_fluid, mass_flux_at_node};
pub use miropolskii::{miropolskii_h, miropolskii_pipe_h};
pub use tt_wf_wrapper::{
    TtWfHeatFluxArgs, evaluate_tt_wf_conductor, tt_wf_heat_flux, tt_wf_quench_front_z,
    update_tt_wf_states,
};
pub use types::{
    ConvectionCorrelation, CorrelationBranch, CorrelationConductor, CorrelationCtx,
    CorrelationNodeKind, CorrelationState, CustomExpressionCache, DarrHartwigSharedState,
    DhLatchEntry, FALLBACK_H_FLOOR, H_RELAX, NodeFluidLookup, NodeFluidMap, TtWfRegimeLabel,
    TtWfSharedState, TtWfStepSnapshot, TtWfWall,
};
