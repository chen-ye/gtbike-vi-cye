//! Unified edge-polyline projection and multi-candidate road snapping.

use std::collections::{HashMap, HashSet};

use super::geometry::{
    dist_2d_coords, dist_3d_f64, lerp_pos_3d, point_to_segment_dist_t_2d, unit_dir_2d,
};
use super::graph::RoadGraph;
use super::types::{
    edge_key, grid_cell, EdgeProjection, EdgeSnapCandidate, OnewayDir, RoadClass, RoutingOptions,
    SnapCandidate, SurfacePreference, UndirectedEdge, CELL_SIZE_M, DERELICT_NEARBY_INTACT_M,
    DERELICT_SNAP_BIAS_M, LONG_EDGE_BOTH_ENDPOINTS_M, SERVICE_ALLEY_BIAS_M,
    SERVICE_ALLEY_NEARBY_NON_ALLEY_M, SNAP_CANDIDATE_WINDOW_M, SNAP_MAX_DIST_M,
    UTURN_DOT_THRESHOLD,
};

impl RoadGraph {
    /// Find the nearest valid main-component non-rail road node within the default snap radius
    /// (500 m) using edge-polyline projection (falling back to vertex scan only when the graph
    /// has zero edges in unit tests).
    pub fn nearest_node(&self, x: f32, y: f32) -> Option<usize> {
        self.nearest_node_within(x, y, SNAP_MAX_DIST_M)
    }

    /// Find the nearest valid main-component non-rail road node within `max_dist_m` meters
    /// using edge-polyline projection (falling back to vertex scan only when the graph has zero
    /// edges in unit tests).
    pub fn nearest_node_within(&self, x: f32, y: f32, max_dist_m: f32) -> Option<usize> {
        if self.nodes.is_empty() || max_dist_m <= 0.0 || !x.is_finite() || !y.is_finite() {
            return None;
        }
        if self.edges.is_empty() {
            return self.nearest_vertex_within(x, y, max_dist_m);
        }
        self.snap_candidates(x, y, max_dist_m, 1)
            .first()
            .map(|c| c.node)
    }

