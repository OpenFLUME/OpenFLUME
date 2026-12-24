//! The outer loop's coupling stage: publish the inner Newton's solution into
//! the node state, then update everything that is solved segregatedly or
//! lagged — node energies, species, the reacting-junction product gas, the
//! correlation h-map and the solid-wall subsystem.

use std::sync::Arc;

use indexmap::IndexMap;

use crate::components::SharedFluid;
use crate::fluids::{FluidModelExt, IdealGas, ThermallyPerfectGas};
use crate::js_compat::js_max;
use crate::solver::conductor_h::compute_conductor_h_map;
use crate::solver::interfaces::InterfaceHistory;
use crate::solver::kernel::KernelIo;
use crate::solver::thermal::{
    ThermalOptions, WallMismatch, WallResponse, convection_mismatch, solve_thermal_subsystem,
};
use crate::solver::types::{SolverContext, SolverResult, StepState};

use super::certification::{UNWEIGHTED, certifying_scaled_norm, mass_balance_mismatch};
use super::legacy_energy::update_legacy_node;
use super::node_properties::{refresh_node_properties, set_h, sync_extended_node};
use super::outer_loop::OuterLoop;
use super::real_fluid_energy::update_segregated_real_fluid_node;
use super::species::update_species_transport;
use super::thresholds::{NO_RESIDUAL, T_TO_H_SCALE, TIE_HEAT_GUARD};
use crate::solver::linalg::norm2;

/// The largest per-node change of the energy state this outer iteration, by
/// kind: |Δh| \[J/kg\] of enthalpy-state fluids and |ΔT| \[K\] of analytic fluids.
pub(super) struct FluidDeltas {
    pub(super) max_delta_h: f64,
    pub(super) max_delta_t: f64,
}

impl FluidDeltas {
    /// The single scalar judged against `fluid_tol`, including the solid-wall
    /// change.  ΔT is mapped onto the Δh scale by a cp-magnitude factor
    /// (`T_TO_H_SCALE`) in a real-fluid network, so one bar judges both.
    pub(super) fn combined(&self, is_real_fluid: bool, max_delta_solid_t: f64) -> f64 {
        let max_delta_fluid = if is_real_fluid {
            js_max(self.max_delta_h, self.max_delta_t * T_TO_H_SCALE)
        } else {
            self.max_delta_t
        };
        js_max(max_delta_fluid, max_delta_solid_t)
    }
}

/// An energy-state change of one node, in the unit of its kind.
enum EnergyDelta {
    /// |Δh| \[J/kg\] of an enthalpy-state fluid.
    Enthalpy(f64),
    /// |ΔT| \[K\] of an analytic fluid.
    Temperature(f64),
}

/// Outcome of the reacting-junction product-gas lag of one outer iteration.
pub(super) struct JunctionLag {
    /// Largest relative change any junction's lag update applied to its
    /// product fluid's (R, γ, μ, cp); gates certification
    /// (`JUNCTION_PARAM_SETTLE_REL`).
    pub(super) max_param_delta: f64,
    /// Names of the product fluids that were swapped.
    pub(super) swapped: Vec<String>,
}

