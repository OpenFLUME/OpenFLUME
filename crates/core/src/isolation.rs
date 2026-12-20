//! Nodes that shut valves cut off from every pressure boundary.
//!
//! A shut valve's momentum row is ṁ = 0, so it carries no pressure
//! information. A node whose every path to a boundary node crosses a shut
//! valve then has a mass balance of zero flows: in a transient its storage
//! term d(ρV)/dt fixes its pressure, in a steady solve nothing does. This
//! module finds those nodes from the network graph, shared by validation
//! (on the persisted model) and the steady solver (on the built context).

/// How a branch connects its endpoints' pressures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    /// The momentum row relates the endpoint pressures and the flow.
    Open,
    /// The row imposes the flow whatever the pressures (`flowSource`).
    Imposed,
    /// A shut valve: the row is ṁ = 0.
    Shut,
}

/// Nodes cut off by shut links: they reach a node of `roots` when shut
/// links count as connections, and do not when only open links do.  A node
/// unreachable either way (no branch, or only imposed-flow links) is not
/// reported: shutting a valve did not isolate it.  Ascending order.
///
/// `links` are `(from, to, link)` over node indices `0..n`.
#[must_use]
pub fn cut_off_by_shut_links(
    n: usize,
    roots: &[usize],
    links: &[(usize, usize, Link)],
) -> Vec<usize> {
    let with_shut = reachable(n, roots, links, |l| l != Link::Imposed);
    let open_only = reachable(n, roots, links, |l| l == Link::Open);
    (0..n).filter(|&i| with_shut[i] && !open_only[i]).collect()
}

/// Nodes reachable from `roots` over the links `passes` admits.
fn reachable(
    n: usize,
    roots: &[usize],
    links: &[(usize, usize, Link)],
    passes: impl Fn(Link) -> bool,
) -> Vec<bool> {
    let mut adjacent: Vec<Vec<usize>> = vec![Vec::new(); n];
    for &(a, b, link) in links {
        if passes(link) && a < n && b < n {
            adjacent[a].push(b);
            adjacent[b].push(a);
        }
    }
    let mut seen = vec![false; n];
    let mut stack: Vec<usize> = Vec::new();
    for &r in roots {
        if r < n && !seen[r] {
            seen[r] = true;
            stack.push(r);
        }
    }
    while let Some(i) = stack.pop() {
        for &k in &adjacent[i] {
            if !seen[k] {
                seen[k] = true;
                stack.push(k);
            }
        }
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_between_two_shut_valves_is_cut_off() {
        // 0 boundary –shut– 1 –open– 2 –shut– 3 boundary.
        let links = [(0, 1, Link::Shut), (1, 2, Link::Open), (2, 3, Link::Shut)];
        assert_eq!(cut_off_by_shut_links(4, &[0, 3], &links), [1, 2]);
    }

    #[test]
    fn a_shut_valve_with_an_open_bypass_cuts_nothing_off() {
        let links = [(0, 1, Link::Shut), (0, 1, Link::Open), (1, 2, Link::Open)];
        assert!(cut_off_by_shut_links(3, &[0], &links).is_empty());
    }

    #[test]
    fn a_flow_source_does_not_carry_pressure_and_a_lone_node_is_not_reported() {
        // 1 hangs off a shut valve and a flow source; 3 has no branch.
        let links = [
            (0, 1, Link::Shut),
            (1, 2, Link::Imposed),
            (2, 0, Link::Open),
        ];
        assert_eq!(cut_off_by_shut_links(4, &[0], &links), [1]);
    }
}
