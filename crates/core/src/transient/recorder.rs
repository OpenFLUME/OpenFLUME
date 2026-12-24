//! Trajectory recording.
//!
//! The per-step arrays are seeded from the t = 0 state; which reporting-only
//! properties a run carries is decided ONCE from that state (a property the
//! fluid model cannot supply has no array at all).  Arrays that exist stay
//! aligned 1:1 with `times`: a later step that cannot evaluate a property
//! pushes NaN.  TT-WF / fluid-front histories are appended ONLY at t = 0 and
//! after an accepted step.

use indexmap::IndexMap;

use crate::correlations::TtWfStepSnapshot;
use crate::dar_hartwig::DhRegime;
use crate::js_compat::js_pow;
use crate::schema::{
    BranchFlowHistories, CapillaryBranchHistory, CapillaryHistory, ClosureFluidState,
    ConductorTransientResult, FluidFrontNodeHistory, JunctionGasHistory, JunctionSummary,
    JunctionSummaryHistory, NetworkConfig, NodeStateProperties, NodeStatePropertyHistories,
    NodeWetnessHistory, SolidTransientResult, TransientBranchResult, TransientNodeResult,
    TransientResult, TtWfConductorHistory, TtWfRegime,
};
use crate::schema::{
    BranchId, ConductorId, HeatPipeSteadyResult, HeatPipeTransientResult, NodeId, ShaftHistory,
    ThermoelectricSteadyResult, ThermoelectricTransientResult,
};
use crate::schema::{InterfaceId, InterfaceTransientResult, TankId, TankTransientResult};
use crate::solver::conductor_h::{compute_conductor_h_map, effective_h};
use crate::solver::derived_properties::{
    BranchDerivedProperties, branch_derived_properties, conductor_heat_flux, node_derived_map,
};
use crate::solver::interfaces::interface_report;
use crate::solver::junction_summary::compute_junction_summaries;
use crate::solver::mixture::composition_report;
use crate::solver::tanks::tank_reports;
use crate::solver::thermal::{
    compute_conductor_heat_rate, heat_pipe_report, melt_fraction, thermoelectric_report,
};
use crate::solver::types::{SolverContext, SolverNode, SolverResult, StepState};

/// Gas-cushion gas volume at pressure `p` (`gasVolume`).
pub fn gas_volume(node: &SolverNode, p: f64) -> Option<f64> {
    let (vg0, poly) = node.gas_cushion?;
    let p0 = node.pressure.unwrap_or(p);
    let c = p0 * js_pow(vg0, poly);
    Some(js_pow(c / p, 1.0 / poly))
}

fn seed(v: Option<f64>) -> Option<Vec<f64>> {
    v.map(|x| vec![x])
}

fn push(target: &mut Option<Vec<f64>>, v: Option<f64>) {
    if let Some(arr) = target {
        arr.push(v.unwrap_or(f64::NAN));
    }
}

fn seed_node_props(p: &NodeStateProperties) -> NodeStatePropertyHistories {
    NodeStatePropertyHistories {
        enthalpy: seed(p.enthalpy),
        internal_energy: seed(p.internal_energy),
        entropy: seed(p.entropy),
        viscosity: seed(p.viscosity),
        specific_heat: seed(p.specific_heat),
        thermal_conductivity: seed(p.thermal_conductivity),
        speed_of_sound: seed(p.speed_of_sound),
    }
}

fn append_node_props(h: &mut NodeStatePropertyHistories, p: &NodeStateProperties) {
    push(&mut h.enthalpy, p.enthalpy);
    push(&mut h.internal_energy, p.internal_energy);
    push(&mut h.entropy, p.entropy);
    push(&mut h.viscosity, p.viscosity);
    push(&mut h.specific_heat, p.specific_heat);
    push(&mut h.thermal_conductivity, p.thermal_conductivity);
    push(&mut h.speed_of_sound, p.speed_of_sound);
}

fn seed_branch(d: &BranchDerivedProperties) -> BranchFlowHistories {
    BranchFlowHistories {
        velocity: Some(vec![d.velocity]),
        d_p: Some(vec![d.d_p]),
        reynolds: Some(vec![d.reynolds]),
        mach: seed(d.mach),
        volumetric_flow: seed(d.volumetric_flow),
        mass_flux: seed(d.mass_flux),
        dynamic_pressure: seed(d.dynamic_pressure),
        drawn_enthalpy: seed(d.drawn.map(|s| s.enthalpy)),
        drawn_quality: seed(d.drawn.map(|s| s.quality)),
        nozzle: d.nozzle.as_ref().map(|p| {
            let mut h = crate::schema::NozzlePerformanceHistory::default();
            h.push(p);
            h
        }),
        turbomachine: d.turbomachine.as_ref().map(|p| {
            let mut h = crate::schema::TurbomachinePerformanceHistory::default();
            h.push(p);
            h
        }),
    }
}

