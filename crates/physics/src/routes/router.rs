//! Unified edge-cost model, Viterbi DP chain selection, multi-target / single-target A*,
//! and mid-edge route snapping with `LegEmitter`.

use std::collections::{HashMap, HashSet};

use super::geometry::{
    build_profile_samples, compute_path_stats, cumulative_distances_3d,
    decimate_to_waypoints_with_anchors, dist_2d_coords, dist_3d, edge_length_m,
    point_to_segment_dist_t_2d, polyline_len_3d, push_dedup, push_surface_span,
    slice_endpoints_dir,
};
use super::graph::RoadGraph;
use super::types::{
    grid_cell, undirected_edge_key, AStarScratch, AStarState, BikeKind, EdgeSnapCandidate,
    EndpointOption, LegRoute, RoadClass, RouteAnchor, RoutePoint, RouteWarning, RouteWarningKind,
    RoutingOptions, SnappedRoute, SurfaceBreakdown, SurfacePreference, SurfaceSpan,
    DEFAULT_PROFILE_SAMPLES, DEFAULT_WP_HEADING_DEG, DEFAULT_WP_MAX_SPACING_M,
    DEFAULT_WP_MIN_SPACING_M, DERELICT_SPAN_PENALTY, ENDPOINT_EPS_M, NON_BIKE_LANE_PENALTY,
    PREFER_DIRT_PAVED_PENALTY, PREFER_PAVED_DIRT_PENALTY, RAIL_EDGE_PENALTY, SNAP_MAX_DIST_M,
    STUNT_JUMP_DERELICT_SUPPRESS_M, STUNT_JUMP_WARN_RADIUS_M, UTURN_DOT_THRESHOLD,
    VITERBI_K_LONG, VITERBI_K_SHORT, VITERBI_LONG_ROUTE_ANCHORS,
};

/// Unified edge penalty model shared across A* expansion, Viterbi DP, and direct sub-edge costing.
struct EdgeCostModel<'a> {
    surface_preference: SurfacePreference,
    highway_penalty: f32,
    oneway_penalty: f32,
    alley_penalty: f32,
    backtrack_penalty: f32,
    earlier_leg_backtrack_penalty: f32,
    uturn_penalty_m: f32,
    avoid_stunt_jumps: bool,
    prefer_bike_lanes: bool,
    prev_leg_edges: Option<&'a HashSet<u64>>,
    earlier_leg_edges: Option<&'a HashSet<u64>>,
    start_node: Option<usize>,
    prev_arrival_dir: Option<(f32, f32)>,
}

impl<'a> EdgeCostModel<'a> {
    fn new(
        options: RoutingOptions,
        prev_leg_edges: Option<&'a HashSet<u64>>,
        earlier_leg_edges: Option<&'a HashSet<u64>>,
        start_node: Option<usize>,
        prev_arrival_dir: Option<(f32, f32)>,
    ) -> Self {
        let opts = options.sanitized();
        let mut highway_penalty = opts.highway_penalty as f32;
        if opts.surface_preference == SurfacePreference::PreferDirt {
            highway_penalty = highway_penalty.max(PREFER_DIRT_PAVED_PENALTY);
        }
        let backtrack_penalty = opts.backtrack_penalty as f32;
        let earlier_leg_backtrack_penalty = 1.0 + (backtrack_penalty - 1.0) * 0.3;
        Self {
            surface_preference: opts.surface_preference,
            highway_penalty,
            oneway_penalty: opts.oneway_penalty as f32,
            alley_penalty: opts.alley_penalty as f32,
            backtrack_penalty,
            earlier_leg_backtrack_penalty,
            uturn_penalty_m: opts.uturn_penalty_m as f32,
            avoid_stunt_jumps: opts.avoid_stunt_jumps,
            prefer_bike_lanes: opts.prefer_bike_lanes,
            prev_leg_edges,
            earlier_leg_edges,
            start_node,
            prev_arrival_dir,
        }
    }

    fn with_start(&self, start_node: Option<usize>, prev_arrival_dir: Option<(f32, f32)>) -> Self {
        Self {
            surface_preference: self.surface_preference,
            highway_penalty: self.highway_penalty,
            oneway_penalty: self.oneway_penalty,
            alley_penalty: self.alley_penalty,
            backtrack_penalty: self.backtrack_penalty,
            earlier_leg_backtrack_penalty: self.earlier_leg_backtrack_penalty,
            uturn_penalty_m: self.uturn_penalty_m,
            avoid_stunt_jumps: self.avoid_stunt_jumps,
            prefer_bike_lanes: self.prefer_bike_lanes,
            prev_leg_edges: self.prev_leg_edges,
            earlier_leg_edges: self.earlier_leg_edges,
            start_node,
            prev_arrival_dir,
        }
    }

    #[inline]
    fn step_multiplier(&self, graph: &RoadGraph, u: u32, v: u32, is_reverse_oneway: bool) -> f32 {
        let mut mult = 1.0f32;
        if is_reverse_oneway {
            mult *= self.oneway_penalty;
        }
        if self.avoid_stunt_jumps && graph.is_derelict_span(u, v) {
            mult *= DERELICT_SPAN_PENALTY;
        }
        let bike_kind = graph.edge_bike_kind(u, v);
        match graph.edge_class_typed(u, v) {
            RoadClass::Rail => {
                mult *= RAIL_EDGE_PENALTY;
            }
            RoadClass::Paved | RoadClass::Tunnel => {
                if self.surface_preference == SurfacePreference::PreferDirt {
                    mult *= PREFER_DIRT_PAVED_PENALTY;
                }
            }
            RoadClass::Dirt => {
                if self.surface_preference == SurfacePreference::PreferPaved {
                    mult *= PREFER_PAVED_DIRT_PENALTY;
                }
            }
            RoadClass::Highway => {
                // Bike-designated highway/expressway corridors override `avoid_highways`,
                // while paved bike lanes still respect `PreferDirt`.
                if bike_kind.is_none() {
                    mult *= self.highway_penalty;
                } else if self.surface_preference == SurfacePreference::PreferDirt
                    && !matches!(bike_kind, Some(BikeKind::UnpavedTrail))
                {
                    mult *= PREFER_DIRT_PAVED_PENALTY;
                }
            }
            RoadClass::Water => {}
        }
        if self.prefer_bike_lanes && graph.has_bike_meta() && bike_kind.is_none() {
            mult *= NON_BIKE_LANE_PENALTY;
        }
        if graph.is_penalized_service_alley(u, v) {
            mult *= self.alley_penalty;
        }
        let ukey = undirected_edge_key(u, v);
        if self.prev_leg_edges.is_some_and(|s| s.contains(&ukey)) {
            mult *= self.backtrack_penalty;
        } else if self.earlier_leg_edges.is_some_and(|s| s.contains(&ukey)) {
            mult *= self.earlier_leg_backtrack_penalty;
        }
        mult
    }

    #[inline]
    fn step_cost(
        &self,
        graph: &RoadGraph,
        u: u32,
        v: u32,
        base_cost: f32,
        is_reverse_oneway: bool,
    ) -> f32 {
        let mut step_cost = base_cost * self.step_multiplier(graph, u, v, is_reverse_oneway);
        if self.start_node == Some(u as usize) {
            if let Some((dx, dy)) = self.prev_arrival_dir {
                if let Some((ox, oy)) = graph.edge_departure_dir(u, v) {
                    if dx * ox + dy * oy < UTURN_DOT_THRESHOLD {
                        step_cost += self.uturn_penalty_m;
                    }
                }
            }
        }
        step_cost
    }

    fn directed_cost_per_m(&self, graph: &RoadGraph, from: u32, to: u32, edge_len_m: f64) -> f32 {
        let e_start = graph.edge_offsets[from as usize] as usize;
        let e_end = graph.edge_offsets[from as usize + 1] as usize;
        let mut base_cost = f32::INFINITY;
        let mut is_reverse_oneway = false;
        for &e in &graph.edges[e_start..e_end] {
            if e.to == to {
                base_cost = e.cost;
                is_reverse_oneway = e.is_reverse_oneway;
                break;
            }
        }
        if !base_cost.is_finite() {
            return f32::INFINITY;
        }
        let base_mult = if edge_len_m > 1e-6 {
            base_cost / (edge_len_m as f32)
        } else {
            1.0
        };
        base_mult * self.step_multiplier(graph, from, to, is_reverse_oneway)
    }
}

#[derive(Debug, Clone, Copy)]
struct OpenWarningSpan {
    idx: usize,
    sum_wx: f64,
    sum_wy: f64,
    total_w: f64,
}

#[derive(Debug, Default)]
struct WarningTracker {
    open_derelict: Option<OpenWarningSpan>,
    open_drawbridge: Option<OpenWarningSpan>,
}

impl WarningTracker {
    fn reset(&mut self) {
        self.open_derelict = None;
        self.open_drawbridge = None;
    }

