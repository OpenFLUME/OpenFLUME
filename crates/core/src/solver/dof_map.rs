//! Degree-of-freedom layout for the Newton unknown vector.
//!
//! Columns are laid out as
//!
//! ```text
//!   [0 .. nInt)                 internal-node pressures P [Pa]
//!   [nInt .. nInt+nBranch)      branch mass flows ṁ [kg/s]
//!   [nInt+nBranch .. nE)        energy unknowns, packed
//!   [nE .. nY)                  mass fractions Y_1 … Y_{N−1} of each
//!                               internal realMixture node, packed
//!   [nY .. nX)                  separation, rain-out and gas-ingestion
//!                               flows ṁ_b, ṁ_r, ṁ_g [kg/s] of each tank
//!   [nX .. nS)                  surface vapor pressure P_s [Pa] of each
//!                               tank whose ullage is a realMixture
//!   [nS .. nVar)                interface displacements x [m], the
//!                               tanks' internal interfaces last
//! ```
//!
//! The energy block is *packed*: only the nodes that actually carry an energy
//! unknown get a column, assigned in internal-node order.  When every internal
//! node carries one (the uniform modes) the packing reproduces the historical
//! block layout exactly.  Column indices always come from here, never from
//! block arithmetic, so the scaling, clamping and publish loops stay correct as
//! the energy block changes shape.

use super::types::SolverContext;

/// Exchange-flow columns per tank: separation, rain-out, gas ingestion.
pub const TANK_FLOWS: usize = 3;

/// What a column holds.  Drives per-variable scaling, step clamps and
/// finite-difference step sizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DofKind {
    P,
    Mdot,
    T,
    H,
    /// An interface displacement \[m\]; its row is the interface force
    /// balance \[Pa\].
    Position,
    /// A mass fraction \[-\] of a mixture node; its row is the species mass
    /// balance \[kg/s\].
    MassFraction,
    /// A tank's separation or rain-out flow \[kg/s\]; its row is the
    /// complementarity condition of the flow, in kg/s.
    ExchangeFlow,
    /// The partial pressure of the gas at the liquid surface of a tank
    /// with a non-condensable gas in its ullage \[Pa\]; its row is the
    /// diffusion balance of the surface, a mass flux \[kg/(m²·s)\].
    SurfaceGasPressure,
}

/// Which energy unknown an internal node contributes to the coupled system.
/// `None` means the node's energy is advanced by the segregated outer Picard
/// loop instead, and it occupies no column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnergyKind {
    None,
    T,
    H,
}

#[derive(Debug, Clone)]
pub struct DofMap {
    pub n_var: usize,
    pub n_int: usize,
    pub n_branch: usize,
    /// Interface count: the last `n_iface` columns are their displacements.
    pub n_iface: usize,
    strokes: Vec<f64>,
    /// Internal nodes (node indices) carrying an energy column, in column
    /// order.
    pub energy_nodes: Vec<usize>,
    /// Per node index: pressure column (internal nodes only).
    pressure_col: Vec<Option<usize>>,
    /// Per node index: energy column.
    energy_col: Vec<Option<usize>>,
    energy_kind: Vec<EnergyKind>,
    col_kind: Vec<DofKind>,
    /// Per node index: first mass-fraction column and the number of them
    /// (one less than the mixture's present components,
    /// `SolverMixture::present`, for an internal mixture node).
    y_cols: Vec<Option<(usize, usize)>>,
    /// Mixture nodes carrying mass-fraction columns, in column order.
    pub mixture_nodes: Vec<usize>,
    /// First column of the tank flows (`TANK_FLOWS` per tank) and the tank
    /// count.
    tank_cols: (usize, usize),
    /// Per tank: its surface-pressure column (tanks with a non-condensable
    /// only).
    surface_cols: Vec<Option<usize>>,
}

impl DofMap {
    /// Build the layout for one solve attempt.  `energy_kind_of` decides, per
    /// internal node index, which energy unknown (if any) enters the coupled
    /// system.
    pub fn new(ctx: &SolverContext, energy_kind_of: impl Fn(usize) -> EnergyKind) -> Self {
        let dof = Self::with_layout(
            ctx.nodes.len(),
            &ctx.internal_nodes,
            ctx.n_branch,
            energy_kind_of,
        );
        let dof = if ctx.mixtures.is_empty() {
            dof
        } else {
            dof.with_mass_fractions(&ctx.internal_nodes, |i| {
                ctx.node_mixture[i].map(|m| ctx.mixtures[m].present.len() - 1)
            })
        };
        let dof = if ctx.tanks.is_empty() {
            dof
        } else {
            dof.with_tank_flows(ctx.tanks.len())
        };
        let dof = if ctx.tanks.iter().any(|t| t.gas.is_some()) {
            dof.with_surface_gas_pressures(ctx.tanks.iter().map(|t| t.gas.is_some()))
        } else {
            dof
        };
        dof.with_interfaces(ctx.interfaces.iter().map(|k| k.stroke()).collect())
    }

