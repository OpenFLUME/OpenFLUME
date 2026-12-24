//! Canvas colouring: map ONE published quantity across the whole network onto a
//! colour ramp, plus the legend-domain arithmetic.
//!
//! The colourable quantities are not maintained here — they are the channel
//! field registry, so anything the solver publishes and the Results tab can plot
//! can also paint the diagram with the same label, unit kind and sign
//! convention.  [`ColorBy`] is therefore a field NAME applied to whichever
//! entity kinds carry it ('temperature' colours fluid and solid nodes alike),
//! plus the mixture component of a composition field ('mass fraction of he'
//! colours every node whose result carries he), and values are read through
//! `resolve_channel_at` so schema layout, mode handling and the non-finite
//! policy live in one place.

use std::collections::HashMap;

use openflume_core::fluid_assignment::resolve_fluid_spec;
use openflume_core::schema::{
    BranchId, ConductorId, FluidModelKind, FluidNode, FluidPreset, InterfaceId, NetworkConfig,
    NodeId, Param,
};

use super::channels::{
    COMPOSITION_FIELDS, ChannelEntity, ChannelField, ChannelFieldInfo, ChannelId,
    channel_field_info, field_meta, list_channel_fields, resolve_channel_at, result_components,
};
use super::colormap::ColorMap;
use super::solve::SolveOutput;
use super::units::QuantityKind;

/// A quantity the canvas paints: a channel field and, for a composition
/// field (mass and mole fraction, partial pressure, condensate fraction),
/// the mixture component it reads.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ColorQuantity {
    pub field: ChannelField,
    /// The component of a composition field, `None` for every other field.
    pub component: Option<String>,
}

impl From<ChannelField> for ColorQuantity {
    fn from(field: ChannelField) -> Self {
        ColorQuantity {
            field,
            component: None,
        }
    }
}

impl ColorQuantity {
    /// One component of a composition field.
    pub fn of_component(field: ChannelField, component: &str) -> Self {
        ColorQuantity {
            field,
            component: Some(component.to_string()),
        }
    }

    /// The field alone, for a quantity without a component.
    pub fn plain_field(&self) -> Option<ChannelField> {
        self.component.is_none().then_some(self.field)
    }

    /// The channel of this quantity on element `id`.
    pub fn channel(&self, entity: ChannelEntity, id: &str) -> ChannelId {
        match &self.component {
            Some(c) => ChannelId::of_component(entity, id, self.field, c),
            None => ChannelId::new(entity, id, self.field),
        }
    }

    /// The label, unit kind and sign convention of the quantity; a
    /// composition field's label names its component: "Mass fraction (he)".
    fn info(&self) -> Option<(String, QuantityKind, bool)> {
        if self.field.is_composition() {
            let component = self.component.as_deref()?;
            let m = field_meta(ChannelEntity::Node, self.field)?;
            return Some((format!("{} ({component})", m.label), m.quantity, m.signed));
        }
        channel_field_info(self.field.as_str()).map(|i| (i.label.to_string(), i.quantity, i.signed))
    }

    /// The quantity's name as the picker and the legend show it.
    pub fn label(&self) -> String {
        self.info().map_or_else(String::new, |i| i.0)
    }
}

/// `None` = no colouring; otherwise the quantity to paint.
pub type ColorBy = Option<ColorQuantity>;

/// The quantities offered by the "Color by" picker, in registry order.
/// Transient-only quantities are included: a steady result simply has no values
/// for them and the diagram greys out.
pub fn color_by_options() -> Vec<ChannelFieldInfo> {
    // Interfaces, shafts and tanks are drawn without a colour of their own.
    list_channel_fields()
        .into_iter()
        .filter_map(|mut info| {
            info.entities.retain(|e| {
                !matches!(
                    e,
                    ChannelEntity::Interface | ChannelEntity::Shaft | ChannelEntity::Tank
                )
            });
            (!info.entities.is_empty()).then_some(info)
        })
        .collect()
}

/// Options grouped under the element kind that carries each quantity; a field
/// several kinds share (temperature) is listed once under the first of them.
pub fn color_by_groups() -> Vec<(&'static str, Vec<ChannelFieldInfo>)> {
    let mut groups: Vec<(ChannelEntity, Vec<ChannelFieldInfo>)> = Vec::new();
    for info in color_by_options() {
        let entity = info.entities[0];
        match groups.iter_mut().find(|g| g.0 == entity) {
            Some(g) => g.1.push(info),
            None => groups.push((entity, vec![info])),
        }
    }
    groups
        .into_iter()
        .map(|(e, o)| (e.group_label(), o))
        .collect()
}

