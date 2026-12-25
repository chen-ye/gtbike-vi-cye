//! Vector road-graph overlay export with chain and cycle merging for `/api/map/roads`.

use std::collections::HashSet;

use super::graph::RoadGraph;
use super::types::{
    edge_key, undirected_edge_key, RoadClass, RoadOverlayByClass, RoadOverlayLines,
};

impl RoadGraph {
    /// Export deduplicated undirected road edges grouped by class with curved shape expansion
    /// and degree-2 same-class chain merging into continuous integer world-meter polylines.
    pub fn export_road_lines(&self) -> RoadOverlayLines {
        let mut out = RoadOverlayLines::empty(self.has_meta());
        let node_count = self.nodes.len();
        if node_count == 0 {
            return out;
        }

        // Deduplicate undirected edges (u < v).
        let mut seen: HashSet<u64> = HashSet::with_capacity(self.edges.len() / 2);
        let mut edges_list: Vec<(u32, u32, RoadClass)> = Vec::new();
        for u_idx in 0..node_count {
            let u = u_idx as u32;
            let e_start = self.edge_offsets[u_idx] as usize;
            let e_end = self.edge_offsets[u_idx + 1] as usize;
            for &edge in &self.edges[e_start..e_end] {
                let v = edge.to;
                if u == v {
                    continue;
                }
                let (lo, hi) = if u < v { (u, v) } else { (v, u) };
                if seen.insert(undirected_edge_key(lo, hi)) {
                    let class = self.edge_class_typed(lo, hi);
                    edges_list.push((lo, hi, class));
                }
            }
        }
        drop(seen);

        let mut adj: Vec<Vec<(usize, u32)>> = vec![Vec::new(); node_count];
        for (edge_idx, &(u, v, _)) in edges_list.iter().enumerate() {
            adj[u as usize].push((edge_idx, v));
            adj[v as usize].push((edge_idx, u));
        }

        let is_mergeable = |node: usize| -> bool {
            let inc = &adj[node];
            inc.len() == 2 && edges_list[inc[0].0].2 == edges_list[inc[1].0].2
        };

        let mut used = vec![false; edges_list.len()];

        // Pass 1: open chains starting at non-mergeable nodes (intersections, endpoints, class boundaries).
        for start in 0..node_count {
            if is_mergeable(start) {
                continue;
            }
            for &(first_edge, first_next) in &adj[start] {
                if used[first_edge] {
                    continue;
                }
                let class = edges_list[first_edge].2;
                let poly = self.trace_overlay_chain(
                    start as u32,
                    first_edge,
                    first_next,
                    class,
                    &edges_list,
                    &adj,
                    &mut used,
                );
                push_overlay_polyline(&mut out.lines, class, poly);
            }
        }

        // Pass 2: isolated pure degree-2 same-class cycles.
        for start_edge in 0..edges_list.len() {
            if used[start_edge] {
                continue;
            }
            let (u, v, class) = edges_list[start_edge];
            let poly =
                self.trace_overlay_chain(u, start_edge, v, class, &edges_list, &adj, &mut used);
            push_overlay_polyline(&mut out.lines, class, poly);
        }

        out
    }

    #[allow(clippy::too_many_arguments)]
    fn trace_overlay_chain(
        &self,
        start: u32,
        mut edge_idx: usize,
        mut next: u32,
        class: RoadClass,
        edges_list: &[(u32, u32, RoadClass)],
        adj: &[Vec<(usize, u32)>],
        used: &mut [bool],
    ) -> Vec<i32> {
        let mut poly = Vec::new();
        let sn = self.nodes[start as usize];
        push_overlay_point(&mut poly, sn.x, sn.y);
        let mut cur = start;

        loop {
            used[edge_idx] = true;
            if let Some(via) = self.shapes.get(&edge_key(cur, next)) {
                for &[x, y, _] in via {
                    push_overlay_point(&mut poly, x, y);
                }
            } else if let Some(via) = self.shapes.get(&edge_key(next, cur)) {
                for &[x, y, _] in via.iter().rev() {
                    push_overlay_point(&mut poly, x, y);
                }
            }
            let nn = self.nodes[next as usize];
            push_overlay_point(&mut poly, nn.x, nn.y);
            cur = next;

            let inc = &adj[cur as usize];
            if inc.len() == 2 {
                let candidate = if inc[0].0 == edge_idx { inc[1] } else { inc[0] };
                if !used[candidate.0] && edges_list[candidate.0].2 == class {
                    edge_idx = candidate.0;
                    next = candidate.1;
                    continue;
                }
            }
            break;
        }

        poly
    }
}