fn append_branch(h: &mut BranchFlowHistories, d: &BranchDerivedProperties) {
    push(&mut h.velocity, Some(d.velocity));
    push(&mut h.d_p, Some(d.d_p));
    push(&mut h.reynolds, Some(d.reynolds));
    push(&mut h.mach, d.mach);
    push(&mut h.volumetric_flow, d.volumetric_flow);
    push(&mut h.mass_flux, d.mass_flux);
    push(&mut h.dynamic_pressure, d.dynamic_pressure);
    push(&mut h.drawn_enthalpy, d.drawn.map(|s| s.enthalpy));
    push(&mut h.drawn_quality, d.drawn.map(|s| s.quality));
    if let (Some(hist), Some(p)) = (&mut h.nozzle, &d.nozzle) {
        hist.push(p);
    }
    if let (Some(hist), Some(p)) = (&mut h.turbomachine, &d.turbomachine) {
        hist.push(p);
    }
}

fn seed_junction(s: &JunctionSummary) -> JunctionSummaryHistory {
    JunctionSummaryHistory {
        pc: vec![s.pc],
        product_temperature: vec![s.product_temperature],
        mdot_by_role: s
            .mdot_by_role
            .iter()
            .map(|(k, v)| (k.clone(), vec![*v]))
            .collect(),
        mdot_total: vec![s.mdot_total],
        of: s.of.map(|o| vec![o]),
        fuel_air_ratio: s.fuel_air_ratio.map(|f| vec![f]),
        gas: JunctionGasHistory {
            t0: vec![s.gas.t0],
            mw: vec![s.gas.mw],
            r: vec![s.gas.r],
            gamma: vec![s.gas.gamma],
            cp: vec![s.gas.cp],
            mu: vec![s.gas.mu],
            cstar: vec![s.gas.cstar],
        },
        clamped_pc: vec![s.clamped_pc],
        clamped_of: vec![s.clamped_of],
    }
}

fn append_junction(h: &mut JunctionSummaryHistory, s: &JunctionSummary) {
    h.pc.push(s.pc);
    h.product_temperature.push(s.product_temperature);
    for (role, arr) in h.mdot_by_role.iter_mut() {
        arr.push(s.mdot_by_role.get(role).copied().unwrap_or(f64::NAN));
    }
    h.mdot_total.push(s.mdot_total);
    if let Some(of) = h.of.as_mut() {
        of.push(s.of.unwrap_or(f64::NAN));
    }
    if let Some(far) = h.fuel_air_ratio.as_mut() {
        far.push(s.fuel_air_ratio.unwrap_or(f64::NAN));
    }
    h.gas.t0.push(s.gas.t0);
    h.gas.mw.push(s.gas.mw);
    h.gas.r.push(s.gas.r);
    h.gas.gamma.push(s.gas.gamma);
    h.gas.cp.push(s.gas.cp);
    h.gas.mu.push(s.gas.mu);
    h.gas.cstar.push(s.gas.cstar);
    h.clamped_pc.push(s.clamped_pc);
    h.clamped_of.push(s.clamped_of);
}

/// The per-step trajectory arrays.
#[derive(Debug, Clone)]
pub struct Accumulators {
    pub times: Vec<f64>,
    pub nodes: IndexMap<NodeId, TransientNodeResult>,
    pub branches: IndexMap<BranchId, TransientBranchResult>,
    pub solids: IndexMap<NodeId, SolidTransientResult>,
    pub conductors: IndexMap<ConductorId, ConductorTransientResult>,
    pub junctions: Option<IndexMap<String, JunctionSummaryHistory>>,
    pub shafts: Option<IndexMap<String, ShaftHistory>>,
    pub interfaces: IndexMap<InterfaceId, InterfaceTransientResult>,
    pub tanks: IndexMap<TankId, TankTransientResult>,
}

