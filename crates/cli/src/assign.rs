//! Path assignments into a model: `--set branches[o].component.cd=0.65`.
//!
//! A path addresses a value of the persisted JSON config. Segments are
//! separated by dots. A segment is a key (`settings`, `endTime`) optionally
//! followed by `[selector]` parts. Applied to an object, a segment or selector
//! is a key; applied to an array it is an index (`nodes[2]`) or, when it is
//! not an integer, the `id` of the element (`branches[o]`, or
//! `branches.o` — the two spellings are equivalent). Dots inside a selector are
//! literal (`nodes[tank.1].pressure`); escape `]` and `\` with a backslash.
//!
//! The value is read as JSON when it parses (`0.65`, `true`, `"text"`,
//! `{"expr":"2*Pc"}`) and as a plain string otherwise (`Nitrogen`).
//!
//! Assignments go through the structural decoder afterwards, so a typo in a
//! field name or a value of the wrong type is rejected with the decoder's
//! error and path instead of being silently dropped.

use openflume_core::config::decode_network_config_owned;
use openflume_core::schema::NetworkConfig;
use serde_json::Value;

use crate::error::ModelError;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{0}")]
pub struct AssignError(pub String);

/// One parsed `path=value`.
#[derive(Debug, Clone, PartialEq)]
pub struct Assignment {
    pub path: Vec<String>,
    pub value: Value,
}

impl Assignment {
    /// Parse `path=value`.
    pub fn parse(text: &str) -> Result<Assignment, AssignError> {
        let (path, value) = text
            .split_once('=')
            .ok_or_else(|| AssignError(format!("expected PATH=VALUE, got \"{text}\"")))?;
        Ok(Assignment {
            path: parse_path(path.trim())?,
            value: parse_value(value),
        })
    }

    pub fn new(path: &str, value: Value) -> Result<Assignment, AssignError> {
        Ok(Assignment {
            path: parse_path(path.trim())?,
            value,
        })
    }
}

/// Read `text` as JSON, falling back to a string.
pub fn parse_value(text: &str) -> Value {
    let t = text.trim();
    serde_json::from_str(t).unwrap_or_else(|_| Value::String(text.to_string()))
}

/// Split a path into its key/selector segments.
pub fn parse_path(path: &str) -> Result<Vec<String>, AssignError> {
    if path.is_empty() {
        return Err(AssignError("empty path".into()));
    }
    let mut segments = Vec::new();
    let mut cur = String::new();
    let mut in_bracket = false;
    let mut have_segment = false;
    let mut after_dot = false;
    let mut chars = path.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let Some(next) = chars.next() else {
                    return Err(AssignError(format!("path \"{path}\" ends in a backslash")));
                };
                cur.push(next);
                have_segment = true;
                after_dot = false;
            }
            '.' if !in_bracket => {
                if !have_segment {
                    return Err(AssignError(format!("path \"{path}\" has an empty segment")));
                }
                segments.push(std::mem::take(&mut cur));
                have_segment = false;
                after_dot = true;
            }
            '[' if !in_bracket => {
                if have_segment {
                    segments.push(std::mem::take(&mut cur));
                }
                in_bracket = true;
                have_segment = true;
            }
            ']' if in_bracket => {
                segments.push(std::mem::take(&mut cur));
                in_bracket = false;
                have_segment = false;
                // `a[0].b` and `a[0][1]`: a dot after `]` is a separator
                // with nothing pending, so swallow exactly one.
                if chars.clone().next() == Some('.') {
                    chars.next();
                    if chars.clone().next().is_none() {
                        return Err(AssignError(format!("path \"{path}\" ends in a dot")));
                    }
                }
            }
            c => {
                cur.push(c);
                have_segment = true;
                after_dot = false;
            }
        }
    }
    if after_dot {
        return Err(AssignError(format!("path \"{path}\" ends in a dot")));
    }
    if in_bracket {
        return Err(AssignError(format!("path \"{path}\" has an unclosed [")));
    }
    if have_segment {
        segments.push(cur);
    } else if segments.is_empty() {
        return Err(AssignError(format!("path \"{path}\" has no segments")));
    }
    Ok(segments)
}

fn describe(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

fn array_slot<'a>(
    items: &'a mut [Value],
    seg: &str,
    walked: &str,
) -> Result<&'a mut Value, AssignError> {
    if let Ok(i) = seg.parse::<usize>() {
        let len = items.len();
        return items.get_mut(i).ok_or_else(|| {
            AssignError(format!("{walked}: index {i} is out of range ({len} items)"))
        });
    }
    items
        .iter_mut()
        .find(|item| item.get("id").and_then(Value::as_str) == Some(seg))
        .ok_or_else(|| AssignError(format!("{walked}: no element with id \"{seg}\"")))
}

