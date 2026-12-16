//! Errors of the shared model / solve layer and the process exit status.

use std::path::PathBuf;

use crate::assign::AssignError;
use openflume_core::config::ConfigDecodeError;
use openflume_core::solver::SolverError;
use openflume_core::text::ParseError;

/// Process exit status of the `openflume` binary (documented in
/// `docs/cli.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitStatus {
    /// Success (and, for `solve`/`sweep`, every case converged).
    Ok,
    /// The input was valid but a solve did not converge (or the solver failed).
    NotConverged,
    /// The input was invalid: unreadable, unparsable, failing validation, or
    /// a bad command line.
    InvalidInput,
    /// Interrupted by Ctrl-C; the partial result was written.
    Interrupted,
}

impl ExitStatus {
    /// The process exit code.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            ExitStatus::Ok => 0,
            ExitStatus::NotConverged => 1,
            ExitStatus::InvalidInput => 2,
            ExitStatus::Interrupted => 130,
        }
    }
}

impl From<ExitStatus> for std::process::ExitCode {
    fn from(status: ExitStatus) -> Self {
        std::process::ExitCode::from(status.code())
    }
}

/// Why a model could not be turned into a [`NetworkConfig`](openflume_core::schema::NetworkConfig).
#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    #[error("{}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// `.fn` text with syntax or structural errors (nothing decodable).
    #[error("could not parse model{}", format_parse_errors(.0))]
    Parse(Vec<ParseError>),
    /// A `.json` config (or a patched config) failed the structural decoder.
    #[error("{0}")]
    Decode(#[from] ConfigDecodeError),
    /// A `--set` / sweep assignment that does not apply to the model.
    #[error("--set: {0}")]
    Assign(AssignError),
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
