//! Formula-bindable numeric parameters and the resolved-config guarantee.
//!
//! # Design: one config type, `Param` fields, checked `ResolvedNetworkConfig`
//!
//! The TypeScript schema types bindable fields as `NumberOrExpression` and
//! derives `ResolvedNetworkConfig` with a deep mapped type that strips every
//! `{ expr }`. Rust has no such type-level mapping, so the equivalent is:
//!
//! * [`Param`] is `Value(f64)` or `Expr { expr }` and appears in the single
//!   persisted [`NetworkConfig`] wherever a field can be bound;
//! * [`ResolvedNetworkConfig`] is a newtype around a `NetworkConfig` whose
//!   only constructor verifies that every [`Param`] is a value. The
//!   parameter-resolution module substitutes formulas through
//!   [`NetworkConfig::visit_params_mut`] and then calls
//!   [`ResolvedNetworkConfig::new`]; solver code that takes a
//!   `&ResolvedNetworkConfig` can read bindable fields with the infallible
//!   [`Param::resolved`] accessor.
//!
//! A config generic over the parameter type (`NetworkConfig<f64>` as the
//! resolved form) would make the guarantee a compile-time one, but it would
//! thread a type parameter through every node, branch, component, conductor
//! and variant patch (a variant's added entities are always unresolved), and
//! every consumer would have to name it. The checked newtype keeps one config
//! type for the decoder, text projection, editor and solver at the price of a
//! documented panic in [`Param::resolved`], which is unreachable through a
//! `ResolvedNetworkConfig`.

use std::fmt;
use std::ops::Deref;

use serde::de::{self, MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::NetworkConfig;
use super::solids::ConductionK;

/// A `[x, y]` pair of a schedule, pump curve or lookup table.
pub type Pair = [f64; 2];

/// A statically-bound model parameter: either a literal SI number or a
/// formula object `{ "expr": "…" }` written in the safe expression language
/// (`usercode::expression`) and resolved ONCE at validation/solve entry
/// against the static model scope (see `param_bindings`) — never during a
/// transient step or Newton iteration, so bindings cannot feed solver state
/// back into the Jacobian.
///
/// Formula capability covers scalar values edited in the Property Panel,
/// including physical coordinates. Canvas coordinates, schedules/tables,
/// solver settings, and dynamic runtime expression systems remain separate
/// and stay literal.
///
/// Which fields are bindable is exactly the set the TypeScript decoder
/// allowlists (`formulaFields.ts`), which is wider than the handful the
/// TypeScript schema annotates: every field typed `Param` here accepts a
/// formula, every `f64` field is literal.
#[derive(Debug, Clone, PartialEq)]
pub enum Param {
    Value(f64),
    Expr { expr: String },
}

impl Default for Param {
    fn default() -> Self {
        Param::Value(0.0)
    }
}

impl From<f64> for Param {
    fn from(v: f64) -> Self {
        Param::Value(v)
    }
}

impl Param {
    /// A formula parameter.
    pub fn expr(expr: impl Into<String>) -> Self {
        Param::Expr { expr: expr.into() }
    }

    /// The literal value, or `None` for a formula.
    pub fn value(&self) -> Option<f64> {
        match self {
            Param::Value(v) => Some(*v),
            Param::Expr { .. } => None,
        }
    }

    /// The formula source, or `None` for a literal.
    pub fn formula(&self) -> Option<&str> {
        match self {
            Param::Value(_) => None,
            Param::Expr { expr } => Some(expr),
        }
    }

    pub fn is_expr(&self) -> bool {
        matches!(self, Param::Expr { .. })
    }

    /// The numeric value of a parameter in a resolved config.
    ///
    /// # Panics
    ///
    /// Panics on a formula. Every `Param` reachable through a
    /// [`ResolvedNetworkConfig`] is a value (checked at construction), so
    /// reaching the panic means unresolved configuration escaped into the
    /// solver — a violated internal invariant, not a user error.
    pub fn resolved(&self) -> f64 {
        match self {
            Param::Value(v) => *v,
            Param::Expr { expr } => {
                panic!("unresolved formula parameter {{ expr: {expr:?} }} reached the solver")
            }
        }
    }
}

/// `Option<Param>` accessors for resolved configs.
pub trait OptParamExt {
    /// `None` when absent; panics on an unresolved formula (see
    /// [`Param::resolved`]).
    fn resolved(&self) -> Option<f64>;
}

impl OptParamExt for Option<Param> {
    fn resolved(&self) -> Option<f64> {
        self.as_ref().map(Param::resolved)
    }
}

impl Serialize for Param {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Param::Value(v) => s.serialize_f64(*v),
            Param::Expr { expr } => {
                let mut m = s.serialize_map(Some(1))?;
                m.serialize_entry("expr", expr)?;
                m.end()
            }
        }
    }
}

