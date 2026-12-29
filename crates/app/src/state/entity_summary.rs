//! "What is this thing?" in a handful of rows.
//!
//! Pure: takes a config and an entity reference and returns the few facts that
//! identify the element: its type, endpoints and the two or three parameters
//! that define it.  Used by the outline's hover card.  Deliberately NOT a
//! second property editor.  (Solved values join the card when results land.)

use openflume_core::schema::NetworkConfig;
use serde_json::{Map, Value};

use super::component_registry::{component_label, conductor_label, interface_label};
use super::fluids_ui::fluid_spec_label;
use super::format::{DEFAULT_SIG_FIGS, format_sig, format_with_unit};
use super::selection::EntityKind;
use super::units::{QuantityKind, UnitPreferences};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryRow {
    pub label: String,
    pub value: String,
}

/// Which glyph the card header draws (presentation maps it onto a painter).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GlyphSpec {
    Node { boundary: bool },
    Branch { component: String },
    SolidNode { ambient: bool },
    Conductor { kind: String },
    Interface { kind: String },
    Shaft,
    Tank,
    Group,
    Note,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntitySummary {
    pub title: String,
    /// Human type name: "Boundary node", "Pipe", "Convection tie".
    pub subtitle: String,
    pub glyph: GlyphSpec,
    /// Defining parameters.
    pub rows: Vec<SummaryRow>,
}

/// Formula-bound fields carry `{ expr }`; show the expression verbatim.
fn scalar_text(
    value: Option<&Value>,
    quantity: QuantityKind,
    prefs: Option<&UnitPreferences>,
) -> Option<String> {
    match value? {
        Value::Number(n) => n
            .as_f64()
            .filter(|v| v.is_finite())
            .map(|v| format_with_unit(v, quantity, prefs, DEFAULT_SIG_FIGS)),
        Value::Object(o) => o.get("expr").map(|e| match e {
            Value::String(s) => format!("= {s}"),
            other => format!("= {other}"),
        }),
        _ => None,
    }
}

fn push(
    rows: &mut Vec<SummaryRow>,
    label: &str,
    value: Option<&Value>,
    q: QuantityKind,
    prefs: Option<&UnitPreferences>,
) {
    if let Some(text) = scalar_text(value, q, prefs) {
        rows.push(SummaryRow {
            label: label.into(),
            value: text,
        });
    }
}

fn push_plain(rows: &mut Vec<SummaryRow>, label: &str, value: Option<&Value>, suffix: &str) {
    match value {
        Some(Value::Number(n)) => {
            if let Some(v) = n.as_f64().filter(|v| v.is_finite()) {
                rows.push(SummaryRow {
                    label: label.into(),
                    value: format!("{}{suffix}", format_sig(v, DEFAULT_SIG_FIGS)),
                });
            }
        }
        Some(Value::String(s)) if !s.is_empty() => rows.push(SummaryRow {
            label: label.into(),
            value: s.clone(),
        }),
        _ => {}
    }
}

