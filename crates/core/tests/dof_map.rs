//! Port of `dofMap.test.ts`: column layout of the Newton unknown vector.
//!
//! The layout-compatibility tests matter most — the map replaced hand-written
//! block arithmetic, so for the uniform modes it must reproduce the historical
//! `nInt + nBranch + i` indexing exactly.  Node indices stand in for ids:
//! nodes 0, 1, 2 ("a", "b", "c") are internal, node 3 is a boundary.

use openflume_core::solver::dof_map::{DofKind, DofMap, EnergyKind};

const NODES: [usize; 3] = [0, 1, 2];
const BOUNDARY: usize = 3;

fn uniform(n_branch: usize, kind: EnergyKind) -> DofMap {
    DofMap::with_layout(4, &NODES, n_branch, |_| kind)
}

fn cols(dof: &DofMap, node: usize, with_energy: bool) -> Vec<usize> {
    let mut v = Vec::new();
    dof.cols_for_node(node, with_energy, &mut v);
    v
}

#[test]
fn lays_out_p_mdot_with_no_energy_block_when_neither_mode_is_active() {
    let dof = uniform(4, EnergyKind::None);
    assert_eq!(dof.n_var, 3 + 4);
    assert!(!dof.has_energy_block());
    for (i, &id) in NODES.iter().enumerate() {
        assert_eq!(dof.pressure_col(id), Some(i));
    }
    for j in 0..4 {
        assert_eq!(dof.mdot_col(j), 3 + j);
    }
    for &id in &NODES {
        assert_eq!(dof.energy_col(id), None);
        assert_eq!(dof.energy_kind(id), EnergyKind::None);
        assert_eq!(cols(&dof, id, true), vec![dof.pressure_col(id).unwrap()]);
    }
}

#[test]
fn packs_the_energy_block_at_nint_nbranch_i_for_extended_and_coupled_h() {
    // useExtendedSystem and useCoupledH both give every node an h column.
    for kind in [EnergyKind::H, EnergyKind::H] {
        let dof = uniform(4, kind);
        assert_eq!(dof.n_var, 3 + 4 + 3);
        for (i, &id) in NODES.iter().enumerate() {
            assert_eq!(dof.energy_col(id), Some(3 + 4 + i));
            assert_eq!(dof.energy_kind(id), EnergyKind::H);
            assert_eq!(dof.kind_of(dof.energy_col(id).unwrap()), DofKind::H);
            assert_eq!(cols(&dof, id, true), vec![i, 3 + 4 + i]);
            assert_eq!(cols(&dof, id, false), vec![i]);
        }
    }
}

#[test]
fn tags_every_column_with_the_quantity_it_holds() {
    let dof = uniform(2, EnergyKind::H);
    let kinds: Vec<DofKind> = (0..dof.n_var).map(|k| dof.kind_of(k)).collect();
    use DofKind::*;
    assert_eq!(kinds, vec![P, P, P, Mdot, Mdot, H, H, H]);
}

#[test]
fn returns_no_columns_for_a_boundary_node() {
    let dof = uniform(1, EnergyKind::H);
    assert_eq!(dof.pressure_col(BOUNDARY), None);
    assert_eq!(dof.energy_col(BOUNDARY), None);
    assert_eq!(cols(&dof, BOUNDARY, true), Vec::<usize>::new());
}

fn mixed(id: usize) -> EnergyKind {
    // The mixed-EOS case: coupled T unknowns beside a segregated node.
    match id {
        0 | 2 => EnergyKind::T,
        _ => EnergyKind::None,
    }
}

#[test]
fn packs_only_participating_nodes_skipping_the_segregated_ones() {
    let dof = DofMap::with_layout(4, &NODES, 2, mixed);
    assert_eq!(dof.n_var, 3 + 2 + 2);
    assert_eq!(dof.energy_nodes, vec![0, 2]);
    assert_eq!(dof.energy_col(0), Some(5));
    assert_eq!(dof.energy_col(1), None);
    assert_eq!(dof.energy_col(2), Some(6));
    // The skipped node keeps its pressure column and contributes no gap.
    assert_eq!(dof.pressure_col(1), Some(1));
    assert_eq!(cols(&dof, 1, true), vec![1]);
}

#[test]
fn keeps_kind_of_and_energy_node_of_consistent_across_a_packed_block() {
    let dof = DofMap::with_layout(4, &NODES, 2, mixed);
    assert_eq!(dof.kind_of(5), DofKind::T);
    assert_eq!(dof.kind_of(6), DofKind::T);
    assert_eq!(dof.energy_node_of(5), Some(0));
    assert_eq!(dof.energy_node_of(6), Some(2));
    for &id in &dof.energy_nodes {
        assert_eq!(dof.energy_node_of(dof.energy_col(id).unwrap()), Some(id));
    }
    assert_eq!(dof.energy_node_of(0), None);
}

#[test]
fn supports_t_and_h_unknowns_coexisting_in_one_vector() {
    let dof = DofMap::with_layout(4, &NODES, 1, |id| match id {
        0 => EnergyKind::T,
        1 => EnergyKind::None,
        _ => EnergyKind::H,
    });
    assert_eq!(dof.n_var, 3 + 1 + 2);
    assert_eq!(dof.kind_of(dof.energy_col(0).unwrap()), DofKind::T);
    assert_eq!(dof.kind_of(dof.energy_col(2).unwrap()), DofKind::H);
}