/// Seed every accumulator array with the t = 0 state.
pub fn init_transient_results(
    ctx: &SolverContext,
    state: &StepState,
) -> SolverResult<Accumulators> {
    let props = node_derived_map(ctx, state);
    let mut nodes = IndexMap::new();
    for (i, n) in ctx.nodes.iter().enumerate() {
        let mut r = TransientNodeResult {
            properties: seed_node_props(&props[i]),
            pressure: vec![state.node_p[i]],
            temperature: vec![state.node_t[i]],
            density: vec![state.node_rho[i]],
            gas_volume: gas_volume(n, state.node_p[i]).map(|v| vec![v]),
            volume: ctx.volume_laws[i]
                .as_ref()
                .map(|law| vec![law.volume_of_state(state, i)]),
            quality: Some(if ctx.is_real_fluid {
                vec![state.quality(i).unwrap_or(f64::NAN)]
            } else {
                Vec::new()
            }),
            phase: None,
            mass_fractions: None,
            mole_fractions: None,
            partial_pressures: None,
            condensate_fractions: None,
        };
        if ctx.is_real_fluid {
            r.phase = Some(vec![state.phase(i).map(|p| p.as_str().to_string())]);
        }
        if ctx.has_species
            && let Some(y) = &state.node_y[i]
        {
            r.mass_fractions = Some(y.iter().map(|(k, v)| (k.clone(), vec![*v])).collect());
        }
        if let Some(c) = composition_report(ctx, state, i) {
            let series = |m: IndexMap<String, f64>| -> IndexMap<String, Vec<f64>> {
                m.into_iter().map(|(k, v)| (k, vec![v])).collect()
            };
            r.mass_fractions = Some(series(c.mass_fractions));
            r.mole_fractions = Some(series(c.mole_fractions));
            r.partial_pressures = Some(series(c.partial_pressures));
            r.condensate_fractions = Some(series(c.condensate_fractions));
        }
        nodes.insert(n.id.clone(), r);
    }
    let mut branches = IndexMap::new();
    for j in 0..ctx.n_branch {
        let d = branch_derived_properties(ctx, state, j, Some(&props), Some(0.0), None)?;
        branches.insert(
            ctx.branches[j].id.clone(),
            TransientBranchResult {
                flow: seed_branch(&d),
                mdot: vec![state.mdots[j]],
            },
        );
    }
    let mut solids = IndexMap::new();
    for (k, s) in ctx.solid_nodes.iter().enumerate() {
        solids.insert(
            s.id.clone(),
            SolidTransientResult {
                temperature: vec![state.solid_t[k]],
                melt_fraction: melt_fraction(ctx, k, state.solid_t[k]).map(|f| vec![f]),
            },
        );
    }
    let h_map = compute_conductor_h_map(ctx, state, None, Some(0.0), None)?;
    let mut conductors = IndexMap::new();
    for (k, c) in ctx.conductors.iter().enumerate() {
        let tf = c.from_ref.temperature(state);
        let tt = c.to_ref.temperature(state);
        let q = compute_conductor_heat_rate(ctx, k, tf, tt, Some(&h_map), Some(0.0))?;
        conductors.insert(
            c.id.clone(),
            ConductorTransientResult {
                heat_rate: vec![q],
                heat_transfer_coeff: c
                    .is_convection()
                    .then(|| vec![effective_h(ctx, Some(&h_map), k)]),
                heat_flux: conductor_heat_flux(c, q).map(|f| vec![f]),
                heat_pipe: heat_pipe_report(ctx, k, tf, tt).map(|r| {
                    let mut h = HeatPipeTransientResult::default();
                    push_heat_pipe(&mut h, r);
                    h
                }),
                thermoelectric: thermoelectric_report(ctx, k, tf, tt, Some(0.0)).map(|r| {
                    let mut h = ThermoelectricTransientResult::default();
                    push_thermoelectric(&mut h, r);
                    h
                }),
            },
        );
    }
    let junctions = compute_junction_summaries(ctx, state)?.map(|m| {
        m.iter()
            .map(|(id, s)| (id.clone(), seed_junction(s)))
            .collect()
    });
    let shafts = if ctx.shafts.is_empty() {
        None
    } else {
        let mut h = IndexMap::new();
        crate::solver::turbomachinery::record_shafts(ctx, state, 0.0, &mut h)?;
        Some(h)
    };
    let mut interfaces = IndexMap::new();
    for (id, r) in interface_report(ctx, state, None) {
        let mut h = InterfaceTransientResult::default();
        h.push(&r);
        interfaces.insert(id, h);
    }
    let mut tanks = IndexMap::new();
    if !ctx.tanks.is_empty() {
        for (id, r) in tank_reports(ctx, state, Some(0.0))? {
            let mut h = TankTransientResult::default();
            h.push(&r);
            tanks.insert(id, h);
        }
    }
    Ok(Accumulators {
        times: vec![0.0],
        nodes,
        branches,
        solids,
        conductors,
        junctions,
        shafts,
        interfaces,
        tanks,
    })
}

