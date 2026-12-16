//! Canvas colouring: map ONE published quantity across the whole network onto a
//! colour ramp, plus the legend-domain arithmetic (port of `colorData.ts`).
//!
//! The colourable quantities are not maintained here — they are the channel
//! field registry, so anything the solver publishes and the Results tab can plot
//! can also paint the diagram with the same label, unit kind and sign
//! convention.  [`ColorBy`] is therefore a field NAME applied to whichever
//! entity kinds carry it ('temperature' colours fluid and solid nodes alike),
//! and values are read through `resolve_channel_at` so schema layout, mode
//! handling and the non-finite policy live in one place.

use std::collections::HashMap;

use openflume_core::fluid_assignment::resolve_fluid_spec;
use openflume_core::schema::{FluidModelKind, FluidNode, FluidPreset, NetworkConfig, Param};

use super::channels::{
    ChannelEntity, ChannelField, ChannelFieldInfo, ChannelId, channel_field_info, field_meta,
    list_channel_fields, resolve_channel_at,
};
use super::solve::SolveOutput;
use super::units::QuantityKind;

/// `None` = no colouring; otherwise the channel field to paint.
pub type ColorBy = Option<ChannelField>;

/// The quantities offered by the "Color by" picker, in registry order.
/// Transient-only quantities are included: a steady result simply has no values
/// for them and the diagram greys out.
pub fn color_by_options() -> Vec<ChannelFieldInfo> {
    list_channel_fields()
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
            color_by: Some(field),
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

/// User-pinned legend `[min, max]` (SI) per colour-by field.
pub type ColorDomainOverrides = HashMap<ChannelField, (f64, f64)>;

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
    pub node_values: HashMap<String, f64>,
    pub branch_values: HashMap<String, f64>,
    pub solid_values: HashMap<String, f64>,
    pub conductor_values: HashMap<String, f64>,
    pub domain: (f64, f64),
    /// The un-overridden `[min, max]` of every value feeding the ramp: the fixed
    /// reference frame the legend sliders drag within.
    pub natural_domain: (f64, f64),
    pub unit_kind: QuantityKind,
    /// Legend title; empty for "none".
    pub label: String,
    pub has_data: bool,
    /// Signed quantities use the diverging ramp anchored at 0.
    pub signed: bool,
    pub data_mode: DataMode,
    pub domain_is_override: bool,
}

