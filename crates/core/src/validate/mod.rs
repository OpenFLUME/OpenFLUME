//! Network validation.
//!
//! Only the referential-integrity checks are ported so far; see
//! [`references`].  [`validate_network`] is the seam where the semantic
//! validator (`validate.ts`) will be wired in.

pub mod references;

use crate::schema::NetworkConfig;

/// Semantic validation: "can the solver run this?".  Returns one message per
/// problem; empty means runnable.
///
/// TODO(port): placeholder returning no issues until `validate.ts` is ported
/// (see PORTING.md "Pending tests").  Callers that must not hand out an
/// unvalidated config before then should inject their own validator through
/// `config::decode_and_validate_network_with` /
/// `text::parse_text_with_validator`.
pub fn validate_network(_config: &NetworkConfig) -> Vec<String> {
    Vec::new()
}