/// The composition quantities `result` can paint, offered under
/// "Composition" in the "Color by" picker: per composition field, each
/// component some node's result carries, in the order the nodes list them.
pub fn composition_color_options(result: Option<&SolveOutput>) -> Vec<ColorQuantity> {
    let Some(result) = result else {
        return Vec::new();
    };
    COMPOSITION_FIELDS
        .iter()
        .flat_map(|(field, _)| {
            result_components(result, *field)
                .into_iter()
                .map(|c| ColorQuantity::of_component(*field, &c))
        })
        .collect()
}

/// True when any fluid node of the result is two-phase at some sample: a
/// vapour quality strictly between 0 and 1.  Single-phase runs either carry no
/// quality at all or only the 0 / 1 sentinels of a saturated end state.
pub fn is_two_phase(result: &SolveOutput) -> bool {
    let wet = |x: f64| x.is_finite() && x > 0.0 && x < 1.0;
    match result {
        SolveOutput::Steady(s) => s.nodes.values().any(|n| n.quality.is_some_and(wet)),
        SolveOutput::Transient(t) => t.nodes.values().any(|n| {
            n.quality
                .as_deref()
                .is_some_and(|q| q.iter().copied().any(wet))
        }),
    }
}

/// The colour quantities offered as one-click chips on the canvas, in order:
/// Pressure, Temperature, Mass flow, ΔP, plus Quality when the result is
/// two-phase.  Everything else stays in the "More" list.  Pressure and
/// temperature colour the nodes; mass flow and ΔP the branches.
pub fn primary_color_fields(result: Option<&SolveOutput>) -> Vec<ChannelField> {
    let mut out = vec![
        ChannelField::Pressure,
        ChannelField::Temperature,
        ChannelField::Mdot,
        ChannelField::DP,
    ];
    if result.is_some_and(is_two_phase) {
        out.push(ChannelField::Quality);
    }
    out
}

/// What Run colours the network by when the user has not picked a quantity
/// this session: Pressure, or Temperature when the result has no pressure
/// variation to show (a pure conduction model, or a network at one pressure)
/// but its temperatures do vary.  "Variation" is a spread above 10⁻⁶ of the
/// largest magnitude, the same threshold the default-series rule uses for a
/// constant series.
pub fn default_color_field(config: &NetworkConfig, result: Option<&SolveOutput>) -> ChannelField {
    let Some(result) = result else {
        return ChannelField::Pressure;
    };
    let spread = |field: ChannelField| -> bool {
        let cd = resolve_color_data(&ColorInputs {
            config,
            result: Some(result),
            live_result: None,
            running: false,
            color_by: Some(field.into()),
            time_index: None,
            result_stale: false,
            domain_override: None,
        });
        let values: Vec<f64> = cd
            .node_values
            .values()
            .chain(cd.solid_values.values())
            .copied()
            .filter(|v| v.is_finite())
            .collect();
        let (lo, hi) = values
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
                (a.min(*v), b.max(*v))
            });
        let scale = lo.abs().max(hi.abs());
        !values.is_empty() && hi - lo > 1e-6 * scale
    };
    if !spread(ChannelField::Pressure) && spread(ChannelField::Temperature) {
        ChannelField::Temperature
    } else {
        ChannelField::Pressure
    }
}

/// User-pinned legend `[min, max]` (SI) per colour-by quantity.
pub type ColorDomainOverrides = HashMap<ColorQuantity, (f64, f64)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataMode {
    None,
    /// Initial / boundary values from the model (before a run, or stale).
    Initial,
    /// Solver results.
    Results,
}

#[derive(Debug, Clone)]
pub struct ColorData {
    pub node_values: HashMap<NodeId, f64>,
    pub branch_values: HashMap<BranchId, f64>,
    pub solid_values: HashMap<NodeId, f64>,
    pub conductor_values: HashMap<ConductorId, f64>,
    pub domain: (f64, f64),
    /// The un-overridden `[min, max]` of every value feeding the ramp: the fixed
    /// reference frame the legend sliders drag within.
    pub natural_domain: (f64, f64),
    pub unit_kind: QuantityKind,
    /// Legend title; empty for "none".
    pub label: String,
    pub has_data: bool,
    /// Signed quantities span a domain centred on 0 (see [`Ramp`]).
    pub signed: bool,
    /// The quantity's colour map.
    pub map: ColorMap,
    /// The quantity painted.
    pub field: ColorBy,
    pub data_mode: DataMode,
    pub domain_is_override: bool,
}

