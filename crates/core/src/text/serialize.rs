//! `NetworkConfig` → `.fn` text.

use serde_json::{Map, Value};

use super::js::{js_number, js_string, js_stringify};
use super::{HEADER, LineMap, LineRange, SerializeOptions};
use crate::schema::NetworkConfig;

/// Singleton top-level field lines, in deterministic emission order.
pub(crate) const FIELD_ORDER: [&str; 12] = [
    "settings",
    "fluid",
    "fluids",
    "closureParams",
    "species",
    "registers",
    "logic",
    "controllers",
    "junctions",
    "shafts",
    "componentLibrary",
    // Named alternatives to this network, as sparse patches (`variants`).
    // Emitted last: they are authorship metadata about the model rather than
    // part of it, and a file with no variants is byte-identical to one written
    // before the field existed.
    "variants",
];

/// `JSON.stringify(n)` for a coordinate (non-finite prints `null`, as in JS).
fn coord(n: f64) -> String {
    if n.is_finite() {
        js_number(n)
    } else {
        "null".into()
    }
}

fn object(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        other => unreachable!("schema entity serialized to non-object: {other}"),
    }
}

fn number_of(m: &Map<String, Value>, key: &str) -> f64 {
    m.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

fn str_of<'a>(m: &'a Map<String, Value>, key: &str) -> &'a str {
    m.get(key).and_then(Value::as_str).unwrap_or("")
}

pub fn serialize_text(config: &NetworkConfig) -> String {
    serialize_text_with_line_map(config).0
}

/// Serialize with explicit options.  `preset` and `show_geometry` are
/// reserved (see the module docs of [`crate::text`]) and have no effect.
pub fn serialize_text_with_options(config: &NetworkConfig, options: &SerializeOptions) -> String {
    let _ = options;
    serialize_text(config)
}