/// `init_transient_results` creates an accumulator for every node, branch,
/// solid node and conductor of the context, keyed by id; the recording loops
/// look them up by the same ids of the same context.
const ACC_NODE: &str = "an accumulator exists for every node (init_transient_results)";
const ACC_BRANCH: &str = "an accumulator exists for every branch (init_transient_results)";
const ACC_SOLID: &str = "an accumulator exists for every solid node (init_transient_results)";
const ACC_CONDUCTOR: &str = "an accumulator exists for every conductor (init_transient_results)";

/// Append one accepted step (at time `t`).  `prev`/`dt` are the pair the
/// accepted step's momentum rows were solved against (fluid-inertia term of
/// the reported dP).
pub fn record_transient_step(
    ctx: &SolverContext,
    config: &NetworkConfig,
    acc: &mut Accumulators,
    t: f64,
    state: &StepState,
    prev: Option<(&StepState, f64)>,
) -> SolverResult<()> {
    acc.times.push(t);
    let props = node_derived_map(ctx, state);
    for (i, n) in ctx.nodes.iter().enumerate() {
        let r = acc.nodes.get_mut(&n.id).expect(ACC_NODE);
        r.pressure.push(state.node_p[i]);
        r.temperature.push(state.node_t[i]);
        r.density.push(state.node_rho[i]);
        append_node_props(&mut r.properties, &props[i]);
        if let Some(vg) = gas_volume(n, state.node_p[i])
            && let Some(arr) = r.gas_volume.as_mut()
        {
            arr.push(vg);
        }
        if let (Some(law), Some(arr)) = (&ctx.volume_laws[i], r.volume.as_mut()) {
            arr.push(law.volume_of_state(state, i));
        }
        if ctx.is_real_fluid {
            if let Some(q) = r.quality.as_mut() {
                q.push(state.quality(i).unwrap_or(f64::NAN));
            }
            if let Some(p) = r.phase.as_mut() {
                p.push(state.phase(i).map(|p| p.as_str().to_string()));
            }
        }
        if ctx.has_species
            && let (Some(y), Some(mf)) = (&state.node_y[i], r.mass_fractions.as_mut())
        {
            for (sp, v) in y.iter() {
                if let Some(arr) = mf.get_mut(sp) {
                    arr.push(*v);
                }
            }
        }
        if let Some(c) = composition_report(ctx, state, i) {
            let push = |series: Option<&mut IndexMap<String, Vec<f64>>>,
                        m: IndexMap<String, f64>| {
                if let Some(series) = series {
                    for (k, v) in m {
                        if let Some(arr) = series.get_mut(&k) {
                            arr.push(v);
                        }
                    }
                }
            };
            push(r.mass_fractions.as_mut(), c.mass_fractions);
            push(r.mole_fractions.as_mut(), c.mole_fractions);
            push(r.partial_pressures.as_mut(), c.partial_pressures);
            push(r.condensate_fractions.as_mut(), c.condensate_fractions);
        }
    }
    for j in 0..ctx.n_branch {
        let d = branch_derived_properties(ctx, state, j, Some(&props), Some(t), prev)?;
        let e = acc.branches.get_mut(&ctx.branches[j].id).expect(ACC_BRANCH);
        e.mdot.push(state.mdots[j]);
        append_branch(&mut e.flow, &d);
    }
    for (k, s) in ctx.solid_nodes.iter().enumerate() {
        let r = acc.solids.get_mut(&s.id).expect(ACC_SOLID);
        r.temperature.push(state.solid_t[k]);
        if let (Some(m), Some(f)) = (
            r.melt_fraction.as_mut(),
            melt_fraction(ctx, k, state.solid_t[k]),
        ) {
            m.push(f);
        }
    }
    // Lagged closure fluid state: record h as the step evaluated it.
    let lagged = if config.settings.closure_fluid_state == Some(ClosureFluidState::Lagged) {
        prev.map(|p| p.0)
    } else {
        None
    };
    let h_map = compute_conductor_h_map(ctx, state, None, Some(t), lagged)?;
    for (k, c) in ctx.conductors.iter().enumerate() {
        let tf = c.from_ref.temperature(state);
        let tt = c.to_ref.temperature(state);
        let q = compute_conductor_heat_rate(ctx, k, tf, tt, Some(&h_map), Some(t))?;
        let e = acc.conductors.get_mut(&c.id).expect(ACC_CONDUCTOR);
        e.heat_rate.push(q);
        if c.is_convection()
            && let Some(h) = e.heat_transfer_coeff.as_mut()
        {
            h.push(effective_h(ctx, Some(&h_map), k));
        }
        if let Some(f) = e.heat_flux.as_mut() {
            f.push(conductor_heat_flux(c, q).unwrap_or(f64::NAN));
        }
        if let (Some(h), Some(r)) = (e.heat_pipe.as_mut(), heat_pipe_report(ctx, k, tf, tt)) {
            push_heat_pipe(h, r);
        }
        if let (Some(h), Some(r)) = (
            e.thermoelectric.as_mut(),
            thermoelectric_report(ctx, k, tf, tt, Some(t)),
        ) {
            push_thermoelectric(h, r);
        }
    }
    for (id, r) in interface_report(ctx, state, prev) {
        if let Some(h) = acc.interfaces.get_mut(&id) {
            h.push(&r);
        }
    }
    if !ctx.tanks.is_empty() {
        for (id, r) in tank_reports(ctx, state, Some(t))? {
            if let Some(h) = acc.tanks.get_mut(&id) {
                h.push(&r);
            }
        }
    }
    if let Some(jr) = acc.junctions.as_mut() {
        let summaries = compute_junction_summaries(ctx, state)?.unwrap_or_default();
        for (id, h) in jr.iter_mut() {
            if let Some(s) = summaries.get(id) {
                append_junction(h, s);
            }
        }
    }
    Ok(())
}

