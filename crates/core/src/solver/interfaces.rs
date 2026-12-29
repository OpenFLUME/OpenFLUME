//! Moving-boundary interfaces and variable-volume fluid nodes.
//!
//! A node's volume is a state when its wall is compliant (`compliance`) or an
//! interface bounds it (`interfaces`):
//!
//! ```text
//! V(P, x) = V₀ + C·(P − P₀) + Σₖ sₖ·Aₖ·(xₖ − xₖ,₀)
//! ```
//!
//! with sₖ = +1 on the interface's `from` side and −1 on its `to` side, so the
//! two sides of an interface trade volume one for one.  The storage term of
//! the mass row becomes (ρV − ρ_prev·V_prev)/dt and the energy balance gains
//! the boundary work −P·(V − V_prev)/dt (backward Euler, the pressure at the
//! end of the step).  The work term applies to fluids whose model carries
//! flow work (h ≠ u: ideal gases, real fluids); the analytic liquids set
//! h = u, neglecting P/ρ, and their balance drops P·dV/dt with it.  Nodes
//! without either feature keep the constant-volume code paths.
//!
//! Each interface adds one unknown, its displacement x, and one row, its
//! force balance in pressure units (`SolverInterface::residual`).  Backward
//! Euler gives v = (x − x_prev)/dt and the inertia m·(v − v_prev)/dt; a
//! massless interface reduces to the algebraic balance.  The hard stops are a
//! complementarity condition written in the min–max form
//! `x − mid(x_min, x − φ/K, x_max) = 0` (Facchinei & Pang 2003, *Finite-
//! Dimensional Variational Inequalities and Complementarity Problems*,
//! Springer, §1.5, doi:10.1007/b97543), which is piecewise smooth and solved
//! by the same Newton iteration.  At a stop the impact is inelastic: the
//! velocity carried into the next step is zero.

use super::types::{SolverError, SolverNode, SolverResult, StepState};
use crate::components::SharedFluid;
use crate::js_compat::js_max;
use crate::scalar::Scalar;
use crate::schema::{Interface, InterfaceId, InterfaceKind, NodeKind};

/// Coulomb friction build-up velocity v_s \[m/s\] when the interface sets
/// none.  The smooth law F_c·v/√(v² + v_s²) replaces the sign function so
/// the force balance stays differentiable at v = 0; at |v| = 10·v_s it
/// carries 99.5 % of F_c.  1 mm/s is below the stroke velocities of the
/// tank pistons and accumulators the element targets (cm/s to m/s).
pub const DEFAULT_FRICTION_VELOCITY: f64 = 1e-3;

/// Time constant \[s\] that turns the steady mass constraint of a sealed
/// chamber, m − m₀ \[kg\], into a mass-row residual \[kg/s\].  A unit
/// conversion only: the root m = m₀ does not depend on it.
pub const SEALED_MASS_TIME: f64 = 1.0;

/// Distance from a stop, as a fraction of the stroke, within which a
/// converged displacement counts as resting on it (the stop row drives
/// x − x_stop to round-off).
const STOP_TOLERANCE: f64 = 1e-9;

/// Pressure \[Pa\] below which the complementarity scaling takes this floor
/// instead of the initial chamber pressure.
const CONTACT_PRESSURE_FLOOR: f64 = 1e5;

/// Which stop the interface rests on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopContact {
    Free,
    Min,
    Max,
}

/// The kinematic state of the previous step, for a transient row.
#[derive(Debug, Clone, Copy)]
pub struct InterfaceHistory {
    pub dt: f64,
    pub x_prev: f64,
    pub v_prev: f64,
}

/// The terms of one interface's force balance at an iterate.
#[derive(Debug, Clone, Copy)]
pub struct InterfaceEval<S> {
    /// The force-balance row \[Pa\].
    pub residual: S,
    /// v = (x − x_prev)/dt \[m/s\]; 0 in a steady solve.
    pub velocity: S,
    /// (P_from − P_to)·A \[N\].
    pub pressure_force: S,
    /// Net force in +x without the stop reaction \[N\].
    pub net_force: S,
    /// m·dv/dt \[N\].
    pub inertia: S,
    pub contact: StopContact,
}