impl ColorData {
    /// The ramp this colouring draws with.
    pub fn ramp(&self) -> Ramp {
        Ramp::new(self.map, self.signed)
    }

    pub fn value_of(&self, entity: ChannelEntity, id: &str) -> Option<f64> {
        match entity {
            ChannelEntity::Node => self.node_values.get(id),
            ChannelEntity::Branch => self.branch_values.get(id),
            ChannelEntity::SolidNode => self.solid_values.get(id),
            ChannelEntity::Conductor => self.conductor_values.get(id),
            ChannelEntity::Interface | ChannelEntity::Shaft | ChannelEntity::Tank => None,
        }
        .copied()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub fn css(self) -> String {
        format!("rgb({}, {}, {})", self.0, self.1, self.2)
    }
}

/// The ramp a colour-by draws with: the quantity's colour map
/// ([`ColorMap::for_field`]: magnitude, temperature or quality) and whether
/// the quantity is signed.  Signed quantities keep a domain centred on zero
/// (`[-m, +m]`, `m = max|domain|`), so zero sits mid-map and the sign reads
/// as which half; the map itself is the quantity's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ramp {
    pub map: ColorMap,
    pub signed: bool,
}

impl Ramp {
    pub const fn new(map: ColorMap, signed: bool) -> Self {
        Ramp { map, signed }
    }

    /// The ramp of a colour-by quantity (`None`: the magnitude map).
    pub fn for_field(field: &ColorBy, signed: bool) -> Self {
        Ramp::new(
            field
                .as_ref()
                .map_or(ColorMap::Magnitude, |q| ColorMap::for_field(q.field)),
            signed,
        )
    }
}

/// No value for an element that should have one (Carbon gray 60, the
/// `border-strong-01` step: visibly "not a map colour" on the canvas).
pub const RAMP_MUTED: Rgb = Rgb(0x6f, 0x6f, 0x6f);

/// Map a value to a display colour.  Unsigned quantities span `[min, max]`;
/// signed ones `[-m, +m]` with `m = max|domain|`.  Out-of-range values keep
/// the end colours; degenerate domains return the middle of the map.
pub fn color_for_value(value: Option<f64>, domain: (f64, f64), ramp: Ramp) -> Rgb {
    let Some(v) = value.filter(|v| v.is_finite()) else {
        return RAMP_MUTED;
    };
    let (min, max) = domain;
    let t = if ramp.signed {
        let m = min.abs().max(max.abs());
        if m == 0.0 {
            0.5
        } else {
            0.5 + 0.5 * (v / m).clamp(-1.0, 1.0)
        }
    } else if min == max {
        0.5
    } else {
        ((v - min) / (max - min)).clamp(0.0, 1.0)
    };
    ramp.map.sample(t)
}

/// Fraction (0..1 along the track) → value within `bounds`, clamped.
pub fn slider_value_from_fraction(bounds: (f64, f64), frac: f64) -> f64 {
    bounds.0 + frac.clamp(0.0, 1.0) * (bounds.1 - bounds.0)
}

/// Move one edge of a domain to `value`; a slider drag clamps against the other
/// handle instead of inverting or collapsing the range.
pub fn move_slider_edge(domain: (f64, f64), edge_is_min: bool, value: f64) -> (f64, f64) {
    let (min, max) = domain;
    let gap = ((max - min) * 0.02).max(1e-9);
    if edge_is_min {
        (value.min(max - gap), max)
    } else {
        (min, value.max(min + gap))
    }
}

/// Where `value` sits along a slider track spanning `bounds`, 0..1 (clamped;
/// a collapsed track puts everything at its left end).
pub fn slider_fraction(bounds: (f64, f64), value: f64) -> f64 {
    let (lo, hi) = bounds;
    let denom = if hi - lo == 0.0 { 1.0 } else { hi - lo };
    ((value - lo) / denom).clamp(0.0, 1.0)
}