pub fn serialize_text_with_line_map(config: &NetworkConfig) -> (String, LineMap) {
    let mut lines: Vec<String> = Vec::new();
    let mut line_map = LineMap::new();

    fn push_entity(lines: &mut Vec<String>, map: &mut LineMap, key: String, line: String) {
        lines.push(line);
        map.insert(
            key,
            LineRange {
                start_line: lines.len(),
                end_line: lines.len(),
            },
        );
    }
    /// Presence metadata: `<key>: []` iff the optional array is present AND empty.
    fn push_empty_marker(lines: &mut Vec<String>, key: &str, len: Option<usize>) {
        if len == Some(0) {
            lines.push(format!("{key}: []"));
        }
    }

    let doc = object(serde_json::to_value(config).expect("a NetworkConfig always serializes"));

    lines.push(HEADER.to_string());
    lines.push(format!("network {} {{", js_string(&config.meta.name)));

    // Singleton top-level fields, fixed order, present fields only.
    for key in FIELD_ORDER {
        if let Some(value) = doc.get(key) {
            lines.push(format!("{key}: {}", js_stringify(value)));
        }
    }

    // Entities: fixed category order, config order within each array.  The
    // empty-array marker sits exactly where that category's records would.
    for node in &config.nodes {
        let mut data = object(serde_json::to_value(node).expect("node serializes"));
        let id = node.id.clone();
        let ty = str_of(&data, "type").to_string();
        let (x, y) = (number_of(&data, "x"), number_of(&data, "y"));
        for key in ["id", "type", "x", "y"] {
            data.shift_remove(key);
        }
        // `position` is emitted last in the payload.
        if let Some(position) = data.shift_remove("position") {
            data.insert("position".into(), position);
        }
        push_entity(
            &mut lines,
            &mut line_map,
            format!("node:{id}"),
            format!(
                "node {} {ty} @ ({}, {}) data: {}",
                js_string(id.as_str()),
                coord(x),
                coord(y),
                js_stringify(&Value::Object(data))
            ),
        );
    }
    push_empty_marker(
        &mut lines,
        "solidNodes",
        config.solid_nodes.as_ref().map(Vec::len),
    );
    for solid in config.solid_nodes.iter().flatten() {
        let mut data = object(serde_json::to_value(solid).expect("solid serializes"));
        let ty = str_of(&data, "type").to_string();
        let (x, y) = (number_of(&data, "x"), number_of(&data, "y"));
        for key in ["id", "type", "x", "y"] {
            data.shift_remove(key);
        }
        push_entity(
            &mut lines,
            &mut line_map,
            format!("solid:{}", solid.id),
            format!(
                "solid {} {ty} @ ({}, {}) data: {}",
                js_string(solid.id.as_str()),
                coord(x),
                coord(y),
                js_stringify(&Value::Object(data))
            ),
        );
    }
    for branch in &config.branches {
        let mut b = object(serde_json::to_value(branch).expect("branch serializes"));
        let mut component = object(b.shift_remove("component").expect("branch has a component"));
        let ty = str_of(&component, "type").to_string();
        component.shift_remove("type");
        let mut data = Map::new();
        for key in ["label", "initialMdot", "draw"] {
            if let Some(v) = b.shift_remove(key) {
                data.insert(key.into(), v);
            }
        }
        data.extend(component);
        push_entity(
            &mut lines,
            &mut line_map,
            format!("branch:{}", branch.id),
            format!(
                "branch {}: {} -> {} {ty} data: {}",
                js_string(branch.id.as_str()),
                js_string(branch.from.as_str()),
                js_string(branch.to.as_str()),
                js_stringify(&Value::Object(data))
            ),
        );
    }
    push_empty_marker(
        &mut lines,
        "conductors",
        config.conductors.as_ref().map(Vec::len),
    );
    for conductor in config.conductors.iter().flatten() {
        let mut c = object(serde_json::to_value(conductor).expect("conductor serializes"));
        let mut spec = object(c.shift_remove("type").expect("conductor has a type"));
        let kind = str_of(&spec, "kind").to_string();
        spec.shift_remove("kind");
        let mut data = Map::new();
        if let Some(label) = c.shift_remove("label") {
            data.insert("label".into(), label);
        }
        data.extend(spec);
        push_entity(
            &mut lines,
            &mut line_map,
            format!("conductor:{}", conductor.id),
            format!(
                "conductor {}: {} -> {} {kind} data: {}",
                js_string(conductor.id.as_str()),
                js_string(conductor.from.as_str()),
                js_string(conductor.to.as_str()),
                js_stringify(&Value::Object(data))
            ),
        );
    }
    push_empty_marker(
        &mut lines,
        "interfaces",
        config.interfaces.as_ref().map(Vec::len),
    );
    for itf in config.interfaces.iter().flatten() {
        let mut data = object(serde_json::to_value(itf).expect("interface serializes"));
        let ty = str_of(&data, "type").to_string();
        for key in ["id", "from", "to", "type"] {
            data.shift_remove(key);
        }
        push_entity(
            &mut lines,
            &mut line_map,
            format!("interface:{}", itf.id),
            format!(
                "interface {}: {} -> {} {ty} data: {}",
                js_string(itf.id.as_str()),
                js_string(itf.from.as_str()),
                js_string(itf.to.as_str()),
                js_stringify(&Value::Object(data))
            ),
        );
    }
    push_empty_marker(&mut lines, "tanks", config.tanks.as_ref().map(Vec::len));
    for tank in config.tanks.iter().flatten() {
        let mut data = object(serde_json::to_value(tank).expect("tank serializes"));
        let ty = str_of(&data, "type").to_string();
        for key in ["id", "type"] {
            data.shift_remove(key);
        }
        push_entity(
            &mut lines,
            &mut line_map,
            format!("tank:{}", tank.id),
            format!(
                "tank {} {ty} data: {}",
                js_string(tank.id.as_str()),
                js_stringify(&Value::Object(data))
            ),
        );
    }
    push_empty_marker(&mut lines, "groups", config.groups.as_ref().map(Vec::len));
    for group in config.groups.iter().flatten() {
        let mut data = object(serde_json::to_value(group).expect("group serializes"));
        for key in ["id", "x", "y"] {
            data.shift_remove(key);
        }
        push_entity(
            &mut lines,
            &mut line_map,
            format!("group:{}", group.id),
            format!(
                "group {} @ ({}, {}) data: {}",
                js_string(&group.id),
                coord(group.x),
                coord(group.y),
                js_stringify(&Value::Object(data))
            ),
        );
    }
    push_empty_marker(&mut lines, "notes", config.notes.as_ref().map(Vec::len));
    for note in config.notes.iter().flatten() {
        let mut data = object(serde_json::to_value(note).expect("note serializes"));
        for key in ["id", "x", "y"] {
            data.shift_remove(key);
        }
        push_entity(
            &mut lines,
            &mut line_map,
            format!("note:{}", note.id),
            format!(
                "note {} @ ({}, {}) data: {}",
                js_string(&note.id),
                coord(note.x),
                coord(note.y),
                js_stringify(&Value::Object(data))
            ),
        );
    }

    lines.push("}".to_string());
    (lines.join("\n") + "\n", line_map)
}