/// Append one shaft sample at time `t`, after the step's shaft speeds have
/// advanced (so the sample is the speed at `t`).
pub fn record_shaft_step(
    ctx: &SolverContext,
    acc: &mut Accumulators,
    t: f64,
    state: &StepState,
) -> SolverResult<()> {
    if let Some(h) = acc.shafts.as_mut() {
        crate::solver::turbomachinery::record_shafts(ctx, state, t, h)?;
    }
    Ok(())
}

/// Append shaft samples taken earlier ([`shaft_samples`]) to the shaft
/// histories.
///
/// [`shaft_samples`]: crate::solver::turbomachinery::shaft_samples
pub fn record_shaft_samples(
    ctx: &SolverContext,
    acc: &mut Accumulators,
    samples: &[crate::schema::ShaftResult],
) {
    if let Some(h) = acc.shafts.as_mut() {
        crate::solver::turbomachinery::push_shaft_samples(ctx, samples, h);
    }
}

fn push_heat_pipe(h: &mut HeatPipeTransientResult, r: HeatPipeSteadyResult) {
    h.governing_limit.push(r.governing_limit);
    h.limit_heat_rate.push(r.limit_heat_rate);
    h.limit_margin.push(r.limit_margin);
    h.vapor_temperature.push(r.vapor_temperature);
}

fn push_thermoelectric(h: &mut ThermoelectricTransientResult, r: ThermoelectricSteadyResult) {
    h.current.push(r.current);
    h.heat_rejected.push(r.heat_rejected);
    h.power.push(r.power);
    h.voltage.push(r.voltage);
    h.cop.push(r.cop);
}

fn sl(v: &[f64], n: usize) -> Vec<f64> {
    v[..n.min(v.len())].to_vec()
}

fn sl_opt(v: &Option<Vec<f64>>, n: usize) -> Option<Vec<f64>> {
    v.as_ref().map(|a| sl(a, n))
}

fn sl_gen<T: Clone>(v: &[T], n: usize) -> Vec<T> {
    v[..n.min(v.len())].to_vec()
}

/// TT-WF / fluid-front / capillary histories.
#[derive(Debug, Clone, Default)]
pub struct HistoryRecorders {
    tt_wf: IndexMap<ConductorId, TtWfConductorHistory>,
    fluid_front: IndexMap<NodeId, FluidFrontNodeHistory>,
    capillary: Option<CapillaryHistory>,
    capillary_times: Vec<f64>,
}

fn regime(r: DhRegime) -> TtWfRegime {
    match r {
        DhRegime::Db => TtWfRegime::Db,
        DhRegime::Nb => TtWfRegime::Nb,
        DhRegime::Tb => TtWfRegime::Tb,
        DhRegime::Fb => TtWfRegime::Fb,
        DhRegime::Sp => TtWfRegime::Sp,
    }
}

impl HistoryRecorders {
    pub fn record_tt_wf(&mut self, snap: Option<IndexMap<String, TtWfStepSnapshot>>) {
        let Some(snap) = snap else { return };
        for (id, s) in snap {
            let h =
                self.tt_wf
                    .entry(ConductorId::from(id))
                    .or_insert_with(|| TtWfConductorHistory {
                        f_wet: Vec::new(),
                        rewet_latched: Vec::new(),
                        regime: Vec::new(),
                    });
            h.f_wet.push(s.f_wet);
            h.rewet_latched.push(s.rewet_latched);
            h.regime.push(regime(s.regime));
        }
    }

