//! The Parts panel catalogue: every element the user can add to the canvas,
//! grouped by what it is for, with its search keywords and its keyboard
//! shortcut, plus the short list the branch type chip offers.
//!
//! Plain data: the panel, the command palette and the type chip all read from
//! here, so a part can be searched for, placed or picked the same way from
//! every surface, and the grouping is tested without a window.

use super::component_library::{LocalComponent, local_component_tool_id};
use openflume_core::schema::InterfaceKind;

use super::component_registry::{
    BRANCH_COMPONENTS, ComponentCategory, component_def, interface_label,
};
use super::connection_rules::ConductorKind;

/// The panel's sections, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PartGroup {
    Nodes,
    PipesFittings,
    ValvesOrifices,
    PumpsTurbomachinery,
    MovingBoundaries,
    Thermal,
    Library,
}

impl PartGroup {
    pub const ALL: [PartGroup; 7] = [
        PartGroup::Nodes,
        PartGroup::PipesFittings,
        PartGroup::ValvesOrifices,
        PartGroup::PumpsTurbomachinery,
        PartGroup::MovingBoundaries,
        PartGroup::Thermal,
        PartGroup::Library,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PartGroup::Nodes => "Nodes",
            PartGroup::PipesFittings => "Pipes and fittings",
            PartGroup::ValvesOrifices => "Valves and orifices",
            PartGroup::PumpsTurbomachinery => "Pumps and turbomachinery",
            PartGroup::MovingBoundaries => "Moving boundaries",
            PartGroup::Thermal => "Thermal: solids and conductors",
            PartGroup::Library => "Library components",
        }
    }

    /// How the parts of the section are used, under its heading.
    pub fn hint(self) -> &'static str {
        match self {
            PartGroup::Nodes | PartGroup::Thermal => "drag onto the canvas, or click then click",
            PartGroup::MovingBoundaries => "click to arm, then click two fluid nodes",
            _ => "drag onto a branch to retype it, or click to arm, then click two nodes",
        }
    }
}

/// A node-like element placed at a point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlaceKind {
    Internal,
    Boundary,
    Solid,
    Ambient,
    Note,
    /// A two-zone tank: its liquid and ullage nodes and the tank record.
    Tank,
}

impl PlaceKind {
    pub fn label(self) -> &'static str {
        match self {
            PlaceKind::Internal => "Volume node",
            PlaceKind::Boundary => "Boundary",
            PlaceKind::Solid => "Solid node",
            PlaceKind::Ambient => "Ambient",
            PlaceKind::Note => "Text note",
            PlaceKind::Tank => "Two-zone tank",
        }
    }
}

/// What using a part does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PartKind {
    /// Placed at a point (drag in, or click the part then the canvas).
    Place(PlaceKind),
    /// A fluid branch component: a built-in type or a library tool id
    /// (`userComponent:<key>`).
    Branch(String),
    /// A thermal tie.
    Conductor(ConductorKind),
    /// A moving-boundary interface between two fluid nodes.
    Interface(InterfaceKind),
    /// A shaft: armed, a click on a pump, turbine or compressor puts it on
    /// the selected shaft (a new one when none is selected).
    Shaft,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub kind: PartKind,
    pub label: String,
    /// One line under the label (empty for most flow components).
    pub hint: String,
    pub group: PartGroup,
    /// The bare-key shortcut (also shown as a badge), if any.
    pub shortcut: Option<char>,
    /// Listed only under the section's "more" toggle (or a search).
    pub secondary: bool,
    /// Extra words the search matches besides the label and hint.
    pub keywords: &'static str,
}

impl Part {
    /// A stable id for widget ids and tests.
    pub fn id(&self) -> String {
        match &self.kind {
            PartKind::Place(k) => format!("place:{k:?}"),
            PartKind::Branch(t) => format!("branch:{t}"),
            PartKind::Conductor(k) => format!("conductor:{}", k.as_str()),
            PartKind::Interface(k) => format!("interface:{}", k.as_str()),
            PartKind::Shaft => "shaft".into(),
        }
    }
}

/// The section a built-in branch component belongs to.
fn branch_group(type_name: &str) -> PartGroup {
    match type_name {
        "valve" | "orifice" | "checkValve" | "reliefValve" | "dynamicCheckValve" | "regulator"
        | "cavitatingVenturi" | "injector" => PartGroup::ValvesOrifices,
        "pump" | "flowSource" | "turbine" | "compressor" => PartGroup::PumpsTurbomachinery,
        _ => PartGroup::PipesFittings,
    }
}

