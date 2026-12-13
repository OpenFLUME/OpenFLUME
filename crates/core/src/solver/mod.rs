//! Steady/transient solver machinery. Only the dependency-free leaves live
//! here so far; the rest of `solver/*` is ported later.

pub mod linalg;
pub mod outer_cycle;
pub mod safe_props;