struct ParamVisitor;

impl<'de> Visitor<'de> for ParamVisitor {
    type Value = Param;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a finite number or { expr: string }")
    }

    fn visit_i64<E: de::Error>(self, v: i64) -> Result<Param, E> {
        Ok(Param::Value(v as f64))
    }

    fn visit_u64<E: de::Error>(self, v: u64) -> Result<Param, E> {
        Ok(Param::Value(v as f64))
    }

    fn visit_f64<E: de::Error>(self, v: f64) -> Result<Param, E> {
        if v.is_finite() {
            Ok(Param::Value(v))
        } else {
            Err(E::custom("expected a finite number"))
        }
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Param, A::Error> {
        let mut expr: Option<String> = None;
        while let Some(key) = map.next_key::<String>()? {
            if key == "expr" {
                expr = Some(map.next_value::<String>().map_err(|_| {
                    de::Error::custom("expression object's \"expr\" must be a string")
                })?);
            } else {
                return Err(de::Error::custom(format!(
                    "expression object has unexpected key {key:?} (only \"expr\" is allowed)"
                )));
            }
        }
        expr.map(|expr| Param::Expr { expr })
            .ok_or_else(|| de::Error::custom("expected a number or { expr: string }"))
    }
}

impl<'de> Deserialize<'de> for Param {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(ParamVisitor)
    }
}

/// One bindable site handed to [`NetworkConfig::visit_params_mut`].
#[derive(Debug)]
pub enum ParamSlot<'a> {
    Param(&'a mut Param),
    /// A conduction conductor's `k`, which holds a formula as one of several
    /// shapes; resolution replaces it with a constant property.
    ConductionK(&'a mut ConductionK),
}

impl ParamSlot<'_> {
    /// The formula source when the slot is still unresolved.
    pub fn formula(&self) -> Option<&str> {
        match self {
            ParamSlot::Param(p) => p.formula(),
            ParamSlot::ConductionK(k) => match &**k {
                ConductionK::Formula { expr } => Some(expr),
                ConductionK::Property(_) => None,
            },
        }
    }

    /// Replace the slot with a literal value.
    pub fn set_value(&mut self, value: f64) {
        match self {
            ParamSlot::Param(p) => **p = Param::Value(value),
            ParamSlot::ConductionK(k) => {
                **k = ConductionK::Property(super::solids::SolidPropertySpec::Constant(value))
            }
        }
    }
}

/// A [`NetworkConfig`] in which every bindable field is a literal number: the
/// shape the solver consumes after `resolve_network_parameters` has replaced
/// each formula with a finite SI value. Derefs to the config, so a resolved
/// config is accepted anywhere a `&NetworkConfig` is.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedNetworkConfig(NetworkConfig);

/// A formula survived into a config that was supposed to be resolved.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unresolved formula at {path}: {{ expr: {expr:?} }}")]
pub struct UnresolvedParam {
    /// Readable field path, e.g. `node 'a'.pressure`.
    pub path: String,
    pub expr: String,
}

impl ResolvedNetworkConfig {
    /// Wrap a config after verifying that no formula remains in it.
    pub fn new(mut config: NetworkConfig) -> Result<Self, UnresolvedParam> {
        let mut first: Option<UnresolvedParam> = None;
        config.visit_params_mut(&mut |path, slot| {
            if first.is_none()
                && let Some(expr) = slot.formula()
            {
                first = Some(UnresolvedParam {
                    path: path.to_string(),
                    expr: expr.to_string(),
                });
            }
        });
        match first {
            Some(err) => Err(err),
            None => Ok(ResolvedNetworkConfig(config)),
        }
    }

    pub fn into_inner(self) -> NetworkConfig {
        self.0
    }
}

impl Deref for ResolvedNetworkConfig {
    type Target = NetworkConfig;
    fn deref(&self) -> &NetworkConfig {
        &self.0
    }
}

impl AsRef<NetworkConfig> for ResolvedNetworkConfig {
    fn as_ref(&self) -> &NetworkConfig {
        &self.0
    }
}