fn branch_parameter_rows(
    c: &Map<String, Value>,
    prefs: Option<&UnitPreferences>,
) -> Vec<SummaryRow> {
    use QuantityKind as Q;
    let mut rows = Vec::new();
    let ty = c.get("type").and_then(Value::as_str).unwrap_or("");
    let r = &mut rows;
    match ty {
        "pipe" | "heatedPipe" => {
            push(r, "Length", c.get("length"), Q::Length, prefs);
            push(r, "Diameter", c.get("diameter"), Q::Length, prefs);
            push(r, "Roughness", c.get("roughness"), Q::Length, prefs);
            if ty == "heatedPipe" {
                push(r, "UA", c.get("ua"), Q::Power, prefs);
                push(r, "Wall T", c.get("wallTemperature"), Q::Temperature, prefs);
            }
        }
        "orifice" => {
            push(r, "Area", c.get("area"), Q::Area, prefs);
            push_plain(r, "Cd", c.get("cd"), "");
        }
        "cavitatingVenturi" => {
            push(r, "Throat area", c.get("throatArea"), Q::Area, prefs);
            push_plain(r, "Cd", c.get("cd"), "");
        }
        "injector" => {
            push(r, "Area", c.get("area"), Q::Area, prefs);
            push_plain(r, "Cd", c.get("cd"), "");
            push_plain(r, "Model", c.get("model"), "");
        }
        "turbine" => {
            push_plain(r, "Speed", c.get("speed"), " rpm");
            push_plain(r, "Flow model", c.get("flowModel"), "");
            push_plain(r, "Efficiency", c.get("efficiency"), "");
        }
        "compressor" => {
            push_plain(r, "Speed", c.get("speed"), " rpm");
        }
        "nozzle" => {
            push(r, "Throat area", c.get("throatArea"), Q::Area, prefs);
            push_plain(r, "Area ratio", c.get("areaRatio"), "");
        }
        "valve" => {
            push(r, "Area", c.get("area"), Q::Area, prefs);
            push_plain(r, "Cd", c.get("cd"), "");
            push_plain(r, "Position", c.get("position"), "");
        }
        "checkValve" | "dynamicCheckValve" => {
            push(r, "Area", c.get("area"), Q::Area, prefs);
            push_plain(r, "Cd", c.get("cd"), "");
        }
        "reliefValve" => {
            push(r, "Crack", c.get("crackPressure"), Q::Pressure, prefs);
            push(
                r,
                "Full open",
                c.get("fullOpenPressure"),
                Q::Pressure,
                prefs,
            );
            push(r, "Area", c.get("area"), Q::Area, prefs);
        }
        "resistance" | "customResistance" => {
            push_plain(r, "K", c.get("k"), "");
            push(r, "Area", c.get("area"), Q::Area, prefs);
        }
        "pump" => {
            if let Some(Value::Array(curve)) = c.get("curve") {
                r.push(SummaryRow {
                    label: "Curve".into(),
                    value: format!("{} points", curve.len()),
                });
            }
            push_plain(r, "Rated speed", c.get("ratedSpeed"), " rpm");
            push_plain(r, "Speed", c.get("speed"), " rpm");
            push_plain(r, "Locked-rotor K", c.get("lockedRotorK"), "");
        }
        "bend" => {
            push(r, "Diameter", c.get("diameter"), Q::Length, prefs);
            push_plain(r, "Angle", c.get("angle"), "°");
            push_plain(r, "r/D", c.get("rOverD"), "");
        }
        "areaChange" => {
            push(r, "Area in", c.get("areaIn"), Q::Area, prefs);
            push(r, "Area out", c.get("areaOut"), Q::Area, prefs);
        }
        "flowSource" => push(r, "Mass flow", c.get("massFlow"), Q::MassFlow, prefs),
        "regulator" => {
            push(r, "Set pressure", c.get("setPressure"), Q::Pressure, prefs);
            push(r, "Max CdA", c.get("maxCdA"), Q::Area, prefs);
        }
        "dpTable" => {
            if let Some(Value::Array(points)) = c.get("points") {
                r.push(SummaryRow {
                    label: "Table".into(),
                    value: format!("{} points", points.len()),
                });
            }
        }
        "userComponent" => push_plain(r, "Component", c.get("component"), ""),
        "heatExchanger" => {
            push_plain(r, "Other stream", c.get("otherBranch"), "");
            push_plain(r, "Arrangement", c.get("arrangement"), "");
            push_plain(r, "UA", c.get("ua"), " W/K");
            push_plain(r, "Zones", c.get("segments"), "");
        }
        "rectChannel" | "capillaryChannel" => {
            push(r, "Width", c.get("width"), Q::Length, prefs);
            push(r, "Height", c.get("height"), Q::Length, prefs);
            push(r, "Length", c.get("length"), Q::Length, prefs);
            if ty == "capillaryChannel" {
                push_plain(r, "Contact angle", c.get("contactAngle"), "°");
                if c.get("stopValve").is_some() {
                    r.push(SummaryRow {
                        label: "Stop valve".into(),
                        value: "yes".into(),
                    });
                }
            }
        }
        _ => {}
    }
    rows
}