    #[allow(clippy::too_many_arguments)]
    fn push_segment(
        &mut self,
        warnings: &mut Vec<RouteWarning>,
        is_derelict: bool,
        is_drawbridge: bool,
        start_m: f64,
        end_m: f64,
        mx: f32,
        my: f32,
    ) {
        update_warning_span(
            warnings,
            &mut self.open_derelict,
            RouteWarningKind::DerelictBridgeGap,
            is_derelict,
            start_m,
            end_m,
            mx,
            my,
        );
        update_warning_span(
            warnings,
            &mut self.open_drawbridge,
            RouteWarningKind::Drawbridge,
            is_drawbridge,
            start_m,
            end_m,
            mx,
            my,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn update_warning_span(
    warnings: &mut Vec<RouteWarning>,
    slot: &mut Option<OpenWarningSpan>,
    kind: RouteWarningKind,
    active: bool,
    start_m: f64,
    end_m: f64,
    mx: f32,
    my: f32,
) {
    if !active || !end_m.is_finite() || !start_m.is_finite() || end_m <= start_m {
        *slot = None;
        return;
    }
    let seg_len = (end_m - start_m).max(1e-3);
    if let Some(span) = slot.as_mut() {
        if (start_m - warnings[span.idx].end_m).abs() <= 1.0 {
            warnings[span.idx].end_m = end_m;
            span.sum_wx += (mx as f64) * seg_len;
            span.sum_wy += (my as f64) * seg_len;
            span.total_w += seg_len;
            warnings[span.idx].x = (span.sum_wx / span.total_w) as f32;
            warnings[span.idx].y = (span.sum_wy / span.total_w) as f32;
            return;
        }
    }
    let idx = warnings.len();
    warnings.push(RouteWarning {
        kind,
        start_m,
        end_m,
        x: mx,
        y: my,
        label: kind.label().to_string(),
    });
    *slot = Some(OpenWarningSpan {
        idx,
        sum_wx: (mx as f64) * seg_len,
        sum_wy: (my as f64) * seg_len,
        total_w: seg_len,
    });
}

fn warning_kind_rank(kind: RouteWarningKind) -> u8 {
    match kind {
        RouteWarningKind::DerelictBridgeGap => 0,
        RouteWarningKind::Drawbridge => 1,
        RouteWarningKind::StuntJump => 2,
    }
}

fn sort_warnings(warnings: &mut [RouteWarning]) {
    warnings.sort_by(|a, b| {
        a.start_m
            .total_cmp(&b.start_m)
            .then_with(|| warning_kind_rank(a.kind).cmp(&warning_kind_rank(b.kind)))
    });
}

fn midpoint_xy_slice(slice: &[[f32; 3]]) -> (f32, f32) {
    if slice.is_empty() {
        return (0.0, 0.0);
    }
    if slice.len() == 1 {
        return (slice[0][0], slice[0][1]);
    }
    let first = slice[0];
    let last = slice[slice.len() - 1];
    ((first[0] + last[0]) * 0.5, (first[1] + last[1]) * 0.5)
}

/// Accumulates deduplicated geometry points, surface spans, traversed edges, warnings, and
/// arrival heading across Direct, Exit, and Entry sub-edge slices within a leg.
struct LegEmitter<'a> {
    graph: &'a RoadGraph,
    geometry: &'a mut Vec<RoutePoint>,
    surface: &'a mut SurfaceBreakdown,
    surface_spans: &'a mut Vec<SurfaceSpan>,
    surface_cursor_m: &'a mut f64,
    warnings: &'a mut Vec<RouteWarning>,
    warning_tracker: &'a mut WarningTracker,
    leg_edges: HashSet<u64>,
    arrival_dir: Option<(f32, f32)>,
}

impl<'a> LegEmitter<'a> {
    fn emit_slice(
        &mut self,
        edge_u: u32,
        edge_v: u32,
        slice: &[[f32; 3]],
        record_surface: bool,
    ) {
        for &pt in slice {
            push_dedup(
                self.geometry,
                RoutePoint {
                    x: pt[0],
                    y: pt[1],
                    z: pt[2],
                },
            );
        }
        if record_surface && edge_u != edge_v {
            self.leg_edges.insert(undirected_edge_key(edge_u, edge_v));
            let seg_len = polyline_len_3d(slice);
            let class = self.graph.edge_class(edge_u, edge_v);
            let seg_start = *self.surface_cursor_m;
            push_surface_span(
                self.surface,
                self.surface_spans,
                self.surface_cursor_m,
                class,
                seg_len,
            );
            let seg_end = *self.surface_cursor_m;
            if seg_end > seg_start {
                let (mx, my) = midpoint_xy_slice(slice);
                self.warning_tracker.push_segment(
                    self.warnings,
                    self.graph.is_derelict_span(edge_u, edge_v),
                    self.graph.is_drawbridge(edge_u, edge_v),
                    seg_start,
                    seg_end,
                    mx,
                    my,
                );
            }
            let (_, arr_dir) = slice_endpoints_dir(slice);
            if arr_dir.is_some() {
                self.arrival_dir = arr_dir;
            }
        }
    }

    fn emit_mid_path(&mut self, mid_path: &[usize]) {
        if mid_path.len() < 2 {
            return;
        }
        for pair in mid_path.windows(2) {
            let eu = pair[0] as u32;
            let ev = pair[1] as u32;
            self.leg_edges.insert(undirected_edge_key(eu, ev));
            let seg_len = edge_length_m(&self.graph.nodes, &self.graph.shapes, eu, ev) as f64;
            let class = self.graph.edge_class(eu, ev);
            let seg_start = *self.surface_cursor_m;
            push_surface_span(
                self.surface,
                self.surface_spans,
                self.surface_cursor_m,
                class,
                seg_len,
            );
            let seg_end = *self.surface_cursor_m;
            if seg_end > seg_start {
                let nu = self.graph.nodes[eu as usize];
                let nv = self.graph.nodes[ev as usize];
                self.warning_tracker.push_segment(
                    self.warnings,
                    self.graph.is_derelict_span(eu, ev),
                    self.graph.is_drawbridge(eu, ev),
                    seg_start,
                    seg_end,
                    (nu.x + nv.x) * 0.5,
                    (nu.y + nv.y) * 0.5,
                );
            }
        }
        let prev = mid_path[mid_path.len() - 2] as u32;
        let last = mid_path[mid_path.len() - 1] as u32;
        if let Some(arr) = self.graph.edge_arrival_dir(prev, last) {
            self.arrival_dir = Some(arr);
        }
        self.graph.expand_path(mid_path, self.geometry);
    }

    fn emit_point(&mut self, pos: [f32; 3]) {
        push_dedup(
            self.geometry,
            RoutePoint {
                x: pos[0],
                y: pos[1],
                z: pos[2],
            },
        );
    }
}

impl RoadGraph {
    /// Snap anchors onto the road graph using true mid-edge polyline splitting with multi-candidate
    /// Viterbi DP, exact sub-edge cost comparison (direct slice vs routing around endpoints),
    /// curved shape expansion, scoped backtrack/U-turn penalties, and exact surface breakdowns.
    pub fn snap_route(
        &self,
        anchors: &[RouteAnchor],
        loop_route: bool,
    ) -> Result<SnappedRoute, String> {
        self.snap_route_with_options(anchors, loop_route, RoutingOptions::default())
    }

    /// Snap anchors onto the road graph using true mid-edge polyline splitting with multi-candidate
    /// Viterbi DP and configurable, admissible [`RoutingOptions`] (all multipliers sanitized >= 1.0).
    pub fn snap_route_with_options(
        &self,
        anchors: &[RouteAnchor],
        loop_route: bool,
        options: RoutingOptions,
    ) -> Result<SnappedRoute, String> {
        if anchors.is_empty() {
            return Err("at least one anchor is required".to_string());
        }
        let options = options.sanitized();

        let k_limit = if anchors.len() <= VITERBI_LONG_ROUTE_ANCHORS {
            VITERBI_K_SHORT
        } else {
            VITERBI_K_LONG
        };

        let cand_sets: Vec<Vec<EdgeSnapCandidate>> = anchors
            .iter()
            .map(|a| {
                if self.edges.is_empty() {
                    self.nearest_vertex_within(a.x, a.y, SNAP_MAX_DIST_M)
                        .map(|node| {
                            let n = self.nodes[node];
                            vec![EdgeSnapCandidate {
                                edge_id: None,
                                u: node,
                                v: node,
                                proj_pos: [n.x, n.y, n.z],
                                dist_from_u: 0.0,
                                dist_to_v: 0.0,
                                snap_dist_m: dist_2d_coords(a.x, a.y, n.x, n.y) as f64,
                                bias_m: 0.0,
                            }]
                        })
                        .unwrap_or_default()
                } else {
                    self.snap_edge_candidates_with_options(
                        a.x,
                        a.y,
                        SNAP_MAX_DIST_M,
                        k_limit,
                        &options,
                    )
                }
            })
            .collect();

        let mut scratch = AStarScratch::new(self.nodes.len());
        let chosen_cands =
            self.select_viterbi_edge_chain(anchors, &cand_sets, loop_route, options, &mut scratch);

        let snapped_anchors: Vec<RouteAnchor> = anchors
            .iter()
            .zip(chosen_cands.iter())
            .map(|(a, cand_opt)| {
                if let Some(c) = cand_opt {
                    RouteAnchor {
                        x: c.proj_pos[0],
                        y: c.proj_pos[1],
                        z: Some(c.proj_pos[2]),
                        name: a.name.clone(),
                    }
                } else {
                    a.clone()
                }
            })
            .collect();

        let mut geometry: Vec<RoutePoint> = Vec::new();
        let mut leg_geom_offsets: Vec<usize> = vec![0; anchors.len()];
        let mut unsnapped_legs: Vec<usize> = Vec::new();
        let mut surface = SurfaceBreakdown::default();
        let mut surface_spans: Vec<SurfaceSpan> = Vec::new();
        let mut surface_cursor_m = 0.0f64;
        let mut warnings: Vec<RouteWarning> = Vec::new();
        let mut warning_tracker = WarningTracker::default();

        if anchors.len() == 1 {
            let a = &snapped_anchors[0];
            let z = a.z.filter(|z| z.is_finite()).unwrap_or(0.0);
            geometry.push(RoutePoint { x: a.x, y: a.y, z });
            leg_geom_offsets[0] = 0;
        } else {
            let mut legs: Vec<(usize, usize)> = Vec::with_capacity(anchors.len());
            for i in 0..(anchors.len() - 1) {
                legs.push((i, i + 1));
            }
            if loop_route {
                legs.push((anchors.len() - 1, 0));
            }

            let mut prev_leg_edges: HashSet<u64> = HashSet::new();
            let mut earlier_leg_edges: HashSet<u64> = HashSet::new();
            let mut prev_arrival_dir: Option<(f32, f32)> = None;

            for (leg_idx, (i, j)) in legs.into_iter().enumerate() {
                let is_closing = loop_route && j == 0;
                let mut routed = false;
                if let (Some(cand_a), Some(cand_b)) = (chosen_cands[i], chosen_cands[j]) {
                    let prev_opt = (!prev_leg_edges.is_empty()).then_some(&prev_leg_edges);
                    let earlier_opt = if is_closing && !earlier_leg_edges.is_empty() {
                        Some(&earlier_leg_edges)
                    } else {
                        None
                    };
                    let cost_model =
                        EdgeCostModel::new(options, prev_opt, earlier_opt, None, prev_arrival_dir);

                    if let Some(leg_route) =
                        self.route_edge_pair(&mut scratch, &cand_a, &cand_b, &cost_model)
                    {
                        if i == 0 && geometry.is_empty() {
                            leg_geom_offsets[0] = 0;
                        }

                        let mut emitter = LegEmitter {
                            graph: self,
                            geometry: &mut geometry,
                            surface: &mut surface,
                            surface_spans: &mut surface_spans,
                            surface_cursor_m: &mut surface_cursor_m,
                            warnings: &mut warnings,
                            warning_tracker: &mut warning_tracker,
                            leg_edges: HashSet::new(),
                            arrival_dir: prev_arrival_dir,
                        };

                        match leg_route {
                            LegRoute::Direct {
                                edge_u,
                                edge_v,
                                start_arc_m,
                                end_arc_m,
                            } => {
                                let slice = if edge_u == edge_v {
                                    vec![cand_a.proj_pos]
                                } else {
                                    self.slice_edge_polyline(
                                        edge_u as usize,
                                        edge_v as usize,
                                        start_arc_m,
                                        end_arc_m,
                                    )
                                };
                                let record = (end_arc_m - start_arc_m).abs() > ENDPOINT_EPS_M;
                                emitter.emit_slice(edge_u, edge_v, &slice, record);
                            }
                            LegRoute::ViaGraph {
                                mut exit,
                                mid_path,
                                mut enter,
                            } => {
                                let mut mid_start = 0usize;
                                let mut mid_end = mid_path.len();

                                // Trim redundant immediate bounce-back onto e_a or e_b when
                                // exit_node / enter_node are adjacent along the source/target edge.
                                if exit.dist_m > ENDPOINT_EPS_M && cand_a.edge_id.is_some() {
                                    let other_a = if exit.node == cand_a.u {
                                        cand_a.v
                                    } else {
                                        cand_a.u
                                    };
                                    if mid_end - mid_start >= 2
                                        && mid_path[mid_start + 1] == other_a
                                    {
                                        exit = EndpointOption {
                                            node: other_a,
                                            arc_m: if other_a == cand_a.u {
                                                0.0
                                            } else {
                                                cand_a.dist_from_u + cand_a.dist_to_v
                                            },
                                            dist_m: if other_a == cand_a.u {
                                                cand_a.dist_from_u
                                            } else {
                                                cand_a.dist_to_v
                                            },
                                        };
                                        mid_start += 1;
                                    }
                                }
                                if enter.dist_m > ENDPOINT_EPS_M && cand_b.edge_id.is_some() {
                                    let other_b = if enter.node == cand_b.u {
                                        cand_b.v
                                    } else {
                                        cand_b.u
                                    };
                                    if mid_end - mid_start >= 2
                                        && mid_path[mid_end - 2] == other_b
                                    {
                                        enter = EndpointOption {
                                            node: other_b,
                                            arc_m: if other_b == cand_b.u {
                                                0.0
                                            } else {
                                                cand_b.dist_from_u + cand_b.dist_to_v
                                            },
                                            dist_m: if other_b == cand_b.u {
                                                cand_b.dist_from_u
                                            } else {
                                                cand_b.dist_to_v
                                            },
                                        };
                                        mid_end -= 1;
                                    }
                                }

                                // 1. Exit sub-slice: A.proj_pos -> exit.node
                                if exit.dist_m > ENDPOINT_EPS_M && cand_a.edge_id.is_some() {
                                    let exit_slice = self.slice_edge_polyline(
                                        cand_a.u,
                                        cand_a.v,
                                        cand_a.dist_from_u,
                                        exit.arc_m,
                                    );
                                    emitter.emit_slice(
                                        cand_a.u as u32,
                                        cand_a.v as u32,
                                        &exit_slice,
                                        true,
                                    );
                                } else {
                                    emitter.emit_point(cand_a.proj_pos);
                                }

                                // 2. Intermediate A* edges
                                emitter.emit_mid_path(&mid_path[mid_start..mid_end]);

                                // 3. Entry sub-slice: enter.node -> B.proj_pos
                                if enter.dist_m > ENDPOINT_EPS_M && cand_b.edge_id.is_some() {
                                    let enter_slice = self.slice_edge_polyline(
                                        cand_b.u,
                                        cand_b.v,
                                        enter.arc_m,
                                        cand_b.dist_from_u,
                                    );
                                    emitter.emit_slice(
                                        cand_b.u as u32,
                                        cand_b.v as u32,
                                        &enter_slice,
                                        true,
                                    );
                                } else {
                                    emitter.emit_point(cand_b.proj_pos);
                                }
                            }
                        }

                        let LegEmitter {
                            leg_edges,
                            arrival_dir,
                            ..
                        } = emitter;
                        earlier_leg_edges.extend(prev_leg_edges.drain());
                        prev_leg_edges = leg_edges;
                        prev_arrival_dir = arrival_dir;
                        if j != 0 {
                            leg_geom_offsets[j] = geometry.len().saturating_sub(1);
                        }
                        routed = true;
                    }
                }
                if !routed {
                    unsnapped_legs.push(leg_idx);
                    prev_arrival_dir = None;
                    warning_tracker.reset();
                    earlier_leg_edges.extend(prev_leg_edges.drain());

                    let a = &snapped_anchors[i];
                    let b = &snapped_anchors[j];
                    let last_z = geometry.last().map(|p| p.z).filter(|z| z.is_finite());
                    let za = a
                        .z
                        .filter(|z| z.is_finite())
                        .or_else(|| b.z.filter(|z| z.is_finite()))
                        .or(last_z)
                        .unwrap_or(0.0);
                    let zb = b
                        .z
                        .filter(|z| z.is_finite())
                        .or_else(|| a.z.filter(|z| z.is_finite()))
                        .or(last_z)
                        .unwrap_or(za);
                    let pa = RoutePoint {
                        x: a.x,
                        y: a.y,
                        z: za,
                    };
                    let pb = RoutePoint {
                        x: b.x,
                        y: b.y,
                        z: zb,
                    };
                    if i == 0 && geometry.is_empty() {
                        leg_geom_offsets[0] = 0;
                    }
                    push_dedup(&mut geometry, pa);
                    push_dedup(&mut geometry, pb);
                    if j != 0 {
                        leg_geom_offsets[j] = geometry.len().saturating_sub(1);
                    }
                    // Advance cursor so subsequent surface_spans align with total distance,
                    // without falsely attributing unsnapped chords to ROAD_CLASS_PAVED.
                    let chord_m = dist_3d(pa, pb) as f64;
                    if chord_m.is_finite() && chord_m > 0.0 {
                        surface_cursor_m += chord_m;
                    }
                }
            }
        }

        let snapped_to_graph =
            unsnapped_legs.is_empty() && chosen_cands.iter().all(|c| c.is_some());
        let waypoints = decimate_to_waypoints_with_anchors(
            &geometry,
            &leg_geom_offsets,
            DEFAULT_WP_MIN_SPACING_M as f32,
            DEFAULT_WP_MAX_SPACING_M as f32,
            DEFAULT_WP_HEADING_DEG as f32,
        );
        let (total_distance_m, elev_gain_m) = compute_path_stats(&geometry);
        let profile_samples = build_profile_samples(&geometry, DEFAULT_PROFILE_SAMPLES);
        let geom_pts: Vec<[f32; 3]> = geometry.iter().map(|p| [p.x, p.y, p.z]).collect();
        let cum_dist = cumulative_distances_3d(&geom_pts);
        self.append_stunt_jump_warnings(&geometry, &cum_dist, &mut warnings);
        sort_warnings(&mut warnings);

        Ok(SnappedRoute {
            anchors: snapped_anchors,
            waypoints,
            geometry,
            total_distance_m,
            elev_gain_m,
            profile_samples,
            surface,
            surface_spans,
            leg_geom_offsets,
            snapped_to_graph,
            unsnapped_legs,
            warnings,
            routing: options,
        })
    }

    /// Audit an arbitrary saved route geometry against the loaded graph for derelict bridge gaps,
    /// drawbridges, and nearby stunt jumps without modifying the route on disk.
    pub fn compute_route_warnings(&self, geometry: &[RoutePoint]) -> Vec<RouteWarning> {
        if geometry.len() < 2 {
            return Vec::new();
        }
        let geom_pts: Vec<[f32; 3]> = geometry.iter().map(|p| [p.x, p.y, p.z]).collect();
        let cum_dist = cumulative_distances_3d(&geom_pts);
        let mut warnings = Vec::new();
        let mut tracker = WarningTracker::default();

        if self.has_node_flags() && !self.valid_edges.is_empty() {
            const MAX_MATCH_XY_M: f64 = 15.0;
            const MAX_MATCH_Z_M: f32 = 8.0;
            const CHUNK_LEN_M: f64 = 15.0;
            let mut seen_edges = HashSet::new();

            for seg in 0..(geometry.len() - 1) {
                let a = geometry[seg];
                let b = geometry[seg + 1];
                let s0 = cum_dist[seg];
                let s1 = cum_dist[seg + 1];
                let seg_len = s1 - s0;
                if !seg_len.is_finite() || seg_len <= 1e-3 {
                    continue;
                }
                let steps = ((seg_len / CHUNK_LEN_M).ceil() as usize).max(1);
                for k in 0..steps {
                    let t0 = k as f64 / steps as f64;
                    let t1 = (k + 1) as f64 / steps as f64;
                    let tm = ((t0 + t1) * 0.5) as f32;
                    let mx = a.x + (b.x - a.x) * tm;
                    let my = a.y + (b.y - a.y) * tm;
                    let mz = a.z + (b.z - a.z) * tm;
                    if !mx.is_finite() || !my.is_finite() || !mz.is_finite() {
                        tracker.reset();
                        continue;
                    }
                    let (cx, cy) = grid_cell(mx, my);
                    seen_edges.clear();
                    let mut best: Option<(u32, u32, f64)> = None;
                    for dy in -1..=1 {
                        for dx in -1..=1 {
                            let Some(bucket) = self.edge_grid.get(&(cx + dx, cy + dy)) else {
                                continue;
                            };
                            for &edge_idx in bucket {
                                if !seen_edges.insert(edge_idx) {
                                    continue;
                                }
                                let edge = self.valid_edges[edge_idx as usize];
                                let proj = self.edge_project_point(edge, mx, my);
                                if proj.d_2d <= MAX_MATCH_XY_M
                                    && (proj.proj_pos[2] - mz).abs() <= MAX_MATCH_Z_M
                                    && best.is_none_or(|(_, _, bd)| proj.d_2d < bd)
                                {
                                    best = Some((edge.u, edge.v, proj.d_2d));
                                }
                            }
                        }
                    }
                    let sub_start = s0 + t0 * seg_len;
                    let sub_end = s0 + t1 * seg_len;
                    if let Some((u, v, _)) = best {
                        tracker.push_segment(
                            &mut warnings,
                            self.is_derelict_span(u, v),
                            self.is_drawbridge(u, v),
                            sub_start,
                            sub_end,
                            mx,
                            my,
                        );
                    } else {
                        tracker.reset();
                    }
                }
            }
        }

        self.append_stunt_jump_warnings(geometry, &cum_dist, &mut warnings);
        sort_warnings(&mut warnings);
        warnings
    }

    fn append_stunt_jump_warnings(
        &self,
        geometry: &[RoutePoint],
        cum_dist: &[f64],
        warnings: &mut Vec<RouteWarning>,
    ) {
        if self.stunt_jumps.is_empty() || geometry.len() < 2 || cum_dist.len() != geometry.len() {
            return;
        }
        let derelict_spans: Vec<(f64, f64, f32, f32)> = warnings
            .iter()
            .filter(|w| w.kind == RouteWarningKind::DerelictBridgeGap)
            .map(|w| (w.start_m, w.end_m, w.x, w.y))
            .collect();

        let warn_r = STUNT_JUMP_WARN_RADIUS_M as f32;
        let suppress_r = STUNT_JUMP_DERELICT_SUPPRESS_M;

        for &[jx, jy, _jz] in &self.stunt_jumps {
            if !jx.is_finite() || !jy.is_finite() {
                continue;
            }
            let mut active_pass: Option<(f32, f64, f32, f32)> = None;
            let flush_pass = |pass: Option<(f32, f64, f32, f32)>, out: &mut Vec<RouteWarning>| {
                let Some((_, arc_m, px, py)) = pass else {
                    return;
                };
                let suppressed = derelict_spans.iter().any(|&(ds, de, dx, dy)| {
                    (arc_m >= ds - suppress_r && arc_m <= de + suppress_r)
                        || (dist_2d_coords(jx, jy, dx, dy) as f64) <= suppress_r
                        || (dist_2d_coords(px, py, dx, dy) as f64) <= suppress_r
                });
                if !suppressed {
                    out.push(RouteWarning {
                        kind: RouteWarningKind::StuntJump,
                        start_m: arc_m,
                        end_m: arc_m,
                        x: jx,
                        y: jy,
                        label: RouteWarningKind::StuntJump.label().to_string(),
                    });
                }
            };

            for seg in 0..(geometry.len() - 1) {
                let a = geometry[seg];
                let b = geometry[seg + 1];
                let min_x = a.x.min(b.x) - warn_r;
                let max_x = a.x.max(b.x) + warn_r;
                let min_y = a.y.min(b.y) - warn_r;
                let max_y = a.y.max(b.y) + warn_r;
                if jx < min_x || jx > max_x || jy < min_y || jy > max_y {
                    flush_pass(active_pass.take(), warnings);
                    continue;
                }
                let (d, t) = point_to_segment_dist_t_2d(jx, jy, a.x, a.y, b.x, b.y);
                if d <= warn_r {
                    let arc = cum_dist[seg] + (t as f64) * (cum_dist[seg + 1] - cum_dist[seg]);
                    let px = a.x + (b.x - a.x) * t;
                    let py = a.y + (b.y - a.y) * t;
                    match active_pass {
                        Some((best_d, _, _, _)) if d >= best_d => {}
                        _ => active_pass = Some((d, arc, px, py)),
                    }
                } else {
                    flush_pass(active_pass.take(), warnings);
                }
            }
            flush_pass(active_pass.take(), warnings);
        }
    }

    fn direct_edge_cost(
        &self,
        a: &EdgeSnapCandidate,
        b: &EdgeSnapCandidate,
        cost_model: &EdgeCostModel<'_>,
    ) -> Option<f32> {
        if a.edge_id != b.edge_id {
            return None;
        }
        if a.edge_id.is_none() {
            return (a.u == b.u).then_some(0.0);
        }
        let delta = b.dist_from_u - a.dist_from_u;
        let len = delta.abs();
        if len <= ENDPOINT_EPS_M {
            return Some(0.0);
        }
        let edge_len = a.dist_from_u + a.dist_to_v;
        let (from, to) = if delta > 0.0 {
            (a.u as u32, a.v as u32)
        } else {
            (a.v as u32, a.u as u32)
        };
        let mult = cost_model.directed_cost_per_m(self, from, to, edge_len);
        if !mult.is_finite() {
            return None;
        }
        let mut cost = (len as f32) * mult;
        if let Some((dx, dy)) = cost_model.prev_arrival_dir {
            let slice = self.slice_edge_polyline(a.u, a.v, a.dist_from_u, b.dist_from_u);
            if let (Some((ox, oy)), _) = slice_endpoints_dir(&slice) {
                if dx * ox + dy * oy < UTURN_DOT_THRESHOLD {
                    cost += cost_model.uturn_penalty_m;
                }
            }
        }
        Some(cost)
    }

    fn route_edge_pair(
        &self,
        scratch: &mut AStarScratch,
        a: &EdgeSnapCandidate,
        b: &EdgeSnapCandidate,
        cost_model: &EdgeCostModel<'_>,
    ) -> Option<LegRoute> {
        if a.edge_id.is_none() && b.edge_id.is_none() {
            return (a.u == b.u).then_some(LegRoute::Direct {
                edge_u: a.u as u32,
                edge_v: a.u as u32,
                start_arc_m: 0.0,
                end_arc_m: 0.0,
            });
        }

        let mut best_cost = f32::INFINITY;
        let mut best_route: Option<LegRoute> = None;

        // Case 1: Same undirected edge direct sub-slice.
        if let Some(direct_cost) = self.direct_edge_cost(a, b, cost_model) {
            best_cost = direct_cost;
            best_route = Some(LegRoute::Direct {
                edge_u: a.u as u32,
                edge_v: a.v as u32,
                start_arc_m: a.dist_from_u,
                end_arc_m: b.dist_from_u,
            });
            if direct_cost == 0.0 {
                return best_route;
            }
        }

        // Case 2: Exit A via u_a or v_a, run A* to u_b or v_b, enter B.
        let (exits, exit_len) = active_endpoint_options(a);
        let (enters, enter_len) = active_endpoint_options(b);
        let a_edge_len = a.dist_from_u + a.dist_to_v;
        let b_edge_len = b.dist_from_u + b.dist_to_v;

        for &exit in &exits[..exit_len] {
            let (exit_cost, inner_arr_dir) = if exit.dist_m <= ENDPOINT_EPS_M || a.edge_id.is_none()
            {
                (0.0f32, cost_model.prev_arrival_dir)
            } else {
                let from = if exit.node == a.u {
                    a.v as u32
                } else {
                    a.u as u32
                };
                let to = exit.node as u32;
                let mult = cost_model.directed_cost_per_m(self, from, to, a_edge_len);
                if !mult.is_finite() {
                    continue;
                }
                let mut c = (exit.dist_m as f32) * mult;
                let exit_slice = self.slice_edge_polyline(a.u, a.v, a.dist_from_u, exit.arc_m);
                let (dep_dir, arr_dir) = slice_endpoints_dir(&exit_slice);
                if let (Some((dx, dy)), Some((ox, oy))) = (cost_model.prev_arrival_dir, dep_dir) {
                    if dx * ox + dy * oy < UTURN_DOT_THRESHOLD {
                        c += cost_model.uturn_penalty_m;
                    }
                }
                (c, arr_dir)
            };

            if exit_cost >= best_cost {
                continue;
            }

            let mid_cost_model = cost_model.with_start(Some(exit.node), inner_arr_dir);

            for &enter in &enters[..enter_len] {
                // Skip trivial out-and-back onto the exact same edge (already covered by Direct).
                if a.edge_id.is_some()
                    && a.edge_id == b.edge_id
                    && exit.node == enter.node
                    && exit.dist_m > ENDPOINT_EPS_M
                    && enter.dist_m > ENDPOINT_EPS_M
                {
                    continue;
                }

                let enter_cost = if enter.dist_m <= ENDPOINT_EPS_M || b.edge_id.is_none() {
                    0.0f32
                } else {
                    let from = enter.node as u32;
                    let to = if enter.node == b.u {
                        b.v as u32
                    } else {
                        b.u as u32
                    };
                    let mult = cost_model.directed_cost_per_m(self, from, to, b_edge_len);
                    if !mult.is_finite() {
                        continue;
                    }
                    let mut c = (enter.dist_m as f32) * mult;
                    if exit.node == enter.node {
                        let enter_slice =
                            self.slice_edge_polyline(b.u, b.v, enter.arc_m, b.dist_from_u);
                        let (dep_dir, _) = slice_endpoints_dir(&enter_slice);
                        if let (Some((dx, dy)), Some((ox, oy))) = (inner_arr_dir, dep_dir) {
                            if dx * ox + dy * oy < UTURN_DOT_THRESHOLD {
                                c += cost_model.uturn_penalty_m;
                            }
                        }
                    }
                    c
                };

                if exit_cost + enter_cost >= best_cost {
                    continue;
                }

                let Some((mid_path, mid_cost)) =
                    self.astar_reconstruct_cost(scratch, exit.node, enter.node, &mid_cost_model)
                else {
                    continue;
                };

                let total = exit_cost + mid_cost + enter_cost;
                if total < best_cost {
                    best_cost = total;
                    best_route = Some(LegRoute::ViaGraph {
                        exit,
                        mid_path,
                        enter,
                    });
                }
            }
        }

        best_route
    }

    fn compute_edge_leg_cost_matrix(
        &self,
        src_cands: &[EdgeSnapCandidate],
        dst_cands: &[EdgeSnapCandidate],
        options: RoutingOptions,
        scratch: &mut AStarScratch,
    ) -> Option<Vec<Vec<Option<f32>>>> {
        if src_cands.is_empty() || dst_cands.is_empty() {
            return None;
        }

        let cost_model = EdgeCostModel::new(options, None, None, None, None);

        // Deduplicate unique exit nodes across all source edge candidates and unique enter nodes
        // across all destination edge candidates so each endpoint runs multi-target A* at most once.
        let mut exit_nodes: Vec<usize> = Vec::with_capacity(src_cands.len() * 2);
        let mut exit_map: HashMap<usize, usize> = HashMap::new();
        for c in src_cands {
            let (opts, len) = active_endpoint_options(c);
            for &opt in &opts[..len] {
                exit_map.entry(opt.node).or_insert_with(|| {
                    let idx = exit_nodes.len();
                    exit_nodes.push(opt.node);
                    idx
                });
            }
        }

        let mut enter_nodes: Vec<usize> = Vec::with_capacity(dst_cands.len() * 2);
        let mut enter_map: HashMap<usize, usize> = HashMap::new();
        for c in dst_cands {
            let (opts, len) = active_endpoint_options(c);
            for &opt in &opts[..len] {
                enter_map.entry(opt.node).or_insert_with(|| {
                    let idx = enter_nodes.len();
                    enter_nodes.push(opt.node);
                    idx
                });
            }
        }

        let mut node_costs: Vec<Vec<Option<f32>>> = Vec::with_capacity(exit_nodes.len());
        for &src_node in &exit_nodes {
            node_costs.push(self.astar_multi_target(scratch, src_node, &enter_nodes, &cost_model));
        }

        let mut mat: Vec<Vec<Option<f32>>> = Vec::with_capacity(src_cands.len());
        let mut any_reachable = false;

        for a in src_cands {
            let (a_opts, a_len) = active_endpoint_options(a);
            let a_edge_len = a.dist_from_u + a.dist_to_v;
            let mut a_exit_costs = [f32::INFINITY; 2];
            for idx in 0..a_len {
                let opt = a_opts[idx];
                if opt.dist_m <= ENDPOINT_EPS_M || a.edge_id.is_none() {
                    a_exit_costs[idx] = 0.0;
                } else {
                    let from = if opt.node == a.u {
                        a.v as u32
                    } else {
                        a.u as u32
                    };
                    let mult = cost_model.directed_cost_per_m(self, from, opt.node as u32, a_edge_len);
                    a_exit_costs[idx] = (opt.dist_m as f32) * mult;
                }
            }

            let mut row = Vec::with_capacity(dst_cands.len());
            for b in dst_cands {
                let mut best: Option<f32> = self.direct_edge_cost(a, b, &cost_model);
                let (b_opts, b_len) = active_endpoint_options(b);
                let b_edge_len = b.dist_from_u + b.dist_to_v;

                for ai in 0..a_len {
                    let ec = a_exit_costs[ai];
                    if !ec.is_finite() {
                        continue;
                    }
                    let a_opt = a_opts[ai];
                    let row_idx = exit_map[&a_opt.node];

                    for bi in 0..b_len {
                        let b_opt = b_opts[bi];
                        if a.edge_id.is_some()
                            && a.edge_id == b.edge_id
                            && a_opt.node == b_opt.node
                            && a_opt.dist_m > ENDPOINT_EPS_M
                            && b_opt.dist_m > ENDPOINT_EPS_M
                        {
                            continue;
                        }
                        let col_idx = enter_map[&b_opt.node];
                        let Some(mc) = node_costs[row_idx][col_idx] else {
                            continue;
                        };
                        let nc = if b_opt.dist_m <= ENDPOINT_EPS_M || b.edge_id.is_none() {
                            0.0f32
                        } else {
                            let to = if b_opt.node == b.u {
                                b.v as u32
                            } else {
                                b.u as u32
                            };
                            let mult = cost_model.directed_cost_per_m(
                                self,
                                b_opt.node as u32,
                                to,
                                b_edge_len,
                            );
                            if !mult.is_finite() {
                                continue;
                            }
                            (b_opt.dist_m as f32) * mult
                        };
                        let total = ec + mc + nc;
                        if best.is_none_or(|cur| total < cur) {
                            best = Some(total);
                        }
                    }
                }

                if best.is_some() {
                    any_reachable = true;
                }
                row.push(best);
            }
            mat.push(row);
        }

        any_reachable.then_some(mat)
    }

    fn select_viterbi_edge_chain(
        &self,
        anchors: &[RouteAnchor],
        cand_sets: &[Vec<EdgeSnapCandidate>],
        loop_route: bool,
        options: RoutingOptions,
        scratch: &mut AStarScratch,
    ) -> Vec<Option<EdgeSnapCandidate>> {
        let m = anchors.len();
        let mut chosen: Vec<Option<EdgeSnapCandidate>> = vec![None; m];
        if m == 0 {
            return chosen;
        }
        if m == 1 {
            chosen[0] = cand_sets[0].first().copied();
            return chosen;
        }

        let mut leg_costs: Vec<Option<Vec<Vec<Option<f32>>>>> = Vec::with_capacity(m - 1);
        for k in 0..(m - 1) {
            leg_costs.push(self.compute_edge_leg_cost_matrix(
                &cand_sets[k],
                &cand_sets[k + 1],
                options,
                scratch,
            ));
        }

        let close_costs: Option<Vec<Vec<Option<f32>>>> = if loop_route {
            self.compute_edge_leg_cost_matrix(&cand_sets[m - 1], &cand_sets[0], options, scratch)
        } else {
            None
        };

        let full_loop_dp = loop_route
            && close_costs.is_some()
            && (0..(m - 1)).all(|k| leg_costs[k].is_some());

        if full_loop_dp {
            let close_mat = close_costs.as_ref().unwrap();
            let mats: Vec<&[Vec<Option<f32>>]> = leg_costs
                .iter()
                .map(|m| m.as_deref().unwrap())
                .collect();
            let mut best_total = f32::INFINITY;
            let mut best_chain: Option<Vec<usize>> = None;

            for start_idx in 0..cand_sets[0].len() {
                if let Some((chain, total)) =
                    solve_viterbi_dp(cand_sets, &mats, Some((start_idx, close_mat)))
                {
                    if total < best_total {
                        best_total = total;
                        best_chain = Some(chain);
                    }
                }
            }

            if let Some(chain) = best_chain {
                for (k, &idx) in chain.iter().enumerate() {
                    chosen[k] = Some(cand_sets[k][idx]);
                }
                return chosen;
            }
        }

        // Partition anchors into contiguous runs connected by reachable legs.
        let mut run_start = 0usize;
        while run_start < m {
            if cand_sets[run_start].is_empty() {
                run_start += 1;
                continue;
            }
            let mut run_end = run_start;
            while run_end + 1 < m && leg_costs[run_end].is_some() {
                run_end += 1;
            }

            if run_start == run_end {
                chosen[run_start] = cand_sets[run_start].first().copied();
            } else {
                let slice = &cand_sets[run_start..=run_end];
                let mats: Vec<&[Vec<Option<f32>>]> = (run_start..run_end)
                    .map(|k| leg_costs[k].as_deref().unwrap())
                    .collect();
                if let Some((chain, _)) = solve_viterbi_dp(slice, &mats, None) {
                    for (off, &idx) in chain.iter().enumerate() {
                        chosen[run_start + off] = Some(cand_sets[run_start + off][idx]);
                    }
                } else {
                    for k in run_start..=run_end {
                        chosen[k] = cand_sets[k].first().copied();
                    }
                }
            }

            run_start = run_end + 1;
        }

        chosen
    }

    /// Run multi-target A* from `start` to all `targets` in a single search, stopping as soon
    /// as every target is settled. Uses `h(u) = min_t dist_2d(u, t)` (admissible & consistent).
    fn astar_multi_target(
        &self,
        scratch: &mut AStarScratch,
        start: usize,
        targets: &[usize],
        cost_model: &EdgeCostModel<'_>,
    ) -> Vec<Option<f32>> {
        let mut results = vec![None; targets.len()];
        let n = self.nodes.len();
        if start >= n || targets.is_empty() {
            return results;
        }

        let mut target_coords: Vec<(f32, f32)> = Vec::with_capacity(targets.len());
        let mut target_slots: HashMap<usize, Vec<usize>> = HashMap::with_capacity(targets.len());
        for (slot, &t) in targets.iter().enumerate() {
            if t >= n {
                continue;
            }
            if t == start {
                results[slot] = Some(0.0);
                continue;
            }
            target_slots.entry(t).or_default().push(slot);
        }

        if target_slots.is_empty() {
            return results;
        }
        for &t in target_slots.keys() {
            let tn = self.nodes[t];
            target_coords.push((tn.x, tn.y));
        }
        let mut remaining = target_slots.len();

        let heuristic = |node: usize| -> f32 {
            let nn = self.nodes[node];
            let mut best = f32::INFINITY;
            for &(tx, ty) in &target_coords {
                let d = dist_2d_coords(nn.x, nn.y, tx, ty);
                if d < best {
                    best = d;
                }
            }
            best
        };

        scratch.reset();
        scratch.set_g(start, 0.0, u32::MAX);
        scratch.heap.push(AStarState {
            node: start as u32,
            g: 0.0,
            f: heuristic(start),
        });

        while let Some(cur) = scratch.heap.pop() {
            let u = cur.node as usize;
            if cur.g > scratch.get_g(u) {
                continue;
            }

            if let Some(slots) = target_slots.remove(&u) {
                for slot in slots {
                    results[slot] = Some(cur.g);
                }
                remaining -= 1;
                if remaining == 0 {
                    break;
                }
            }

            let e_start = self.edge_offsets[u] as usize;
            let e_end = self.edge_offsets[u + 1] as usize;
            for &edge in &self.edges[e_start..e_end] {
                let v = edge.to as usize;
                let step_cost =
                    cost_model.step_cost(self, u as u32, edge.to, edge.cost, edge.is_reverse_oneway);
                let tentative_g = cur.g + step_cost;
                if tentative_g < scratch.get_g(v) {
                    scratch.set_g(v, tentative_g, u as u32);
                    let h = heuristic(v);
                    scratch.heap.push(AStarState {
                        node: edge.to,
                        g: tentative_g,
                        f: tentative_g + h,
                    });
                }
            }
        }

        results
    }

    /// Run binary-heap A* from `start` to `goal` using Euclidean 2D distance heuristic.
    pub fn astar(&self, start: usize, goal: usize) -> Option<Vec<usize>> {
        self.astar_with_penalties(start, goal, None, None)
    }

    /// Run binary-heap A* from `start` to `goal` using Euclidean 2D distance heuristic,
    /// optionally penalizing already-traversed undirected edges and immediate U-turns
    /// leaving `start`.
    ///
    /// All penalties are strictly non-negative / `>= 1.0`, so the 2D Euclidean heuristic
    /// remains admissible.
    pub fn astar_with_penalties(
        &self,
        start: usize,
        goal: usize,
        visited_undirected: Option<&HashSet<u64>>,
        prev_arrival_dir: Option<(f32, f32)>,
    ) -> Option<Vec<usize>> {
        let mut scratch = AStarScratch::new(self.nodes.len());
        let cost_model = EdgeCostModel::new(
            RoutingOptions::default(),
            visited_undirected,
            None,
            Some(start),
            prev_arrival_dir,
        );
        self.astar_reconstruct_cost(&mut scratch, start, goal, &cost_model)
            .map(|(path, _)| path)
    }

    fn astar_reconstruct_cost(
        &self,
        scratch: &mut AStarScratch,
        start: usize,
        goal: usize,
        cost_model: &EdgeCostModel<'_>,
    ) -> Option<(Vec<usize>, f32)> {
        let n = self.nodes.len();
        if start >= n || goal >= n {
            return None;
        }
        if start == goal {
            return Some((vec![start], 0.0));
        }

        let goal_node = self.nodes[goal];
        scratch.reset();
        scratch.set_g(start, 0.0, u32::MAX);
        let h0 = dist_2d_coords(
            self.nodes[start].x,
            self.nodes[start].y,
            goal_node.x,
            goal_node.y,
        );
        scratch.heap.push(AStarState {
            node: start as u32,
            g: 0.0,
            f: h0,
        });

        while let Some(cur) = scratch.heap.pop() {
            let u = cur.node as usize;
            if u == goal {
                let mut path = Vec::new();
                let mut step = goal as u32;
                path.push(goal);
                while step != start as u32 {
                    let prev = scratch.came_from[step as usize];
                    if prev == u32::MAX {
                        return None;
                    }
                    path.push(prev as usize);
                    step = prev;
                }
                path.reverse();
                return Some((path, cur.g));
            }

            if cur.g > scratch.get_g(u) {
                continue;
            }

            let e_start = self.edge_offsets[u] as usize;
            let e_end = self.edge_offsets[u + 1] as usize;
            for &edge in &self.edges[e_start..e_end] {
                let v = edge.to as usize;
                let step_cost =
                    cost_model.step_cost(self, u as u32, edge.to, edge.cost, edge.is_reverse_oneway);
                let tentative_g = cur.g + step_cost;
                if tentative_g < scratch.get_g(v) {
                    scratch.set_g(v, tentative_g, u as u32);
                    let vn = self.nodes[v];
                    let h = dist_2d_coords(vn.x, vn.y, goal_node.x, goal_node.y);
                    scratch.heap.push(AStarState {
                        node: edge.to,
                        g: tentative_g,
                        f: tentative_g + h,
                    });
                }
            }
        }

        None
    }
}

/// Exact mid-edge snap penalty: along-edge travel distance is already accounted for in
/// the edge-to-edge transition costs, so only perpendicular distance + alley bias remain.
#[inline]
fn snap_penalty(c: &EdgeSnapCandidate) -> f32 {
    (2.0 * (c.snap_dist_m + c.bias_m)) as f32
}

/// Unified Viterbi dynamic-programming solver for both open runs (`close == None`) and
/// closed loops pinned to a fixed starting candidate (`close == Some((start_idx, close_mat))`).
fn solve_viterbi_dp(
    cand_sets: &[Vec<EdgeSnapCandidate>],
    leg_mats: &[&[Vec<Option<f32>>]],
    close: Option<(usize, &[Vec<Option<f32>>])>,
) -> Option<(Vec<usize>, f32)> {
    let len = cand_sets.len();
    if len == 0 {
        return None;
    }

    let mut dp: Vec<Vec<f32>> = cand_sets
        .iter()
        .map(|cs| vec![f32::INFINITY; cs.len()])
        .collect();
    let mut back: Vec<Vec<usize>> = cand_sets
        .iter()
        .map(|cs| vec![usize::MAX; cs.len()])
        .collect();

    if let Some((start_idx, _)) = close {
        dp[0][start_idx] = snap_penalty(&cand_sets[0][start_idx]);
    } else {
        for (i, c) in cand_sets[0].iter().enumerate() {
            dp[0][i] = snap_penalty(c);
        }
    }

    for k in 0..(len - 1) {
        let mat = leg_mats[k];
        for i in 0..cand_sets[k].len() {
            let prev = dp[k][i];
            if !prev.is_finite() {
                continue;
            }
            for j in 0..cand_sets[k + 1].len() {
                let Some(rc) = mat[i][j] else {
                    continue;
                };
                let cand_cost = prev + rc + snap_penalty(&cand_sets[k + 1][j]);
                if cand_cost < dp[k + 1][j] {
                    dp[k + 1][j] = cand_cost;
                    back[k + 1][j] = i;
                }
            }
        }
    }

    let (mut cur, best_cost) = if let Some((start_idx, close_mat)) = close {
        dp[len - 1]
            .iter()
            .enumerate()
            .filter_map(|(i, &tail)| {
                if !tail.is_finite() {
                    return None;
                }
                close_mat[i][start_idx].map(|cc| (i, tail + cc))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))?
    } else {
        dp[len - 1]
            .iter()
            .enumerate()
            .filter(|(_, v)| v.is_finite())
            .map(|(i, &v)| (i, v))
            .min_by(|a, b| a.1.total_cmp(&b.1))?
    };

    let mut chain = vec![0usize; len];
    for k in (0..len).rev() {
        chain[k] = cur;
        if k > 0 {
            cur = back[k][cur];
        }
    }
    Some((chain, best_cost))
}

fn active_endpoint_options(c: &EdgeSnapCandidate) -> ([EndpointOption; 2], usize) {
    let dummy = EndpointOption {
        node: c.u,
        arc_m: 0.0,
        dist_m: 0.0,
    };
    if c.edge_id.is_none() || c.u == c.v || c.dist_from_u <= ENDPOINT_EPS_M {
        return ([dummy, dummy], 1);
    }
    let total = c.dist_from_u + c.dist_to_v;
    if c.dist_to_v <= ENDPOINT_EPS_M {
        let opt_v = EndpointOption {
            node: c.v,
            arc_m: total,
            dist_m: 0.0,
        };
        return ([opt_v, opt_v], 1);
    }
    (
        [
            EndpointOption {
                node: c.u,
                arc_m: 0.0,
                dist_m: c.dist_from_u,
            },
            EndpointOption {
                node: c.v,
                arc_m: total,
                dist_m: c.dist_to_v,
            },
        ],
        2,
    )
}

#[cfg(test)]
mod tests {
    use super::super::types::{ROAD_CLASS_DIRT, ROAD_CLASS_HIGHWAY, ROAD_CLASS_PAVED, ROAD_CLASS_RAIL};
    use super::*;

    #[test]
    fn road_graph_astar_shapes_penalties_and_loop() {
        let nodes = vec![
            (0.0, 0.0, 1.0, vec![(1 << 1), (2 << 1) | 1]),
            (100.0, 0.0, 2.0, vec![(4 << 1)]),
            (150.0, -5.0, 1.0, vec![(3 << 1) | 1]),
            (300.0, 0.0, 3.0, vec![]),
            (200.0, 80.0, 5.0, vec![(3 << 1)]),
        ];
        // Shape stored in forward order for (0 -> 1) and reverse order for (3 -> 4) to test both directions!
        let shapes = vec![
            (0, 1, vec![[33.0, 10.0, 1.3], [66.0, 12.0, 1.7]]),
            (3, 4, vec![[265.0, 30.0, 3.8], [235.0, 60.0, 4.5]]),
        ];
        let g = RoadGraph::from_raw_nodes(nodes, shapes).unwrap();
        assert_eq!(g.node_count(), 5);
        assert_eq!(g.shape_count(), 2);

        // Shortest penalized path avoids no_gps branch (node 2).
        let path = g.astar(0, 3).expect("path must exist");
        assert_eq!(path, vec![0, 1, 4, 3]);

        // Snap route expands both forward (0->1) and reversed (4->3 using 3->4) curved points.
        let snapped = g
            .snap_route(
                &[
                    RouteAnchor { x: 2.0, y: -1.0, z: None, name: Some("A".into()) },
                    RouteAnchor { x: 298.0, y: 1.0, z: None, name: Some("B".into()) },
                ],
                false,
            )
            .unwrap();
        assert_eq!(snapped.geometry.len(), 8, "geom = {:?}", snapped.geometry);
        assert!((snapped.geometry[1].y - 10.0).abs() < 1e-4, "forward curve point missing");
        assert!((snapped.geometry[5].x - 235.0).abs() < 1e-4, "reversed curve point order wrong");
        assert!((snapped.geometry[6].x - 265.0).abs() < 1e-4, "reversed curve point order wrong");
        assert_eq!(snapped.profile_samples.len(), 24);
        assert!(snapped.elev_gain_m > 3.5);

        // Loop route returns to node 0 cleanly.
        let looped = g
            .snap_route(
                &[
                    RouteAnchor { x: 0.0, y: 0.0, z: None, name: None },
                    RouteAnchor { x: 300.0, y: 0.0, z: None, name: None },
                ],
                true,
            )
            .unwrap();
        assert!(looped.snapped_to_graph);
        assert!(looped.unsnapped_legs.is_empty());
        assert_eq!(looped.leg_geom_offsets.len(), 2);
        assert!(
            looped.total_distance_m > snapped.total_distance_m * 1.9,
            "looped {:.2} m vs outbound {:.2} m",
            looped.total_distance_m,
            snapped.total_distance_m
        );
        let first = looped.geometry.first().unwrap();
        let last = looped.geometry.last().unwrap();
        assert!((first.x - last.x).abs() < 1e-3 && (first.y - last.y).abs() < 1e-3);

        // Off-road anchor (> 500 m) falls back to direct chord honestly (no fake paved_m).
        let offroad = g
            .snap_route(
                &[
                    RouteAnchor { x: 0.0, y: 0.0, z: None, name: None },
                    RouteAnchor { x: 2000.0, y: 2000.0, z: Some(42.0), name: None },
                ],
                false,
            )
            .unwrap();
        assert!(!offroad.snapped_to_graph);
        assert_eq!(offroad.unsnapped_legs, vec![0]);
        assert!(offroad.surface.is_empty());
        assert!(offroad.surface_spans.is_empty());
        assert_eq!(offroad.geometry.len(), 2);
        assert!((offroad.geometry[1].z - 42.0).abs() < 1e-4);

        // Spatial grid nearest_node agrees across cell boundaries.
        let grid_graph = RoadGraph::from_raw_nodes(
            vec![
                (199.0, 199.0, 0.0, vec![]),
                (205.0, 200.0, 0.0, vec![]),
                (1000.0, 1000.0, 0.0, vec![]),
            ],
            vec![],
        )
        .unwrap();
        assert_eq!(grid_graph.nearest_node(201.0, 200.0), Some(0));
        assert_eq!(grid_graph.nearest_node(203.0, 200.0), Some(1));
        assert_eq!(grid_graph.nearest_node(5000.0, 5000.0), None);
    }

    #[test]
    fn road_graph_loop_avoids_backtracking_and_allows_cul_de_sac() {
        let nodes = vec![
            (0.0, 0.0, 0.0, vec![1 << 1, 3 << 1]),
            (100.0, 0.0, 0.0, vec![0 << 1, 2 << 1]),
            (200.0, 0.0, 0.0, vec![1 << 1, 3 << 1]),
            (100.0, -66.33, 0.0, vec![0 << 1, 2 << 1]),
        ];
        let g = RoadGraph::from_raw_nodes(nodes, vec![]).unwrap();

        let looped = g
            .snap_route(
                &[
                    RouteAnchor { x: 0.0, y: 0.0, z: None, name: Some("A".into()) },
                    RouteAnchor { x: 200.0, y: 0.0, z: None, name: Some("B".into()) },
                ],
                true,
            )
            .unwrap();

        let visited_top = looped
            .geometry
            .iter()
            .any(|p| (p.x - 100.0).abs() < 1e-3 && p.y.abs() < 1e-3);
        let visited_bottom = looped
            .geometry
            .iter()
            .any(|p| (p.x - 100.0).abs() < 1e-3 && p.y < -60.0);
        assert!(visited_top, "outbound should take top road: {:?}", looped.geometry);
        assert!(visited_bottom, "return should take bottom road (no backtrack): {:?}", looped.geometry);
        assert!(
            looped.total_distance_m > 430.0 && looped.total_distance_m < 450.0,
            "expected ~440 m true loop, got {:.2} m",
            looped.total_distance_m
        );

        let cul_de_sac = RoadGraph::from_raw_nodes(
            vec![
                (0.0, 0.0, 0.0, vec![1 << 1]),
                (100.0, 0.0, 0.0, vec![0 << 1]),
            ],
            vec![],
        )
        .unwrap();
        let out_and_back = cul_de_sac
            .snap_route(
                &[
                    RouteAnchor { x: 0.0, y: 0.0, z: None, name: None },
                    RouteAnchor { x: 100.0, y: 0.0, z: None, name: None },
                ],
                true,
            )
            .unwrap();
        assert_eq!(out_and_back.geometry.len(), 3);
        assert!((out_and_back.total_distance_m - 200.0).abs() < 1e-2);
    }

    #[test]
    fn road_graph_three_anchor_avoids_immediate_uturn() {
        let nodes = vec![
            (0.0, 0.0, 0.0, vec![1 << 1, 5 << 1]),
            (100.0, 0.0, 0.0, vec![0 << 1, 2 << 1]),
            (200.0, 0.0, 0.0, vec![1 << 1, 3 << 1]),
            (200.0, 100.0, 0.0, vec![2 << 1, 4 << 1]),
            (50.0, 100.0, 0.0, vec![3 << 1, 5 << 1]),
            (0.0, 100.0, 0.0, vec![0 << 1, 4 << 1]),
        ];
        let g = RoadGraph::from_raw_nodes(nodes, vec![]).unwrap();

        assert_eq!(g.astar(1, 4), Some(vec![1, 0, 5, 4]));
        assert_eq!(
            g.astar_with_penalties(1, 4, None, Some((1.0, 0.0))),
            Some(vec![1, 0, 5, 4])
        );

        let snapped = g
            .snap_route(
                &[
                    RouteAnchor { x: 0.0, y: 0.0, z: None, name: Some("A".into()) },
                    RouteAnchor { x: 100.0, y: 0.0, z: None, name: Some("B".into()) },
                    RouteAnchor { x: 50.0, y: 100.0, z: None, name: Some("C".into()) },
                ],
                false,
            )
            .unwrap();
        let visited_forward = snapped
            .geometry
            .iter()
            .any(|p| (p.x - 200.0).abs() < 1e-3 && p.y.abs() < 1e-3);
        let revisited_west = snapped
            .geometry
            .iter()
            .any(|p| p.x.abs() < 1e-3 && (p.y - 100.0).abs() < 1e-3);
        assert!(visited_forward, "route should continue forward through (200,0): {:?}", snapped.geometry);
        assert!(!revisited_west, "route should not U-turn back through (0,100): {:?}", snapped.geometry);
        assert!((snapped.total_distance_m - 450.0).abs() < 1e-2);
    }

    #[test]
    fn road_meta_astar_avoids_rail_and_computes_surface_spans() {
        let nodes = vec![
            (0.0, 0.0, 0.0, vec![1 << 1, 3 << 1]),
            (100.0, 0.0, 0.0, vec![0 << 1, 2 << 1]),
            (200.0, 0.0, 0.0, vec![1 << 1, 5 << 1]),
            (0.0, 100.0, 0.0, vec![0 << 1, 4 << 1]),
            (100.0, 100.0, 0.0, vec![3 << 1, 5 << 1]),
            (200.0, 100.0, 0.0, vec![4 << 1, 2 << 1]),
        ];
        let classes = vec![
            ROAD_CLASS_PAVED,
            ROAD_CLASS_RAIL,
            ROAD_CLASS_PAVED,
            ROAD_CLASS_PAVED,
            ROAD_CLASS_PAVED,
            ROAD_CLASS_DIRT,
        ];
        let g = RoadGraph::from_raw_nodes(nodes, vec![])
            .unwrap()
            .with_node_classes(classes);

        assert_eq!(g.astar(0, 2), Some(vec![0, 3, 4, 5, 2]));

        let snapped = g
            .snap_route(
                &[
                    RouteAnchor { x: 0.0, y: 0.0, z: None, name: None },
                    RouteAnchor { x: 200.0, y: 0.0, z: None, name: None },
                ],
                false,
            )
            .unwrap();
        assert!((snapped.surface.paved_m - 200.0).abs() < 1e-3);
        assert!((snapped.surface.dirt_m - 200.0).abs() < 1e-3);
        assert_eq!(snapped.surface.rail_m, 0.0);
        assert_eq!(snapped.surface.highway_m, 0.0);
        assert_eq!(snapped.surface.tunnel_m, 0.0);
        assert!((snapped.surface.total_m() - 400.0).abs() < 1e-3);
        assert_eq!(snapped.surface_spans.len(), 2);
        assert_eq!(snapped.surface_spans[0].class, ROAD_CLASS_PAVED);
        assert!((snapped.surface_spans[0].start_m - 0.0).abs() < 1e-3);
        assert!((snapped.surface_spans[0].end_m - 200.0).abs() < 1e-3);
        assert_eq!(snapped.surface_spans[1].class, ROAD_CLASS_DIRT);
        assert!((snapped.surface_spans[1].start_m - 200.0).abs() < 1e-3);
        assert!((snapped.surface_spans[1].end_m - 400.0).abs() < 1e-3);

        let rail_click_snap = g
            .snap_route(
                &[
                    RouteAnchor { x: 0.0, y: 0.0, z: None, name: None },
                    RouteAnchor { x: 100.0, y: 0.0, z: None, name: None },
                ],
                false,
            )
            .unwrap();
        assert!(rail_click_snap.snapped_to_graph);
        assert_eq!(rail_click_snap.surface.rail_m, 0.0);
        assert_eq!(g.edge_class(0, 1), ROAD_CLASS_RAIL);
        assert_eq!(g.astar(0, 1), Some(vec![0, 1]));
    }

    #[test]
    fn viterbi_picks_legal_divided_highway_carriageway() {
        let nodes = vec![
            (0.0, 0.0, 0.0, vec![1 << 1]),
            (200.0, 0.0, 0.0, vec![2 << 1]),
            (400.0, 0.0, 0.0, vec![6 << 1]),
            (0.0, 15.0, 0.0, vec![7 << 1]),
            (200.0, 15.0, 0.0, vec![3 << 1]),
            (400.0, 15.0, 0.0, vec![4 << 1]),
            (700.0, 7.5, 0.0, vec![5 << 1]),
            (-300.0, 7.5, 0.0, vec![0 << 1]),
        ];
        let g = RoadGraph::from_raw_nodes(nodes, vec![]).unwrap();

        let snapped = g
            .snap_route(
                &[
                    RouteAnchor { x: 0.0, y: 12.0, z: None, name: None },
                    RouteAnchor { x: 400.0, y: 12.0, z: None, name: None },
                ],
                false,
            )
            .unwrap();
        assert!(snapped.snapped_to_graph);
        assert!(
            (snapped.total_distance_m - 400.0).abs() < 5.0,
            "expected legal 400 m EB route, got {:.1} m: {:?}",
            snapped.total_distance_m,
            snapped.geometry
        );
        assert!(snapped.geometry.iter().all(|p| p.y.abs() < 1.0));
    }

    #[test]
    fn scoped_backtrack_penalty_allows_reusing_earlier_corridor() {
        let nodes = vec![
            (0.0, 0.0, 0.0, vec![1 << 1, 3 << 1]),
            (100.0, 0.0, 0.0, vec![0 << 1, 2 << 1]),
            (200.0, 0.0, 0.0, vec![1 << 1, 3 << 1, 4 << 1]),
            (100.0, 150.0, 0.0, vec![0 << 1, 2 << 1]),
            (300.0, 0.0, 0.0, vec![2 << 1]),
        ];
        let g = RoadGraph::from_raw_nodes(nodes, vec![]).unwrap();
        let snapped = g
            .snap_route(
                &[
                    RouteAnchor { x: 0.0, y: 0.0, z: None, name: None },
                    RouteAnchor { x: 200.0, y: 0.0, z: None, name: None },
                    RouteAnchor { x: 300.0, y: 0.0, z: None, name: None },
                    RouteAnchor { x: 0.0, y: 0.0, z: None, name: None },
                ],
                false,
            )
            .unwrap();
        assert!(snapped.snapped_to_graph);
        assert!(
            snapped.total_distance_m < 610.0,
            "expected corridor reuse (~600 m), got {:.1} m: {:?}",
            snapped.total_distance_m,
            snapped.geometry
        );
        assert!(!snapped.geometry.iter().any(|p| p.y > 100.0));
    }

    #[test]
    fn anchor_offsets_and_waypoints_align() {
        let nodes = vec![
            (0.0, 0.0, 1.0, vec![1 << 1]),
            (50.0, 0.0, 2.0, vec![0 << 1, 2 << 1]),
            (100.0, 0.0, 3.0, vec![1 << 1, 3 << 1]),
            (150.0, 0.0, 4.0, vec![2 << 1]),
        ];
        let g = RoadGraph::from_raw_nodes(nodes, vec![]).unwrap();
        let snapped = g
            .snap_route(
                &[
                    RouteAnchor { x: 0.0, y: 0.0, z: None, name: None },
                    RouteAnchor { x: 50.0, y: 0.0, z: None, name: None },
                    RouteAnchor { x: 150.0, y: 0.0, z: None, name: None },
                ],
                false,
            )
            .unwrap();
        assert_eq!(snapped.leg_geom_offsets.len(), 3);
        assert_eq!(snapped.leg_geom_offsets, vec![0, 1, 3]);
        for (k, &off) in snapped.leg_geom_offsets.iter().enumerate() {
            let a = &snapped.anchors[k];
            let p = snapped.geometry[off];
            assert!((p.x - a.x).abs() < 1e-3 && (p.y - a.y).abs() < 1e-3);
            assert!(
                snapped
                    .waypoints
                    .iter()
                    .any(|w| (w.x - a.x).abs() <= 2.0 && (w.y - a.y).abs() <= 2.0),
                "anchor {k} missing from waypoints: {:?}",
                snapped.waypoints
            );
        }
    }

    #[test]
    fn mid_edge_single_curved_edge_and_slice_polyline() {
        let nodes = vec![
            (0.0, 0.0, 0.0, vec![1 << 1]),
            (1000.0, 0.0, 10.0, vec![0 << 1]),
        ];
        let shapes = vec![(
            0,
            1,
            vec![[350.0, 60.0, 3.5], [500.0, 80.0, 5.0]],
        )];
        let g = RoadGraph::from_raw_nodes(nodes, shapes)
            .unwrap()
            .with_node_classes(vec![ROAD_CLASS_HIGHWAY, ROAD_CLASS_HIGHWAY]);

        let fwd = g.slice_edge_polyline(0, 1, 200.0, 600.0);
        assert!(fwd.len() >= 4, "expected curved intermediate vertices: {fwd:?}");
        assert!(
            fwd.iter().any(|p| (p[0] - 350.0).abs() < 1e-2 && (p[1] - 60.0).abs() < 1e-2),
            "missing first curve vertex in forward slice: {fwd:?}"
        );
        assert!(
            fwd.iter().any(|p| (p[0] - 500.0).abs() < 1e-2 && (p[1] - 80.0).abs() < 1e-2),
            "missing second curve vertex in forward slice: {fwd:?}"
        );
        let rev = g.slice_edge_polyline(0, 1, 600.0, 200.0);
        assert_eq!(rev.len(), fwd.len());
        for (a, b) in fwd.iter().zip(rev.iter().rev()) {
            assert!((a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4 && (a[2] - b[2]).abs() < 1e-4);
        }

        let p200 = g.slice_edge_polyline(0, 1, 200.0, 200.0)[0];
        let p600 = g.slice_edge_polyline(0, 1, 600.0, 600.0)[0];

        let single = g
            .snap_route(
                &[RouteAnchor { x: p200[0], y: p200[1], z: None, name: Some("Single".into()) }],
                false,
            )
            .unwrap();
        assert!(single.snapped_to_graph);
        assert!((single.anchors[0].x - p200[0]).abs() < 0.1);
        assert!((single.anchors[0].y - p200[1]).abs() < 0.1);
        assert!((single.anchors[0].z.unwrap() - p200[2]).abs() < 0.05);
        assert_eq!(single.leg_geom_offsets, vec![0]);

        let snapped = g
            .snap_route(
                &[
                    RouteAnchor { x: p200[0], y: p200[1], z: None, name: Some("Start".into()) },
                    RouteAnchor { x: p600[0], y: p600[1], z: None, name: Some("End".into()) },
                ],
                false,
            )
            .unwrap();
        assert!(snapped.snapped_to_graph);
        assert!(snapped.unsnapped_legs.is_empty());
        let d0 = ((snapped.anchors[0].x - p200[0]).powi(2) + (snapped.anchors[0].y - p200[1]).powi(2)).sqrt();
        let d1 = ((snapped.anchors[1].x - p600[0]).powi(2) + (snapped.anchors[1].y - p600[1]).powi(2)).sqrt();
        assert!(d0 < 0.5, "start anchor drifted {d0:.3} m from click: {:?}", snapped.anchors[0]);
        assert!(d1 < 0.5, "end anchor drifted {d1:.3} m from click: {:?}", snapped.anchors[1]);
        assert!(
            (snapped.total_distance_m - 400.0).abs() < 1.0,
            "expected ~400 m direct mid-edge distance, got {:.2} m",
            snapped.total_distance_m
        );
        assert!(
            (snapped.surface.highway_m - snapped.total_distance_m as f64).abs() < 0.5,
            "surface highway_m={:.2} vs total={:.2}",
            snapped.surface.highway_m,
            snapped.total_distance_m
        );
        assert!(
            snapped.geometry.iter().any(|p| (p.x - 350.0).abs() < 1e-2 && (p.y - 60.0).abs() < 1e-2),
            "curved vertex (350,60) lost: {:?}",
            snapped.geometry
        );
        assert!(
            snapped.geometry.iter().any(|p| (p.x - 500.0).abs() < 1e-2 && (p.y - 80.0).abs() < 1e-2),
            "curved vertex (500,80) lost: {:?}",
            snapped.geometry
        );
        assert_eq!(snapped.leg_geom_offsets.len(), 2);
        assert_eq!(snapped.leg_geom_offsets[0], 0);
        assert_eq!(snapped.leg_geom_offsets[1], snapped.geometry.len() - 1);
        for (k, &off) in snapped.leg_geom_offsets.iter().enumerate() {
            let a = &snapped.anchors[k];
            let p = snapped.geometry[off];
            assert!((p.x - a.x).abs() < 1e-2 && (p.y - a.y).abs() < 1e-2);
        }

        let looped = g
            .snap_route(
                &[
                    RouteAnchor { x: p200[0], y: p200[1], z: None, name: None },
                    RouteAnchor { x: p600[0], y: p600[1], z: None, name: None },
                ],
                true,
            )
            .unwrap();
        assert!(looped.snapped_to_graph);
        assert!(
            (looped.total_distance_m - 800.0).abs() < 1.5,
            "expected ~800 m loop on single edge, got {:.2} m",
            looped.total_distance_m
        );
        let first = looped.geometry.first().unwrap();
        let last = looped.geometry.last().unwrap();
        assert!((first.x - last.x).abs() < 1e-2 && (first.y - last.y).abs() < 1e-2);
    }

    #[test]
    fn mid_edge_two_adjacent_edges_midpoint_to_midpoint() {
        let nodes = vec![
            (0.0, 0.0, 0.0, vec![1 << 1]),
            (400.0, 0.0, 4.0, vec![0 << 1, 2 << 1]),
            (800.0, 0.0, 12.0, vec![1 << 1]),
        ];
        let g = RoadGraph::from_raw_nodes(nodes, vec![])
            .unwrap()
            .with_node_classes(vec![ROAD_CLASS_PAVED, ROAD_CLASS_PAVED, ROAD_CLASS_DIRT]);

        let snapped = g
            .snap_route(
                &[
                    RouteAnchor { x: 200.0, y: 0.0, z: None, name: Some("Mid1".into()) },
                    RouteAnchor { x: 600.0, y: 0.0, z: None, name: Some("Mid2".into()) },
                ],
                false,
            )
            .unwrap();
        assert!(snapped.snapped_to_graph);
        assert!((snapped.anchors[0].x - 200.0).abs() < 0.1);
        assert!((snapped.anchors[0].z.unwrap() - 2.0).abs() < 0.05);
        assert!((snapped.anchors[1].x - 600.0).abs() < 0.1);
        assert!((snapped.anchors[1].z.unwrap() - 8.0).abs() < 0.05);
        assert!(
            (snapped.total_distance_m - 400.0).abs() < 0.5,
            "expected ~400 m (200 m + 200 m), got {:.2} m: {:?}",
            snapped.total_distance_m,
            snapped.geometry
        );
        assert!((snapped.surface.paved_m - 200.0).abs() < 0.5, "paved={:.2}", snapped.surface.paved_m);
        assert!((snapped.surface.dirt_m - 200.0).abs() < 0.5, "dirt={:.2}", snapped.surface.dirt_m);
        assert_eq!(snapped.surface_spans.len(), 2);
        assert_eq!(snapped.leg_geom_offsets, vec![0, 2]);
    }

    #[test]
    fn mid_edge_oneway_reverse_prefers_legal_turnaround_loop() {
        let nodes = vec![
            (0.0, 0.0, 0.0, vec![1 << 1]),
            (1000.0, 0.0, 0.0, vec![2 << 1]),
            (1000.0, 50.0, 0.0, vec![3 << 1]),
            (0.0, 50.0, 0.0, vec![0 << 1]),
        ];
        let g = RoadGraph::from_raw_nodes(nodes, vec![]).unwrap();
        let snapped = g
            .snap_route(
                &[
                    RouteAnchor { x: 600.0, y: 0.0, z: None, name: Some("A".into()) },
                    RouteAnchor { x: 200.0, y: 0.0, z: None, name: Some("B".into()) },
                ],
                false,
            )
            .unwrap();
        assert!(snapped.snapped_to_graph);
        assert!(
            snapped.geometry.iter().any(|p| p.y > 40.0),
            "expected legal turnaround loop around y=50 instead of wrong-way slice: {:?}",
            snapped.geometry
        );
        assert!(
            (snapped.total_distance_m - 1700.0).abs() < 1.0,
            "expected ~1700 m legal turnaround, got {:.2} m",
            snapped.total_distance_m
        );
    }

    #[test]
    fn routing_options_sanitized_enforces_admissibility_and_defaults() {
        let def = RoutingOptions::default();
        assert!(def.is_default());
        assert_eq!(def.surface_preference, SurfacePreference::Balanced);
        assert_eq!(def.highway_penalty, 1.0);
        assert_eq!(def.oneway_penalty, 4.5);
        assert_eq!(def.alley_penalty, 2.2);
        assert_eq!(def.backtrack_penalty, 2.2);
        assert_eq!(def.uturn_penalty_m, 80.0);
        assert!(def.avoid_stunt_jumps);
        assert!(def.prefer_bike_lanes);

        let dirty = RoutingOptions {
            surface_preference: SurfacePreference::PreferDirt,
            highway_penalty: f64::NAN,
            oneway_penalty: 0.2,
            alley_penalty: -3.0,
            backtrack_penalty: 99.0,
            uturn_penalty_m: -15.0,
            avoid_stunt_jumps: false,
            prefer_bike_lanes: false,
        }
        .sanitized();
        assert!(!dirty.is_default());
        assert_eq!(dirty.surface_preference, SurfacePreference::PreferDirt);
        assert_eq!(dirty.highway_penalty, 1.0);
        assert_eq!(dirty.oneway_penalty, 1.0);
        assert_eq!(dirty.alley_penalty, 1.0);
        assert_eq!(dirty.backtrack_penalty, 10.0);
        assert_eq!(dirty.uturn_penalty_m, 0.0);
        assert!(!dirty.avoid_stunt_jumps);
        assert!(!dirty.prefer_bike_lanes);

        let high = RoutingOptions {
            surface_preference: SurfacePreference::Balanced,
            highway_penalty: f64::INFINITY,
            oneway_penalty: f64::NEG_INFINITY,
            alley_penalty: 0.99,
            backtrack_penalty: 0.5,
            uturn_penalty_m: 999.0,
            avoid_stunt_jumps: true,
            prefer_bike_lanes: true,
        }
        .sanitized();
        assert_eq!(high.highway_penalty, 1.0);
        assert_eq!(high.oneway_penalty, 4.5);
        assert_eq!(high.alley_penalty, 1.0);
        assert_eq!(high.backtrack_penalty, 1.0);
        assert_eq!(high.uturn_penalty_m, 500.0);
        assert!(high.avoid_stunt_jumps);
        assert!(high.prefer_bike_lanes);
    }

    #[test]
    fn route_definition_without_routing_deserializes_to_default() {
        let legacy_json = r#"{
            "id": "legacy-route",
            "name": "Legacy",
            "description": "Old saved route",
            "loop_route": false,
            "reverse": false,
            "anchors": [{"x": 0.0, "y": 0.0, "z": 0.0, "name": null}],
            "waypoints": [],
            "geometry": [],
            "total_distance_m": 0.0,
            "elev_gain_m": 0.0,
            "profile_samples": [],
            "created_at_unix_s": 1,
            "updated_at_unix_s": 2
        }"#;
        let parsed: super::super::types::RouteDefinition =
            serde_json::from_str(legacy_json).expect("legacy RouteDefinition must deserialize");
        assert_eq!(parsed.routing, RoutingOptions::default());
        assert!(parsed.routing.is_default());
    }

    #[test]
    fn surface_preference_paved_and_dirt_routing() {
        // Direct dirt shortcut (nodes 0-1-2 = 200 m, node 1 is dirt)
        // Parallel paved road (nodes 0-3-4-2 = ~300 m, all paved)
        // Under PreferPaved: dirt shortcut costs 200 * 2.8 = 560 > 300 -> picks paved!
        let nodes_paved = vec![
            (0.0, 0.0, 0.0, vec![1 << 1, 3 << 1]),
            (100.0, 0.0, 0.0, vec![0 << 1, 2 << 1]),
            (200.0, 0.0, 0.0, vec![1 << 1, 4 << 1]),
            (50.0, 75.0, 0.0, vec![0 << 1, 4 << 1]),
            (150.0, 75.0, 0.0, vec![3 << 1, 2 << 1]),
        ];
        let g_paved = RoadGraph::from_raw_nodes(nodes_paved, vec![])
            .unwrap()
            .with_node_classes(vec![
                ROAD_CLASS_PAVED,
                ROAD_CLASS_DIRT,
                ROAD_CLASS_PAVED,
                ROAD_CLASS_PAVED,
                ROAD_CLASS_PAVED,
            ]);
        let anchors = [
            RouteAnchor { x: 0.0, y: 0.0, z: None, name: None },
            RouteAnchor { x: 200.0, y: 0.0, z: None, name: None },
        ];
        let balanced = g_paved
            .snap_route_with_options(&anchors, false, RoutingOptions::default())
            .unwrap();
        assert!(balanced.surface.dirt_m > 150.0, "balanced should take shorter dirt");

        let prefer_paved = g_paved
            .snap_route_with_options(
                &anchors,
                false,
                RoutingOptions {
                    surface_preference: SurfacePreference::PreferPaved,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(prefer_paved.surface.dirt_m, 0.0);
        assert!(prefer_paved.surface.paved_m > 250.0);
        assert!(prefer_paved.geometry.iter().any(|p| p.y > 50.0));

        // Direct paved road (nodes 0-1-2 = 200 m, paved)
        // Longer dirt trail (nodes 0-3-4-2 = ~300 m, nodes 3 & 4 are dirt)
        // Under PreferDirt: paved costs 200 * 2.6 = 520 > 300 -> picks dirt!
        let g_dirt = RoadGraph::from_raw_nodes(
            vec![
                (0.0, 0.0, 0.0, vec![1 << 1, 3 << 1]),
                (100.0, 0.0, 0.0, vec![0 << 1, 2 << 1]),
                (200.0, 0.0, 0.0, vec![1 << 1, 4 << 1]),
                (50.0, -75.0, 0.0, vec![0 << 1, 4 << 1]),
                (150.0, -75.0, 0.0, vec![3 << 1, 2 << 1]),
            ],
            vec![],
        )
        .unwrap()
        .with_node_classes(vec![
            ROAD_CLASS_PAVED,
            ROAD_CLASS_PAVED,
            ROAD_CLASS_PAVED,
            ROAD_CLASS_DIRT,
            ROAD_CLASS_DIRT,
        ]);
        let prefer_dirt = g_dirt
            .snap_route_with_options(
                &anchors,
                false,
                RoutingOptions {
                    surface_preference: SurfacePreference::PreferDirt,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(prefer_dirt.surface.dirt_m > 250.0);
        assert_eq!(prefer_dirt.surface.paved_m, 0.0);
        assert!(prefer_dirt.geometry.iter().any(|p| p.y < -50.0));
    }

    #[test]
    fn highway_penalty_detours_onto_parallel_paved_street() {
        // Highway path: 0 -> 1 -> 2 -> 3 (300 m; 1-2 is highway because both endpoints are highway)
        // Parallel paved street: 0 -> 4 -> 5 -> 3 (~500 m)
        // highway_penalty=4.0: 100*4 = 400 + 200 = 600 > 500 -> picks paved street!
        let nodes = vec![
            (0.0, 0.0, 0.0, vec![1 << 1, 4 << 1]),
            (100.0, 0.0, 0.0, vec![0 << 1, 2 << 1]),
            (200.0, 0.0, 0.0, vec![1 << 1, 3 << 1]),
            (300.0, 0.0, 0.0, vec![2 << 1, 5 << 1]),
            (100.0, 100.0, 0.0, vec![0 << 1, 5 << 1]),
            (200.0, 100.0, 0.0, vec![4 << 1, 3 << 1]),
        ];
        let g = RoadGraph::from_raw_nodes(nodes, vec![])
            .unwrap()
            .with_node_classes(vec![
                ROAD_CLASS_PAVED,
                ROAD_CLASS_HIGHWAY,
                ROAD_CLASS_HIGHWAY,
                ROAD_CLASS_PAVED,
                ROAD_CLASS_PAVED,
                ROAD_CLASS_PAVED,
            ]);
        let anchors = [
            RouteAnchor { x: 0.0, y: 0.0, z: None, name: None },
            RouteAnchor { x: 300.0, y: 0.0, z: None, name: None },
        ];

        let default_route = g
            .snap_route_with_options(&anchors, false, RoutingOptions::default())
            .unwrap();
        assert!((default_route.surface.highway_m - 100.0).abs() < 1e-2);

        let avoid_hw = g
            .snap_route_with_options(
                &anchors,
                false,
                RoutingOptions {
                    highway_penalty: 4.0,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(avoid_hw.surface.highway_m, 0.0);
        assert!(avoid_hw.geometry.iter().any(|p| p.y > 50.0));

        // PreferDirt also raises highway multiplier to >= 2.6 even if highway_penalty is 1.0.
        let nodes_hw_dirt = vec![
            (0.0, 0.0, 0.0, vec![1 << 1, 4 << 1]),
            (100.0, 0.0, 0.0, vec![0 << 1, 2 << 1]),
            (200.0, 0.0, 0.0, vec![1 << 1, 3 << 1]),
            (300.0, 0.0, 0.0, vec![2 << 1, 5 << 1]),
            (100.0, 80.0, 0.0, vec![0 << 1, 5 << 1]),
            (200.0, 80.0, 0.0, vec![4 << 1, 3 << 1]),
        ];
        let g_hw_dirt = RoadGraph::from_raw_nodes(nodes_hw_dirt, vec![])
            .unwrap()
            .with_node_classes(vec![
                ROAD_CLASS_DIRT,
                ROAD_CLASS_HIGHWAY,
                ROAD_CLASS_HIGHWAY,
                ROAD_CLASS_DIRT,
                ROAD_CLASS_DIRT,
                ROAD_CLASS_DIRT,
            ]);
        let prefer_dirt = g_hw_dirt
            .snap_route_with_options(
                &anchors,
                false,
                RoutingOptions {
                    surface_preference: SurfacePreference::PreferDirt,
                    highway_penalty: 1.0,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(prefer_dirt.surface.highway_m, 0.0);
        assert!(prefer_dirt.surface.dirt_m > 300.0);
    }

    #[test]
    fn oneway_penalty_controls_wrong_way_vs_legal_detour() {
        // Short wrong-way edge: raw direction is 1 -> 0 (100 m), so going 0 -> 1 is wrong-way.
        // Legal detour: 0 -> 2 -> 3 -> 1 (~600 m).
        let nodes = vec![
            (0.0, 0.0, 0.0, vec![2 << 1]),
            (100.0, 0.0, 0.0, vec![0 << 1]),
            (0.0, 250.0, 0.0, vec![3 << 1]),
            (100.0, 250.0, 0.0, vec![1 << 1]),
        ];
        let g = RoadGraph::from_raw_nodes(nodes, vec![]).unwrap();
        let anchors = [
            RouteAnchor { x: 0.0, y: 0.0, z: None, name: None },
            RouteAnchor { x: 100.0, y: 0.0, z: None, name: None },
        ];

        // oneway_penalty = 1.0 allows the 100 m wrong-way connector directly.
        let allow_wrong_way = g
            .snap_route_with_options(
                &anchors,
                false,
                RoutingOptions {
                    oneway_penalty: 1.0,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(
            (allow_wrong_way.total_distance_m - 100.0).abs() < 1e-2,
            "expected direct 100 m wrong-way connector, got {:.2} m",
            allow_wrong_way.total_distance_m
        );
        assert!(!allow_wrong_way.geometry.iter().any(|p| p.y > 10.0));

        // oneway_penalty = 8.0 costs 800 > 600 -> detours legally via y = 250.
        let strict_legal = g
            .snap_route_with_options(
                &anchors,
                false,
                RoutingOptions {
                    oneway_penalty: 8.0,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(
            strict_legal.geometry.iter().any(|p| p.y > 200.0),
            "expected legal detour around y=250, got {:?}",
            strict_legal.geometry
        );
        assert!(
            (strict_legal.total_distance_m - 600.0).abs() < 1e-2,
            "expected ~600 m legal detour, got {:.2} m",
            strict_legal.total_distance_m
        );
    }

    #[test]
    fn derelict_span_avoidance_warnings_drawbridge_and_stunt_jump_dedup() {
        use super::super::types::{FLAG_DERELICT_SPAN, FLAG_DRAWBRIDGE};

        // Direct bridge 0(0,0) -> 1(100,0) [derelict] -> 2(200,0) [derelict] -> 3(300,0)
        // Intact detour 0 -> 4(100,200) -> 5(200,200) [drawbridge] -> 3 (~547 m << 50x derelict!)
        // Stunt jump #1 at (150, 5): overlaps derelict span -> suppressed when crossing derelict bridge!
        // Stunt jump #2 at (150, 210): near intact drawbridge detour -> emitted!
        let graph_json = r#"{"regions":{"main":{"nodes":[
            [0,0,0,[2,8]],
            [100,0,0,[0,4]],
            [200,0,0,[2,6]],
            [300,0,0,[4,10]],
            [100,200,0,[0,10]],
            [200,200,0,[8,6]]
        ]}}}"#;
        let meta = serde_json::json!({
            "version": 2,
            "node_count": 6,
            "node_class": [0, 0, 0, 0, 0, 0],
            "node_flags": [0, FLAG_DERELICT_SPAN, FLAG_DERELICT_SPAN, 0, 0, FLAG_DRAWBRIDGE],
            "stunt_jumps": [[150.0, 5.0, 0.0], [150.0, 210.0, 0.0]]
        })
        .to_string();
        let g = RoadGraph::load_from_json_with_meta(graph_json, None, Some(&meta)).unwrap();
        let anchors = [
            RouteAnchor { x: 0.0, y: 0.0, z: None, name: None },
            RouteAnchor { x: 300.0, y: 0.0, z: None, name: None },
        ];

        // Default (avoid_stunt_jumps = true): detours via intact drawbridge, 0 derelict warnings,
        // 1 Drawbridge warning, and 1 StuntJump warning on the detour.
        let safe = g
            .snap_route_with_options(&anchors, false, RoutingOptions::default())
            .unwrap();
        assert!(safe.geometry.iter().any(|p| p.y > 150.0));
        assert!(
            !safe.warnings.iter().any(|w| w.kind == RouteWarningKind::DerelictBridgeGap),
            "safe route must avoid derelict spans: {:?}",
            safe.warnings
        );
        assert_eq!(
            safe.warnings.iter().filter(|w| w.kind == RouteWarningKind::Drawbridge).count(),
            1,
            "expected 1 merged drawbridge warning: {:?}",
            safe.warnings
        );
        assert_eq!(
            safe.warnings.iter().filter(|w| w.kind == RouteWarningKind::StuntJump).count(),
            1,
            "expected 1 stunt jump warning on detour: {:?}",
            safe.warnings
        );

        // avoid_stunt_jumps = false: crosses direct derelict bridge, merges 3 contiguous edges into
        // 1 DerelictBridgeGap warning, and suppresses overlapping StuntJump at (150, 5).
        let direct = g
            .snap_route_with_options(
                &anchors,
                false,
                RoutingOptions {
                    avoid_stunt_jumps: false,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!((direct.total_distance_m - 300.0).abs() < 1e-2);
        assert_eq!(direct.warnings.len(), 1, "warnings: {:?}", direct.warnings);
        assert_eq!(direct.warnings[0].kind, RouteWarningKind::DerelictBridgeGap);
        assert!(direct.warnings[0].start_m.abs() < 1e-2);
        assert!((direct.warnings[0].end_m - 300.0).abs() < 1e-2);

        // Saved-route audit helper finds the same derelict gap and suppresses the overlapping stunt jump.
        let audited = g.compute_route_warnings(&direct.geometry);
        assert_eq!(
            audited.iter().filter(|w| w.kind == RouteWarningKind::DerelictBridgeGap).count(),
            1,
            "audited warnings: {audited:?}"
        );
        assert!(
            !audited.iter().any(|w| w.kind == RouteWarningKind::StuntJump),
            "overlapping stunt jump should be suppressed in audit: {audited:?}"
        );
    }

    #[test]
    fn derelict_snap_bias_prefers_intact_edge_within_40m() {
        use super::super::types::FLAG_DERELICT_SPAN;

        // Derelict bridge along y=0, intact bridge along y=20 (within 40 m).
        let graph_json = r#"{"regions":{"main":{"nodes":[
            [0,0,0,[2,4]],
            [200,0,0,[0,6]],
            [0,20,0,[0,6]],
            [200,20,0,[2,4]]
        ]}}}"#;
        let meta = serde_json::json!({
            "version": 2,
            "node_count": 4,
            "node_class": [0, 0, 0, 0],
            "node_flags": [FLAG_DERELICT_SPAN, FLAG_DERELICT_SPAN, 0, 0]
        })
        .to_string();
        let g = RoadGraph::load_from_json_with_meta(graph_json, None, Some(&meta)).unwrap();

        let cands = g.snap_edge_candidates_with_options(100.0, 2.0, 100.0, 4, &RoutingOptions::default());
        assert_eq!(cands[0].u, 2);
        assert_eq!(cands[0].v, 3);
        let derelict = cands.iter().find(|c| c.u == 0 && c.v == 1).unwrap();
        assert!((derelict.bias_m - 25.0).abs() < 1e-3);

        let allow = g.snap_edge_candidates_with_options(
            100.0,
            2.0,
            100.0,
            4,
            &RoutingOptions {
                avoid_stunt_jumps: false,
                ..Default::default()
            },
        );
        assert_eq!(allow[0].u, 0);
        assert_eq!(allow[0].v, 1);
        assert_eq!(allow[0].bias_m, 0.0);
    }

    #[test]
    fn highway_bike_lane_overrides_avoid_highways_and_respects_prefer_dirt() {
        use super::super::types::{FLAG_ARTERIAL, FLAG_HAS_BIKE_LANE, FLAG_ROAD_STREET};

        // Direct highway 0(0,0) -> 1(100,0) -> 2(200,0) -> 3(300,0) (300 m; 1-2 is highway).
        // Parallel paved detour 0 -> 4(100,100) -> 5(200,100) -> 3 (~383 m).
        // With highway_penalty=4.0:
        // - Without bike lane on 1-2: 1-2 costs 400 -> total > 600 -> detours via 4-5.
        // - With bda=1 && bit23 (FLAG_ARTERIAL | FLAG_HAS_BIKE_LANE | FLAG_ROAD_STREET) on 1-2:
        //   highway_penalty is overridden -> stays on direct highway!
        let nodes = vec![
            (0.0, 0.0, 0.0, vec![1 << 1, 4 << 1]),
            (100.0, 0.0, 0.0, vec![0 << 1, 2 << 1]),
            (200.0, 0.0, 0.0, vec![1 << 1, 3 << 1]),
            (300.0, 0.0, 0.0, vec![2 << 1, 5 << 1]),
            (100.0, 100.0, 0.0, vec![0 << 1, 5 << 1]),
            (200.0, 100.0, 0.0, vec![4 << 1, 3 << 1]),
        ];
        let classes = vec![
            ROAD_CLASS_PAVED,
            ROAD_CLASS_HIGHWAY,
            ROAD_CLASS_HIGHWAY,
            ROAD_CLASS_PAVED,
            ROAD_CLASS_PAVED,
            ROAD_CLASS_PAVED,
        ];
        let hwy_bike = FLAG_ARTERIAL | FLAG_HAS_BIKE_LANE | FLAG_ROAD_STREET;
        let g = RoadGraph::from_raw_nodes(nodes, vec![])
            .unwrap()
            .with_node_meta(classes, vec![0, hwy_bike, hwy_bike, 0, 0, 0]);
        assert_eq!(g.edge_class_typed(1, 2), RoadClass::Highway);
        assert_eq!(g.edge_bike_kind(1, 2), Some(BikeKind::BikeLane));

        let anchors = [
            RouteAnchor { x: 0.0, y: 0.0, z: None, name: None },
            RouteAnchor { x: 300.0, y: 0.0, z: None, name: None },
        ];
        let avoid_hw_opts = RoutingOptions {
            highway_penalty: 4.0,
            prefer_bike_lanes: false,
            ..Default::default()
        };
        let route_bike = g.snap_route_with_options(&anchors, false, avoid_hw_opts).unwrap();
        assert!((route_bike.surface.highway_m - 100.0).abs() < 1e-2);
        assert!((route_bike.total_distance_m - 300.0).abs() < 1e-2);

        // Sanity: removing bike lane from node 2 makes avoid_highways detour via 4-5.
        let g_no_bike = g.clone().with_node_meta(
            vec![
                ROAD_CLASS_PAVED,
                ROAD_CLASS_HIGHWAY,
                ROAD_CLASS_HIGHWAY,
                ROAD_CLASS_PAVED,
                ROAD_CLASS_PAVED,
                ROAD_CLASS_PAVED,
            ],
            vec![0, hwy_bike, FLAG_ARTERIAL | FLAG_ROAD_STREET, 0, 0, 0],
        );
        assert_eq!(g_no_bike.edge_bike_kind(1, 2), None);
        let route_detour = g_no_bike
            .snap_route_with_options(&anchors, false, avoid_hw_opts)
            .unwrap();
        assert_eq!(route_detour.surface.highway_m, 0.0);
        assert!(route_detour.geometry.iter().any(|p| p.y > 50.0));

        // PreferDirt still penalizes a paved highway bike lane relative to a nearby dirt bypass.
        // Direct paved highway bike lane: 0-1-2-3 (300 m, all paved/hwy-with-bike-lane).
        // Dirt bypass: 0-4-5-3 (~383 m, all dirt) -> under PreferDirt, paved costs 300*2.6=780 > 383.
        let g_dirt_bypass = RoadGraph::from_raw_nodes(
            vec![
                (0.0, 0.0, 0.0, vec![1 << 1, 4 << 1]),
                (100.0, 0.0, 0.0, vec![0 << 1, 2 << 1]),
                (200.0, 0.0, 0.0, vec![1 << 1, 3 << 1]),
                (300.0, 0.0, 0.0, vec![2 << 1, 5 << 1]),
                (100.0, 80.0, 0.0, vec![0 << 1, 5 << 1]),
                (200.0, 80.0, 0.0, vec![4 << 1, 3 << 1]),
            ],
            vec![],
        )
        .unwrap()
        .with_node_meta(
            vec![
                ROAD_CLASS_DIRT,
                ROAD_CLASS_HIGHWAY,
                ROAD_CLASS_HIGHWAY,
                ROAD_CLASS_DIRT,
                ROAD_CLASS_DIRT,
                ROAD_CLASS_DIRT,
            ],
            vec![0, hwy_bike, hwy_bike, 0, 0, 0],
        );
        let prefer_dirt = g_dirt_bypass
            .snap_route_with_options(
                &anchors,
                false,
                RoutingOptions {
                    surface_preference: SurfacePreference::PreferDirt,
                    highway_penalty: 4.0,
                    prefer_bike_lanes: true,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(prefer_dirt.surface.highway_m, 0.0);
        assert!(prefer_dirt.surface.dirt_m > 300.0);
    }

    #[test]
    fn prefer_bike_lanes_admissible_bias_and_surface_preference_interaction() {
        use super::super::types::{FLAG_BIKE_PATH, FLAG_HAS_BIKE_LANE, FLAG_ROAD_STREET, FLAG_ROUGH_SURFACE};

        // Direct non-bike street: 0(0,0) -> 1(100,0) -> 2(200,0) (200 m).
        // Slightly longer bike-lane street: 0 -> 3(100,50) -> 2 (~223.6 m, ratio 1.12x < 1.25x).
        // Much longer bike-lane street: 0 -> 4(100,-100) -> 2 (~282.8 m, ratio 1.41x > 1.25x).
        let bike_lane = FLAG_HAS_BIKE_LANE | FLAG_ROAD_STREET;
        let nodes = vec![
            (0.0, 0.0, 0.0, vec![1 << 1, 3 << 1, 4 << 1]),
            (100.0, 0.0, 0.0, vec![0 << 1, 2 << 1]),
            (200.0, 0.0, 0.0, vec![1 << 1, 3 << 1, 4 << 1]),
            (100.0, 50.0, 0.0, vec![0 << 1, 2 << 1]),
            (100.0, -100.0, 0.0, vec![0 << 1, 2 << 1]),
        ];
        let g = RoadGraph::from_raw_nodes(nodes, vec![])
            .unwrap()
            .with_node_meta(
                vec![ROAD_CLASS_PAVED; 5],
                vec![bike_lane, 0, bike_lane, bike_lane, bike_lane],
            );
        let anchors = [
            RouteAnchor { x: 0.0, y: 0.0, z: None, name: None },
            RouteAnchor { x: 200.0, y: 0.0, z: None, name: None },
        ];

        // Default (prefer_bike_lanes = true): chooses the 223.6 m bike lane (cost 223.6 < 200*1.25=250).
        let with_bias = g
            .snap_route_with_options(&anchors, false, RoutingOptions::default())
            .unwrap();
        assert!(with_bias.geometry.iter().any(|p| p.y > 40.0));
        assert!((with_bias.total_distance_m - 223.61).abs() < 1.0);

        // prefer_bike_lanes = false: chooses the shorter 200 m direct street.
        let no_bias = g
            .snap_route_with_options(
                &anchors,
                false,
                RoutingOptions {
                    prefer_bike_lanes: false,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(no_bias.geometry.iter().all(|p| p.y.abs() < 1.0));
        assert!((no_bias.total_distance_m - 200.0).abs() < 1e-2);

        // Verify step_multiplier stays >= 1.0 (strict A* admissibility) for all combinations.
        let opts = RoutingOptions {
            highway_penalty: 0.1,
            oneway_penalty: 0.1,
            alley_penalty: 0.1,
            backtrack_penalty: 0.1,
            uturn_penalty_m: -50.0,
            avoid_stunt_jumps: true,
            prefer_bike_lanes: true,
            surface_preference: SurfacePreference::Balanced,
        };
        let cm = EdgeCostModel::new(opts, None, None, None, None);
        for (u, v) in [(0, 1), (0, 3), (1, 2), (3, 2)] {
            assert!(cm.step_multiplier(&g, u, v, false) >= 1.0);
        }

        // PreferPaved still prefers a slightly longer paved street (200 m * 1.25 = 250) over a
        // direct unpaved trail (150 m * 2.8 = 420).
        let unpaved = FLAG_BIKE_PATH | FLAG_ROUGH_SURFACE;
        let g_surface = RoadGraph::from_raw_nodes(
            vec![
                (0.0, 0.0, 0.0, vec![1 << 1, 3 << 1]),
                (75.0, 0.0, 0.0, vec![0 << 1, 2 << 1]),
                (150.0, 0.0, 0.0, vec![1 << 1, 3 << 1]),
                (75.0, 66.14, 0.0, vec![0 << 1, 2 << 1]),
            ],
            vec![],
        )
        .unwrap()
        .with_node_meta(
            vec![ROAD_CLASS_PAVED, ROAD_CLASS_DIRT, ROAD_CLASS_PAVED, ROAD_CLASS_PAVED],
            vec![unpaved, unpaved, unpaved, 0],
        );
        let paved_anchors = [
            RouteAnchor { x: 0.0, y: 0.0, z: None, name: None },
            RouteAnchor { x: 150.0, y: 0.0, z: None, name: None },
        ];
        let prefer_paved = g_surface
            .snap_route_with_options(
                &paved_anchors,
                false,
                RoutingOptions {
                    surface_preference: SurfacePreference::PreferPaved,
                    prefer_bike_lanes: true,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(prefer_paved.surface.dirt_m, 0.0);
        assert!(prefer_paved.geometry.iter().any(|p| p.y > 50.0));

        // Without bike meta (`node_flags` empty), `prefer_bike_lanes` is a no-op.
        let g_no_meta = RoadGraph::from_raw_nodes(
            vec![
                (0.0, 0.0, 0.0, vec![1 << 1, 3 << 1]),
                (100.0, 0.0, 0.0, vec![0 << 1, 2 << 1]),
                (200.0, 0.0, 0.0, vec![1 << 1, 3 << 1]),
                (100.0, 50.0, 0.0, vec![0 << 1, 2 << 1]),
            ],
            vec![],
        )
        .unwrap();
        assert!(!g_no_meta.has_bike_meta());
        let cm_no_meta = EdgeCostModel::new(RoutingOptions::default(), None, None, None, None);
        assert_eq!(cm_no_meta.step_multiplier(&g_no_meta, 0, 1, false), 1.0);
    }
}
