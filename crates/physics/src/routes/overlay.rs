//! Vector road-graph overlay export with chain and cycle merging for `/api/map/roads`.

use std::collections::{HashMap, HashSet};

use super::geometry::edge_length_m;
use super::graph::RoadGraph;
use super::types::{
    edge_key, undirected_edge_key, BikeKind, BikeOverlayLines, HazardPoint, NodeFlags, RoadClass,
    RoadOverlayByClass, RoadOverlayLines,
};

#[inline]
fn round1(v: f32) -> f32 {
    let r = (v * 10.0).round() / 10.0;
    if r == 0.0 { 0.0 } else { r }
}

impl RoadGraph {
    /// Export deduplicated undirected road edges grouped by class with curved shape expansion
    /// and degree-2 same-class chain merging into continuous integer world-meter polylines,
    /// plus cycling infrastructure polylines, 3D downhill MTB routes, and clustered hazard badges.
    pub fn export_road_lines(&self) -> RoadOverlayLines {
        let mut out = RoadOverlayLines::empty(self.has_meta());
        out.bike.downhill_routes = self.downhill_routes.clone();
        out.hazards.stunt_jumps = self.stunt_jumps.clone();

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
                let mut poly = Vec::new();
                self.trace_chain_points(
                    start as u32,
                    first_edge,
                    first_next,
                    class,
                    &edges_list,
                    &adj,
                    &mut used,
                    |x, y| push_overlay_point(&mut poly, x, y),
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
            let mut poly = Vec::new();
            self.trace_chain_points(
                u,
                start_edge,
                v,
                class,
                &edges_list,
                &adj,
                &mut used,
                |x, y| push_overlay_point(&mut poly, x, y),
            );
            push_overlay_polyline(&mut out.lines, class, poly);
        }

        if self.has_node_flags() {
            self.export_bike_lines(&edges_list, &mut out.bike);
            out.hazards.derelict_spans = self.export_hazard_points(|nf| nf.is_derelict_span());
            out.hazards.drawbridges = self.export_hazard_points(|nf| nf.is_drawbridge());
        }

        out
    }

    fn export_bike_lines(
        &self,
        road_edges: &[(u32, u32, RoadClass)],
        out: &mut BikeOverlayLines,
    ) {
        let mut bike_edges: Vec<(u32, u32, BikeKind)> = Vec::new();
        for &(lo, hi, _) in road_edges {
            if let Some(kind) = self.edge_bike_kind(lo, hi) {
                bike_edges.push((lo, hi, kind));
            }
        }
        if bike_edges.is_empty() {
            return;
        }

        let mut node_to_local: HashMap<u32, usize> = HashMap::new();
        let mut local_to_node: Vec<u32> = Vec::new();
        let mut local_edges: Vec<(u32, u32, BikeKind)> = Vec::with_capacity(bike_edges.len());
        let mut get_local = |nid: u32| -> usize {
            *node_to_local.entry(nid).or_insert_with(|| {
                let id = local_to_node.len();
                local_to_node.push(nid);
                id
            })
        };
        for &(lo, hi, kind) in &bike_edges {
            let lu = get_local(lo) as u32;
            let lv = get_local(hi) as u32;
            local_edges.push((lu, lv, kind));
        }

        let mut adj: Vec<Vec<(usize, u32)>> = vec![Vec::new(); local_to_node.len()];
        for (edge_idx, &(lu, lv, _)) in local_edges.iter().enumerate() {
            adj[lu as usize].push((edge_idx, lv));
            adj[lv as usize].push((edge_idx, lu));
        }

        let is_mergeable = |node: usize| -> bool {
            let inc = &adj[node];
            inc.len() == 2 && local_edges[inc[0].0].2 == local_edges[inc[1].0].2
        };

        let mut used = vec![false; local_edges.len()];

        // Trace using global node IDs for node/shape lookups while merging over local bike adjacency.
        let trace_bike = |start_local: u32,
                          mut edge_idx: usize,
                          mut next_local: u32,
                          kind: BikeKind,
                          used: &mut [bool]|
         -> Vec<[f32; 2]> {
            let mut poly = Vec::new();
            let mut cur_local = start_local;
            let start_global = local_to_node[cur_local as usize];
            let sn = self.nodes[start_global as usize];
            push_bike_point(&mut poly, sn.x, sn.y);

            loop {
                used[edge_idx] = true;
                let cur_global = local_to_node[cur_local as usize];
                let next_global = local_to_node[next_local as usize];
                if let Some(via) = self.shapes.get(&edge_key(cur_global, next_global)) {
                    for &[x, y, _] in via {
                        push_bike_point(&mut poly, x, y);
                    }
                } else if let Some(via) = self.shapes.get(&edge_key(next_global, cur_global)) {
                    for &[x, y, _] in via.iter().rev() {
                        push_bike_point(&mut poly, x, y);
                    }
                }
                let nn = self.nodes[next_global as usize];
                push_bike_point(&mut poly, nn.x, nn.y);
                cur_local = next_local;

                let inc = &adj[cur_local as usize];
                if inc.len() == 2 {
                    let cand = if inc[0].0 == edge_idx { inc[1] } else { inc[0] };
                    if !used[cand.0] && local_edges[cand.0].2 == kind {
                        edge_idx = cand.0;
                        next_local = cand.1;
                        continue;
                    }
                }
                break;
            }
            poly
        };

        for start in 0..local_to_node.len() {
            if is_mergeable(start) {
                continue;
            }
            for &(first_edge, first_next) in &adj[start] {
                if used[first_edge] {
                    continue;
                }
                let kind = local_edges[first_edge].2;
                let poly = trace_bike(start as u32, first_edge, first_next, kind, &mut used);
                push_bike_polyline(out, kind, poly);
            }
        }
        for start_edge in 0..local_edges.len() {
            if used[start_edge] {
                continue;
            }
            let (lu, lv, kind) = local_edges[start_edge];
            let poly = trace_bike(lu, start_edge, lv, kind, &mut used);
            push_bike_polyline(out, kind, poly);
        }
    }