/// One arrow-key step of a legend knob: 2 % of the track (`bounds`), clamped
/// against the other knob like a drag.
pub fn nudge_slider_edge(
    domain: (f64, f64),
    bounds: (f64, f64),
    edge_is_min: bool,
    direction: f64,
) -> (f64, f64) {
    let step = (bounds.1 - bounds.0).max(1e-9) * 0.02;
    let edge = if edge_is_min { domain.0 } else { domain.1 };
    move_slider_edge(domain, edge_is_min, edge + direction.signum() * step)
}

/// A typed legend bound (SI): the new domain, or `None` when the value is not a
/// finite number or the range would invert or collapse.  Unlike a drag, typing
/// never clamps: the edit is rejected.
pub fn commit_legend_bound(domain: (f64, f64), edge_is_min: bool, si: f64) -> Option<(f64, f64)> {
    if !si.is_finite() {
        return None;
    }
    let next = if edge_is_min {
        (si, domain.1)
    } else {
        (domain.0, si)
    };
    (next.0 < next.1).then_some(next)
}

/// The legend ramp at fraction `t` (0..1) of its gradient (clamped).
pub fn ramp_color_at(ramp: Ramp, t: f64) -> Rgb {
    ramp.map.sample(t)
}

/// The stops of the legend gradient: `(fraction, colour)`, the map's own
/// stops, matching [`color_for_value`].
pub fn ramp_gradient_stops(ramp: Ramp) -> Vec<(f64, Rgb)> {
    let stops = ramp.map.stops();
    let n = (stops.len() - 1) as f64;
    stops
        .iter()
        .enumerate()
        .map(|(i, c)| (i as f64 / n, *c))
        .collect()
}

/// The flat colours at the very ends of the ramp — what every out-of-domain value
/// is clamped to.
pub fn ramp_end_colors(ramp: Ramp) -> (Rgb, Rgb) {
    (ramp.map.sample(0.0), ramp.map.sample(1.0))
}

/// Element fill: data-driven when colouring is active and a value exists, muted
/// when active but this element has none, `base` otherwise.
pub fn fill_for_canvas(
    color_by: Option<&ColorQuantity>,
    value: Option<f64>,
    domain: Option<(f64, f64)>,
    ramp: Ramp,
    base: Rgb,
) -> Rgb {
    if color_by.is_none() {
        return base;
    }
    match (value, domain) {
        (Some(v), Some(d)) => color_for_value(Some(v), d, ramp),
        _ => RAMP_MUTED,
    }
}

fn si_number(p: Option<&Param>) -> Option<f64> {
    match p {
        Some(Param::Value(v)) => Some(*v),
        _ => None,
    }
}

/// Density from the model alone (before a run).
fn editing_density(config: &NetworkConfig, node: &FluidNode) -> Option<f64> {
    let fluid = resolve_fluid_spec(config, node);
    let p = si_number(node.pressure.as_ref())?;
    let t = si_number(node.temperature.as_ref())?;
    if t <= 0.0 {
        return None;
    }
    let param = |k: &str| fluid.params.as_ref()?.get(k)?.as_number();
    match fluid.model {
        FluidModelKind::Incompressible => param("rho").or(match fluid.preset {
            Some(FluidPreset::Water) => Some(1000.0),
            _ => None,
        }),
        FluidModelKind::IncompCoolant => {
            use openflume_core::fluids::FluidModelExt;
            openflume_core::fluids::IncompCoolant::from_params(fluid.params.as_ref())
                .ok()?
                .density(p, t)
                .ok()
        }
        FluidModelKind::IdealGas => match param("R") {
            Some(r) => Some(p / (r * t)),
            None if fluid.preset == Some(FluidPreset::Air) => Some(p / (287.0 * t)),
            None => None,
        },
        _ => None,
    }
}

/// Quantities whose natural domain is wider than the data: vapour quality,
/// the wetted / front fractions and a mixture's mass, mole and condensate
/// fractions are physically `[0, 1]`, so a handful of elements must not be
/// stretched across the whole ramp.  The domain still expands if a value
/// falls outside.
fn is_fraction_field(f: ChannelField) -> bool {
    matches!(
        f,
        ChannelField::Quality
            | ChannelField::FWet
            | ChannelField::FluidFront
            | ChannelField::MassFraction
            | ChannelField::MoleFraction
            | ChannelField::CondensateFraction
    )
}