/// Set `assignment.path` in the JSON document `doc`.
///
/// Missing object keys are created at the last segment only (so an optional
/// field can be set); every intermediate segment must exist.
pub fn apply(doc: &mut Value, assignment: &Assignment) -> Result<(), AssignError> {
    let mut cur = doc;
    let mut walked = String::new();
    let last = assignment.path.len() - 1;
    for (i, seg) in assignment.path.iter().enumerate() {
        let here = if walked.is_empty() {
            seg.clone()
        } else {
            format!("{walked}.{seg}")
        };
        match cur {
            Value::Object(map) => {
                if i == last {
                    map.insert(seg.clone(), assignment.value.clone());
                    return Ok(());
                }
                cur = map
                    .get_mut(seg)
                    .ok_or_else(|| AssignError(format!("{here}: no such field")))?;
            }
            Value::Array(items) => {
                let slot = array_slot(items, seg, &walked)?;
                if i == last {
                    *slot = assignment.value.clone();
                    return Ok(());
                }
                cur = slot;
            }
            other => {
                return Err(AssignError(format!(
                    "{walked}: cannot index into {} with \"{seg}\"",
                    describe(other)
                )));
            }
        }
        walked = here;
    }
    unreachable!("a path has at least one segment");
}

/// Apply `assignments` to the JSON form of `config` and decode the result.
pub fn apply_to_config(
    config: &NetworkConfig,
    assignments: &[Assignment],
) -> Result<NetworkConfig, ModelError> {
    if assignments.is_empty() {
        return Ok(config.clone());
    }
    let mut doc = serde_json::to_value(config).expect("a NetworkConfig serialises");
    for a in assignments {
        apply(&mut doc, a).map_err(|e| ModelError::Other(format!("--set: {e}")))?;
    }
    Ok(decode_network_config_owned(doc)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn paths_split_on_dots_and_brackets() {
        assert_eq!(
            parse_path("branches[o].component.cd").unwrap(),
            ["branches", "o", "component", "cd"]
        );
        assert_eq!(parse_path("a[0][1].b").unwrap(), ["a", "0", "1", "b"]);
        assert_eq!(parse_path("a.b.c").unwrap(), ["a", "b", "c"]);
        assert_eq!(
            parse_path(r"nodes[a\.b\]c].p").unwrap(),
            ["nodes", "a.b]c", "p"]
        );
        assert!(parse_path("").is_err());
        assert!(parse_path("a..b").is_err());
        assert!(parse_path("a[").is_err());
        assert!(parse_path("a.").is_err());
    }

    #[test]
    fn values_are_json_or_string() {
        assert_eq!(parse_value("0.65"), json!(0.65));
        assert_eq!(parse_value("1e5"), json!(1e5));
        assert_eq!(parse_value("true"), json!(true));
        assert_eq!(parse_value("Nitrogen"), json!("Nitrogen"));
        assert_eq!(parse_value("\"7\""), json!("7"));
        assert_eq!(parse_value(r#"{"expr":"2*Pc"}"#), json!({"expr": "2*Pc"}));
    }

    #[test]
    fn arrays_are_addressed_by_index_or_id() {
        let mut doc = json!({"branches": [{"id": "a", "k": 1}, {"id": "b", "k": 2}]});
        for text in ["branches[b].k=5", "branches.b.k=5", "branches[1].k=5"] {
            let mut d = doc.clone();
            apply(&mut d, &Assignment::parse(text).unwrap()).unwrap();
            assert_eq!(d["branches"][1]["k"], json!(5), "{text}");
            assert_eq!(d["branches"][0]["k"], json!(1));
        }
        let err = apply(&mut doc, &Assignment::parse("branches[zz].k=5").unwrap()).unwrap_err();
        assert!(err.0.contains("no element with id \"zz\""), "{err}");
        let err = apply(&mut doc, &Assignment::parse("branches[9].k=5").unwrap()).unwrap_err();
        assert!(err.0.contains("out of range"), "{err}");
    }

    #[test]
    fn last_key_is_created_but_intermediates_must_exist() {
        let mut doc = json!({"settings": {}});
        apply(&mut doc, &Assignment::parse("settings.endTime=2").unwrap()).unwrap();
        assert_eq!(doc["settings"]["endTime"], json!(2));
        let err = apply(&mut doc, &Assignment::parse("nope.x=1").unwrap()).unwrap_err();
        assert!(err.0.contains("no such field"), "{err}");
        let err = apply(
            &mut doc,
            &Assignment::parse("settings.endTime.x=1").unwrap(),
        )
        .unwrap_err();
        assert!(err.0.contains("cannot index into a number"), "{err}");
    }
}