/// Search words a label does not already carry.
fn branch_keywords(type_name: &str) -> &'static str {
    match type_name {
        "pipe" => "line tube duct friction fitting",
        "heatedPipe" => "heat exchanger wall tube",
        "rectChannel" => "duct slot",
        "capillaryChannel" => "wick microchannel",
        "heatExchanger" => "plate shell tube recuperator precooler chiller cdu ntu",
        "bend" => "elbow fitting",
        "areaChange" => "expansion contraction reducer fitting",
        "resistance" => "loss k factor",
        "dpTable" => "lookup curve table",
        "customResistance" => "formula expression",
        "valve" => "throttle ball gate",
        "orifice" => "restrictor nozzle cd",
        "checkValve" | "dynamicCheckValve" => "non-return one-way",
        "reliefValve" => "safety pressure relief",
        "regulator" => "pressure regulator",
        "cavitatingVenturi" => "venturi choke",
        "injector" => "rocket nitrous two-phase dyer flashing",
        "nozzle" => "rocket thruster thrust isp de laval",
        "turbine" => "turbopump expander gas generator stodola shaft power torque",
        "compressor" => "turbocharger gas turbine brayton map surge shaft power",
        "pump" => "compressor fan turbomachinery head",
        "flowSource" => "mass flow source fixed",
        _ => "",
    }
}

/// The bare-key shortcut of a built-in part.
fn branch_shortcut(type_name: &str) -> Option<char> {
    match type_name {
        "pipe" => Some('P'),
        "valve" => Some('V'),
        "orifice" => Some('O'),
        _ => None,
    }
}

/// Every part, in panel order: nodes, the three flow sections (common
/// components first, advanced ones under "more"), moving boundaries, thermal,
/// then the library.
pub fn parts_catalog(library: &[LocalComponent]) -> Vec<Part> {
    let place = |kind: PlaceKind, hint: &str, shortcut: char, group, keywords| Part {
        kind: PartKind::Place(kind),
        label: kind.label().to_string(),
        hint: hint.to_string(),
        group,
        shortcut: Some(shortcut),
        secondary: false,
        keywords,
    };
    let mut parts = vec![
        place(
            PlaceKind::Boundary,
            "fixed pressure and temperature",
            'B',
            PartGroup::Nodes,
            "boundary inlet outlet supply sink reservoir",
        ),
        place(
            PlaceKind::Internal,
            "solved P, T; a tank or a junction",
            'N',
            PartGroup::Nodes,
            "internal node volume tank junction plenum",
        ),
        Part {
            kind: PartKind::Place(PlaceKind::Tank),
            label: PlaceKind::Tank.label().to_string(),
            hint: "liquid and ullage zones; transient".into(),
            group: PartGroup::Nodes,
            shortcut: None,
            secondary: false,
            keywords: "tank two-zone liquid ullage vapor cryogenic propellant self-pressurizing \
                       stratified vessel",
        },
        place(
            PlaceKind::Note,
            "an annotation on the canvas",
            'T',
            PartGroup::Nodes,
            "note text comment annotation",
        ),
    ];
    for group in [
        PartGroup::PipesFittings,
        PartGroup::ValvesOrifices,
        PartGroup::PumpsTurbomachinery,
    ] {
        let mut defs: Vec<_> = BRANCH_COMPONENTS
            .iter()
            .filter(|d| d.id != "userComponent" && branch_group(d.id) == group)
            .collect();
        // Common components first; the array order within each.
        defs.sort_by_key(|d| d.category != ComponentCategory::Common);
        for d in defs {
            parts.push(Part {
                kind: PartKind::Branch(d.id.to_string()),
                label: d.label.to_string(),
                hint: String::new(),
                group,
                shortcut: branch_shortcut(d.id),
                secondary: d.category != ComponentCategory::Common,
                keywords: branch_keywords(d.id),
            });
        }
    }
    parts.push(Part {
        kind: PartKind::Shaft,
        label: "Shaft".into(),
        hint: "links pumps, turbines and compressors".into(),
        group: PartGroup::PumpsTurbomachinery,
        shortcut: None,
        secondary: false,
        keywords: "shaft rotor spool turbopump gear inertia motor torque",
    });
    for (kind, hint, keywords) in [
        (
            InterfaceKind::Piston,
            "mass, seal friction, stops",
            "interface piston tank accumulator moving boundary",
        ),
        (
            InterfaceKind::Bellows,
            "a spring with an effective area",
            "interface bellows spring moving boundary",
        ),
        (
            InterfaceKind::Diaphragm,
            "massless; equalizes the two pressures",
            "interface diaphragm bladder membrane accumulator moving boundary",
        ),
    ] {
        parts.push(Part {
            kind: PartKind::Interface(kind),
            label: interface_label(kind).to_string(),
            hint: hint.to_string(),
            group: PartGroup::MovingBoundaries,
            shortcut: None,
            secondary: false,
            keywords,
        });
    }
    parts.push(place(
        PlaceKind::Solid,
        "a wall or mass with a temperature",
        'S',
        PartGroup::Thermal,
        "solid thermal mass wall node",
    ));
    parts.push(place(
        PlaceKind::Ambient,
        "a fixed-temperature surrounding",
        'A',
        PartGroup::Thermal,
        "ambient environment sink thermal",
    ));
    for (kind, label, keywords) in [
        (
            ConductorKind::Conduction,
            "Conduction",
            "thermal tie conductor",
        ),
        (
            ConductorKind::Convection,
            "Convection",
            "thermal tie heat transfer coefficient film",
        ),
        (
            ConductorKind::Radiation,
            "Radiation",
            "thermal tie emissivity",
        ),
        (
            ConductorKind::HeatPipe,
            "Heat pipe",
            "thermal tie wick capillary limit evaporator condenser",
        ),
        (
            ConductorKind::Thermoelectric,
            "Thermoelectric module",
            "thermal tie peltier tec cooler seebeck",
        ),
    ] {
        parts.push(Part {
            kind: PartKind::Conductor(kind),
            label: label.to_string(),
            hint: String::new(),
            group: PartGroup::Thermal,
            shortcut: None,
            secondary: false,
            keywords,
        });
    }
    for c in library {
        parts.push(Part {
            kind: PartKind::Branch(local_component_tool_id(&c.key)),
            label: c.display_label().to_string(),
            hint: c.key.clone(),
            group: PartGroup::Library,
            shortcut: None,
            secondary: false,
            keywords: "local user custom library component",
        });
    }
    parts
}

