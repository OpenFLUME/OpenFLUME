//! Example deep links.  On the web, `#example=<slug>` in the URL opens a
//! built-in example by a stable, URL-safe slug; natively the same slug is the
//! `--example <slug>` command-line argument (port of `src/ui/exampleLink.ts`).

use super::examples::example_by_slug;

pub const EXAMPLE_FRAGMENT_KEY: &str = "example";

/// Stable, URL-safe slug for an example display name: lower-case, `+` becomes
/// ` plus `, other non-alphanumeric runs become `-`, trimmed.
pub fn example_slug(name: &str) -> String {
    let lowered = name.to_lowercase().replace('+', " plus ");
    let mut out = String::new();
    let mut pending = false;
    for ch in lowered.chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            if pending && !out.is_empty() {
                out.push('-');
            }
            pending = false;
            out.push(ch);
        } else {
            pending = true;
        }
    }
    out
}

/// What a startup link asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExampleLink {
    /// A known example.
    Example { slug: String, name: String },
    /// A slug no example answers to: reported, the model left alone.
    Unknown { slug: String },
}

/// Resolve a slug (from `--example` or a URL fragment).
pub fn resolve_example_link(slug: &str) -> ExampleLink {
    match example_by_slug(slug) {
        Some(e) => ExampleLink::Example {
            slug: slug.to_string(),
            name: e.name,
        },
        None => ExampleLink::Unknown {
            slug: slug.to_string(),
        },
    }
}

/// Parse a URL fragment (with or without the leading `#`) for `example=<slug>`.
pub fn parse_example_fragment(hash: &str) -> Option<ExampleLink> {
    hash.trim_start_matches('#')
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(k, v)| *k == EXAMPLE_FRAGMENT_KEY && !v.is_empty())
        .map(|(_, v)| resolve_example_link(v))
}

pub fn build_example_url(base_url: &str, name: &str) -> String {
    format!("{base_url}#{EXAMPLE_FRAGMENT_KEY}={}", example_slug(name))
}

/// The message shown for an unknown slug.
pub fn unknown_example_message(slug: &str) -> String {
    format!("The link refers to an unknown example \"{slug}\".")
}

/// How a startup link is applied to the current model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkAction {
    /// Load immediately (the open model is empty).
    Load(String),
    /// Ask first ("Open the example …? It replaces the network currently open").
    Confirm(String),
    /// Report an error; the model is left alone.
    Report(String),
}

/// Policy: an unknown slug is reported; a known one loads at once over an empty
/// model and asks over existing work.
pub fn plan_link(link: &ExampleLink, model_is_empty: bool) -> LinkAction {
    match link {
        ExampleLink::Unknown { slug } => LinkAction::Report(unknown_example_message(slug)),
        ExampleLink::Example { name, .. } if model_is_empty => LinkAction::Load(name.clone()),
        ExampleLink::Example { name, .. } => LinkAction::Confirm(name.clone()),
    }
}