/// An interface with its resolved numbers and node indices.
#[derive(Debug, Clone)]
pub struct SolverInterface {
    pub id: InterfaceId,
    pub kind: InterfaceKind,
    pub from_idx: usize,
    pub to_idx: usize,
    pub area: f64,
    pub mass: f64,
    pub spring_rate: f64,
    pub preload: f64,
    pub pressure_difference: f64,
    pub damping: f64,
    pub friction_force: f64,
    pub friction_velocity: f64,
    pub x0: f64,
    pub v0: f64,
    pub x_min: f64,
    pub x_max: f64,
    /// Pressure part of the complementarity scaling \[Pa/m\]: a reference
    /// chamber pressure per stroke length (see `ncp_scale`).  It conditions
    /// the stop rows and does not move the solution.
    pub contact_stiffness: f64,
    /// The tank (index into `SolverContext::tanks`) whose liquid surface
    /// this interface is; `None` for a user interface.
    pub tank: Option<usize>,
}

impl SolverInterface {
    /// Stroke length x_max − x_min \[m\].
    pub fn stroke(&self) -> f64 {
        self.x_max - self.x_min
    }

    /// The force balance at displacement `x` and the two side pressures.
    /// `history` is `None` in a steady solve (v = 0, no inertia, no
    /// friction: the steady position is the frictionless equilibrium).
    pub fn evaluate<S: Scalar>(
        &self,
        x: S,
        p_from: S,
        p_to: S,
        history: Option<InterfaceHistory>,
    ) -> InterfaceEval<S> {
        let (velocity, inertia) = match history {
            Some(h) => {
                let v = (x - h.x_prev) / h.dt;
                let inertia = if self.mass > 0.0 {
                    (v - h.v_prev) * (self.mass / h.dt)
                } else {
                    S::constant(0.0)
                };
                (v, inertia)
            }
            None => (S::constant(0.0), S::constant(0.0)),
        };
        let pressure_force = (p_from - p_to) * self.area;
        let mut net_force = pressure_force;
        if self.pressure_difference != 0.0 {
            net_force -= self.pressure_difference * self.area;
        }
        if self.preload != 0.0 {
            net_force -= self.preload;
        }
        if self.spring_rate != 0.0 {
            net_force -= (x - self.x0) * self.spring_rate;
        }
        if history.is_some() {
            if self.damping != 0.0 {
                net_force -= velocity * self.damping;
            }
            if self.friction_force != 0.0 {
                let vs = self.friction_velocity;
                let smooth_sign = velocity / (velocity * velocity + vs * vs).sqrt();
                net_force -= smooth_sign * self.friction_force;
            }
        }
        let phi = (inertia - net_force) / self.area;
        let k = self.ncp_scale(history);
        let trial = x.value() - phi.value() / k;
        let (residual, contact) = if trial > self.x_max {
            ((x - self.x_max) * k, StopContact::Max)
        } else if trial < self.x_min {
            ((x - self.x_min) * k, StopContact::Min)
        } else {
            (phi, StopContact::Free)
        };
        InterfaceEval {
            residual,
            velocity,
            pressure_force,
            net_force,
            inertia,
            contact,
        }
    }

    /// The scale K \[Pa/m\] of the complementarity form: the row's own
    /// stiffness ∂φ/∂x from inertia, damping and spring, plus the pressure
    /// reference `contact_stiffness`.  With K ≈ ∂φ/∂x the trial point
    /// x − φ/K is one Newton step of the free row, so mid() projects that
    /// step onto the stroke and an iterate away from the stops never selects
    /// a stop branch.
    fn ncp_scale(&self, history: Option<InterfaceHistory>) -> f64 {
        let mut k = self.contact_stiffness + self.spring_rate / self.area;
        if let Some(h) = history {
            k += self.mass / (self.area * h.dt * h.dt) + self.damping / (self.area * h.dt);
        }
        k
    }