    fn export_hazard_points(&self, pred: impl Fn(NodeFlags) -> bool) -> Vec<HazardPoint> {
        let node_count = self.nodes.len();
        let mut flagged = vec![false; node_count];
        for (i, is_flagged) in flagged.iter_mut().enumerate() {
            *is_flagged = pred(self.node_flags_typed(i));
        }

        let mut visited = vec![false; node_count];
        let mut out = Vec::new();
        let mut stack = Vec::new();

        for start in 0..node_count {
            if !flagged[start] || visited[start] {
                continue;
            }
            visited[start] = true;
            stack.push(start);
            let mut comp: Vec<usize> = Vec::new();
            while let Some(u) = stack.pop() {
                comp.push(u);
                let e_start = self.edge_offsets[u] as usize;
                let e_end = self.edge_offsets[u + 1] as usize;
                for &edge in &self.edges[e_start..e_end] {
                    let v = edge.to as usize;
                    if flagged[v] && !visited[v] {
                        visited[v] = true;
                        stack.push(v);
                    }
                }
            }
            comp.sort_unstable();
            let comp_set: HashSet<usize> = comp.iter().copied().collect();

            // Collect unique internal edges between flagged nodes in this component.
            let mut internal_edges: Vec<(u32, u32, f32)> = Vec::new();
            let mut comp_deg: HashMap<usize, Vec<(usize, f32)>> = HashMap::new();
            let mut seen_edges: HashSet<u64> = HashSet::new();
            for &u in &comp {
                let e_start = self.edge_offsets[u] as usize;
                let e_end = self.edge_offsets[u + 1] as usize;
                for &edge in &self.edges[e_start..e_end] {
                    let v = edge.to as usize;
                    if !comp_set.contains(&v) || u == v {
                        continue;
                    }
                    let (lo, hi) = if u < v { (u as u32, v as u32) } else { (v as u32, u as u32) };
                    if seen_edges.insert(undirected_edge_key(lo, hi)) {
                        let len = edge_length_m(&self.nodes, &self.shapes, lo, hi);
                        internal_edges.push((lo, hi, len));
                        comp_deg.entry(lo as usize).or_default().push((hi as usize, len));
                        comp_deg.entry(hi as usize).or_default().push((lo as usize, len));
                    }
                }
            }

            if internal_edges.is_empty() {
                let n = self.nodes[comp[0]];
                out.push(HazardPoint {
                    x: round1(n.x),
                    y: round1(n.y),
                    z: round1(n.z),
                    length_m: 0.0,
                });
                continue;
            }

            let total_len: f32 = internal_edges.iter().map(|&(_, _, l)| l).sum();
            let mid_pos = self
                .chain_midpoint(&comp, &comp_deg, total_len)
                .unwrap_or_else(|| self.centroid_nearest_vertex(&internal_edges));

            out.push(HazardPoint {
                x: round1(mid_pos[0]),
                y: round1(mid_pos[1]),
                z: round1(mid_pos[2]),
                length_m: round1(total_len),
            });
        }

        out
    }