impl ColorData {
    pub fn value_of(&self, entity: ChannelEntity, id: &str) -> Option<f64> {
        match entity {
            ChannelEntity::Node => self.node_values.get(id),
            ChannelEntity::Branch => self.branch_values.get(id),
            ChannelEntity::SolidNode => self.solid_values.get(id),
            ChannelEntity::Conductor => self.conductor_values.get(id),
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

/// 5-stop perceptual ramp for unsigned quantities (cyan → pale → orange → red);
/// the cold stop is the accent colour so colour-by pressure starts in the same
/// family as the fluid network.
const UNSIGNED_STOPS: [Rgb; 5] = [
    Rgb(0x19, 0x7c, 0xb4),
    Rgb(0x62, 0xc2, 0xd2),
    Rgb(0xff, 0xff, 0xbf),
    Rgb(0xfd, 0xae, 0x61),
    Rgb(0xd7, 0x19, 0x1c),
];
/// Diverging cyan–white–orange ramp for signed quantities (anchored at 0).
const SIGNED_LO: Rgb = Rgb(0x16, 0x63, 0x8c);
const SIGNED_MID: Rgb = Rgb(0xf7, 0xf7, 0xf7);
const SIGNED_HI: Rgb = Rgb(0xe0, 0x82, 0x14);

pub const RAMP_MUTED: Rgb = Rgb(0x6b, 0x72, 0x80);

/// JS `Math.round` (ties toward +∞).
fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

fn lerp_stops(stops: &[Rgb], t: f64) -> Rgb {
    let x = t.clamp(0.0, 1.0) * (stops.len() - 1) as f64;
    let i = ((stops.len() - 2) as f64).min(x.floor()) as usize;
    let f = x - i as f64;
    let (a, b) = (stops[i], stops[i + 1]);
    let ch = |a: u8, b: u8| js_round(f64::from(a) + (f64::from(b) - f64::from(a)) * f) as u8;
    Rgb(ch(a.0, b.0), ch(a.1, b.1), ch(a.2, b.2))
}

/// Map a value to a display colour.  Unsigned quantities use the 5-stop ramp
/// over `[min, max]`; signed ones the diverging ramp over `[-m, +m]` with
/// `m = max|domain|`.  Degenerate domains return the mid stop.
pub fn color_for_value(value: Option<f64>, domain: (f64, f64), signed: bool) -> Rgb {
    let Some(v) = value.filter(|v| v.is_finite()) else {
        return RAMP_MUTED;
    };
    let (min, max) = domain;
    if signed {
        let m = min.abs().max(max.abs());
        if m == 0.0 {
            return SIGNED_MID;
        }
        let t = (v / m).clamp(-1.0, 1.0);
        return if t >= 0.0 {
            lerp_stops(&[SIGNED_MID, SIGNED_HI], t)
        } else {
            lerp_stops(&[SIGNED_MID, SIGNED_LO], -t)
        };
    }
    if min == max {
        return lerp_stops(&UNSIGNED_STOPS, 0.5);
    }
    lerp_stops(&UNSIGNED_STOPS, ((v - min) / (max - min)).clamp(0.0, 1.0))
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
/// against the other knob like a drag (`nudge` in `FlowCanvas.tsx`).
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

/// A typed legend bound (SI): the new domain, or `None` when the value is not
/// a finite number or the range would invert or collapse.  Unlike a drag,
/// typing never clamps: the edit is rejected (`commitBound` in
/// `FlowCanvas.tsx`).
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

/// The legend ramp at fraction `t` (0..1) of its gradient: the colours
/// [`ramp_gradient_stops`] lists, interpolated.
pub fn ramp_color_at(signed: bool, t: f64) -> Rgb {
    if signed {
        lerp_stops(&[SIGNED_LO, SIGNED_MID, SIGNED_HI], t)
    } else {
        lerp_stops(&UNSIGNED_STOPS, t)
    }
}

/// The stops of the legend gradient: `(fraction, colour)`, matching
/// [`color_for_value`].
pub fn ramp_gradient_stops(signed: bool) -> Vec<(f64, Rgb)> {
    if signed {
        return vec![(0.0, SIGNED_LO), (0.5, SIGNED_MID), (1.0, SIGNED_HI)];
    }
    UNSIGNED_STOPS
        .iter()
        .enumerate()
        .map(|(i, c)| (i as f64 / (UNSIGNED_STOPS.len() - 1) as f64, *c))
        .collect()
}

/// The flat colours at the very ends of the ramp — what every out-of-domain value
/// is clamped to.
pub fn ramp_end_colors(signed: bool) -> (Rgb, Rgb) {
    if signed {
        (SIGNED_LO, SIGNED_HI)
    } else {
        (UNSIGNED_STOPS[0], UNSIGNED_STOPS[UNSIGNED_STOPS.len() - 1])
    }
}

/// Element fill: data-driven when colouring is active and a value exists, muted
/// when active but this element has none, `base` otherwise.
pub fn fill_for_canvas(
    color_by: ColorBy,
    value: Option<f64>,
    domain: Option<(f64, f64)>,
    signed: bool,
    base: Rgb,
) -> Rgb {
    if color_by.is_none() {
        return base;
    }
    match (value, domain) {
        (Some(v), Some(d)) => color_for_value(Some(v), d, signed),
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

/// Quantities whose natural domain is wider than the data: vapour quality and
/// the wetted / front fractions are physically `[0, 1]`, so a handful of
/// two-phase elements must not be stretched across the whole ramp.  The domain
/// still expands if a value falls outside.
fn is_fraction_field(f: ChannelField) -> bool {
    matches!(
        f,
        ChannelField::Quality | ChannelField::FWet | ChannelField::FluidFront
    )
}

fn finalize(
    node_values: HashMap<String, f64>,
    branch_values: HashMap<String, f64>,
    solid_values: HashMap<String, f64>,
    conductor_values: HashMap<String, f64>,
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
        if color_by.is_some_and(is_fraction_field) {
            (min.min(0.0), max.max(1.0))
        } else if min == max {
            (min - 1.0, max + 1.0)
        } else {
            (min, max)
        }
    };
    let is_override = domain_override.is_some_and(|(a, b)| a < b);
    let info = color_by.and_then(|f| channel_field_info(f.as_str()));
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
        unit_kind: info.as_ref().map_or(QuantityKind::Pressure, |i| i.quantity),
        label: info.as_ref().map_or("", |i| i.label).to_string(),
        has_data: !all.is_empty(),
        signed: info.as_ref().is_some_and(|i| i.signed),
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
    let Some(color_by) = inp.color_by else {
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
        for n in &inp.config.nodes {
            if let Some(v) = editing_node_value(inp.config, n, color_by) {
                nodes.insert(n.id.clone(), v);
            }
        }
        if color_by == ChannelField::Temperature {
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
            inp.color_by,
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
            inp.color_by,
            DataMode::None,
            inp.domain_override,
        );
    };

    let ids = result_ids(source);
    let collect = |entity: ChannelEntity, ids: &[String], into: &mut HashMap<String, f64>| {
        if field_meta(entity, color_by).is_none() {
            return;
        }
        for id in ids {
            if let Some(v) = resolve_channel_at(
                Some(source),
                &ChannelId::new(entity, id, color_by),
                inp.time_index,
            ) {
                into.insert(id.clone(), v);
            }
        }
    };
    collect(ChannelEntity::Node, &ids.nodes, &mut nodes);
    collect(ChannelEntity::Branch, &ids.branches, &mut branches);
    collect(ChannelEntity::SolidNode, &ids.solids, &mut solids);
    collect(ChannelEntity::Conductor, &ids.conductors, &mut conductors);
    finalize(
        nodes,
        branches,
        solids,
        conductors,
        inp.color_by,
        DataMode::Results,
        inp.domain_override,
    )
}

struct ResultIds {
    nodes: Vec<String>,
    branches: Vec<String>,
    solids: Vec<String>,
    conductors: Vec<String>,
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
            let mut nodes: Vec<String> = t.nodes.keys().cloned().collect();
            for k in t.fluid_front.iter().flatten().map(|(k, _)| k) {
                if !nodes.contains(k) {
                    nodes.push(k.clone());
                }
            }
            let mut conductors: Vec<String> = t
                .conductors
                .iter()
                .flatten()
                .map(|(k, _)| k.clone())
                .collect();
            for k in t.tt_wf.iter().flatten().map(|(k, _)| k) {
                if !conductors.contains(k) {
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
    pub nodes: HashMap<String, NodeSnapshot>,
    pub branches: HashMap<String, BranchSnapshot>,
    pub solid_nodes: HashMap<String, Option<f64>>,
    pub conductors: HashMap<String, Option<f64>>,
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
        }
        _ => {}
    }
    s
}