    /// A fixed step that did not converge is still a recorded time, and its
    /// TT-WF and fluid-front states stay at the last committed ones; repeating
    /// that entry keeps both histories aligned 1:1 with `times`.
    pub fn hold_committed_states(&mut self) {
        for h in self.tt_wf.values_mut() {
            if let (Some(&f), Some(&l), Some(&r)) =
                (h.f_wet.last(), h.rewet_latched.last(), h.regime.last())
            {
                h.f_wet.push(f);
                h.rewet_latched.push(l);
                h.regime.push(r);
            }
        }
        for h in self.fluid_front.values_mut() {
            if let Some(&a) = h.fraction.last() {
                h.fraction.push(a);
            }
        }
    }

    pub fn record_fluid_front(&mut self, snap: Option<IndexMap<String, f64>>) {
        let Some(snap) = snap else { return };
        for (id, a) in snap {
            self.fluid_front
                .entry(NodeId::from(id))
                .or_insert_with(|| FluidFrontNodeHistory {
                    fraction: Vec::new(),
                })
                .fraction
                .push(a);
        }
    }

    /// Append the capillary network's current state (one entry per recorded
    /// time).
    pub fn record_capillary(&mut self, ctx: &SolverContext, t: f64) {
        let Some(net) = &ctx.capillary else { return };
        let snap = net.report(&ctx.branches);
        let cap = self.capillary.get_or_insert_with(|| CapillaryHistory {
            branches: IndexMap::new(),
            nodes: IndexMap::new(),
            events: Vec::new(),
        });
        for (id, b) in snap.branches {
            let h = cap
                .branches
                .entry(id)
                .or_insert_with(|| CapillaryBranchHistory {
                    fill: Vec::new(),
                    status: Vec::new(),
                    fill_end: Vec::new(),
                });
            h.fill.push(b.fill);
            h.status.push(b.status);
            h.fill_end.push(b.fill_end);
        }
        for (id, n) in snap.nodes {
            cap.nodes
                .entry(id)
                .or_insert_with(|| NodeWetnessHistory { wet: Vec::new() })
                .wet
                .push(n.wet);
        }
        cap.events = snap.events;
        self.capillary_times.push(t);
    }

    /// Capillary history sliced to `[0, step_index]` (all when `None`).
    pub fn capillary_result(&self, step_index: Option<usize>) -> Option<CapillaryHistory> {
        let cap = self.capillary.as_ref()?;
        let Some(si) = step_index else {
            return Some(cap.clone());
        };
        let n = si + 1;
        let branches = cap
            .branches
            .iter()
            .map(|(id, b)| {
                (
                    id.clone(),
                    CapillaryBranchHistory {
                        fill: sl(&b.fill, n),
                        status: sl_gen(&b.status, n),
                        fill_end: sl_gen(&b.fill_end, n),
                    },
                )
            })
            .collect();
        let nodes = cap
            .nodes
            .iter()
            .map(|(id, v)| {
                (
                    id.clone(),
                    NodeWetnessHistory {
                        wet: sl_gen(&v.wet, n),
                    },
                )
            })
            .collect();
        let cutoff = if self.capillary_times.is_empty() {
            None
        } else {
            Some(self.capillary_times[n.min(self.capillary_times.len()) - 1])
        };
        let events = match cutoff {
            None => Vec::new(),
            Some(c) => cap
                .events
                .iter()
                .filter(|e| !(e.time > c))
                .cloned()
                .collect(),
        };
        Some(CapillaryHistory {
            branches,
            nodes,
            events,
        })
    }

    pub fn tt_wf_result(&self) -> Option<IndexMap<ConductorId, TtWfConductorHistory>> {
        (!self.tt_wf.is_empty()).then(|| self.tt_wf.clone())
    }

    pub fn fluid_front_result(&self) -> Option<IndexMap<NodeId, FluidFrontNodeHistory>> {
        (!self.fluid_front.is_empty()).then(|| self.fluid_front.clone())
    }
}

/// What a partial result says about the run so far.  Two independent facts,
/// not one outcome: a run that is stopped from outside after only converged
/// steps reports `converged: true` AND `aborted: true`, which is why this is
/// not a [`StepOutcome`](crate::solver::step::StepOutcome).
#[derive(Debug, Clone, Copy)]
pub struct RunStatus {
    /// Every step recorded so far converged.
    pub all_converged: bool,
    /// The run was stopped by `should_abort` / the cancel token.
    pub aborted: bool,
}