    /// The velocity carried into the next step: v, or 0 on a stop
    /// (inelastic impact).
    pub fn end_velocity(&self, eval: &InterfaceEval<f64>) -> f64 {
        match eval.contact {
            StopContact::Free => eval.velocity,
            StopContact::Min | StopContact::Max => 0.0,
        }
    }
}

/// How a variable-volume node's volume follows its pressure and the
/// displacements of its interfaces.
#[derive(Debug, Clone)]
pub struct VolumeLaw {
    /// Volume at the initial pressure and positions \[m³\].
    pub v0: f64,
    /// dV/dP \[m³/Pa\].
    pub compliance: f64,
    /// Initial pressure P₀ \[Pa\].
    pub p_ref: f64,
    /// (interface index, signed area sₖ·Aₖ \[m²\], xₖ,₀ \[m\]).
    pub terms: Vec<(usize, f64, f64)>,
    /// The energy balance carries the boundary work −P·dV/dt.
    pub boundary_work: bool,
    /// Initial fluid mass \[kg\] of a sealed chamber (an internal node with
    /// no branch): its steady mass row holds m = m₀.
    pub sealed_mass: Option<f64>,
}

impl VolumeLaw {
    /// V(P, x) \[m³\]; `positions` are the interface displacements in
    /// interface order.
    pub fn volume<S: Scalar>(&self, p: S, positions: &[S]) -> S {
        let mut v = S::constant(self.v0);
        if self.compliance != 0.0 {
            v += (p - self.p_ref) * self.compliance;
        }
        for &(k, signed_area, x0) in &self.terms {
            v += (positions[k] - x0) * signed_area;
        }
        v
    }

    /// The volume of the accepted state `s`.
    pub fn volume_of_state(&self, s: &StepState, node: usize) -> f64 {
        self.volume(s.node_p[node], &s.iface_x)
    }
}

/// Interface displacements inside an unknown vector: its last
/// `n_interfaces` entries.
#[inline]
pub fn positions_in<S>(x: &[S], n_interfaces: usize) -> &[S] {
    &x[x.len() - n_interfaces..]
}

/// Initial density \[kg/m³\] and whether the model carries flow work
/// (h ≠ u) at the node's initial state.
fn initial_density(fluid: &SharedFluid, node: &SolverNode) -> SolverResult<(f64, bool)> {
    let p = node.pressure.unwrap_or(CONTACT_PRESSURE_FLOOR);
    if let Some(q) = node.quality {
        let h = fluid.enthalpy_pq(p, q)?;
        let ph = fluid.state_ph(p, h)?;
        let u = fluid.internal_energy_ph(p, h)?;
        return Ok((ph.rho, h != u));
    }
    let t = node.temperature.unwrap_or(300.0);
    let st = fluid.state_pt(p, t)?;
    Ok((st.rho, st.h != st.u))
}