fn finalize(
    node_values: HashMap<NodeId, f64>,
    branch_values: HashMap<BranchId, f64>,
    solid_values: HashMap<NodeId, f64>,
    conductor_values: HashMap<ConductorId, f64>,
    color_by: ColorBy,
    data_mode: DataMode,
    domain_override: Option<(f64, f64)>,
) -> ColorData {
    let all: Vec<f64> = node_values
        .values()
        .chain(branch_values.values())
        .chain(solid_values.values())
        .chain(conductor_values.values())
        .copied()
        .filter(|v| v.is_finite())
        .collect();
    let natural = if all.is_empty() {
        (0.0, 0.0)
    } else {
        let min = all.iter().copied().fold(f64::INFINITY, f64::min);
        let max = all.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        if color_by
            .as_ref()
            .is_some_and(|q| is_fraction_field(q.field))
        {
            (min.min(0.0), max.max(1.0))
        } else if min == max {
            (min - 1.0, max + 1.0)
        } else {
            (min, max)
        }
    };
    let is_override = domain_override.is_some_and(|(a, b)| a < b);
    let info = color_by.as_ref().and_then(ColorQuantity::info);
    ColorData {
        node_values,
        branch_values,
        solid_values,
        conductor_values,
        domain: if is_override {
            domain_override.unwrap_or(natural)
        } else {
            natural
        },
        natural_domain: natural,
        unit_kind: info.as_ref().map_or(QuantityKind::Pressure, |i| i.1),
        has_data: !all.is_empty(),
        signed: info.as_ref().is_some_and(|i| i.2),
        label: info.map_or_else(String::new, |i| i.0),
        map: color_by
            .as_ref()
            .map_or(ColorMap::Magnitude, |q| ColorMap::for_field(q.field)),
        field: color_by,
        data_mode: if all.is_empty() {
            DataMode::None
        } else {
            data_mode
        },
        domain_is_override: is_override,
    }
}

/// The quantities that can be shown BEFORE a solve, straight from the model's
/// initial / boundary values; everything else is a solver output.
fn editing_node_value(config: &NetworkConfig, node: &FluidNode, f: ChannelField) -> Option<f64> {
    match f {
        ChannelField::Pressure => si_number(node.pressure.as_ref()),
        ChannelField::Temperature => si_number(node.temperature.as_ref()),
        ChannelField::Density => editing_density(config, node),
        ChannelField::Quality => node.quality,
        _ => None,
    }
}

/// The inputs `resolve_color_data` reads, grouped.
pub struct ColorInputs<'a> {
    pub config: &'a NetworkConfig,
    pub result: Option<&'a SolveOutput>,
    pub live_result: Option<&'a SolveOutput>,
    pub running: bool,
    pub color_by: ColorBy,
    pub time_index: Option<usize>,
    pub result_stale: bool,
    pub domain_override: Option<(f64, f64)>,
}