impl OuterLoop<'_> {
    /// Publish the inner Newton's P, ṁ and node energies into `state`, and
    /// update the energy of every internal node:
    ///   - extended / coupled-h system: h was solved in the Newton — publish it;
    ///   - real fluid, segregated: nodal enthalpy balance with P, ṁ frozen;
    ///   - ideal gas / incompressible: nodal temperature balance with P, ṁ frozen.
    ///
    /// Then species transport and the pressures.
    pub(super) fn publish_newton_solution(
        &mut self,
        ctx: &SolverContext,
        state: &mut StepState,
    ) -> SolverResult<FluidDeltas> {
        let n_int = ctx.n_int;
        let old_t: Vec<f64> = state.node_t.clone();
        let mut deltas = FluidDeltas {
            max_delta_h: 0.0,
            max_delta_t: 0.0,
        };
        // The compositions first: a mixture node's properties are published
        // at its new (P, h, Y).
        crate::solver::mixture::publish_mass_fractions(ctx, state, &self.kernel.dof, &self.x);
        for i in 0..n_int {
            let node = ctx.internal_nodes[i];
            let p_curr = self.x[self.kernel.dof.internal_pressure_col(node)];
            match self.update_node_energy(ctx, state, node, p_curr, old_t[node])? {
                EnergyDelta::Enthalpy(d) => deltas.max_delta_h = js_max(deltas.max_delta_h, d),
                EnergyDelta::Temperature(d) => deltas.max_delta_t = js_max(deltas.max_delta_t, d),
            }
        }

        update_species_transport(ctx, state, &self.x, self.cfg.dt, self.cfg.prev_state);

        for i in 0..n_int {
            state.node_p[ctx.internal_nodes[i]] = self.x[i];
        }
        if !ctx.interfaces.is_empty() {
            self.publish_interfaces(ctx, state);
        }
        for k in 0..ctx.tanks.len() {
            state.tank_flows[k] = self.kernel.dof.tank_flow_cols(k).map(|c| self.x[c]);
            if let Some(c) = self.kernel.dof.surface_col(k) {
                state.tank_surface_gas_p[k] = self.x[c];
            }
        }
        Ok(deltas)
    }

    /// Publish the interface displacements and end-of-step velocities (zero
    /// on a stop).  Runs after the node pressures are published.
    fn publish_interfaces(&self, ctx: &SolverContext, state: &mut StepState) {
        let dof = &self.kernel.dof;
        let history = |k: usize| match (self.cfg.dt, self.cfg.prev_state) {
            (Some(dt), Some(prev)) => Some(InterfaceHistory {
                dt,
                x_prev: prev.iface_x[k],
                v_prev: prev.iface_v[k],
            }),
            _ => None,
        };
        for (k, itf) in ctx.interfaces.iter().enumerate() {
            let x = self.x[dof.position_col(k)];
            let eval = itf.evaluate(
                x,
                state.node_p[itf.from_idx],
                state.node_p[itf.to_idx],
                history(k),
            );
            state.iface_x[k] = x;
            state.iface_v[k] = itf.end_velocity(&eval);
        }
    }

    /// Energy update of one internal node at the inner Newton's pressure
    /// `p_curr`; `old_t` is the node's temperature at the start of the outer
    /// iteration.
    fn update_node_energy(
        &mut self,
        ctx: &SolverContext,
        state: &mut StepState,
        node: usize,
        p_curr: f64,
        old_t: f64,
    ) -> SolverResult<EnergyDelta> {
        let fluid = &ctx.node_fluid[node];
        if self.cfg.use_coupled_h || self.cfg.use_extended_system {
            // h was solved in the inner Newton — publish it directly.
            let h_curr = self.x[self.kernel.dof.energy_col_of(node)];
            if fluid.capabilities().enthalpy_state {
                Ok(EnergyDelta::Enthalpy(sync_extended_node(
                    ctx, state, node, p_curr, h_curr,
                )?))
            } else {
                set_h(state, node, h_curr);
                let ph = fluid.state_ph(p_curr, h_curr)?;
                let delta = (ph.t - old_t).abs();
                state.node_t[node] = ph.t;
                state.node_rho[node] = ph.rho;
                state.node_mu[node] = ph.mu;
                Ok(EnergyDelta::Temperature(delta))
            }
        } else if fluid.capabilities().enthalpy_state {
            Ok(EnergyDelta::Enthalpy(update_segregated_real_fluid_node(
                ctx,
                state,
                &self.x,
                &self.kernel.conductor_h_map,
                self.kernel.wall_response.as_ref(),
                node,
                p_curr,
                self.h_relax,
                self.cfg.dt,
                self.cfg.prev_state,
            )?))
        } else {
            Ok(EnergyDelta::Temperature(update_legacy_node(
                ctx,
                state,
                &self.x,
                &self.kernel.conductor_h_map,
                self.kernel.wall_response.as_ref(),
                node,
                p_curr,
                self.start_t[node],
                old_t,
                self.cfg.dt,
                self.cfg.prev_state,
                self.t_picard_damp.as_mut(),
            )?))
        }
    }

    /// Reacting-junction product-gas property lag (Picard).
    ///
    /// T0 itself is coupled inside the Newton residual (`kernel`); only the
    /// weakly-sensitive property closure (R, γ, μ, cp) of each junction's
    /// product continuum is refreshed here, from the model at the just-published
    /// (Pc, per-role ṁ).  The swap goes through the LIVE named-fluid map backing
    /// fluidAssignment, so the property refresh that follows and the next inner
    /// Newton read the updated gas.  The largest relative parameter change gates
    /// certification (settle criterion).
    pub(super) fn update_junction_product_gas(
        &self,
        ctx: &mut SolverContext,
        state: &StepState,
    ) -> SolverResult<JunctionLag> {
        let n_int = ctx.n_int;
        let mut max_param_delta = 0.0;
        let mut swapped: Vec<String> = Vec::new();
        if !ctx.junctions.is_empty() && ctx.has_named_fluids {
            let mut swaps: Vec<(String, SharedFluid)> = Vec::new();
            for jn in &ctx.junctions {
                let Some(current) = named_model(ctx, &jn.product_fluid_name) else {
                    continue;
                };
                let rel = |next: f64, prev: f64| (next - prev).abs() / js_max(prev.abs(), 1e-12);
                if let Some(fuel) = jn.fuel_source() {
                    let Some(tpg) = current.as_any().downcast_ref::<ThermallyPerfectGas>() else {
                        continue; // validated upstream
                    };
                    let Some(far) = ctx.burner_fuel_air_ratio(jn, fuel, |jb| self.x[n_int + jb])
                    else {
                        continue;
                    };
                    // Relative to the ratio, floored at 1e-4 (a lean
                    // burner's FAR is O(1e-2)) so a cold start from air
                    // does not divide by zero.
                    let prev = tpg.fuel_air_ratio();
                    let delta = (far - prev).abs() / js_max(prev, 1e-4);
                    max_param_delta = js_max(max_param_delta, delta);
                    if delta > 0.0 {
                        swaps.push((
                            jn.product_fluid_name.clone(),
                            Arc::new(ThermallyPerfectGas::combustion_products(tpg.fuel(), far)),
                        ));
                    }
                    continue;
                }
                let Some((model, _)) = jn.thermochemistry() else {
                    continue;
                };
                let mut by_role = IndexMap::new();
                for (role, idxs) in &jn.role_branches {
                    let mut sum = 0.0;
                    for &jb in idxs {
                        sum += self.x[n_int + jb].abs();
                    }
                    by_role.insert(role.clone(), sum);
                }
                let pc = state.node_p[jn.node_idx];
                let gas = model.evaluate(pc, &by_role)?.gas;
                let Some(ig) = current.as_any().downcast_ref::<IdealGas>() else {
                    continue; // validated upstream
                };
                let delta = js_max(
                    js_max(rel(gas.r, ig.r), rel(gas.gamma, ig.gamma)),
                    js_max(rel(gas.mu, ig.mu), rel(gas.cp, ig.cp(pc, gas.t0)?)),
                );
                max_param_delta = js_max(max_param_delta, delta);
                if delta > 0.0 {
                    swaps.push((
                        jn.product_fluid_name.clone(),
                        Arc::new(IdealGas::new(gas.r, gas.gamma, gas.mu, gas.cp)),
                    ));
                }
            }
            for (name, next) in swaps {
                ctx.fluid_assignment.set_named(&name, next);
                swapped.push(name);
            }
            if !swapped.is_empty() {
                ctx.refresh_fluid_tables();
            }
        }
        Ok(JunctionLag {
            max_param_delta,
            swapped,
        })
    }

    /// Refresh everything derived from the just-published state: node
    /// properties, the correlation-based h-map, and the solid-wall
    /// subsystem, then rebuild the wall response from the solved walls and
    /// record the relative mismatch of the old one (`wall_mismatch`).
    /// Returns the largest solid-node |ΔT| \[K\].
    pub(super) fn refresh_coupled_models(
        &mut self,
        ctx: &SolverContext,
        state: &mut StepState,
        lag: &JunctionLag,
    ) -> SolverResult<f64> {
        let n_int = ctx.n_int;
        refresh_node_properties(ctx, state)?;
        // A product-fluid swap re-interprets h = cp·T.  refresh_node_properties
        // above re-derived state.node_h from the (continuous) temperature under
        // the NEW cp; the inner Newton's persistent unknown vector must follow,
        // or the next outer warm-starts from enthalpies that decode to
        // (cp_old/cp_new)-scaled temperatures and can strand the Newton.
        if !lag.swapped.is_empty() && self.cfg.use_coupled_h {
            for &node in &self.kernel.dof.energy_nodes {
                let named = ctx.nodes[node].config.fluid.as_deref();
                if named.is_some_and(|n| lag.swapped.iter().any(|s| s == n)) {
                    self.x[self.kernel.dof.energy_col_of(node)] = state.h_or_nan(node);
                }
            }
        }
        state.mdots[..ctx.n_branch].copy_from_slice(&self.x[n_int..n_int + ctx.n_branch]);
        self.kernel.invalidate_stag_t_cache();

        // Recompute correlation-based h after the state update, then solve the
        // thermal subsystem.
        self.kernel.conductor_h_map = compute_conductor_h_map(
            ctx,
            state,
            Some(&self.kernel.conductor_h_map),
            self.cfg.t,
            self.cfg.lagged_fluid_state,
        )?;
        let mut max_delta_solid_t = 0.0;
        if ctx.n_solid > 0 {
            let res = solve_thermal_subsystem(
                ctx,
                state,
                ThermalOptions {
                    dt: self.cfg.dt,
                    prev_state: self.cfg.prev_state,
                    t: self.cfg.t,
                },
                self.cfg.tol,
                Some(&self.kernel.conductor_h_map),
            )?;
            // Steady: the fluid energy update of this outer read the solid
            // temperatures from before this wall solve, so the state has
            // settled only when the wall solve itself moved the solids by
            // less than the bar.  The last Newton step alone is below
            // tol·100 whenever the wall solve converges, and would certify
            // a fluid state that never received the new wall heat (a solid
            // heat input into fluid that starts at the solid's temperature).
            max_delta_solid_t = if self.cfg.dt.is_none() {
                js_max(res.max_delta_t, res.max_change_t)
            } else {
                res.max_delta_t
            };
        }
        // The heat the fluid balances of this outer received against the
        // conductor heat at the just-solved walls.
        self.wall_mismatch = self
            .kernel
            .wall_response
            .as_ref()
            .map_or_else(WallMismatch::default, |w| {
                convection_mismatch(ctx, state, w, &self.kernel.conductor_h_map, TIE_HEAT_GUARD)
            });
        if ctx.n_solid > 0 {
            let options = ThermalOptions {
                dt: self.cfg.dt,
                prev_state: self.cfg.prev_state,
                t: self.cfg.t,
            };
            self.kernel.wall_response =
                WallResponse::build(ctx, state, options, Some(&self.kernel.conductor_h_map))?;
        }
        Ok(max_delta_solid_t)
    }

    /// certify_after_coupling (opt-in): re-measure the scaled residual at the
    /// POST-wall-solve / POST-h-map state.  X still holds the inner Newton's
    /// best point; state.solid_t and kernel.conductor_h_map now reflect this
    /// outer's coupling, so compute_residual(X) measures the residual at the
    /// actual candidate-certified state.  This replaces the pre-coupling
    /// metric for certification, best-outer tracking, and hopeless-step
    /// detection (the pre-coupling value converges against the previous
    /// outer's coupling and would falsely certify — the certification-lag
    /// finding).
    pub(super) fn recertify_after_coupling(
        &mut self,
        ctx: &SolverContext,
        state: &StepState,
        outer: usize,
    ) {
        let io = KernelIo {
            ctx,
            state,
            prev_state: self.cfg.prev_state,
        };
        let mut rc = Vec::new();
        match self.kernel.compute_residual(&io, &self.x, &mut rc) {
            Ok(()) => {
                self.totals.return_residual = norm2(&rc);
                self.totals.last_inner_best_res_scaled =
                    certifying_scaled_norm(&self.kernel.dof, &rc, UNWEIGHTED);
                self.totals.mass_mismatch = mass_balance_mismatch(
                    &self.kernel.node_mass_balances(&io, &self.x, &rc),
                    self.weights.guard_flow(),
                );
            }
            Err(_) => {
                self.totals.last_inner_best_res_scaled = NO_RESIDUAL;
                self.totals.mass_mismatch = NO_RESIDUAL;
                self.totals.return_residual = NO_RESIDUAL;
            }
        }
        self.track_progress(outer);
    }
}

/// The live named fluid model (a reacting junction's product gas).
fn named_model(ctx: &SolverContext, name: &str) -> Option<crate::components::SharedFluid> {
    ctx.fluid_assignment.named(name).cloned()
}
