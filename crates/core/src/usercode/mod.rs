//! User-authored logic: the formula expression language and its authoring
//! helpers.
//!
//! * [`expression`]     expression language (parser + hash-consed DAG
//!   evaluator) used by logic rules, controllers and custom correlations.
//! * [`formula_tokens`] tolerant tokenizer / reference segmenter for the
//!   visual formula editor.
//! * [`rewrite_ids`]    entity-id rewriting inside formula source.
//! * [`sandbox`]        Rhai sandbox for user-authored branch components.

pub mod expression;
pub mod formula_tokens;
pub mod rewrite_ids;
pub mod sandbox;
