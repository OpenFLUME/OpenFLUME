//! Typed element identifiers.
//!
//! A model names its elements by string ids, and those strings are the
//! persisted contract (`"id"`, `"from"`, `"to"`, result-map keys).  Each id
//! namespace gets its own type, so a branch id cannot be passed where a node id
//! is expected.  The namespaces follow `validate::references`: fluid and solid
//! nodes share ONE namespace (a conductor may join any two of them, and
//! a `heatInput` controller may target either), branches and conductors have
//! their own.
//!
//! Every id is `#[serde(transparent)]` over its `String`, so JSON and `.fn`
//! text are byte-identical to plain strings, and its `Hash`, `Eq`, `Ord` and
//! `Debug` are the string's: maps keyed by an id iterate, sort and print
//! exactly as they did when keyed by `String`, and `Borrow<str>` lets them be
//! looked up by `&str`.  Any string is a valid id at this level (ids from a
//! file are checked by validation, not by construction), so conversion from a
//! string is `From`, not `TryFrom`.

use std::borrow::Borrow;
use std::fmt;

use serde::{Deserialize, Serialize};

macro_rules! string_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            /// The id with text `id`.
            pub fn new(id: impl Into<String>) -> Self {
                $name(id.into())
            }

            /// The id's text.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }

            /// The id's text, by value.
            #[must_use]
            pub fn into_string(self) -> String {
                self.0
            }
        }

        /// The string's `Debug` (quoted), so messages built with `{:?}` read
        /// as they did when ids were `String`s.
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Debug::fmt(&self.0, f)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }

        impl Borrow<str> for $name {
            fn borrow(&self) -> &str {
                &self.0
            }
        }

        impl From<String> for $name {
            fn from(id: String) -> Self {
                $name(id)
            }
        }

        impl From<&str> for $name {
            fn from(id: &str) -> Self {
                $name(id.to_owned())
            }
        }

        impl From<&String> for $name {
            fn from(id: &String) -> Self {
                $name(id.clone())
            }
        }

        impl From<$name> for String {
            fn from(id: $name) -> String {
                id.0
            }
        }

        impl PartialEq<str> for $name {
            fn eq(&self, other: &str) -> bool {
                self.0 == other
            }
        }

        impl PartialEq<&str> for $name {
            fn eq(&self, other: &&str) -> bool {
                self.0 == *other
            }
        }

        impl PartialEq<String> for $name {
            fn eq(&self, other: &String) -> bool {
                &self.0 == other
            }
        }

        impl PartialEq<$name> for str {
            fn eq(&self, other: &$name) -> bool {
                self == other.0
            }
        }

        impl PartialEq<$name> for &str {
            fn eq(&self, other: &$name) -> bool {
                *self == other.0
            }
        }

        impl PartialEq<$name> for String {
            fn eq(&self, other: &$name) -> bool {
                *self == other.0
            }
        }
    };
}

string_id! {
    /// Id of a fluid node or a solid node (one namespace: `FluidNode::id`,
    /// `SolidNode::id`, branch and conductor endpoints).
    NodeId
}

string_id! {
    /// Id of a fluid branch (`Branch::id`).
    BranchId
}

string_id! {
    /// Id of a thermal conductor (`Conductor::id`).
    ConductorId
}

string_id! {
    /// Id of a moving-boundary interface (`Interface::id`).
    InterfaceId
}

string_id! {
    /// Id of a two-zone tank (`Tank::id`).
    TankId
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};

    use indexmap::IndexMap;

    use super::*;

    #[test]
    fn serialises_as_a_plain_string() {
        let id = NodeId::from("tank \"A\"");
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(json, serde_json::to_string("tank \"A\"").unwrap());
        assert_eq!(serde_json::from_str::<NodeId>(&json).unwrap(), id);
        let map: IndexMap<BranchId, f64> = [("b".into(), 1.0), ("a".into(), 2.0)].into();
        assert_eq!(serde_json::to_string(&map).unwrap(), r#"{"b":1.0,"a":2.0}"#);
    }

    #[test]
    fn decode_errors_match_string() {
        let id = serde_json::from_str::<NodeId>("3").unwrap_err().to_string();
        let s = serde_json::from_str::<String>("3").unwrap_err().to_string();
        assert_eq!(id, s);
    }

    #[test]
    fn orders_and_prints_like_the_string() {
        let mut ids: Vec<NodeId> = ["b", "B", "a10", "a2", ""].map(NodeId::from).into();
        ids.sort();
        let mut strings = vec!["b", "B", "a10", "a2", ""];
        strings.sort_unstable();
        assert_eq!(ids, strings);
        assert_eq!(format!("{:?}", NodeId::from("x")), format!("{:?}", "x"));
        assert_eq!(format!("{}", ConductorId::from("x")), "x");
        let tree: BTreeMap<NodeId, ()> = ids.iter().cloned().map(|i| (i, ())).collect();
        assert!(tree.keys().map(NodeId::as_str).eq(strings.iter().copied()));
    }

    #[test]
    fn maps_look_up_by_str() {
        let hash: HashMap<NodeId, u8> = [(NodeId::from("n"), 1)].into();
        assert_eq!(hash.get("n"), Some(&1));
        let index: IndexMap<BranchId, u8> = [(BranchId::from("b"), 2)].into();
        assert_eq!(index.get("b"), Some(&2));
    }
}