/// Resolve the interfaces and the volume laws of every node.  `internal`
/// are the interfaces of the tanks, appended after the user interfaces.
pub fn build_interfaces(
    interfaces: &[Interface],
    internal: Vec<SolverInterface>,
    nodes: &[SolverNode],
    node_index: &std::collections::HashMap<crate::schema::NodeId, usize>,
    node_fluid: &[SharedFluid],
    incident_branches: &[Vec<usize>],
) -> SolverResult<(Vec<SolverInterface>, Vec<Option<VolumeLaw>>)> {
    let mut out = Vec::with_capacity(interfaces.len());
    for itf in interfaces {
        let idx = |id: &crate::schema::NodeId| {
            node_index
                .get(id)
                .copied()
                .ok_or(SolverError::Invariant("interface endpoint is not a node"))
        };
        let from_idx = idx(&itf.from)?;
        let to_idx = idx(&itf.to)?;
        let p_ref = js_max(
            CONTACT_PRESSURE_FLOOR,
            js_max(
                nodes[from_idx].pressure.unwrap_or(0.0),
                nodes[to_idx].pressure.unwrap_or(0.0),
            ),
        );
        let stroke = itf.max_position - itf.min_position;
        out.push(SolverInterface {
            id: itf.id.clone(),
            kind: itf.kind,
            from_idx,
            to_idx,
            area: itf.area,
            mass: itf.mass_or_zero(),
            spring_rate: itf.spring_rate.unwrap_or(0.0),
            preload: itf.preload.unwrap_or(0.0),
            pressure_difference: itf.pressure_difference.unwrap_or(0.0),
            damping: itf.damping.unwrap_or(0.0),
            friction_force: itf.friction_force.unwrap_or(0.0),
            friction_velocity: itf.friction_velocity.unwrap_or(DEFAULT_FRICTION_VELOCITY),
            x0: itf.initial_position_or_zero(),
            v0: itf.initial_velocity.unwrap_or(0.0),
            x_min: itf.min_position,
            x_max: itf.max_position,
            contact_stiffness: p_ref / stroke,
            tank: None,
        });
    }
    out.extend(internal);

    let mut laws: Vec<Option<VolumeLaw>> = vec![None; nodes.len()];
    for (i, n) in nodes.iter().enumerate() {
        if n.kind != NodeKind::Internal {
            continue;
        }
        let compliance = n.config.compliance.unwrap_or(0.0);
        let terms: Vec<(usize, f64, f64)> = out
            .iter()
            .enumerate()
            .flat_map(|(k, itf)| {
                let mut t = Vec::new();
                if itf.from_idx == i {
                    t.push((k, itf.area, itf.x0));
                }
                if itf.to_idx == i {
                    t.push((k, -itf.area, itf.x0));
                }
                t
            })
            .collect();
        if compliance == 0.0 && terms.is_empty() {
            continue;
        }
        let (rho0, flow_work) = initial_density(&node_fluid[i], n)?;
        let sealed = !terms.is_empty() && incident_branches[i].is_empty();
        laws[i] = Some(VolumeLaw {
            v0: n.volume,
            compliance,
            p_ref: n.pressure.unwrap_or(CONTACT_PRESSURE_FLOOR),
            terms,
            boundary_work: flow_work,
            sealed_mass: sealed.then_some(rho0 * n.volume),
        });
    }
    Ok((out, laws))
}

/// The reported state of every user interface at `state` (a tank reports
/// its own liquid surface).  `prev` is the accepted state and step size the
/// state was solved from (`None` at t = 0 and in a steady solve).
pub fn interface_report(
    ctx: &super::types::SolverContext,
    state: &StepState,
    prev: Option<(&StepState, f64)>,
) -> Vec<(InterfaceId, crate::schema::InterfaceSteadyResult)> {
    let volume_of = |node: usize| {
        ctx.volume_laws[node]
            .as_ref()
            .map(|law| law.volume_of_state(state, node))
    };
    ctx.interfaces
        .iter()
        .enumerate()
        .filter(|(_, itf)| itf.tank.is_none())
        .map(|(k, itf)| {
            let history = prev.map(|(p, dt)| InterfaceHistory {
                dt,
                x_prev: p.iface_x[k],
                v_prev: p.iface_v[k],
            });
            let eval = itf.evaluate(
                state.iface_x[k],
                state.node_p[itf.from_idx],
                state.node_p[itf.to_idx],
                history,
            );
            // A converged state rests on a stop only where x sits on it; the
            // t = 0 sample of a transient has no step to judge the inertia
            // by, and its static balance alone cannot put it there.
            let x = state.iface_x[k];
            let on_stop = (x - itf.x_min).abs() <= STOP_TOLERANCE * itf.stroke()
                || (x - itf.x_max).abs() <= STOP_TOLERANCE * itf.stroke();
            let bottomed_out = on_stop && eval.contact != StopContact::Free;
            let report = crate::schema::InterfaceSteadyResult {
                position: state.iface_x[k],
                velocity: state.iface_v[k],
                volume_from: volume_of(itf.from_idx),
                volume_to: volume_of(itf.to_idx),
                force: eval.pressure_force,
                stop_force: if bottomed_out {
                    eval.inertia - eval.net_force
                } else {
                    0.0
                },
                bottomed_out,
            };
            (itf.id.clone(), report)
        })
        .collect()
}