    /// Append the exchange-flow columns of `n` tanks (separation, rain-out
    /// and gas ingestion, `TANK_FLOWS` each).  Must follow the mass
    /// fractions and precede the interfaces.
    #[must_use]
    pub fn with_tank_flows(mut self, n: usize) -> Self {
        debug_assert_eq!(self.n_iface, 0, "tank flows precede the interfaces");
        self.tank_cols = (self.n_var, n);
        self.col_kind
            .extend(std::iter::repeat_n(DofKind::ExchangeFlow, TANK_FLOWS * n));
        self.n_var += TANK_FLOWS * n;
        self
    }

    /// Append a surface gas-pressure column for every tank whose entry of
    /// `has` is true, in tank order.  Must follow the tank flows and
    /// precede the interfaces.
    #[must_use]
    pub fn with_surface_gas_pressures(mut self, has: impl Iterator<Item = bool>) -> Self {
        debug_assert_eq!(
            self.n_iface, 0,
            "surface gas pressures precede the interfaces"
        );
        self.surface_cols = has
            .map(|h| {
                h.then(|| {
                    self.col_kind.push(DofKind::SurfaceGasPressure);
                    self.n_var += 1;
                    self.n_var - 1
                })
            })
            .collect();
        self
    }

    /// The surface gas-pressure column of tank `k`; `None` for a tank of one
    /// species.
    #[inline]
    pub fn surface_col(&self, k: usize) -> Option<usize> {
        self.surface_cols.get(k).copied().flatten()
    }

    /// Columns of tank `k`'s separation, rain-out and gas-ingestion flows.
    #[inline]
    pub fn tank_flow_cols(&self, k: usize) -> [usize; TANK_FLOWS] {
        debug_assert!(k < self.tank_cols.1, "tank without flow columns");
        let c = self.tank_cols.0 + TANK_FLOWS * k;
        [c, c + 1, c + 2]
    }

    /// Append the mass-fraction columns of the internal nodes (in
    /// pressure-column order) for which `count_of` gives a count, after the
    /// energy block.  Must precede [`with_interfaces`](Self::with_interfaces).
    #[must_use]
    pub fn with_mass_fractions(
        mut self,
        internal_nodes: &[usize],
        count_of: impl Fn(usize) -> Option<usize>,
    ) -> Self {
        debug_assert_eq!(self.n_iface, 0, "mass fractions precede the interfaces");
        for &i in internal_nodes {
            let Some(n) = count_of(i) else {
                continue;
            };
            self.y_cols[i] = Some((self.n_var, n));
            self.mixture_nodes.push(i);
            self.col_kind
                .extend(std::iter::repeat_n(DofKind::MassFraction, n));
            self.n_var += n;
        }
        self
    }

    /// The mass-fraction columns of a node: the first column and the count
    /// (`None` for a node without them).
    #[inline]
    pub fn y_cols(&self, node: usize) -> Option<(usize, usize)> {
        self.y_cols[node]
    }

    /// The mixture node owning a mass-fraction column, with the index of the
    /// column among the node's free fractions (`SolverMixture::present`
    /// maps it to its component).
    pub fn y_node_of(&self, col: usize) -> Option<(usize, usize)> {
        if self.col_kind.get(col) != Some(&DofKind::MassFraction) {
            return None;
        }
        self.mixture_nodes.iter().find_map(|&i| {
            let (c0, n) = self.y_cols[i]?;
            (col >= c0 && col < c0 + n).then(|| (i, col - c0))
        })
    }

    /// Append one interface-displacement column per entry of `strokes` (the
    /// stroke lengths \[m\], their column scales) after the energy block.
    #[must_use]
    pub fn with_interfaces(mut self, strokes: Vec<f64>) -> Self {
        let n = strokes.len();
        self.col_kind
            .extend(std::iter::repeat_n(DofKind::Position, n));
        self.n_iface = n;
        self.n_var += n;
        self.strokes = strokes;
        self
    }

    /// Stroke length \[m\] of the interface in column `col`.
    #[inline]
    pub fn stroke_of(&self, col: usize) -> f64 {
        self.strokes[col - (self.n_var - self.n_iface)]
    }