    pub(super) fn nearest_vertex_within(&self, x: f32, y: f32, max_dist_m: f32) -> Option<usize> {
        let (cx, cy) = grid_cell(x, y);
        let max_rings = (max_dist_m / CELL_SIZE_M).ceil() as i32;
        let max_dist_sq = max_dist_m * max_dist_m;

        let mut best: Option<(usize, f32)> = None;

        for ring in 0..=max_rings {
            if let Some((_, best_sq)) = best {
                if ring >= 2 {
                    let min_possible = (ring - 1) as f32 * CELL_SIZE_M;
                    if best_sq <= min_possible * min_possible {
                        break;
                    }
                }
            }

            for dy in -ring..=ring {
                for dx in -ring..=ring {
                    if dx.abs().max(dy.abs()) != ring {
                        continue;
                    }
                    if let Some(bucket) = self.grid.get(&(cx + dx, cy + dy)) {
                        for &idx in bucket {
                            let n = self.nodes[idx as usize];
                            let ddx = n.x - x;
                            let ddy = n.y - y;
                            let d_sq = ddx * ddx + ddy * ddy;
                            if d_sq <= max_dist_sq {
                                match best {
                                    None => best = Some((idx as usize, d_sq)),
                                    Some((_, best_sq)) if d_sq < best_sq => {
                                        best = Some((idx as usize, d_sq));
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }
        }

        best.map(|(idx, _)| idx)
    }

    /// Return up to `max_k` candidate nodes projected onto nearby valid undirected edge
    /// polylines (main component, non-rail) within `max_dist_m`.
    ///
    /// - Edges within `min(best_d_edge + 40 m, max_dist_m)` emit their closer endpoint, plus
    ///   their opposite endpoint when the edge is longer than 25 m so mid-edge clicks can
    ///   continue forward without backtracking.
    /// - Service/alley edges receive a `+15 m` `bias_m` whenever a non-alley edge lies within
    ///   `best_d_edge + 12 m`.
    /// - Deduplicates by node index (keeping lowest `snap_dist_m + bias_m`), sorts by
    ///   `(snap_dist_m + bias_m, d_node, node)`, and preserves opposite-carriageway parallel
    ///   one-way twins within 40 m when truncating to `max_k`.
    pub fn snap_candidates(
        &self,
        x: f32,
        y: f32,
        max_dist_m: f32,
        max_k: usize,
    ) -> Vec<SnapCandidate> {
        let Some((projected, best_d_edge)) = self.collect_edge_projections(x, y, max_dist_m, max_k)
        else {
            return Vec::new();
        };

        let cutoff = (best_d_edge + SNAP_CANDIDATE_WINDOW_M as f64).min(max_dist_m as f64);
        let has_nearby_non_alley = projected.iter().any(|&(edge_idx, proj)| {
            !self.valid_edges[edge_idx as usize].is_service_or_alley
                && proj.d_2d <= best_d_edge + SERVICE_ALLEY_NEARBY_NON_ALLEY_M as f64
        });

        #[derive(Clone, Copy)]
        struct ScoredCandidate {
            cand: SnapCandidate,
            d_node: f32,
            oneway_dir_vec: Option<(f32, f32)>,
        }

        let mut by_node: HashMap<usize, ScoredCandidate> = HashMap::new();
        let mut insert_cand = |node: usize,
                               d_edge: f32,
                               bias_m: f32,
                               oneway_dir_vec: Option<(f32, f32)>| {
            let n = self.nodes[node];
            let d_node = dist_2d_coords(x, y, n.x, n.y);
            let score = d_edge + bias_m;
            let entry = ScoredCandidate {
                cand: SnapCandidate {
                    node,
                    snap_dist_m: d_edge,
                    bias_m,
                },
                d_node,
                oneway_dir_vec,
            };
            match by_node.get_mut(&node) {
                Some(existing) => {
                    let ex_score = existing.cand.snap_dist_m + existing.cand.bias_m;
                    let better = score
                        .total_cmp(&ex_score)
                        .then_with(|| d_node.total_cmp(&existing.d_node));
                    if better.is_lt() {
                        *existing = entry;
                    }
                }
                None => {
                    by_node.insert(node, entry);
                }
            }
        };

        for (edge_idx, proj) in projected {
            if proj.d_2d > cutoff {
                continue;
            }
            let edge = self.valid_edges[edge_idx as usize];
            let bias_m = if edge.is_service_or_alley && has_nearby_non_alley {
                SERVICE_ALLEY_BIAS_M
            } else {
                0.0
            };
            let oneway_vec = self.oneway_dir_vec(edge);
            let total_len = proj.dist_from_u + proj.dist_to_v;
            let t = if total_len > 1e-4 {
                (proj.dist_from_u / total_len).clamp(0.0, 1.0)
            } else {
                0.0
            };

            let (closer, other) = if t <= 0.5 {
                (edge.u as usize, edge.v as usize)
            } else {
                (edge.v as usize, edge.u as usize)
            };
            let d_edge = proj.d_2d as f32;
            insert_cand(closer, d_edge, bias_m, oneway_vec);
            // Only emit the opposite endpoint for mid-edge clicks on long edges so endpoint /
            // intersection clicks never teleport or collapse legs onto adjacent interior nodes.
            if edge.length_m > LONG_EDGE_BOTH_ENDPOINTS_M && (0.25..=0.75).contains(&t) {
                insert_cand(other, d_edge, bias_m, oneway_vec);
            }
        }

        let mut list: Vec<ScoredCandidate> = by_node.into_values().collect();
        list.sort_by(|a, b| {
            let sa = a.cand.snap_dist_m + a.cand.bias_m;
            let sb = b.cand.snap_dist_m + b.cand.bias_m;
            sa.total_cmp(&sb)
                .then_with(|| a.d_node.total_cmp(&b.d_node))
                .then_with(|| a.cand.node.cmp(&b.cand.node))
        });

        preserve_opposite_oneway(
            &mut list,
            max_k,
            cutoff as f32,
            |c| c.oneway_dir_vec,
            |c| c.cand.snap_dist_m,
        );

        list.truncate(max_k);
        list.into_iter().map(|s| s.cand).collect()
    }

    /// Return up to `max_k` diverse mid-edge polyline projection candidates (main component,
    /// non-rail) within `min(best_d_edge + 40 m, max_dist_m)`.
    ///
    /// Each projected point on undirected edge `(u, v)` is emitted as ONE candidate carrying
    /// exact interpolated 3D position and arc lengths `(dist_from_u, dist_to_v)`. Service/alley
    /// edges receive a `+15 m` bias when a non-alley edge lies within `best_d_edge + 12 m`,
    /// intersection clicks sharing the exact same 3D `proj_pos` are deduplicated, and opposite
    /// parallel one-way carriageways within the cutoff window survive truncation.
    pub fn snap_edge_candidates(
        &self,
        x: f32,
        y: f32,
        max_dist_m: f32,
        max_k: usize,
    ) -> Vec<EdgeSnapCandidate> {
        self.snap_edge_candidates_with_options(
            x,
            y,
            max_dist_m,
            max_k,
            &RoutingOptions::default(),
        )
    }

    /// Return up to `max_k` diverse mid-edge polyline projection candidates respecting `options`
    /// (preserving dirt candidates under `PreferDirt`, non-highway candidates under
    /// `highway_penalty > 1.5`, and honoring `alley_penalty <= 1.0`).
    pub fn snap_edge_candidates_with_options(
        &self,
        x: f32,
        y: f32,
        max_dist_m: f32,
        max_k: usize,
        options: &RoutingOptions,
    ) -> Vec<EdgeSnapCandidate> {
        let opts = options.sanitized();
        let Some((projected, best_d_edge)) = self.collect_edge_projections(x, y, max_dist_m, max_k)
        else {
            return Vec::new();
        };

        let cutoff = (best_d_edge + SNAP_CANDIDATE_WINDOW_M as f64).min(max_dist_m as f64);
        let has_nearby_non_alley = projected.iter().any(|&(edge_idx, proj)| {
            !self.valid_edges[edge_idx as usize].is_service_or_alley
                && proj.d_2d <= best_d_edge + SERVICE_ALLEY_NEARBY_NON_ALLEY_M as f64
        });
        let has_nearby_intact = projected.iter().any(|&(edge_idx, proj)| {
            let e = self.valid_edges[edge_idx as usize];
            !self.is_derelict_span(e.u, e.v) && proj.d_2d <= best_d_edge + DERELICT_NEARBY_INTACT_M
        });

        #[derive(Clone, Copy)]
        struct ScoredEdgeCandidate {
            cand: EdgeSnapCandidate,
            oneway_dir_vec: Option<(f32, f32)>,
            road_class: RoadClass,
            is_derelict: bool,
        }

        let mut list: Vec<ScoredEdgeCandidate> = Vec::new();
        for (edge_idx, proj) in projected {
            if proj.d_2d > cutoff {
                continue;
            }
            let edge = self.valid_edges[edge_idx as usize];
            let road_class = self.edge_class_typed(edge.u, edge.v);
            let is_dirt = road_class == RoadClass::Dirt;
            let is_derelict = self.is_derelict_span(edge.u, edge.v);
            let mut bias_m = if !is_dirt
                && edge.is_service_or_alley
                && has_nearby_non_alley
                && opts.alley_penalty > 1.0
            {
                SERVICE_ALLEY_BIAS_M as f64
            } else {
                0.0
            };
            if opts.avoid_stunt_jumps && is_derelict && has_nearby_intact {
                bias_m += DERELICT_SNAP_BIAS_M;
            }
            list.push(ScoredEdgeCandidate {
                cand: EdgeSnapCandidate {
                    edge_id: Some(edge_idx as usize),
                    u: edge.u as usize,
                    v: edge.v as usize,
                    proj_pos: proj.proj_pos,
                    dist_from_u: proj.dist_from_u,
                    dist_to_v: proj.dist_to_v,
                    snap_dist_m: proj.d_2d,
                    bias_m,
                },
                oneway_dir_vec: self.oneway_dir_vec(edge),
                road_class,
                is_derelict,
            });
        }

        list.sort_by(|a, b| {
            let sa = a.cand.snap_dist_m + a.cand.bias_m;
            let sb = b.cand.snap_dist_m + b.cand.bias_m;
            sa.total_cmp(&sb)
                .then_with(|| a.cand.snap_dist_m.total_cmp(&b.cand.snap_dist_m))
                .then_with(|| a.cand.edge_id.cmp(&b.cand.edge_id))
        });

        // Deduplicate candidates that land on the exact same 3D vertex (e.g. multiple streets
        // meeting at an intersection), since leaving that vertex costs 0 m in any direction.
        let mut deduped: Vec<ScoredEdgeCandidate> = Vec::with_capacity(list.len());
        for item in list {
            let same_pos = deduped
                .iter()
                .any(|ex| dist_3d_f64(ex.cand.proj_pos, item.cand.proj_pos) < 0.05);
            if !same_pos {
                deduped.push(item);
            }
        }

        preserve_opposite_oneway(
            &mut deduped,
            max_k,
            cutoff,
            |c| c.oneway_dir_vec,
            |c| c.cand.snap_dist_m,
        );

        // Preserve at least one preferred surface/class candidate inside the cutoff window so
        // Viterbi DP can choose it instead of truncating it behind closer penalized edges.
        if deduped.len() > max_k && max_k >= 2 {
            let keep_dir = deduped[0].oneway_dir_vec;
            let is_protected = |c: &ScoredEdgeCandidate| -> bool {
                keep_dir.is_some_and(|(d0x, d0y)| {
                    c.oneway_dir_vec
                        .is_some_and(|(dx, dy)| dx * d0x + dy * d0y < UTURN_DOT_THRESHOLD)
                })
            };
            let preserve_matching = |items: &mut [ScoredEdgeCandidate],
                                     pred: fn(&ScoredEdgeCandidate) -> bool| {
                if items[..max_k].iter().any(pred) {
                    return;
                }
                let Some(src_off) = items[max_k..]
                    .iter()
                    .position(|c| c.cand.snap_dist_m <= cutoff && pred(c))
                else {
                    return;
                };
                if let Some(dst_idx) = (1..max_k).rev().find(|&i| !is_protected(&items[i])) {
                    items.swap(dst_idx, max_k + src_off);
                }
            };
            if opts.surface_preference == SurfacePreference::PreferDirt {
                preserve_matching(&mut deduped, |c| c.road_class == RoadClass::Dirt);
            }
            if opts.highway_penalty > 1.5 {
                preserve_matching(&mut deduped, |c| {
                    c.road_class != RoadClass::Highway && c.road_class != RoadClass::Rail
                });
            }
            if opts.avoid_stunt_jumps {
                preserve_matching(&mut deduped, |c| !c.is_derelict);
            }
        }

        deduped.truncate(max_k);
        deduped.into_iter().map(|s| s.cand).collect()
    }

    fn collect_edge_projections(
        &self,
        x: f32,
        y: f32,
        max_dist_m: f32,
        max_k: usize,
    ) -> Option<(Vec<(u32, EdgeProjection)>, f64)> {
        if self.valid_edges.is_empty()
            || max_dist_m <= 0.0
            || max_k == 0
            || !x.is_finite()
            || !y.is_finite()
        {
            return None;
        }

        let (cx, cy) = grid_cell(x, y);
        let max_rings = (max_dist_m / CELL_SIZE_M).ceil() as i32;
        let max_dist_f64 = max_dist_m as f64;

        let mut seen_edges: HashSet<u32> = HashSet::new();
        let mut projected: Vec<(u32, EdgeProjection)> = Vec::new();
        let mut best_d_edge = f64::INFINITY;

        for ring in 0..=max_rings {
            if best_d_edge.is_finite() && ring >= 2 {
                let min_possible = (ring - 1) as f64 * CELL_SIZE_M as f64;
                let window_limit = (best_d_edge + SNAP_CANDIDATE_WINDOW_M as f64).min(max_dist_f64);
                if min_possible > window_limit {
                    break;
                }
            }

            for dy in -ring..=ring {
                for dx in -ring..=ring {
                    if dx.abs().max(dy.abs()) != ring {
                        continue;
                    }
                    if let Some(bucket) = self.edge_grid.get(&(cx + dx, cy + dy)) {
                        for &edge_idx in bucket {
                            if !seen_edges.insert(edge_idx) {
                                continue;
                            }
                            let edge = self.valid_edges[edge_idx as usize];
                            let proj = self.edge_project_point(edge, x, y);
                            if proj.d_2d <= max_dist_f64 {
                                if proj.d_2d < best_d_edge {
                                    best_d_edge = proj.d_2d;
                                }
                                projected.push((edge_idx, proj));
                            }
                        }
                    }
                }
            }
        }

        if projected.is_empty() || !best_d_edge.is_finite() {
            return None;
        }
        Some((projected, best_d_edge))
    }

    fn oneway_dir_vec(&self, edge: UndirectedEdge) -> Option<(f32, f32)> {
        let nu = self.nodes[edge.u as usize];
        let nv = self.nodes[edge.v as usize];
        match edge.oneway_dir {
            OnewayDir::Forward => unit_dir_2d(nu.x, nu.y, nv.x, nv.y),
            OnewayDir::Reverse => unit_dir_2d(nv.x, nv.y, nu.x, nu.y),
            OnewayDir::TwoWay => None,
        }
    }

    /// Unified 2D point projection onto a straight or curved 3D edge polyline,
    /// returning 2D perpendicular distance, linearly interpolated 3D position, and
    /// 3D arc lengths from `u` and to `v`.
    pub(super) fn edge_project_point(&self, edge: UndirectedEdge, px: f32, py: f32) -> EdgeProjection {
        let nu = self.nodes[edge.u as usize];
        let nv = self.nodes[edge.v as usize];
        let pu = [nu.x, nu.y, nu.z];
        let pv = [nv.x, nv.y, nv.z];

        let via_opt = self
            .shapes
            .get(&edge_key(edge.u, edge.v))
            .map(|s| (s, false))
            .or_else(|| self.shapes.get(&edge_key(edge.v, edge.u)).map(|s| (s, true)));

        let Some((via, rev)) = via_opt else {
            let (d, seg_t) = point_to_segment_dist_t_2d(px, py, nu.x, nu.y, nv.x, nv.y);
            let seg_len = dist_3d_f64(pu, pv);
            let tf = seg_t as f64;
            let dist_from_u = tf * seg_len;
            return EdgeProjection {
                d_2d: d as f64,
                proj_pos: lerp_pos_3d(pu, pv, tf),
                dist_from_u,
                dist_to_v: (seg_len - dist_from_u).max(0.0),
            };
        };

        let mut best_d = f64::INFINITY;
        let mut best_pos = pu;
        let mut best_cum = 0.0f64;
        let mut cum = 0.0f64;
        let mut prev = pu;

        let mut visit = |a: [f32; 3], b: [f32; 3]| {
            let seg_len = dist_3d_f64(a, b);
            let (d, seg_t) = point_to_segment_dist_t_2d(px, py, a[0], a[1], b[0], b[1]);
            let d64 = d as f64;
            if d64 < best_d {
                let tf = seg_t as f64;
                best_d = d64;
                best_pos = lerp_pos_3d(a, b, tf);
                best_cum = cum + tf * seg_len;
            }
            cum += seg_len;
        };

        if rev {
            for &vp in via.iter().rev() {
                visit(prev, vp);
                prev = vp;
            }
        } else {
            for &vp in via {
                visit(prev, vp);
                prev = vp;
            }
        }
        visit(prev, pv);

        EdgeProjection {
            d_2d: best_d,
            proj_pos: best_pos,
            dist_from_u: best_cum.clamp(0.0, cum),
            dist_to_v: (cum - best_cum).max(0.0),
        }
    }
}

/// Ensure an opposite-carriageway parallel one-way twin within `cutoff` survives truncation to `max_k`.
fn preserve_opposite_oneway<T, D: PartialOrd>(
    list: &mut [T],
    max_k: usize,
    cutoff: D,
    dir_fn: impl Fn(&T) -> Option<(f32, f32)>,
    dist_fn: impl Fn(&T) -> D,
) {
    if list.len() > max_k && max_k >= 2 {
        if let Some((d0x, d0y)) = dir_fn(&list[0]) {
            let has_opposite_in_top = list[..max_k].iter().any(|c| {
                dir_fn(c).is_some_and(|(dx, dy)| dx * d0x + dy * d0y < UTURN_DOT_THRESHOLD)
            });
            if !has_opposite_in_top {
                if let Some(opp_pos) = list[max_k..].iter().position(|c| {
                    dist_fn(c) <= cutoff
                        && dir_fn(c)
                            .is_some_and(|(dx, dy)| dx * d0x + dy * d0y < UTURN_DOT_THRESHOLD)
                }) {
                    list.swap(max_k - 1, max_k + opp_pos);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::types::{
        RouteAnchor, FLAG_RAIL, FLAG_SERVICE_OR_ALLEY, ROAD_CLASS_DIRT, ROAD_CLASS_HIGHWAY,
        ROAD_CLASS_PAVED, ROAD_CLASS_TUNNEL,
    };
    use super::*;

    #[test]
    fn edge_projection_beats_closer_off_road_vertex() {
        // Long straight edge 0 (0, 0) <-> 1 (400, 0) in main component (2 nodes + 2 more = 4 nodes).
        // Separate street vertex 2 (200, 12) <-> 3 (200, 100) is closer by vertex distance (12 m vs 200 m),
        // but clicking at (200, 5) is only 5 m from edge 0-1 (vs 7 m from vertex 2 / edge 2-3).
        let nodes = vec![
            (0.0, 0.0, 0.0, vec![1 << 1, 3 << 1]),
            (400.0, 0.0, 0.0, vec![0 << 1]),
            (200.0, 12.0, 0.0, vec![3 << 1]),
            (200.0, 100.0, 0.0, vec![2 << 1, 0 << 1]),
        ];
        let g = RoadGraph::from_raw_nodes(nodes, vec![]).unwrap();
        let cands = g.snap_candidates(200.0, 5.0, 500.0, 4);
        assert!(!cands.is_empty());
        assert!(
            cands[0].node == 0 || cands[0].node == 1,
            "expected edge 0-1 endpoint to beat vertex 2, got {cands:?}"
        );
        assert!((cands[0].snap_dist_m - 5.0).abs() < 1e-3);
        // Long edge (> 25 m) emits both endpoints.
        assert!(cands.iter().any(|c| c.node == 0));
        assert!(cands.iter().any(|c| c.node == 1));
    }

    #[test]
    fn disconnected_component_and_rail_ignored_and_unsnapped_honest_z() {
        // Main component: 0(0,20,10) <-> 1(100,20,12) <-> 2(200,20,14)  [all paved]
        // Disconnected tiny island right next to click: 3(50,0,0) <-> 4(60,0,0)
        // Rail node attached to main component right at click: 5(50,5,0) <-> 0, class=TUNNEL + FLAG_RAIL
        let nodes = vec![
            (0.0, 20.0, 10.0, vec![1 << 1, 5 << 1]),
            (100.0, 20.0, 12.0, vec![0 << 1, 2 << 1]),
            (200.0, 20.0, 14.0, vec![1 << 1]),
            (50.0, 0.0, 0.0, vec![4 << 1]),
            (60.0, 0.0, 0.0, vec![3 << 1]),
            (50.0, 5.0, 0.0, vec![0 << 1]),
        ];
        let classes = vec![
            ROAD_CLASS_PAVED,
            ROAD_CLASS_PAVED,
            ROAD_CLASS_PAVED,
            ROAD_CLASS_PAVED,
            ROAD_CLASS_PAVED,
            ROAD_CLASS_TUNNEL,
        ];
        let flags = vec![0, 0, 0, 0, 0, FLAG_RAIL];
        let g = RoadGraph::from_raw_nodes(nodes, vec![])
            .unwrap()
            .with_node_meta(classes, flags);
        assert_eq!(g.main_component_size(), 4);
        assert!(g.is_rail_node(5));

        // Click at (50, 2): disconnected island (2 m) and rail node (3 m) must both be ignored.
        let picked = g.nearest_node(50.0, 2.0).unwrap();
        assert!(
            picked == 0 || picked == 1,
            "expected main-component street node, got {picked}"
        );

        // Out-of-range anchor (> 500 m) with z=None inherits neighboring finite Z (no Z=0 cliff),
        // marks snapped_to_graph=false, lists unsnapped leg, and records zero fake paved_m.
        let partial = g
            .snap_route(
                &[
                    RouteAnchor { x: 0.0, y: 20.0, z: None, name: Some("Start".into()) },
                    RouteAnchor { x: 200.0, y: 20.0, z: None, name: Some("Mid".into()) },
                    RouteAnchor { x: 2000.0, y: 20.0, z: None, name: Some("Sea".into()) },
                ],
                false,
            )
            .unwrap();
        assert!(!partial.snapped_to_graph);
        assert_eq!(partial.unsnapped_legs, vec![1]);
        assert_eq!(partial.leg_geom_offsets.len(), 3);
        // Each 100 m horizontal segment climbs 2 m in Z -> sqrt(100^2 + 2^2) * 2 ≈ 200.04 m.
        assert!(
            (partial.surface.total_m() - 200.04).abs() < 0.05,
            "surface total = {}",
            partial.surface.total_m()
        );
        assert!(
            (partial.geometry.last().unwrap().z - 14.0).abs() < 1e-3,
            "unsnapped point should inherit neighbor Z=14.0, got {}",
            partial.geometry.last().unwrap().z
        );
    }

    #[test]
    fn service_or_alley_penalty_and_snap_bias() {
        // Street path: 0(0,0) <-> 1(100,20) <-> 2(200,0)  (~204 m, normal street)
        // Alley shortcut: 0(0,0) <-> 3(100,0) <-> 2(200,0) (200 m, node 3 has FLAG_SERVICE_OR_ALLEY)
        // Dirt edge: 2(200,0) <-> 4(300,0) (class DIRT + FLAG_SERVICE_OR_ALLEY -> NOT penalized)
        let nodes = vec![
            (0.0, 0.0, 0.0, vec![1 << 1, 3 << 1]),
            (100.0, 20.0, 0.0, vec![0 << 1, 2 << 1]),
            (200.0, 0.0, 0.0, vec![1 << 1, 3 << 1, 4 << 1]),
            (100.0, 0.0, 0.0, vec![0 << 1, 2 << 1]),
            (300.0, 0.0, 0.0, vec![2 << 1]),
        ];
        let classes = vec![
            ROAD_CLASS_PAVED,
            ROAD_CLASS_PAVED,
            ROAD_CLASS_PAVED,
            ROAD_CLASS_PAVED,
            ROAD_CLASS_DIRT,
        ];
        let flags = vec![0, 0, 0, FLAG_SERVICE_OR_ALLEY, FLAG_SERVICE_OR_ALLEY];
        let g = RoadGraph::from_raw_nodes(nodes, vec![])
            .unwrap()
            .with_node_meta(classes, flags);

        // Route avoids parking-lot/alley shortcut node 3 despite slightly shorter raw length.
        assert_eq!(g.astar(0, 2), Some(vec![0, 1, 2]));

        // Snap bias (+15 m) prefers street node 1 when clicking closer to alley edge 0-3 (5 m)
        // vs street edge 0-1 (14 m) — within +12 m of best_d_edge.
        let cands = g.snap_candidates(100.0, 5.0, 100.0, 4);
        assert_eq!(cands[0].node, 1, "expected street node 1 to beat biased alley, got {cands:?}");
        assert!(cands.iter().any(|c| c.node == 3 && (c.bias_m - 15.0).abs() < 1e-3));
    }

    #[test]
    fn snap_edge_candidates_with_options_preserves_dirt_and_non_highway() {
        // Stack 3 closer highway edges (y = 0, 2, 4) and 1 dirt trail (y = 20) within 40 m window,
        // connected into a single component via cross-links at x = 0.
        let nodes = vec![
            (0.0, 0.0, 0.0, vec![1 << 1, 2 << 1]),
            (200.0, 0.0, 0.0, vec![0 << 1]),
            (0.0, 2.0, 0.0, vec![3 << 1, 0 << 1, 4 << 1]),
            (200.0, 2.0, 0.0, vec![2 << 1]),
            (0.0, 4.0, 0.0, vec![5 << 1, 2 << 1, 6 << 1]),
            (200.0, 4.0, 0.0, vec![4 << 1]),
            (0.0, 20.0, 0.0, vec![7 << 1, 4 << 1]),
            (200.0, 20.0, 0.0, vec![6 << 1]),
        ];
        let g = RoadGraph::from_raw_nodes(nodes, vec![])
            .unwrap()
            .with_node_classes(vec![
                ROAD_CLASS_HIGHWAY,
                ROAD_CLASS_HIGHWAY,
                ROAD_CLASS_HIGHWAY,
                ROAD_CLASS_HIGHWAY,
                ROAD_CLASS_HIGHWAY,
                ROAD_CLASS_HIGHWAY,
                ROAD_CLASS_DIRT,
                ROAD_CLASS_DIRT,
            ]);

        let prefer_dirt = RoutingOptions {
            surface_preference: SurfacePreference::PreferDirt,
            ..Default::default()
        };
        let cands = g.snap_edge_candidates_with_options(100.0, 0.0, 100.0, 2, &prefer_dirt);
        assert_eq!(cands.len(), 2);
        let dirt_cand = cands.iter().find(|c| c.u == 6 && c.v == 7);
        assert!(dirt_cand.is_some(), "expected dirt candidate preserved: {cands:?}");
        assert_eq!(dirt_cand.unwrap().bias_m, 0.0);

        let avoid_hw = RoutingOptions {
            highway_penalty: 3.0,
            ..Default::default()
        };
        let hw_cands = g.snap_edge_candidates_with_options(100.0, 0.0, 100.0, 2, &avoid_hw);
        assert!(
            hw_cands.iter().any(|c| c.u == 6 && c.v == 7),
            "expected non-highway candidate preserved under highway_penalty > 1.5: {hw_cands:?}"
        );
    }
}