    fn chain_midpoint(
        &self,
        comp: &[usize],
        comp_deg: &HashMap<usize, Vec<(usize, f32)>>,
        total_len: f32,
    ) -> Option<[f32; 3]> {
        if !total_len.is_finite() || total_len <= 1e-3 {
            return None;
        }
        let mut endpoints = Vec::new();
        for &u in comp {
            let deg = comp_deg.get(&u).map(Vec::len).unwrap_or(0);
            if deg > 2 {
                return None;
            }
            if deg == 1 {
                endpoints.push(u);
            }
        }
        if endpoints.len() != 2 {
            return None;
        }
        let target = total_len as f64 * 0.5;
        let mut prev = usize::MAX;
        let mut cur = endpoints[0];
        let mut cum = 0.0f64;

        loop {
            let Some(neighbors) = comp_deg.get(&cur) else {
                break;
            };
            let Some(&(next, _)) = neighbors.iter().find(|&&(n, _)| n != prev) else {
                break;
            };
            let pts = self.edge_polyline_points(cur, next);
            for pair in pts.windows(2) {
                let dx = (pair[1][0] - pair[0][0]) as f64;
                let dy = (pair[1][1] - pair[0][1]) as f64;
                let dz = (pair[1][2] - pair[0][2]) as f64;
                let seg_len = (dx * dx + dy * dy + dz * dz).sqrt();
                if cum + seg_len >= target && seg_len > 1e-9 {
                    let t = ((target - cum) / seg_len).clamp(0.0, 1.0) as f32;
                    return Some([
                        pair[0][0] + (pair[1][0] - pair[0][0]) * t,
                        pair[0][1] + (pair[1][1] - pair[0][1]) * t,
                        pair[0][2] + (pair[1][2] - pair[0][2]) * t,
                    ]);
                }
                cum += seg_len;
            }
            prev = cur;
            cur = next;
        }
        None
    }

    fn centroid_nearest_vertex(&self, internal_edges: &[(u32, u32, f32)]) -> [f32; 3] {
        let mut sx = 0.0f64;
        let mut sy = 0.0f64;
        let mut sz = 0.0f64;
        let mut sw = 0.0f64;
        for &(u, v, len) in internal_edges {
            let nu = self.nodes[u as usize];
            let nv = self.nodes[v as usize];
            let w = (len as f64).max(1e-3);
            sx += ((nu.x + nv.x) as f64 * 0.5) * w;
            sy += ((nu.y + nv.y) as f64 * 0.5) * w;
            sz += ((nu.z + nv.z) as f64 * 0.5) * w;
            sw += w;
        }
        let cx = sx / sw;
        let cy = sy / sw;
        let mut best_pos = [cx as f32, cy as f32, (sz / sw) as f32];
        let mut best_d2 = f64::INFINITY;
        for &(u, v, _) in internal_edges {
            for p in self.edge_polyline_points(u as usize, v as usize) {
                let dx = p[0] as f64 - cx;
                let dy = p[1] as f64 - cy;
                let d2 = dx * dx + dy * dy;
                if d2 < best_d2 {
                    best_d2 = d2;
                    best_pos = p;
                }
            }
        }
        best_pos
    }