#[inline]
fn push_overlay_point(poly: &mut Vec<i32>, x: f32, y: f32) {
    if !x.is_finite() || !y.is_finite() {
        return;
    }
    let ix = x.round() as i32;
    let iy = y.round() as i32;
    if poly.len() >= 2 && poly[poly.len() - 2] == ix && poly[poly.len() - 1] == iy {
        return;
    }
    poly.push(ix);
    poly.push(iy);
}

fn push_overlay_polyline(lines: &mut RoadOverlayByClass, class: RoadClass, poly: Vec<i32>) {
    if poly.len() < 4 {
        return;
    }
    match class {
        RoadClass::Highway => lines.highway.push(poly),
        RoadClass::Dirt => lines.dirt.push(poly),
        RoadClass::Tunnel => lines.tunnel.push(poly),
        RoadClass::Rail => lines.rail.push(poly),
        RoadClass::Paved | RoadClass::Water => lines.paved.push(poly),
    }
}

#[cfg(test)]
mod tests {
    use super::super::types::{ROAD_CLASS_DIRT, ROAD_CLASS_HIGHWAY, ROAD_CLASS_PAVED};
    use super::*;

    #[test]
    fn export_road_lines_dedups_merges_chains_expands_shapes_and_cycles() {
        let nodes = vec![
            (0.4, 0.2, 0.0, vec![1 << 1]),
            (100.0, 0.0, 0.0, vec![0 << 1, 2 << 1]),
            (200.0, 0.0, 0.0, vec![1 << 1, 3 << 1]),
            (300.0, 0.0, 0.0, vec![2 << 1]),
            (0.0, 100.0, 0.0, vec![5 << 1, 6 << 1]),
            (50.0, 150.0, 0.0, vec![4 << 1, 6 << 1]),
            (100.0, 100.0, 0.0, vec![4 << 1, 5 << 1]),
        ];
        let shapes = vec![(1, 0, vec![[66.2, 12.6, 0.0], [33.1, 8.4, 0.0]])];
        let classes = vec![
            ROAD_CLASS_HIGHWAY,
            ROAD_CLASS_HIGHWAY,
            ROAD_CLASS_HIGHWAY,
            ROAD_CLASS_DIRT,
            ROAD_CLASS_PAVED,
            ROAD_CLASS_PAVED,
            ROAD_CLASS_PAVED,
        ];
        let g = RoadGraph::from_raw_nodes(nodes, shapes)
            .unwrap()
            .with_node_classes(classes);

        let out = g.export_road_lines();
        assert!(out.has_meta);
        assert_eq!(out.classes, vec!["paved", "highway", "dirt", "tunnel", "rail"]);
        assert_eq!(out.lines.highway.len(), 1, "highway chain must merge: {:?}", out.lines.highway);
        let h = &out.lines.highway[0];
        let fwd = vec![0, 0, 33, 8, 66, 13, 100, 0, 200, 0];
        let rev = vec![200, 0, 100, 0, 66, 13, 33, 8, 0, 0];
        assert!(h == &fwd || h == &rev, "unexpected highway polyline: {h:?}");

        assert_eq!(out.lines.dirt.len(), 1);
        assert_eq!(out.lines.dirt[0], vec![200, 0, 300, 0]);

        assert_eq!(out.lines.paved.len(), 1, "isolated cycle must emit 1 closed polyline: {:?}", out.lines.paved);
        let p = &out.lines.paved[0];
        assert_eq!(p.len(), 8);
        assert_eq!(p[0], p[6]);
        assert_eq!(p[1], p[7]);
        assert!(out.lines.tunnel.is_empty());
        assert!(out.lines.rail.is_empty());
    }
}