fn conductor_parameter_rows(
    t: &Map<String, Value>,
    prefs: Option<&UnitPreferences>,
) -> Vec<SummaryRow> {
    use QuantityKind as Q;
    let mut rows = Vec::new();
    let r = &mut rows;
    match t.get("kind").and_then(Value::as_str).unwrap_or("") {
        "conduction" => {
            push_plain(r, "k", t.get("k"), "");
            push(r, "Area", t.get("area"), Q::Area, prefs);
            push(r, "Length", t.get("length"), Q::Length, prefs);
        }
        "convection" => {
            if let Some(Value::Object(corr)) = t.get("correlation") {
                let model = corr
                    .get("model")
                    .and_then(Value::as_str)
                    .unwrap_or("correlation");
                r.push(SummaryRow {
                    label: "Model".into(),
                    value: model.into(),
                });
            } else {
                push_plain(r, "h", t.get("h"), "");
            }
            push(r, "Area", t.get("area"), Q::Area, prefs);
        }
        "radiation" => {
            push_plain(r, "Emissivity", t.get("emissivity"), "");
            push(r, "Area", t.get("area"), Q::Area, prefs);
            push_plain(r, "View factor", t.get("viewFactor"), "");
        }
        "heatPipe" => {
            if let Some(Value::String(fluid)) = t.get("fluid") {
                r.push(SummaryRow {
                    label: "Fluid".into(),
                    value: fluid.clone(),
                });
            }
            push(r, "Diameter", t.get("outerDiameter"), Q::Length, prefs);
            push_plain(r, "Pipes", t.get("count"), "");
        }
        "thermoelectric" => {
            push_plain(r, "Current", t.get("current"), "A");
            push_plain(r, "Modules", t.get("count"), "");
        }
        _ => {}
    }
    rows
}

fn interface_parameter_rows(
    i: &Map<String, Value>,
    prefs: Option<&UnitPreferences>,
) -> Vec<SummaryRow> {
    use QuantityKind as Q;
    let mut rows = Vec::new();
    let r = &mut rows;
    push(r, "Area", i.get("area"), Q::Area, prefs);
    push_plain(r, "Mass", i.get("mass"), " kg");
    push_plain(r, "Spring rate", i.get("springRate"), " N/m");
    push(
        r,
        "ΔP held",
        i.get("pressureDifference"),
        Q::Pressure,
        prefs,
    );
    if let (Some(lo), Some(hi)) = (
        scalar_text(i.get("minPosition"), Q::Length, prefs),
        scalar_text(i.get("maxPosition"), Q::Length, prefs),
    ) {
        r.push(SummaryRow {
            label: "Stroke".into(),
            value: format!("{lo} to {hi}"),
        });
    }
    rows
}

