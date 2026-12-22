//! The persisted model schema (`NetworkConfig` and friends) and result types.
//!
//! JSON field names are camelCase and identical to those of OpenFLUME 0.4, so
//! its `.fn` files and JSON configs load unchanged.  Unknown fields are
//! rejected; see [`crate::config`].

pub mod branches;
pub mod fluids;
pub mod ids;
pub mod interfaces;
pub mod junctions;
pub mod logic;
pub mod network;
pub mod nodes;
pub mod param;
pub mod results;
pub mod shafts;
pub mod solids;
pub mod tanks;
pub mod variants;
mod visit;

pub use branches::*;
pub use fluids::*;
pub use ids::{BranchId, ConductorId, InterfaceId, NodeId, TankId};
pub use interfaces::*;
pub use junctions::*;
pub use logic::*;
pub use network::*;
pub use nodes::*;
pub use param::*;
pub use results::*;
pub use shafts::*;
pub use solids::*;
pub use tanks::*;
pub use variants::*;