impl RunStatus {
    /// A progress snapshot of a run that is still going.
    pub fn running(all_converged: bool) -> Self {
        RunStatus {
            all_converged,
            aborted: false,
        }
    }
}

/// Slice the trajectory down to `[0, step_index]` for progress snapshots and
/// early returns (`buildPartialTransientResult` + the capillary field).
pub fn build_partial(
    acc: &Accumulators,
    history: &HistoryRecorders,
    step_index: usize,
    status: RunStatus,
) -> TransientResult {
    let RunStatus {
        all_converged: converged,
        aborted,
    } = status;
    let n = step_index + 1;
    let nodes = acc
        .nodes
        .iter()
        .map(|(id, r)| {
            let p = &r.properties;
            (
                id.clone(),
                TransientNodeResult {
                    properties: NodeStatePropertyHistories {
                        enthalpy: sl_opt(&p.enthalpy, n),
                        internal_energy: sl_opt(&p.internal_energy, n),
                        entropy: sl_opt(&p.entropy, n),
                        viscosity: sl_opt(&p.viscosity, n),
                        specific_heat: sl_opt(&p.specific_heat, n),
                        thermal_conductivity: sl_opt(&p.thermal_conductivity, n),
                        speed_of_sound: sl_opt(&p.speed_of_sound, n),
                    },
                    pressure: sl(&r.pressure, n),
                    temperature: sl(&r.temperature, n),
                    density: sl(&r.density, n),
                    gas_volume: sl_opt(&r.gas_volume, n),
                    volume: sl_opt(&r.volume, n),
                    quality: Some(r.quality.as_ref().map_or_else(Vec::new, |q| sl(q, n))),
                    phase: r.phase.as_ref().map(|v| sl_gen(v, n)),
                    mass_fractions: r
                        .mass_fractions
                        .as_ref()
                        .map(|m| m.iter().map(|(k, v)| (k.clone(), sl(v, n))).collect()),
                    mole_fractions: r
                        .mole_fractions
                        .as_ref()
                        .map(|m| m.iter().map(|(k, v)| (k.clone(), sl(v, n))).collect()),
                    partial_pressures: r
                        .partial_pressures
                        .as_ref()
                        .map(|m| m.iter().map(|(k, v)| (k.clone(), sl(v, n))).collect()),
                    condensate_fractions: r
                        .condensate_fractions
                        .as_ref()
                        .map(|m| m.iter().map(|(k, v)| (k.clone(), sl(v, n))).collect()),
                },
            )
        })
        .collect();
    let branches = acc
        .branches
        .iter()
        .map(|(id, b)| {
            let f = &b.flow;
            (
                id.clone(),
                TransientBranchResult {
                    flow: BranchFlowHistories {
                        velocity: sl_opt(&f.velocity, n),
                        d_p: sl_opt(&f.d_p, n),
                        reynolds: sl_opt(&f.reynolds, n),
                        mach: sl_opt(&f.mach, n),
                        volumetric_flow: sl_opt(&f.volumetric_flow, n),
                        mass_flux: sl_opt(&f.mass_flux, n),
                        dynamic_pressure: sl_opt(&f.dynamic_pressure, n),
                        drawn_enthalpy: sl_opt(&f.drawn_enthalpy, n),
                        drawn_quality: sl_opt(&f.drawn_quality, n),
                        nozzle: f.nozzle.as_ref().map(|h| h.truncated(n)),
                        turbomachine: f.turbomachine.as_ref().map(|h| h.truncated(n)),
                    },
                    mdot: sl(&b.mdot, n),
                },
            )
        })
        .collect();
    let solids = acc
        .solids
        .iter()
        .map(|(id, s)| {
            (
                id.clone(),
                SolidTransientResult {
                    temperature: sl(&s.temperature, n),
                    melt_fraction: sl_opt(&s.melt_fraction, n),
                },
            )
        })
        .collect();
    let conductors = acc
        .conductors
        .iter()
        .map(|(id, c)| {
            (
                id.clone(),
                ConductorTransientResult {
                    heat_rate: sl(&c.heat_rate, n),
                    heat_transfer_coeff: sl_opt(&c.heat_transfer_coeff, n),
                    heat_flux: sl_opt(&c.heat_flux, n),
                    heat_pipe: c.heat_pipe.as_ref().map(|h| HeatPipeTransientResult {
                        governing_limit: sl_gen(&h.governing_limit, n),
                        limit_heat_rate: sl(&h.limit_heat_rate, n),
                        limit_margin: sl(&h.limit_margin, n),
                        vapor_temperature: sl(&h.vapor_temperature, n),
                    }),
                    thermoelectric: c.thermoelectric.as_ref().map(|h| {
                        ThermoelectricTransientResult {
                            current: sl(&h.current, n),
                            heat_rejected: sl(&h.heat_rejected, n),
                            power: sl(&h.power, n),
                            voltage: sl(&h.voltage, n),
                            cop: sl(&h.cop, n),
                        }
                    }),
                },
            )
        })
        .collect();
    let junctions = acc.junctions.as_ref().map(|m| {
        m.iter()
            .map(|(id, h)| {
                (
                    id.clone(),
                    JunctionSummaryHistory {
                        pc: sl(&h.pc, n),
                        product_temperature: sl(&h.product_temperature, n),
                        mdot_by_role: h
                            .mdot_by_role
                            .iter()
                            .map(|(k, v)| (k.clone(), sl(v, n)))
                            .collect(),
                        mdot_total: sl(&h.mdot_total, n),
                        of: sl_opt(&h.of, n),
                        fuel_air_ratio: sl_opt(&h.fuel_air_ratio, n),
                        gas: JunctionGasHistory {
                            t0: sl(&h.gas.t0, n),
                            mw: sl(&h.gas.mw, n),
                            r: sl(&h.gas.r, n),
                            gamma: sl(&h.gas.gamma, n),
                            cp: sl(&h.gas.cp, n),
                            mu: sl(&h.gas.mu, n),
                            cstar: sl(&h.gas.cstar, n),
                        },
                        clamped_pc: sl_gen(&h.clamped_pc, n),
                        clamped_of: sl_gen(&h.clamped_of, n),
                    },
                )
            })
            .collect()
    });
    let tt_wf = history.tt_wf_result().map(|m| {
        m.into_iter()
            .map(|(id, h)| {
                (
                    id,
                    TtWfConductorHistory {
                        f_wet: sl(&h.f_wet, n),
                        rewet_latched: sl_gen(&h.rewet_latched, n),
                        regime: sl_gen(&h.regime, n),
                    },
                )
            })
            .collect()
    });
    let fluid_front = history.fluid_front_result().map(|m| {
        m.into_iter()
            .map(|(id, h)| {
                (
                    id,
                    FluidFrontNodeHistory {
                        fraction: sl(&h.fraction, n),
                    },
                )
            })
            .collect()
    });
    TransientResult {
        converged,
        times: sl(&acc.times, n),
        nodes,
        branches,
        solid_nodes: Some(solids),
        junctions,
        conductors: Some(conductors),
        step_residuals: None,
        step_residuals_scaled: None,
        step_newton_iterations: None,
        step_outer_iterations: None,
        step_converged: None,
        outer_cap_steps: None,
        tt_wf,
        fluid_front,
        capillary: history.capillary_result(Some(step_index)),
        shafts: acc.shafts.as_ref().map(|m| {
            m.iter()
                .map(|(id, h)| {
                    (
                        id.clone(),
                        ShaftHistory {
                            speed: sl(&h.speed, n),
                            motor_torque: sl(&h.motor_torque, n),
                            loss_torque: sl(&h.loss_torque, n),
                            net_torque: sl(&h.net_torque, n),
                            member_torques: h
                                .member_torques
                                .iter()
                                .map(|(b, v)| (b.clone(), sl(v, n)))
                                .collect(),
                        },
                    )
                })
                .collect()
        }),
        interfaces: (!acc.interfaces.is_empty()).then(|| {
            acc.interfaces
                .iter()
                .map(|(id, h)| (id.clone(), h.truncated(n)))
                .collect()
        }),
        tanks: (!acc.tanks.is_empty()).then(|| {
            acc.tanks
                .iter()
                .map(|(id, h)| (id.clone(), h.truncated(n)))
                .collect()
        }),
        aborted: aborted.then_some(true),
        user_terminated: None,
        termination_reason: None,
        final_registers: None,
        final_controller_outputs: None,
        stats: None,
    }
}

/// The full (unsliced) result.
pub fn build_full(
    acc: &Accumulators,
    history: &HistoryRecorders,
    converged: bool,
) -> TransientResult {
    let mut r = build_partial(
        acc,
        history,
        acc.times.len().saturating_sub(1),
        RunStatus::running(converged),
    );
    r.capillary = history.capillary_result(None);
    r
}