fn as_map(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

fn labelled(label: &Option<String>, id: &str, rows: &mut Vec<SummaryRow>) {
    if let Some(l) = label.as_deref().filter(|l| !l.is_empty() && *l != id) {
        rows.push(SummaryRow {
            label: "Label".into(),
            value: l.into(),
        });
    }
}

/// The glyph of one element's card, or `None` for an unknown id: what
/// [`summarize_entity`] puts in `glyph`, without building the card (the
/// outline draws one per row every frame).
pub fn entity_glyph(config: &NetworkConfig, kind: EntityKind, id: &str) -> Option<GlyphSpec> {
    Some(match kind {
        EntityKind::Node => {
            let node = config.nodes.iter().find(|n| n.id == id)?;
            GlyphSpec::Node {
                boundary: node.node_type == openflume_core::schema::NodeKind::Boundary,
            }
        }
        EntityKind::Branch => {
            let branch = config.branches.iter().find(|b| b.id == id)?;
            GlyphSpec::Branch {
                component: branch.component.type_name().into(),
            }
        }
        EntityKind::SolidNode => {
            let node = config.solid_nodes.iter().flatten().find(|n| n.id == id)?;
            GlyphSpec::SolidNode {
                ambient: node.solid_type == openflume_core::schema::SolidKind::Ambient,
            }
        }
        EntityKind::Conductor => {
            let c = config.conductors.iter().flatten().find(|c| c.id == id)?;
            GlyphSpec::Conductor {
                kind: c.spec.kind().into(),
            }
        }
        EntityKind::Interface => {
            let i = config.interfaces.iter().flatten().find(|i| i.id == id)?;
            GlyphSpec::Interface {
                kind: i.kind.as_str().into(),
            }
        }
        EntityKind::Shaft => {
            config.shafts.iter().flatten().find(|s| s.id == id)?;
            GlyphSpec::Shaft
        }
        EntityKind::Tank => {
            config.tanks.iter().flatten().find(|t| t.id == id)?;
            GlyphSpec::Tank
        }
        EntityKind::Group => {
            config.groups.iter().flatten().find(|g| g.id == id)?;
            GlyphSpec::Group
        }
        EntityKind::Note => {
            config.notes.iter().flatten().find(|n| n.id == id)?;
            GlyphSpec::Note
        }
    })
}

/// The card for one element, or `None` for an unknown id.
pub fn summarize_entity(
    config: &NetworkConfig,
    kind: EntityKind,
    id: &str,
    prefs: Option<&UnitPreferences>,
) -> Option<EntitySummary> {
    use QuantityKind as Q;
    match kind {
        EntityKind::Node => {
            let node = config.nodes.iter().find(|n| n.id == id)?;
            let j = as_map(serde_json::to_value(node).ok()?);
            let mut rows = Vec::new();
            labelled(&node.label, node.id.as_str(), &mut rows);
            rows.push(SummaryRow {
                label: "Fluid".into(),
                value: node
                    .fluid
                    .clone()
                    .unwrap_or_else(|| fluid_spec_label(&config.fluid)),
            });
            push(&mut rows, "Pressure", j.get("pressure"), Q::Pressure, prefs);
            if node.quality.is_some() {
                push_plain(&mut rows, "Quality", j.get("quality"), "");
            } else {
                push(
                    &mut rows,
                    "Temperature",
                    j.get("temperature"),
                    Q::Temperature,
                    prefs,
                );
            }
            push(&mut rows, "Volume", j.get("volume"), Q::Volume, prefs);
            push(&mut rows, "Heat input", j.get("heatInput"), Q::Power, prefs);
            if node.pressure_schedule.is_some() || node.temperature_schedule.is_some() {
                rows.push(SummaryRow {
                    label: "Schedules".into(),
                    value: "yes".into(),
                });
            }
            if let Some(g) = &node.group {
                rows.push(SummaryRow {
                    label: "Subnetwork".into(),
                    value: g.clone(),
                });
            }
            let boundary = node.node_type == openflume_core::schema::NodeKind::Boundary;
            Some(EntitySummary {
                title: node.id.to_string(),
                subtitle: if boundary {
                    "Boundary node"
                } else {
                    "Internal node"
                }
                .into(),
                glyph: GlyphSpec::Node { boundary },
                rows,
            })
        }
        EntityKind::Branch => {
            let branch = config.branches.iter().find(|b| b.id == id)?;
            let mut rows = Vec::new();
            labelled(&branch.label, branch.id.as_str(), &mut rows);
            rows.push(SummaryRow {
                label: "From → to".into(),
                value: format!("{} → {}", branch.from, branch.to),
            });
            rows.extend(branch_parameter_rows(
                &as_map(serde_json::to_value(&branch.component).ok()?),
                prefs,
            ));
            if let Some(shaft) = crate::state::shaft_ui::shaft_of(config, id) {
                rows.push(SummaryRow {
                    label: "Shaft".into(),
                    value: shaft
                        .label
                        .clone()
                        .filter(|l| !l.is_empty())
                        .unwrap_or_else(|| shaft.id.clone()),
                });
            }
            if let Some(hx) = crate::state::hx_ui::exchanger_of(config, id) {
                rows.push(SummaryRow {
                    label: "Exchanger pass of".into(),
                    value: hx.to_string(),
                });
            }
            Some(EntitySummary {
                title: branch.id.to_string(),
                subtitle: component_label(branch.component.type_name()).into(),
                glyph: GlyphSpec::Branch {
                    component: branch.component.type_name().into(),
                },
                rows,
            })
        }
        EntityKind::SolidNode => {
            let node = config.solid_nodes.iter().flatten().find(|n| n.id == id)?;
            let j = as_map(serde_json::to_value(node).ok()?);
            let mut rows = Vec::new();
            labelled(&node.label, node.id.as_str(), &mut rows);
            push(
                &mut rows,
                "Temperature",
                j.get("temperature"),
                Q::Temperature,
                prefs,
            );
            push_plain(&mut rows, "Mass", j.get("mass"), " kg");
            match j.get("cp") {
                Some(Value::Number(_)) => push_plain(&mut rows, "cp", j.get("cp"), " J/kg·K"),
                Some(_) => rows.push(SummaryRow {
                    label: "cp".into(),
                    value: "table / material".into(),
                }),
                None => {}
            }
            push(&mut rows, "Heat input", j.get("heatInput"), Q::Power, prefs);
            let ambient = node.solid_type == openflume_core::schema::SolidKind::Ambient;
            Some(EntitySummary {
                title: node.id.to_string(),
                subtitle: if ambient {
                    "Ambient node"
                } else {
                    "Solid node"
                }
                .into(),
                glyph: GlyphSpec::SolidNode { ambient },
                rows,
            })
        }
        EntityKind::Conductor => {
            let c = config.conductors.iter().flatten().find(|c| c.id == id)?;
            let mut rows = Vec::new();
            labelled(&c.label, c.id.as_str(), &mut rows);
            rows.push(SummaryRow {
                label: "Between".into(),
                value: format!("{} ↔ {}", c.from, c.to),
            });
            let spec = as_map(serde_json::to_value(&c.spec).ok()?);
            rows.extend(conductor_parameter_rows(&spec, prefs));
            Some(EntitySummary {
                title: c.id.to_string(),
                subtitle: format!("{} tie", conductor_label(c.spec.kind())),
                glyph: GlyphSpec::Conductor {
                    kind: c.spec.kind().into(),
                },
                rows,
            })
        }
        EntityKind::Interface => {
            let i = config.interfaces.iter().flatten().find(|i| i.id == id)?;
            let j = as_map(serde_json::to_value(i).ok()?);
            let mut rows = Vec::new();
            labelled(&i.label, i.id.as_str(), &mut rows);
            rows.push(SummaryRow {
                label: "From → to".into(),
                value: format!("{} → {}", i.from, i.to),
            });
            rows.extend(interface_parameter_rows(&j, prefs));
            Some(EntitySummary {
                title: i.id.to_string(),
                subtitle: interface_label(i.kind).into(),
                glyph: GlyphSpec::Interface {
                    kind: i.kind.as_str().into(),
                },
                rows,
            })
        }
        EntityKind::Shaft => {
            let shaft = config.shafts.iter().flatten().find(|s| s.id == id)?;
            let j = as_map(serde_json::to_value(shaft).ok()?);
            let mut rows = Vec::new();
            labelled(&shaft.label, &shaft.id, &mut rows);
            rows.push(SummaryRow {
                label: "Members".into(),
                value: if shaft.members.is_empty() {
                    "none".into()
                } else {
                    shaft
                        .members
                        .iter()
                        .map(|m| match m.gear_ratio {
                            Some(g) if g != 1.0 => {
                                format!("{} (×{})", m.branch, format_sig(g, DEFAULT_SIG_FIGS))
                            }
                            _ => m.branch.to_string(),
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                },
            });
            push_plain(&mut rows, "Speed", j.get("speed"), " rpm");
            push_plain(&mut rows, "Inertia", j.get("inertia"), " kg·m²");
            push_plain(
                &mut rows,
                "Bearing friction",
                j.get("frictionTorque"),
                " N·m",
            );
            push_plain(&mut rows, "Damping", j.get("damping"), " N·m·s/rad");
            push_plain(&mut rows, "Motor torque", j.get("motorTorque"), " N·m");
            if shaft.motor_torque_schedule.is_some() {
                rows.push(SummaryRow {
                    label: "Motor torque".into(),
                    value: "scheduled".into(),
                });
            }
            Some(EntitySummary {
                title: shaft.id.clone(),
                subtitle: "Shaft".into(),
                glyph: GlyphSpec::Shaft,
                rows,
            })
        }
        EntityKind::Tank => {
            let t = config.tanks.iter().flatten().find(|t| t.id == id)?;
            let mut rows = Vec::new();
            labelled(&t.label, t.id.as_str(), &mut rows);
            rows.push(SummaryRow {
                label: "Liquid / ullage".into(),
                value: format!("{} / {}", t.liquid, t.ullage),
            });
            rows.push(SummaryRow {
                label: "Geometry".into(),
                value: crate::state::tank_ui::shape_label(t.geometry.shape()).into(),
            });
            let [lo, hi] = t.fill_limits;
            rows.push(SummaryRow {
                label: "Fill limits".into(),
                value: format!(
                    "{} to {}",
                    format_sig(lo, DEFAULT_SIG_FIGS),
                    format_sig(hi, DEFAULT_SIG_FIGS)
                ),
            });
            for (label, side) in [
                ("Liquid-side h", &t.interface.liquid_side),
                ("Vapor-side h", &t.interface.vapor_side),
            ] {
                rows.push(SummaryRow {
                    label: label.into(),
                    value: match crate::state::tank_ui::side_h(side) {
                        Some(h) => {
                            format_with_unit(h, Q::HeatTransferCoeff, prefs, DEFAULT_SIG_FIGS)
                        }
                        None => "Natural convection".into(),
                    },
                });
            }
            if !t.wall_bands.is_empty() {
                rows.push(SummaryRow {
                    label: "Wall bands".into(),
                    value: t.wall_bands.len().to_string(),
                });
            }
            Some(EntitySummary {
                title: t.id.to_string(),
                subtitle: crate::state::tank_ui::tank_kind_label(t.kind).into(),
                glyph: GlyphSpec::Tank,
                rows,
            })
        }
        EntityKind::Group => {
            let g = config.groups.iter().flatten().find(|g| g.id == id)?;
            let members = config
                .nodes
                .iter()
                .filter(|n| n.group.as_deref() == Some(g.id.as_str()))
                .count();
            Some(EntitySummary {
                title: if g.label.is_empty() {
                    g.id.clone()
                } else {
                    g.label.clone()
                },
                subtitle: "Subnetwork".into(),
                glyph: GlyphSpec::Group,
                rows: vec![SummaryRow {
                    label: "Members".into(),
                    value: format!("{members} nodes"),
                }],
            })
        }
        EntityKind::Note => {
            let n = config.notes.iter().flatten().find(|n| n.id == id)?;
            let text = if n.text.chars().count() > 160 {
                format!("{}…", n.text.chars().take(160).collect::<String>())
            } else {
                n.text.clone()
            };
            Some(EntitySummary {
                title: n.id.clone(),
                subtitle: "Note".into(),
                glyph: GlyphSpec::Note,
                rows: vec![SummaryRow {
                    label: "Text".into(),
                    value: text,
                }],
            })
        }
    }
}
