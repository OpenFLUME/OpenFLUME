//! Port of src/core/__tests__/graph.test.ts — adjacency, traversal and
//! station-axis primitives.
//!
//! These back both the physical-geometry derivation and the Runs view's
//! flow-path profiles, so the cases that matter are the shapes real models
//! take: unbranched chains, junctions, closed loops, and paths whose
//! components carry no length at all.
//!
//! The TS case "ignores malformed links rather than throwing" (links that are
//! not `{from: string, to: string}`) has no Rust counterpart: the type system
//! rules those links out.

use openflume_core::graph::{
    GraphLink, Hop, StationAxisKind, build_adjacency, connected_component, cumulative_stations,
    degree_of, hop_between, hops_from, order_simple_path, simple_path_endpoints,
};

fn links(v: &[(&str, &str, &str)]) -> Vec<GraphLink> {
    v.iter()
        .map(|(id, f, t)| GraphLink::new(*id, *f, *t))
        .collect()
}

fn hop(edge: &str, other: &str, reversed: bool) -> Hop {
    Hop {
        edge_id: edge.to_string(),
        other: other.to_string(),
        reversed,
    }
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// a - b - c - d
fn chain() -> Vec<GraphLink> {
    links(&[("b1", "a", "b"), ("b2", "b", "c"), ("b3", "c", "d")])
}

/// in → j, then j splits to out1 / out2
fn tee() -> Vec<GraphLink> {
    links(&[("b1", "in", "j"), ("b2", "j", "out1"), ("b3", "j", "out2")])
}

/// a - b - c - a
fn loop3() -> Vec<GraphLink> {
    links(&[("b1", "a", "b"), ("b2", "b", "c"), ("b3", "c", "a")])
}

mod build_adjacency_ {
    use super::*;

    #[test]
    fn records_both_directions_with_the_traversal_sense() {
        let adj = build_adjacency(&chain());
        assert_eq!(hops_from(&adj, "a"), [hop("b1", "b", false)]);
        // Arriving at "b" from "a" runs with the link; leaving toward "a" is
        // against it.
        assert_eq!(
            hops_from(&adj, "b"),
            [hop("b1", "a", true), hop("b2", "c", false)]
        );
    }

    #[test]
    fn drops_self_loops_so_degree_counting_stays_honest() {
        let adj = build_adjacency(&links(&[("b1", "a", "a"), ("b2", "a", "b")]));
        assert_eq!(degree_of(&adj, "a"), 1);
        let others: Vec<&str> = hops_from(&adj, "a")
            .iter()
            .map(|h| h.other.as_str())
            .collect();
        assert_eq!(others, ["b"]);
    }

    #[test]
    fn counts_parallel_links_separately() {
        let adj = build_adjacency(&links(&[("b1", "a", "b"), ("b2", "a", "b")]));
        assert_eq!(degree_of(&adj, "a"), 2);
        assert_eq!(degree_of(&adj, "b"), 2);
    }

    #[test]
    fn a_node_with_no_links_has_no_hops_and_zero_degree() {
        let adj = build_adjacency(&chain());
        assert!(hops_from(&adj, "orphan").is_empty());
        assert_eq!(degree_of(&adj, "orphan"), 0);
    }
}

mod connected_component_ {
    use super::*;

    #[test]
    fn returns_the_whole_chain_in_breadth_first_order_from_the_start() {
        let adj = build_adjacency(&chain());
        assert_eq!(
            connected_component(&adj, "a"),
            Some(strs(&["a", "b", "c", "d"]))
        );
        assert_eq!(
            connected_component(&adj, "c"),
            Some(strs(&["c", "b", "d", "a"]))
        );
    }

    #[test]
    fn separates_two_uncoupled_chains_the_counterflow_exchanger_shape() {
        let adj = build_adjacency(&links(&[("h1", "hIn", "hOut"), ("c1", "cIn", "cOut")]));
        assert_eq!(
            connected_component(&adj, "hIn"),
            Some(strs(&["hIn", "hOut"]))
        );
        assert_eq!(
            connected_component(&adj, "cIn"),
            Some(strs(&["cIn", "cOut"]))
        );
    }

    #[test]
    fn terminates_on_a_loop() {
        let adj = build_adjacency(&loop3());
        let mut c = connected_component(&adj, "a").unwrap();
        c.sort();
        assert_eq!(c, strs(&["a", "b", "c"]));
    }

    #[test]
    fn is_none_for_a_node_with_no_links() {
        assert_eq!(
            connected_component(&build_adjacency(&chain()), "orphan"),
            None
        );
    }
}

mod simple_path_endpoints_ {
    use super::*;

    #[test]
    fn finds_the_two_ends_of_an_unbranched_chain() {
        let adj = build_adjacency(&chain());
        assert_eq!(
            simple_path_endpoints(&adj, &strs(&["a", "b", "c", "d"])),
            Some(("a".to_string(), "d".to_string()))
        );
    }

    #[test]
    fn rejects_a_junction() {
        let adj = build_adjacency(&tee());
        assert_eq!(
            simple_path_endpoints(&adj, &strs(&["in", "j", "out1", "out2"])),
            None
        );
    }

    #[test]
    fn rejects_a_closed_loop_which_has_no_ends() {
        let adj = build_adjacency(&loop3());
        assert_eq!(simple_path_endpoints(&adj, &strs(&["a", "b", "c"])), None);
    }

    #[test]
    fn rejects_an_isolated_node_and_a_single_node() {
        let adj = build_adjacency(&chain());
        assert_eq!(simple_path_endpoints(&adj, &strs(&["a", "orphan"])), None);
        assert_eq!(simple_path_endpoints(&adj, &strs(&["a"])), None);
    }
}

mod order_simple_path_ {
    use super::*;

    #[test]
    fn walks_a_chain_from_either_end() {
        let adj = build_adjacency(&chain());
        assert_eq!(
            order_simple_path(&adj, "a", "d"),
            Some(strs(&["a", "b", "c", "d"]))
        );
        assert_eq!(
            order_simple_path(&adj, "d", "a"),
            Some(strs(&["d", "c", "b", "a"]))
        );
    }

    #[test]
    fn gives_up_rather_than_spinning_when_the_target_is_unreachable() {
        let adj = build_adjacency(&loop3());
        assert_eq!(order_simple_path(&adj, "a", "elsewhere"), None);
    }

    #[test]
    fn returns_the_single_node_when_origin_and_target_coincide() {
        assert_eq!(
            order_simple_path(&build_adjacency(&chain()), "b", "b"),
            Some(strs(&["b"]))
        );
    }

    #[test]
    fn dead_ends_return_none() {
        // origin is an isolated id: no hops at all
        assert_eq!(
            order_simple_path(&build_adjacency(&chain()), "orphan", "a"),
            None
        );
    }
}

mod hop_between_ {
    use super::*;

    #[test]
    fn names_the_link_joining_two_nodes_in_either_direction() {
        let adj = build_adjacency(&chain());
        assert_eq!(
            hop_between(&adj, "b", "c").map(|h| h.edge_id.as_str()),
            Some("b2")
        );
        assert_eq!(
            hop_between(&adj, "c", "b").map(|h| h.edge_id.as_str()),
            Some("b2")
        );
        assert_eq!(hop_between(&adj, "a", "d"), None);
    }
}

mod cumulative_stations_ {
    use super::*;

    #[test]
    fn accumulates_real_distance_when_every_hop_has_a_length() {
        let axis = cumulative_stations(&[Some(2.0), Some(3.0), Some(5.0)]);
        assert_eq!(axis.kind, StationAxisKind::Length);
        assert_eq!(axis.stations, [0.0, 2.0, 5.0, 10.0]);
        assert_eq!(axis.total, 10.0);
    }

    #[test]
    fn degrades_the_whole_axis_to_ordinal_when_one_hop_has_no_length() {
        // A pipe run interrupted by a valve: mixing metres with a gap would put
        // stations at coordinates that mean nothing.
        let axis = cumulative_stations(&[Some(2.0), None, Some(5.0)]);
        assert_eq!(axis.kind, StationAxisKind::Ordinal);
        assert_eq!(axis.stations, [0.0, 1.0, 2.0, 3.0]);
        assert_eq!(axis.total, 3.0);
    }

    #[test]
    fn is_ordinal_when_no_hop_has_a_length_at_all() {
        let axis = cumulative_stations(&[None, None]);
        assert_eq!(axis.kind, StationAxisKind::Ordinal);
        assert_eq!(axis.stations, [0.0, 1.0, 2.0]);
    }

    #[test]
    fn is_ordinal_when_the_known_distance_is_zero() {
        let axis = cumulative_stations(&[Some(0.0), Some(0.0)]);
        assert_eq!(axis.kind, StationAxisKind::Ordinal);
        assert_eq!(axis.stations, [0.0, 1.0, 2.0]);
    }

    #[test]
    fn rejects_negative_and_non_finite_lengths() {
        assert_eq!(
            cumulative_stations(&[Some(1.0), Some(-1.0)]).kind,
            StationAxisKind::Ordinal
        );
        assert_eq!(
            cumulative_stations(&[Some(1.0), Some(f64::NAN)]).kind,
            StationAxisKind::Ordinal
        );
        assert_eq!(
            cumulative_stations(&[Some(1.0), Some(f64::INFINITY)]).kind,
            StationAxisKind::Ordinal
        );
    }

    #[test]
    fn yields_a_single_station_for_an_empty_path() {
        let axis = cumulative_stations(&[]);
        assert_eq!(axis.stations, [0.0]);
        assert_eq!(axis.total, 0.0);
    }
}
