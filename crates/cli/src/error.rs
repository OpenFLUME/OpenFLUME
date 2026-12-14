//! Errors of the shared model / solve layer and their process exit codes.

use openflume_core::config::ConfigDecodeError;
use openflume_core::solver::SolverError;
use openflume_core::text::ParseError;

/// Process exit codes of the `openflume` binary.
pub mod exit {
    /// Success (and, for `solve`/`sweep`, every case converged).
    pub const OK: i32 = 0;
    /// The input was valid but a solve did not converge (or was cancelled).
    pub const NOT_CONVERGED: i32 = 1;
    /// The input was invalid: unreadable, unparsable, failing validation, or
    /// a bad command line.
    pub const INVALID_INPUT: i32 = 2;
}

/// Why a model could not be turned into a [`NetworkConfig`](openflume_core::schema::NetworkConfig).
#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    #[error("{path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    /// `.fn` text with syntax or structural errors (nothing decodable).
    #[error("could not parse model{}", format_parse_errors(.0))]
    Parse(Vec<ParseError>),
    /// A `.json` config (or a patched config) failed the structural decoder.
    #[error("{0}")]
    Decode(#[from] ConfigDecodeError),
    #[error("{0}")]
    Other(String),
}

fn format_parse_errors(errors: &[ParseError]) -> String {
    let mut out = String::new();
    for e in errors {
        out.push_str("\n  - ");
        if let Some(line) = e.line {
            out.push_str(&format!("line {line}: "));
        }
        out.push_str(&e.message);
    }
    out
}

/// Why a solve did not produce a result.
#[derive(Debug, thiserror::Error)]
pub enum SolveError {
    /// The model decoded but failed semantic validation.
    #[error("network failed validation ({} error{})", .0.len(), if .0.len() == 1 { "" } else { "s" })]
    Validation(Vec<String>),
    #[error("{0}")]
    Solver(#[from] SolverError),
}