    /// The layout for `n_nodes` nodes of which `internal_nodes` (node
    /// indices, in pressure-column order) are internal, and `n_branch`
    /// branches.
    pub fn with_layout(
        n_nodes: usize,
        internal_nodes: &[usize],
        n_branch: usize,
        energy_kind_of: impl Fn(usize) -> EnergyKind,
    ) -> Self {
        let n_int = internal_nodes.len();
        let mut col_kind = Vec::with_capacity(n_int + n_branch + n_int);
        col_kind.extend(std::iter::repeat_n(DofKind::P, n_int));
        col_kind.extend(std::iter::repeat_n(DofKind::Mdot, n_branch));
        let mut energy_nodes = Vec::new();
        let mut energy_col = vec![None; n_nodes];
        let mut energy_kind = vec![EnergyKind::None; n_nodes];
        let mut pressure_col = vec![None; n_nodes];
        for (col, &i) in internal_nodes.iter().enumerate() {
            pressure_col[i] = Some(col);
            let kind = energy_kind_of(i);
            energy_kind[i] = kind;
            match kind {
                EnergyKind::None => continue,
                EnergyKind::T => col_kind.push(DofKind::T),
                EnergyKind::H => col_kind.push(DofKind::H),
            }
            energy_col[i] = Some(n_int + n_branch + energy_nodes.len());
            energy_nodes.push(i);
        }
        DofMap {
            n_var: n_int + n_branch + energy_nodes.len(),
            n_int,
            n_branch,
            n_iface: 0,
            strokes: Vec::new(),
            energy_nodes,
            pressure_col,
            energy_col,
            energy_kind,
            col_kind,
            y_cols: vec![None; n_nodes],
            mixture_nodes: Vec::new(),
            tank_cols: (0, 0),
            surface_cols: Vec::new(),
        }
    }

    /// Layout for the uniform modes: either every internal node carries the
    /// same energy unknown or none does.  `use_extended_system` (real-fluid
    /// transient) and `use_coupled_h` (coupled enthalpy system) give every
    /// node an `h` column; the modes are mutually exclusive.
    pub fn uniform(ctx: &SolverContext, use_extended_system: bool, use_coupled_h: bool) -> Self {
        let kind = if use_extended_system || use_coupled_h {
            EnergyKind::H
        } else {
            EnergyKind::None
        };
        Self::new(ctx, |_| kind)
    }

    /// True when at least one node carries an energy column.
    pub fn has_energy_block(&self) -> bool {
        !self.energy_nodes.is_empty()
    }

    /// Column of an internal node's pressure; `None` for boundary nodes.
    #[inline]
    pub fn pressure_col(&self, node: usize) -> Option<usize> {
        self.pressure_col[node]
    }

    /// Column of an INTERNAL node's pressure.  `with_layout` gives every
    /// internal node one, so loops over `ctx.internal_nodes` use this instead
    /// of unwrapping [`pressure_col`](Self::pressure_col).
    #[inline]
    pub fn internal_pressure_col(&self, node: usize) -> usize {
        self.pressure_col[node]
            .expect("internal node without a pressure column (set by with_layout)")
    }

    /// Column of the energy unknown of a node listed in `energy_nodes`
    /// (`with_layout` assigns one to each of them).
    #[inline]
    pub fn energy_col_of(&self, node: usize) -> usize {
        self.energy_col[node].expect("energy node without an energy column (set by with_layout)")
    }

    /// Column of interface `k`'s displacement.
    #[inline]
    pub fn position_col(&self, k: usize) -> usize {
        self.n_var - self.n_iface + k
    }

    #[inline]
    pub fn mdot_col(&self, branch: usize) -> usize {
        self.n_int + branch
    }

    /// Column of a node's energy unknown.
    #[inline]
    pub fn energy_col(&self, node: usize) -> Option<usize> {
        self.energy_col[node]
    }

    #[inline]
    pub fn energy_kind(&self, node: usize) -> EnergyKind {
        self.energy_kind[node]
    }

    #[inline]
    pub fn kind_of(&self, col: usize) -> DofKind {
        self.col_kind[col]
    }

    /// The node owning an energy column.
    pub fn energy_node_of(&self, col: usize) -> Option<usize> {
        col.checked_sub(self.n_int + self.n_branch)
            .and_then(|k| self.energy_nodes.get(k).copied())
    }

    /// Columns an internal node occupies: `[P]`, or `[P, energy]` when
    /// `with_energy` and the node carries an energy unknown, followed by its
    /// mass fractions when it has them.
    pub fn cols_for_node(&self, node: usize, with_energy: bool, out: &mut Vec<usize>) {
        let Some(p) = self.pressure_col[node] else {
            return;
        };
        out.push(p);
        if with_energy && let Some(e) = self.energy_col[node] {
            out.push(e);
        }
        if let Some((c0, n)) = self.y_cols[node] {
            out.extend(c0..c0 + n);
        }
    }
}