pub fn resolve_color_data(inp: &ColorInputs<'_>) -> ColorData {
    let (mut nodes, mut branches, mut solids, mut conductors) = (
        HashMap::new(),
        HashMap::new(),
        HashMap::new(),
        HashMap::new(),
    );
    let Some(color_by) = inp.color_by.as_ref() else {
        return finalize(
            nodes,
            branches,
            solids,
            conductors,
            None,
            DataMode::None,
            None,
        );
    };
    let has_result = inp.result.is_some() || (inp.live_result.is_some() && inp.running);
    if !has_result || inp.result_stale {
        // A composition is a solver output: no initial values.
        if let Some(field) = color_by.plain_field() {
            for n in &inp.config.nodes {
                if let Some(v) = editing_node_value(inp.config, n, field) {
                    nodes.insert(n.id.clone(), v);
                }
            }
        }
        if color_by.plain_field() == Some(ChannelField::Temperature) {
            for s in inp.config.solid_nodes.iter().flatten() {
                if let Some(v) = si_number(Some(&s.temperature)) {
                    solids.insert(s.id.clone(), v);
                }
            }
        }
        return finalize(
            nodes,
            branches,
            solids,
            conductors,
            inp.color_by.clone(),
            DataMode::Initial,
            inp.domain_override,
        );
    }

    let source = if inp.running {
        inp.live_result
    } else {
        inp.result
    };
    let usable = source.filter(|s| match s {
        SolveOutput::Transient(t) => !t.times.is_empty(),
        SolveOutput::Steady(_) => true,
    });
    let Some(source) = usable else {
        return finalize(
            nodes,
            branches,
            solids,
            conductors,
            inp.color_by.clone(),
            DataMode::None,
            inp.domain_override,
        );
    };

    let ids = result_ids(source);
    fn collect<K: AsRef<str> + Clone + Eq + std::hash::Hash>(
        source: &SolveOutput,
        color_by: &ColorQuantity,
        time_index: Option<usize>,
        entity: ChannelEntity,
        ids: &[K],
        into: &mut HashMap<K, f64>,
    ) {
        if field_meta(entity, color_by.field).is_none() {
            return;
        }
        for id in ids {
            if let Some(v) = resolve_channel_at(
                Some(source),
                &color_by.channel(entity, id.as_ref()),
                time_index,
            ) {
                into.insert(id.clone(), v);
            }
        }
    }
    let ti = inp.time_index;
    collect(
        source,
        color_by,
        ti,
        ChannelEntity::Node,
        &ids.nodes,
        &mut nodes,
    );
    collect(
        source,
        color_by,
        ti,
        ChannelEntity::Branch,
        &ids.branches,
        &mut branches,
    );
    collect(
        source,
        color_by,
        ti,
        ChannelEntity::SolidNode,
        &ids.solids,
        &mut solids,
    );
    collect(
        source,
        color_by,
        ti,
        ChannelEntity::Conductor,
        &ids.conductors,
        &mut conductors,
    );
    finalize(
        nodes,
        branches,
        solids,
        conductors,
        inp.color_by.clone(),
        DataMode::Results,
        inp.domain_override,
    )
}

struct ResultIds {
    nodes: Vec<NodeId>,
    branches: Vec<BranchId>,
    solids: Vec<NodeId>,
    conductors: Vec<ConductorId>,
}

fn result_ids(r: &SolveOutput) -> ResultIds {
    match r {
        SolveOutput::Steady(s) => ResultIds {
            nodes: s.nodes.keys().cloned().collect(),
            branches: s.branches.keys().cloned().collect(),
            solids: s
                .solid_nodes
                .iter()
                .flatten()
                .map(|(k, _)| k.clone())
                .collect(),
            conductors: s
                .conductors
                .iter()
                .flatten()
                .map(|(k, _)| k.clone())
                .collect(),
        },
        SolveOutput::Transient(t) => {
            let mut nodes: Vec<NodeId> = t.nodes.keys().cloned().collect();
            for k in t.fluid_front.iter().flatten().map(|(k, _)| k) {
                if !nodes.contains(k) {
                    nodes.push(k.clone());
                }
            }
            let mut conductors: Vec<ConductorId> = t
                .conductors
                .iter()
                .flatten()
                .map(|(k, _)| k.clone())
                .collect();
            for k in t.tt_wf.iter().flatten().map(|(k, _)| k) {
                if !conductors.iter().any(|c| k == c) {
                    conductors.push(k.clone());
                }
            }
            ResultIds {
                nodes,
                branches: t.branches.keys().cloned().collect(),
                solids: t
                    .solid_nodes
                    .iter()
                    .flatten()
                    .map(|(k, _)| k.clone())
                    .collect(),
                conductors,
            }
        }
    }
}

/* ---------------- snapshot ---------------- */

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct NodeSnapshot {
    pub pressure: Option<f64>,
    pub temperature: Option<f64>,
    pub density: Option<f64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BranchSnapshot {
    pub mdot: Option<f64>,
    pub d_p: Option<f64>,
    pub velocity: Option<f64>,
    pub reynolds: Option<f64>,
}

/// The values the canvas labels read: steady result, or the transient sample at
/// the time index (the live trajectory while running).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    pub nodes: HashMap<NodeId, NodeSnapshot>,
    pub branches: HashMap<BranchId, BranchSnapshot>,
    pub solid_nodes: HashMap<NodeId, Option<f64>>,
    pub conductors: HashMap<ConductorId, Option<f64>>,
    /// Interface displacement \[m\].
    pub interfaces: HashMap<InterfaceId, Option<f64>>,
    /// Shaft speed \[rpm\].
    pub shafts: HashMap<String, Option<f64>>,
    /// Heat-exchanger duty \[W\], keyed by the exchanger branch (steady
    /// results only).
    pub heat_exchangers: HashMap<String, f64>,
    /// Tank liquid fill fraction and level \[m\] (transient results only).
    pub tanks: HashMap<String, (f64, f64)>,
}