/// Case-insensitive, every whitespace-separated word of `query` must occur in
/// the label, hint, keywords or section name.  An empty query matches all.
pub fn part_matches(part: &Part, query: &str) -> bool {
    let hay = format!(
        "{} {} {} {}",
        part.label,
        part.hint,
        part.keywords,
        part.group.label()
    )
    .to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|w| hay.contains(w))
}

/// The parts matching `query`, in catalogue order.
pub fn filter_parts<'a>(parts: &'a [Part], query: &str) -> Vec<&'a Part> {
    parts.iter().filter(|p| part_matches(p, query)).collect()
}

/// The part a bare key places or arms (B N T S A P V O).
pub fn part_for_shortcut(parts: &[Part], key: char) -> Option<&Part> {
    let key = key.to_ascii_uppercase();
    parts.iter().find(|p| p.shortcut == Some(key))
}

/// The types the branch type chip lists, most common first: the five common
/// line components, then every other built-in in registry order, then the
/// library's components.  `(tool id, label)`.
pub fn type_choices(library: &[LocalComponent]) -> Vec<(String, String)> {
    const FIRST: [&str; 5] = ["pipe", "valve", "orifice", "pump", "checkValve"];
    let mut out: Vec<(String, String)> = FIRST
        .iter()
        .filter_map(|id| component_def(id).map(|d| (d.id.to_string(), d.label.to_string())))
        .collect();
    for d in BRANCH_COMPONENTS
        .iter()
        .filter(|d| d.id != "userComponent" && !FIRST.contains(&d.id))
    {
        out.push((d.id.to_string(), d.label.to_string()));
    }
    for c in library {
        out.push((
            local_component_tool_id(&c.key),
            c.display_label().to_string(),
        ));
    }
    out
}

/// How many entries the chip shows before a search narrows them.
pub const TYPE_CHIP_SHORT_LIST: usize = 5;

/// The chip's list for `query`: the short list when empty, else every match.
pub fn filter_type_choices<'a>(
    choices: &'a [(String, String)],
    query: &str,
) -> Vec<&'a (String, String)> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return choices.iter().take(TYPE_CHIP_SHORT_LIST).collect();
    }
    choices
        .iter()
        .filter(|(id, label)| {
            let hay = format!("{} {} {}", label, id, branch_keywords(id)).to_lowercase();
            q.split_whitespace().all(|w| hay.contains(w))
        })
        .collect()
}