    #[allow(clippy::too_many_arguments)]
    fn trace_chain_points<K: Copy + Eq>(
        &self,
        start: u32,
        mut edge_idx: usize,
        mut next: u32,
        kind: K,
        edges_list: &[(u32, u32, K)],
        adj: &[Vec<(usize, u32)>],
        used: &mut [bool],
        mut push_pt: impl FnMut(f32, f32),
    ) {
        let sn = self.nodes[start as usize];
        push_pt(sn.x, sn.y);
        let mut cur = start;

        loop {
            used[edge_idx] = true;
            if let Some(via) = self.shapes.get(&edge_key(cur, next)) {
                for &[x, y, _] in via {
                    push_pt(x, y);
                }
            } else if let Some(via) = self.shapes.get(&edge_key(next, cur)) {
                for &[x, y, _] in via.iter().rev() {
                    push_pt(x, y);
                }
            }
            let nn = self.nodes[next as usize];
            push_pt(nn.x, nn.y);
            cur = next;

            let inc = &adj[cur as usize];
            if inc.len() == 2 {
                let candidate = if inc[0].0 == edge_idx { inc[1] } else { inc[0] };
                if !used[candidate.0] && edges_list[candidate.0].2 == kind {
                    edge_idx = candidate.0;
                    next = candidate.1;
                    continue;
                }
            }
            break;
        }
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

#[inline]
fn push_bike_point(poly: &mut Vec<[f32; 2]>, x: f32, y: f32) {
    if !x.is_finite() || !y.is_finite() {
        return;
    }
    let rx = round1(x);
    let ry = round1(y);
    if let Some(&last) = poly.last() {
        if last[0] == rx && last[1] == ry {
            return;
        }
    }
    poly.push([rx, ry]);
}

fn push_bike_polyline(out: &mut BikeOverlayLines, kind: BikeKind, poly: Vec<[f32; 2]>) {
    if poly.len() < 2 {
        return;
    }
    match kind {
        BikeKind::BikeLane => out.bike_lane.push(poly),
        BikeKind::PavedPath => out.paved_path.push(poly),
        BikeKind::UnpavedTrail => out.unpaved_trail.push(poly),
    }
}

#[cfg(test)]
mod tests {
    use super::super::types::{
        DownhillRoute, FLAG_BIKE_PATH, FLAG_DERELICT_SPAN, FLAG_DRAWBRIDGE, FLAG_HAS_BIKE_LANE,
        FLAG_ROAD_STREET, FLAG_ROUGH_SURFACE, ROAD_CLASS_DIRT, ROAD_CLASS_HIGHWAY,
        ROAD_CLASS_PAVED,
    };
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
        assert!(out.bike.bike_lane.is_empty());
        assert!(out.bike.paved_path.is_empty());
        assert!(out.bike.unpaved_trail.is_empty());
        assert!(out.bike.downhill_routes.is_empty());
        assert!(out.hazards.derelict_spans.is_empty());
        assert!(out.hazards.drawbridges.is_empty());
        assert!(out.hazards.stunt_jumps.is_empty());
    }

    #[test]
    fn export_bike_overlays_downhill_and_clustered_hazard_midpoints() {
        let graph_json = r#"{"regions":{"main":{"nodes":[
            [0,0,0,[2]],
            [50,0,0,[0,4]],
            [100,0,0,[2,6]],
            [150,0,0,[4,8]],
            [200,0,0,[6,10]],
            [250,0,0,[8,12]],
            [300,0,0,[10,14]],
            [360,0,0,[12]]
        ]}}}"#;
        let lane = FLAG_HAS_BIKE_LANE | FLAG_ROAD_STREET;
        let path = FLAG_BIKE_PATH;
        let trail = FLAG_BIKE_PATH | FLAG_ROUGH_SURFACE;
        let meta = serde_json::json!({
            "version": 2,
            "node_count": 8,
            "node_class": [0,0,0,0,0,0,0,0],
            "node_flags": [
                lane,
                lane,
                path,
                trail,
                FLAG_DERELICT_SPAN,
                FLAG_DERELICT_SPAN,
                FLAG_DRAWBRIDGE,
                FLAG_DRAWBRIDGE
            ],
            "stunt_jumps": [[10.0, 20.0, 3.0]],
            "downhill_routes": [DownhillRoute {
                id: "dh1".into(),
                label: "DH 1".into(),
                drop_m: -50.0,
                length_m: 100.0,
                avg_grade_pct: -50.0,
                points: vec![[0.0, 0.0, 100.0], [100.0, 0.0, 50.0]]
            }]
        })
        .to_string();
        let g = RoadGraph::load_from_json_with_meta(graph_json, None, Some(&meta)).unwrap();
        let out = g.export_road_lines();
        assert_eq!(out.bike.bike_lane.len(), 1);
        assert_eq!(out.bike.paved_path.len(), 1);
        assert_eq!(out.bike.unpaved_trail.len(), 1);
        assert_eq!(out.bike.downhill_routes.len(), 1);
        assert_eq!(out.hazards.stunt_jumps, vec![[10.0, 20.0, 3.0]]);
        assert_eq!(out.hazards.derelict_spans.len(), 1);
        assert!((out.hazards.derelict_spans[0].x - 225.0).abs() < 0.2);
        assert!((out.hazards.derelict_spans[0].length_m - 50.0).abs() < 0.2);
        assert_eq!(out.hazards.drawbridges.len(), 1);
        assert!((out.hazards.drawbridges[0].x - 330.0).abs() < 0.2);
        assert!((out.hazards.drawbridges[0].length_m - 60.0).abs() < 0.2);
    }
}