pub fn resolve_snapshot(
    config: &NetworkConfig,
    result: Option<&SolveOutput>,
    live_result: Option<&SolveOutput>,
    running: bool,
    time_index: Option<usize>,
) -> Snapshot {
    let mut s = Snapshot::default();
    for n in &config.nodes {
        s.nodes.insert(n.id.clone(), NodeSnapshot::default());
    }
    for b in &config.branches {
        s.branches.insert(b.id.clone(), BranchSnapshot::default());
    }
    for n in config.solid_nodes.iter().flatten() {
        s.solid_nodes.insert(n.id.clone(), None);
    }
    for c in config.conductors.iter().flatten() {
        s.conductors.insert(c.id.clone(), None);
    }
    for i in config.interfaces.iter().flatten() {
        s.interfaces.insert(i.id.clone(), None);
    }
    for sh in config.shafts.iter().flatten() {
        s.shafts.insert(sh.id.clone(), None);
    }
    let source = match (running, result, live_result) {
        (_, Some(SolveOutput::Steady(_)), _) => result,
        (true, _, live) => live,
        (false, r, _) => r,
    };
    match source {
        Some(SolveOutput::Steady(r)) => {
            for (id, n) in &r.nodes {
                s.nodes.insert(
                    id.clone(),
                    NodeSnapshot {
                        pressure: Some(n.pressure),
                        temperature: Some(n.temperature),
                        density: Some(n.density),
                    },
                );
            }
            for (id, b) in &r.branches {
                s.branches.insert(
                    id.clone(),
                    BranchSnapshot {
                        mdot: Some(b.mdot),
                        d_p: Some(b.d_p),
                        velocity: Some(b.velocity),
                        reynolds: Some(b.reynolds),
                    },
                );
            }
            for (id, n) in r.solid_nodes.iter().flatten() {
                s.solid_nodes.insert(id.clone(), Some(n.temperature));
            }
            for (id, c) in r.conductors.iter().flatten() {
                s.conductors.insert(id.clone(), Some(c.heat_rate));
            }
            for (id, i) in r.interfaces.iter().flatten() {
                s.interfaces.insert(id.clone(), Some(i.position));
            }
            for (id, sh) in r.shafts.iter().flatten() {
                s.shafts.insert(id.clone(), Some(sh.speed));
            }
            for (id, hx) in r.heat_exchangers.iter().flatten() {
                s.heat_exchangers.insert(id.to_string(), hx.duty);
            }
        }
        Some(SolveOutput::Transient(t)) if !t.times.is_empty() => {
            let idx = time_index
                .unwrap_or(t.times.len() - 1)
                .min(t.times.len() - 1);
            let at = |v: &[f64]| v.get(idx).copied();
            for (id, n) in &t.nodes {
                s.nodes.insert(
                    id.clone(),
                    NodeSnapshot {
                        pressure: at(&n.pressure),
                        temperature: at(&n.temperature),
                        density: at(&n.density),
                    },
                );
            }
            for (id, b) in &t.branches {
                s.branches.insert(
                    id.clone(),
                    BranchSnapshot {
                        mdot: at(&b.mdot),
                        ..Default::default()
                    },
                );
            }
            for (id, n) in t.solid_nodes.iter().flatten() {
                s.solid_nodes.insert(id.clone(), at(&n.temperature));
            }
            for (id, c) in t.conductors.iter().flatten() {
                s.conductors.insert(id.clone(), at(&c.heat_rate));
            }
            for (id, i) in t.interfaces.iter().flatten() {
                s.interfaces.insert(id.clone(), at(&i.position));
            }
            for (id, sh) in t.shafts.iter().flatten() {
                s.shafts.insert(id.clone(), at(&sh.speed));
            }
            for (id, tk) in t.tanks.iter().flatten() {
                if let Some(fill) = at(&tk.fill_fraction).filter(|f| f.is_finite()) {
                    let level = at(&tk.level).unwrap_or(f64::NAN);
                    s.tanks.insert(id.to_string(), (fill, level));
                }
            }
        }
        _ => {}
    }
    s
}
