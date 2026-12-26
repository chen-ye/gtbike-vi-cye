//! Route storage management, road-graph snapping (with chord fallback),
//! and active route progression runner for `gtbikevi-bridge`.

use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, RwLock as StdRwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use gtbikevi_physics::{
    build_profile_samples, compute_path_stats, cumulative_distances_3d, decimate_to_waypoints,
    sample_upcoming_elevation_with_cum_dist, RoadGraph, RouteAnchor, RouteDefinition, RoutePoint,
    RouteWarning, RouteWarningKind, RouteWaypoint, RoutingOptions, SurfaceBreakdown, SurfaceSpan,
    DEFAULT_PROFILE_SAMPLES, DEFAULT_WP_HEADING_DEG, DEFAULT_WP_MAX_SPACING_M,
    DEFAULT_WP_MIN_SPACING_M,
};
use gtbikevi_protocol::RouteTarget;
use serde::{Deserialize, Serialize};

use crate::storage::{self, SessionRecord};

const MIN_LOOKAHEAD_RADIUS_M: f32 = 45.0;
const LOOKAHEAD_TIME_S: f32 = 5.5;
const MAX_LOOKAHEAD_RADIUS_M: f32 = 180.0;
const SHARP_TURN_MAX_LOOKAHEAD_M: f32 = 50.0;
const SHARP_TURN_DOT_THRESHOLD: f32 = -0.174; // cos(100°) ≈ -0.1736
const FINAL_FINISH_RADIUS_M: f32 = 12.0;
const DEFAULT_SHAPE_PREVIEW_POINTS: usize = 40;
const OFF_ROUTE_PROJECTION_MAX_M: f64 = 60.0;
const PROJECTION_MIN_WINDOW_VERTS: usize = 8;
const PROJECTION_BACK_WINDOW_M: f64 = MAX_LOOKAHEAD_RADIUS_M as f64 + 40.0;
const WP_EXACT_MATCH_TOL_M: f64 = 1e-3;
pub const UPCOMING_WINDOW_M: f64 = 2000.0;
pub const UPCOMING_STEP_M: f64 = 25.0;

#[inline]
fn now_unix_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[inline]
fn dist_2d(ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let dx = bx - ax;
    let dy = by - ay;
    (dx * dx + dy * dy).sqrt()
}

#[inline]
fn dist_3d_wp(a: RouteWaypoint, b: RouteWaypoint) -> f32 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let dz = b.z - a.z;
    (dx * dx + dy * dy + dz * dz).sqrt()
}

#[inline]
fn dist_3d_f64(a: [f32; 3], b: [f32; 3]) -> f64 {
    let dx = (b[0] - a[0]) as f64;
    let dy = (b[1] - a[1]) as f64;
    let dz = (b[2] - a[2]) as f64;
    (dx * dx + dy * dy + dz * dz).sqrt()
}

#[inline]
fn point_to_segment_dist_t_2d_f64(px: f64, py: f64, a: [f32; 3], b: [f32; 3]) -> (f64, f64) {
    let ax = a[0] as f64;
    let ay = a[1] as f64;
    let abx = (b[0] as f64) - ax;
    let aby = (b[1] as f64) - ay;
    let len_sq = abx * abx + aby * aby;
    if len_sq < 1e-12 {
        let dx = px - ax;
        let dy = py - ay;
        return ((dx * dx + dy * dy).sqrt(), 0.0);
    }
    let t = (((px - ax) * abx + (py - ay) * aby) / len_sq).clamp(0.0, 1.0);
    let dx = px - (ax + t * abx);
    let dy = py - (ay + t * aby);
    ((dx * dx + dy * dy).sqrt(), t)
}

#[inline]
fn point_to_segment_dist_t_3d_f64(p: [f32; 3], a: [f32; 3], b: [f32; 3]) -> (f64, f64) {
    let px = p[0] as f64;
    let py = p[1] as f64;
    let pz = p[2] as f64;
    let ax = a[0] as f64;
    let ay = a[1] as f64;
    let az = a[2] as f64;
    let abx = (b[0] as f64) - ax;
    let aby = (b[1] as f64) - ay;
    let abz = (b[2] as f64) - az;
    let len_sq = abx * abx + aby * aby + abz * abz;
    if len_sq < 1e-12 {
        let dx = px - ax;
        let dy = py - ay;
        let dz = pz - az;
        return ((dx * dx + dy * dy + dz * dz).sqrt(), 0.0);
    }
    let t = (((px - ax) * abx + (py - ay) * aby + (pz - az) * abz) / len_sq).clamp(0.0, 1.0);
    let dx = px - (ax + t * abx);
    let dy = py - (ay + t * aby);
    let dz = pz - (az + t * abz);
    ((dx * dx + dy * dy + dz * dz).sqrt(), t)
}

/// Map each oriented waypoint monotonically onto its matching vertex (or segment projection
/// when waypoints lie along straight segments between sparse geometry vertices).
fn map_waypoints_to_geometry(
    geom: &[[f32; 3]],
    cum_dist: &[f64],
    wps: &[RouteWaypoint],
) -> (Vec<usize>, Vec<f64>) {
    let n = geom.len();
    if n == 0 || cum_dist.len() != n || wps.is_empty() {
        return (Vec::new(), Vec::new());
    }

    let mut wp_idx = Vec::with_capacity(wps.len());
    let mut wp_dist = Vec::with_capacity(wps.len());
    let mut seg_cursor = 0usize;
    let mut arc_cursor = 0.0f64;

    for wp in wps {
        let target = [wp.x, wp.y, wp.z];

        // Fast path: decimated waypoints are exact vertices of `geometry`, scanned monotonically.
        let mut exact_match = None;
        for (i, &pt) in geom.iter().enumerate().skip(seg_cursor) {
            if dist_3d_f64(pt, target) <= WP_EXACT_MATCH_TOL_M {
                exact_match = Some(i);
                break;
            }
        }

        if let Some(idx) = exact_match {
            let d = cum_dist[idx];
            wp_idx.push(idx);
            wp_dist.push(d);
            // Step past the matched vertex when possible so closed loops (wp[last] == wp[0])
            // and out-and-back routes resolve revisited coordinates to the later occurrence.
            seg_cursor = (idx + 1).min(n - 1);
            arc_cursor = d;
            continue;
        }

        if n == 1 {
            wp_idx.push(0);
            wp_dist.push(0.0);
            continue;
        }

        // Fallback for waypoints that fall along geometry segments instead of exact vertices.
        let search_start = seg_cursor.saturating_sub(1).min(n - 2);
        let mut best_seg = search_start;
        let mut best_arc = arc_cursor;
        let mut best_d3 = f64::INFINITY;
        for seg in search_start..(n - 1) {
            let (d3, t) = point_to_segment_dist_t_3d_f64(target, geom[seg], geom[seg + 1]);
            let seg_len = (cum_dist[seg + 1] - cum_dist[seg]).max(0.0);
            let arc = cum_dist[seg] + t * seg_len;
            if arc + 1e-6 < arc_cursor {
                continue;
            }
            if d3 < best_d3 {
                best_d3 = d3;
                best_seg = seg;
                best_arc = arc.max(arc_cursor);
            }
        }
        wp_idx.push(best_seg);
        wp_dist.push(best_arc);
        seg_cursor = best_seg;
        arc_cursor = best_arc;
    }

    (wp_idx, wp_dist)
}

#[inline]
fn is_sharp_turn(prev: RouteWaypoint, wp: RouteWaypoint, next: RouteWaypoint) -> bool {
    let in_dx = wp.x - prev.x;
    let in_dy = wp.y - prev.y;
    let in_len = (in_dx * in_dx + in_dy * in_dy).sqrt();
    let out_dx = next.x - wp.x;
    let out_dy = next.y - wp.y;
    let out_len = (out_dx * out_dx + out_dy * out_dy).sqrt();
    if in_len < 1e-3 || out_len < 1e-3 {
        return false;
    }
    let dot = (in_dx * out_dx + in_dy * out_dy) / (in_len * out_len);
    dot < SHARP_TURN_DOT_THRESHOLD
}

/// Compact route listing item (omits dense `geometry`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouteSummary {
    pub id: String,
    pub name: String,
    pub description: String,
    pub loop_route: bool,
    pub reverse: bool,
    pub waypoint_count: usize,
    pub anchor_count: usize,
    pub total_distance_m: f32,
    pub elev_gain_m: f32,
    pub profile_samples: Vec<u8>,
    #[serde(default)]
    pub surface: SurfaceBreakdown,
    /// Normalized 2D silhouette `[px, py]` in `0..=255` (west->east, north=0->south=255).
    pub shape_preview: Vec<[u8; 2]>,
    #[serde(default)]
    pub warning_count: usize,
    #[serde(default)]
    pub has_derelict_warning: bool,
    pub updated_at_unix_s: u64,
}

impl RouteSummary {
    pub fn from_with_graph(r: &RouteDefinition, graph: Option<&RoadGraph>) -> Self {
        let warnings = graph
            .map(|g| g.compute_route_warnings(&r.geometry))
            .unwrap_or_default();
        let warning_count = warnings.len();
        let has_derelict_warning = warnings
            .iter()
            .any(|w| w.kind == RouteWarningKind::DerelictBridgeGap);
        let anchor_pts: Vec<RoutePoint>;
        let preview_src = if r.geometry.len() >= 2 {
            r.geometry.as_slice()
        } else {
            anchor_pts = r
                .anchors
                .iter()
                .map(|a| RoutePoint {
                    x: a.x,
                    y: a.y,
                    z: a.z.unwrap_or(0.0),
                })
                .collect();
            anchor_pts.as_slice()
        };
        let shape_preview = build_shape_preview(preview_src, DEFAULT_SHAPE_PREVIEW_POINTS);
        Self {
            id: r.id.clone(),
            name: r.name.clone(),
            description: r.description.clone(),
            loop_route: r.loop_route,
            reverse: r.reverse,
            waypoint_count: r.waypoints.len(),
            anchor_count: r.anchors.len(),
            total_distance_m: r.total_distance_m,
            elev_gain_m: r.elev_gain_m,
            profile_samples: r.profile_samples.clone(),
            surface: r.surface,
            shape_preview,
            warning_count,
            has_derelict_warning,
            updated_at_unix_s: r.updated_at_unix_s,
        }
    }
}

impl From<&RouteDefinition> for RouteSummary {
    fn from(r: &RouteDefinition) -> Self {
        Self::from_with_graph(r, None)
    }
}

/// Full route payload returned by `GET /api/routes/{id}` with computed warnings (never persisted).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouteDetailResponse {
    #[serde(flatten)]
    pub route: RouteDefinition,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<RouteWarning>,
}

/// Where a newly activated route should begin tracking from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteStartMode {
    #[default]
    Start,
    Nearest,
}

/// Live active-route telemetry summary included in `UiSnapshot` and `/api/routes/activate`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActiveRouteSummary {
    pub id: String,
    pub name: String,
    pub current_wp: usize,
    pub total_wps: usize,
    pub distance_done_m: f32,
    pub distance_remaining_m: f32,
    pub total_distance_m: f32,
    pub distance_to_next_m: f32,
    pub loop_route: bool,
    pub reverse: bool,
    pub finished: bool,
    pub profile_samples: Vec<u8>,
    pub upcoming_step_m: u16,
    pub upcoming_origin_m: f32,
    pub upcoming_elev_m: Vec<f32>,
}

/// Response returned by `POST /api/routes/snap`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnappedRouteResponse {
    pub anchors: Vec<RouteAnchor>,
    pub waypoints: Vec<RouteWaypoint>,
    pub geometry: Vec<RoutePoint>,
    pub total_distance_m: f32,
    pub elev_gain_m: f32,
    pub profile_samples: Vec<u8>,
    #[serde(default)]
    pub surface: SurfaceBreakdown,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub surface_spans: Vec<SurfaceSpan>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub leg_geom_offsets: Vec<usize>,
    pub snapped_to_graph: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unsnapped_legs: Vec<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<RouteWarning>,
    #[serde(default)]
    pub routing: RoutingOptions,
}

/// GPX recording file metadata returned by `GET /api/recordings`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordingInfo {
    pub filename: String,
    pub size_bytes: u64,
    pub modified_unix_s: u64,
}

/// Tracks live progression along an active route with speed-scaled lookahead advancement.
#[derive(Debug, Clone)]
pub struct ActiveRouteRunner {
    pub route: RouteDefinition,
    pub current_index: usize,
    pub visited_count: usize,
    pub loop_route: bool,
    pub reverse: bool,
    pub finished: bool,
    pub distance_done_m: f32,
    pub distance_remaining_m: f32,
    pub distance_to_next_m: f32,
    pub last_advance_pos: Option<(f32, f32)>,
    geom_points: Vec<[f32; 3]>,
    geom_cum_dist: Vec<f64>,
    geom_total_m: f64,
    wp_geom_idx: Vec<usize>,
    wp_geom_dist: Vec<f64>,
    on_closing_leg: bool,
}

impl ActiveRouteRunner {
    pub fn new(route: RouteDefinition, loop_route: Option<bool>, reverse: Option<bool>) -> Self {
        Self::new_with_start_mode(route, loop_route, reverse, RouteStartMode::Start, None)
    }

    pub fn new_with_start_mode(
        route: RouteDefinition,
        loop_route: Option<bool>,
        reverse: Option<bool>,
        start_mode: RouteStartMode,
        rider_pos: Option<(f32, f32)>,
    ) -> Self {
        let loop_route = loop_route.unwrap_or(route.loop_route);
        let reverse = reverse.unwrap_or(route.reverse);
        let finished = route.waypoints.is_empty();
        let geom_points: Vec<[f32; 3]> = if reverse {
            route.geometry.iter().rev().map(|p| [p.x, p.y, p.z]).collect()
        } else {
            route.geometry.iter().map(|p| [p.x, p.y, p.z]).collect()
        };
        let geom_cum_dist = cumulative_distances_3d(&geom_points);
        let geom_total_m = geom_cum_dist.last().copied().unwrap_or(0.0);
        let eff_wps: Vec<RouteWaypoint> = if reverse {
            route.waypoints.iter().rev().copied().collect()
        } else {
            route.waypoints.clone()
        };
        let (wp_geom_idx, wp_geom_dist) =
            map_waypoints_to_geometry(&geom_points, &geom_cum_dist, &eff_wps);
        let total = if geom_points.len() >= 2 && geom_total_m > 1e-3 {
            geom_total_m as f32
        } else {
            route.total_distance_m.max(0.0)
        };
        let mut runner = Self {
            route,
            current_index: 0,
            visited_count: 0,
            loop_route,
            reverse,
            finished,
            distance_done_m: 0.0,
            distance_remaining_m: if finished { 0.0 } else { total },
            distance_to_next_m: 0.0,
            last_advance_pos: None,
            geom_points,
            geom_cum_dist,
            geom_total_m,
            wp_geom_idx,
            wp_geom_dist,
            on_closing_leg: false,
        };

        if start_mode != RouteStartMode::Nearest || runner.finished {
            return runner;
        }
        let Some((px, py)) = rider_pos else {
            return runner;
        };
        if !px.is_finite() || !py.is_finite() {
            return runner;
        }

        let mut best_idx = 0usize;
        let mut best_dist = f32::INFINITY;
        for (i, wp) in eff_wps.iter().enumerate() {
            let d = dist_2d(px, py, wp.x, wp.y);
            if d < best_dist {
                best_dist = d;
                best_idx = i;
            }
        }

        // Advance one waypoint forward if the rider is already past `best_idx` along the
        // outgoing segment so rejoining doesn't force an unnecessary U-turn.
        let mut join_idx = best_idx;
        if eff_wps.len() > 1 && (best_idx + 1 < eff_wps.len() || runner.loop_route) {
            let next_idx = if best_idx + 1 < eff_wps.len() {
                best_idx + 1
            } else {
                0
            };
            let wp = eff_wps[best_idx];
            let next = eff_wps[next_idx];
            let seg_dx = next.x - wp.x;
            let seg_dy = next.y - wp.y;
            let seg_len = (seg_dx * seg_dx + seg_dy * seg_dy).sqrt();
            if seg_len > 1e-3 {
                let proj = (px - wp.x) * (seg_dx / seg_len) + (py - wp.y) * (seg_dy / seg_len);
                if proj > 0.0 {
                    join_idx = next_idx;
                }
            }
        }

        let dist_to_next = dist_2d(px, py, eff_wps[join_idx].x, eff_wps[join_idx].y).max(0.0);
        runner.current_index = join_idx;
        runner.visited_count = join_idx;
        runner.on_closing_leg = runner.loop_route && best_idx + 1 == eff_wps.len() && join_idx == 0;
        runner.distance_to_next_m = dist_to_next;
        let lap_done = runner
            .project_to_geometry_window(px, py, None, false)
            .map(|(arc, _)| arc)
            .unwrap_or_else(|| runner.lap_done_at_anchor(join_idx));
        let total_f64 = runner.total_distance_m() as f64;
        let lap_done = lap_done.clamp(0.0, total_f64);
        runner.distance_remaining_m = (total_f64 - lap_done).max(0.0) as f32;
        runner.distance_done_m = lap_done as f32;
        runner
    }

    pub fn restore(
        route: RouteDefinition,
        current_index: usize,
        visited_count: usize,
        loop_route: bool,
        reverse: bool,
    ) -> Self {
        let mut runner = Self::new(route, Some(loop_route), Some(reverse));
        let len = runner.route.waypoints.len();
        if len > 0 {
            runner.current_index = current_index.min(len - 1);
            runner.visited_count = visited_count;
            runner.on_closing_leg =
                runner.loop_route && len > 1 && runner.current_index == 0 && runner.visited_count >= len;
            let total = runner.total_distance_m() as f64;
            let lap_done = runner.lap_done_at_anchor(runner.current_index).clamp(0.0, total);
            let completed_laps = runner.completed_laps(len);
            runner.distance_remaining_m = (total - lap_done).max(0.0) as f32;
            runner.distance_done_m = (completed_laps as f64 * total + lap_done) as f32;
        }
        runner
    }

    #[inline]
    fn has_dense_geometry(&self) -> bool {
        self.geom_points.len() >= 2
            && self.geom_total_m > 1e-3
            && self.wp_geom_idx.len() == self.route.waypoints.len()
            && self.wp_geom_dist.len() == self.route.waypoints.len()
    }

    #[inline]
    fn total_distance_m(&self) -> f32 {
        if self.has_dense_geometry() {
            self.geom_total_m as f32
        } else {
            self.route.total_distance_m.max(0.0)
        }
    }

    #[inline]
    fn completed_laps(&self, wp_count: usize) -> usize {
        if !self.loop_route || wp_count == 0 {
            return 0;
        }
        let laps = self.visited_count / wp_count;
        if self.on_closing_leg && self.current_index == 0 {
            laps.saturating_sub(1)
        } else {
            laps
        }
    }

    fn lap_done_at_anchor(&self, idx: usize) -> f64 {
        if self.has_dense_geometry() {
            if self.loop_route && self.on_closing_leg && idx == 0 {
                return self.wp_geom_dist.last().copied().unwrap_or(self.geom_total_m);
            }
            return self.wp_geom_dist.get(idx).copied().unwrap_or(0.0);
        }
        let total = self.total_distance_m() as f64;
        (total - self.remaining_segments_from(idx) as f64).max(0.0)
    }

    fn project_to_geometry_window(
        &self,
        pos_x: f32,
        pos_y: f32,
        prev_lap_done: Option<f64>,
        allow_wrapped_tail: bool,
    ) -> Option<(f64, bool)> {
        if !self.has_dense_geometry() || !pos_x.is_finite() || !pos_y.is_finite() {
            return None;
        }
        let last_seg = self.geom_points.len() - 2;
        let idx = self.current_index.min(self.wp_geom_idx.len() - 1);
        let (anchor_gidx, curr_gidx, win_end) =
            if self.loop_route && self.on_closing_leg && idx == 0 {
                let last_wp_gidx = *self.wp_geom_idx.last()?;
                (last_wp_gidx, last_seg, last_seg)
            } else {
                let prev_gidx = if idx > 0 { self.wp_geom_idx[idx - 1] } else { 0 };
                let curr_gidx = self.wp_geom_idx[idx];
                (
                    prev_gidx,
                    curr_gidx,
                    (curr_gidx + PROJECTION_MIN_WINDOW_VERTS).min(last_seg),
                )
            };

        let mut win_start = anchor_gidx.saturating_sub(PROJECTION_MIN_WINDOW_VERTS);
        let anchor_arc = self.geom_cum_dist[anchor_gidx];
        while win_start > 0 && anchor_arc - self.geom_cum_dist[win_start] < PROJECTION_BACK_WINDOW_M
        {
            win_start -= 1;
        }
        win_start = win_start.min(last_seg);
        let win_end = win_end.max(curr_gidx.min(last_seg)).min(last_seg);

        let px = pos_x as f64;
        let py = pos_y as f64;
        let mut best_dist2d = f64::INFINITY;
        let mut best_arc = 0.0f64;
        let mut best_is_prev_tail = false;

        let mut consider_range = |start: usize, end: usize, is_prev_tail: bool| {
            for seg in start..=end {
                let (d2d, t) = point_to_segment_dist_t_2d_f64(
                    px,
                    py,
                    self.geom_points[seg],
                    self.geom_points[seg + 1],
                );
                let seg_len = (self.geom_cum_dist[seg + 1] - self.geom_cum_dist[seg]).max(0.0);
                let arc = (self.geom_cum_dist[seg] + t * seg_len).clamp(0.0, self.geom_total_m);

                let is_better = if d2d + 1e-2 < best_dist2d {
                    true
                } else if (d2d - best_dist2d).abs() <= 1e-2 {
                    match prev_lap_done {
                        Some(prev) => (arc - prev).abs() < (best_arc - prev).abs(),
                        None => d2d < best_dist2d,
                    }
                } else {
                    false
                };
                if is_better {
                    best_dist2d = d2d;
                    best_arc = arc;
                    best_is_prev_tail = is_prev_tail;
                }
            }
        };

        consider_range(win_start, win_end, false);

        // When lookahead advances a loop route from wp[0] to wp[1] while the rider is still
        // approaching the start/finish seam, include the wrapped tail of the previous lap so
        // distance and elevation remain continuous across the wrap boundary.
        if allow_wrapped_tail {
            let mut tail_start = last_seg.saturating_sub(PROJECTION_MIN_WINDOW_VERTS);
            while tail_start > 0
                && self.geom_total_m - self.geom_cum_dist[tail_start] < PROJECTION_BACK_WINDOW_M
            {
                tail_start -= 1;
            }
            consider_range(tail_start.min(last_seg), last_seg, true);
        }

        if best_dist2d > OFF_ROUTE_PROJECTION_MAX_M {
            return None;
        }
        Some((best_arc.clamp(0.0, self.geom_total_m), best_is_prev_tail))
    }

    pub fn effective_waypoints(&self) -> Vec<RouteWaypoint> {
        if self.reverse {
            self.route.waypoints.iter().rev().copied().collect()
        } else {
            self.route.waypoints.clone()
        }
    }

    pub fn effective_profile_samples(&self) -> Vec<u8> {
        if self.reverse {
            self.route.profile_samples.iter().rev().copied().collect()
        } else {
            self.route.profile_samples.clone()
        }
    }

    pub fn effective_upcoming_elevation(&self) -> (u16, f32, Vec<f32>) {
        if self.finished || self.geom_points.len() < 2 {
            return (0, 0.0, Vec::new());
        }
        let (origin_m, samples) = sample_upcoming_elevation_with_cum_dist(
            &self.geom_points,
            &self.geom_cum_dist,
            self.distance_done_m as f64,
            UPCOMING_WINDOW_M,
            UPCOMING_STEP_M,
            self.loop_route,
        );
        if samples.len() >= 2 {
            (UPCOMING_STEP_M as u16, origin_m, samples)
        } else {
            (0, 0.0, Vec::new())
        }
    }

    fn remaining_segments_from(&self, idx: usize) -> f32 {
        if self.has_dense_geometry() {
            if let Some(&wp_dist) = self.wp_geom_dist.get(idx) {
                return (self.geom_total_m - wp_dist).max(0.0) as f32;
            }
        }
        let wps = self.effective_waypoints();
        if idx + 1 >= wps.len() {
            return 0.0;
        }
        let mut sum = 0.0f32;
        for pair in wps[idx..].windows(2) {
            sum += dist_3d_wp(pair[0], pair[1]);
        }
        sum
    }

    /// Update progression from rider world coordinates `(pos_x, pos_y)` and speed.
    /// Returns `true` if the target waypoint changed or the route finished.
    pub fn update(&mut self, pos_x: f32, pos_y: f32, actual_speed_mps: f32) -> bool {
        let wps = self.effective_waypoints();
        if wps.is_empty() {
            self.finished = true;
            self.distance_to_next_m = 0.0;
            self.distance_remaining_m = 0.0;
            return false;
        }
        if self.finished {
            return false;
        }
        if self.current_index >= wps.len() {
            self.current_index = wps.len() - 1;
        }

        let speed = if actual_speed_mps.is_finite() {
            actual_speed_mps.max(0.0)
        } else {
            0.0
        };

        let prev_total = self.total_distance_m() as f64;
        let prev_lap_done = if prev_total > 1e-3 && self.loop_route {
            Some((self.distance_done_m as f64).rem_euclid(prev_total))
        } else {
            Some((self.distance_done_m as f64).clamp(0.0, prev_total))
        };

        let mut changed = false;
        let mut dist_to_next = 0.0f32;
        let max_steps = wps.len();

        for _ in 0..max_steps {
            let wp = wps[self.current_index];
            dist_to_next = dist_2d(pos_x, pos_y, wp.x, wp.y);
            let is_final = self.current_index + 1 >= wps.len();

            if !is_final {
                let mut threshold = wp
                    .radius_m
                    .max(MIN_LOOKAHEAD_RADIUS_M)
                    .max(speed * LOOKAHEAD_TIME_S)
                    .min(MAX_LOOKAHEAD_RADIUS_M);
                if self.current_index > 0 {
                    let prev = wps[self.current_index - 1];
                    let next = wps[self.current_index + 1];
                    if is_sharp_turn(prev, wp, next) {
                        threshold = threshold.min(SHARP_TURN_MAX_LOOKAHEAD_M);
                    }
                }
                if dist_to_next <= threshold {
                    self.current_index += 1;
                    self.visited_count += 1;
                    self.on_closing_leg = false;
                    self.last_advance_pos = Some((pos_x, pos_y));
                    changed = true;
                    continue;
                }
                break;
            }

            if self.loop_route {
                let threshold = wp
                    .radius_m
                    .max(MIN_LOOKAHEAD_RADIUS_M)
                    .max(speed * LOOKAHEAD_TIME_S)
                    .min(MAX_LOOKAHEAD_RADIUS_M);
                if wps.len() > 1 && dist_to_next <= threshold {
                    self.current_index = 0;
                    self.visited_count += 1;
                    self.on_closing_leg = true;
                    self.last_advance_pos = Some((pos_x, pos_y));
                    changed = true;
                    continue;
                }
                break;
            }

            if dist_to_next <= FINAL_FINISH_RADIUS_M {
                self.finished = true;
                self.visited_count += 1;
                self.last_advance_pos = Some((pos_x, pos_y));
                self.distance_to_next_m = 0.0;
                self.distance_remaining_m = 0.0;
                self.distance_done_m = self.total_distance_m();
                return true;
            }
            break;
        }

        self.distance_to_next_m = dist_to_next.max(0.0);
        let allow_wrapped_tail =
            self.loop_route && self.current_index == 1 && self.visited_count >= wps.len();
        let total = self.total_distance_m() as f64;
        let (lap_done, on_prev_lap_tail) = self
            .project_to_geometry_window(pos_x, pos_y, prev_lap_done, allow_wrapped_tail)
            .unwrap_or_else(|| (self.lap_done_at_anchor(self.current_index), false));
        let lap_done = lap_done.clamp(0.0, total);
        self.distance_remaining_m = (total - lap_done).max(0.0) as f32;
        let mut completed_laps = self.completed_laps(wps.len());
        if on_prev_lap_tail {
            completed_laps = completed_laps.saturating_sub(1);
        }
        self.distance_done_m = (completed_laps as f64 * total + lap_done) as f32;

        changed
    }

    pub fn to_protocol_target(&self) -> RouteTarget {
        let wps = self.effective_waypoints();
        if wps.is_empty() {
            return RouteTarget::default();
        }
        let idx = self.current_index.min(wps.len() - 1);
        let wp = wps[idx];
        let (upcoming_step_m, upcoming_origin_m, upcoming_elev_m) =
            self.effective_upcoming_elevation();
        let upcoming_elev_dm = upcoming_elev_m
            .into_iter()
            .map(|z_m| {
                if z_m.is_finite() {
                    (z_m * 10.0).round().clamp(i16::MIN as f32, i16::MAX as f32) as i16
                } else {
                    0
                }
            })
            .collect();
        RouteTarget {
            active: !self.finished,
            is_final: idx + 1 >= wps.len() && !self.loop_route,
            loop_route: self.loop_route,
            wp_index: idx.min(u16::MAX as usize) as u16,
            wp_total: wps.len().min(u16::MAX as usize) as u16,
            target_x: wp.x,
            target_y: wp.y,
            target_z: wp.z,
            distance_done_m: self.distance_done_m,
            distance_remaining_m: self.distance_remaining_m,
            distance_to_next_m: self.distance_to_next_m,
            total_distance_m: self.total_distance_m(),
            profile_samples: self.effective_profile_samples(),
            upcoming_step_m,
            upcoming_origin_m,
            upcoming_elev_dm,
        }
    }

    pub fn to_ui_summary(&self) -> ActiveRouteSummary {
        let (upcoming_step_m, upcoming_origin_m, upcoming_elev_m) =
            self.effective_upcoming_elevation();
        ActiveRouteSummary {
            id: self.route.id.clone(),
            name: self.route.name.clone(),
            current_wp: self.current_index,
            total_wps: self.route.waypoints.len(),
            distance_done_m: self.distance_done_m,
            distance_remaining_m: self.distance_remaining_m,
            total_distance_m: self.total_distance_m(),
            distance_to_next_m: self.distance_to_next_m,
            loop_route: self.loop_route,
            reverse: self.reverse,
            finished: self.finished,
            profile_samples: self.effective_profile_samples(),
            upcoming_step_m,
            upcoming_origin_m,
            upcoming_elev_m,
        }
    }

    pub fn to_session_record(&self) -> SessionRecord {
        SessionRecord::Route {
            route_id: Some(self.route.id.clone()),
            current_index: self.current_index,
            visited_count: self.visited_count,
            loop_route: self.loop_route,
            reverse: self.reverse,
        }
    }
}

/// Lifecycle state of the Leonida `RoadGraph` and map cache sync.
#[derive(Clone, Default)]
pub enum MapGraphState {
    #[default]
    Missing,
    Downloading,
    LoadingGraph,
    Ready(Arc<RoadGraph>),
    Failed(String),
}

impl MapGraphState {
    pub fn graph(&self) -> Option<Arc<RoadGraph>> {
        match self {
            Self::Ready(g) => Some(g.clone()),
            _ => None,
        }
    }

    pub fn is_loaded(&self) -> bool {
        matches!(self, Self::Ready(_))
    }

    pub fn is_loading(&self) -> bool {
        matches!(self, Self::Downloading | Self::LoadingGraph)
    }

    pub fn sync_status(&self) -> &'static str {
        match self {
            Self::Downloading | Self::LoadingGraph => "syncing",
            Self::Failed(_) => "error",
            Self::Missing | Self::Ready(_) => "idle",
        }
    }

    pub fn sync_error(&self) -> Option<&str> {
        match self {
            Self::Failed(err) => Some(err.as_str()),
            _ => None,
        }
    }
}

/// Shared route repository, optional road graph, and active route state.
pub struct RouteManager {
    pub routes_dir: Option<PathBuf>,
    pub map_dir: PathBuf,
    pub out_dir: PathBuf,
    pub graph_state: MapGraphState,
    pub graph_generation: u64,
    pub roads_json_cache: Arc<StdRwLock<Option<(u64, Arc<String>)>>>,
    pub active: Option<ActiveRouteRunner>,
    pub in_memory_routes: Vec<RouteDefinition>,
    pub live_track: Vec<RoutePoint>,
    needs_udp_send: bool,
    pending_session_records: Vec<SessionRecord>,
}

impl RouteManager {
    pub fn new(routes_dir: Option<PathBuf>, map_dir: PathBuf, out_dir: PathBuf) -> Self {
        Self {
            routes_dir,
            map_dir,
            out_dir,
            graph_state: MapGraphState::Missing,
            graph_generation: 0,
            roads_json_cache: Arc::new(StdRwLock::new(None)),
            active: None,
            in_memory_routes: Vec::new(),
            live_track: Vec::new(),
            needs_udp_send: false,
            pending_session_records: Vec::new(),
        }
    }

    pub fn road_graph(&self) -> Option<Arc<RoadGraph>> {
        self.graph_state.graph()
    }

    pub fn set_graph_ready(&mut self, graph: Arc<RoadGraph>) {
        self.graph_state = MapGraphState::Ready(graph);
        self.graph_generation = self.graph_generation.wrapping_add(1);
        if let Ok(mut guard) = self.roads_json_cache.write() {
            *guard = None;
        }
    }

    pub fn graph_source(&self) -> &'static str {
        match &self.graph_state {
            MapGraphState::Ready(g) => match g.source_kind() {
                Some("local") | Some("local_rpf") => "local_rpf",
                _ => "gtavimap",
            },
            _ => "none",
        }
    }

    pub fn graph_has_bike_meta(&self) -> bool {
        match &self.graph_state {
            MapGraphState::Ready(g) => g.has_bike_meta(),
            _ => false,
        }
    }

    pub fn graph_loaded(&self) -> bool {
        self.graph_state.is_loaded()
    }

    pub fn graph_loading(&self) -> bool {
        self.graph_state.is_loading()
    }

    pub fn map_sync_status(&self) -> &'static str {
        self.graph_state.sync_status()
    }

    pub fn map_sync_error(&self) -> Option<String> {
        self.graph_state.sync_error().map(str::to_string)
    }

    pub fn graph_nodes(&self) -> usize {
        match &self.graph_state {
            MapGraphState::Ready(g) => g.node_count(),
            _ => 0,
        }
    }

    pub fn graph_has_meta(&self) -> bool {
        match &self.graph_state {
            MapGraphState::Ready(g) => g.has_meta(),
            _ => false,
        }
    }

    pub fn mark_udp_send_needed(&mut self) {
        self.needs_udp_send = true;
    }

    pub fn take_udp_send_needed(&mut self) -> bool {
        let needed = self.needs_udp_send;
        self.needs_udp_send = false;
        needed
    }

    pub fn take_pending_session_records(&mut self) -> Vec<SessionRecord> {
        std::mem::take(&mut self.pending_session_records)
    }

    pub fn active_summary(&self) -> Option<ActiveRouteSummary> {
        self.active.as_ref().map(ActiveRouteRunner::to_ui_summary)
    }

    pub fn active_protocol_target(&self) -> RouteTarget {
        self.active
            .as_ref()
            .map(ActiveRouteRunner::to_protocol_target)
            .unwrap_or_default()
    }

    pub fn list_routes(&self) -> Vec<RouteDefinition> {
        if let Some(ref dir) = self.routes_dir {
            storage::list_routes(dir)
        } else {
            let mut routes = self.in_memory_routes.clone();
            routes.sort_by(|a, b| {
                b.updated_at_unix_s
                    .cmp(&a.updated_at_unix_s)
                    .then_with(|| a.id.cmp(&b.id))
            });
            routes
        }
    }

    pub fn load_route(&self, id: &str) -> io::Result<RouteDefinition> {
        storage::validate_safe_route_id(id)?;
        if let Some(ref dir) = self.routes_dir {
            storage::load_route(dir, id)
        } else {
            self.in_memory_routes
                .iter()
                .find(|r| r.id == id)
                .cloned()
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "route not found"))
        }
    }

    pub fn save_route(&mut self, route: &RouteDefinition) -> io::Result<RouteDefinition> {
        storage::validate_safe_route_id(&route.id)?;
        let saved = route.clone();
        if let Some(ref dir) = self.routes_dir {
            storage::save_route(dir, &saved)?;
        } else if let Some(existing) = self.in_memory_routes.iter_mut().find(|r| r.id == saved.id) {
            *existing = saved.clone();
        } else {
            self.in_memory_routes.push(saved.clone());
        }
        Ok(saved)
    }

    pub fn delete_route(&mut self, id: &str) -> io::Result<()> {
        storage::validate_safe_route_id(id)?;
        if let Some(ref dir) = self.routes_dir {
            storage::delete_route(dir, id)?;
        } else {
            let before = self.in_memory_routes.len();
            self.in_memory_routes.retain(|r| r.id != id);
            if self.in_memory_routes.len() == before {
                return Err(io::Error::new(io::ErrorKind::NotFound, "route not found"));
            }
        }
        if self.active.as_ref().is_some_and(|a| a.route.id == id) {
            self.stop_route();
        }
        Ok(())
    }

    pub fn unique_route_id(&self, name: &str) -> String {
        let base = storage::slugify_route_id(name);
        let existing_ids: Vec<String> = self.list_routes().into_iter().map(|r| r.id).collect();
        if !existing_ids.iter().any(|id| id == &base) {
            return base;
        }
        for n in 2..=9999 {
            let suffix = format!("-{n}");
            let max_prefix = 48usize.saturating_sub(suffix.len());
            let prefix = base[..base.len().min(max_prefix)].trim_end_matches('-');
            let candidate = format!("{prefix}{suffix}");
            if !existing_ids.iter().any(|id| id == &candidate) {
                return candidate;
            }
        }
        format!("{base}-{}", now_unix_s())
    }

    pub fn activate_route_with_mode(
        &mut self,
        id: &str,
        loop_route: Option<bool>,
        reverse: Option<bool>,
        start_mode: RouteStartMode,
        rider_pos: Option<(f32, f32)>,
    ) -> io::Result<ActiveRouteSummary> {
        let route = self.load_route(id)?;
        let runner = ActiveRouteRunner::new_with_start_mode(
            route,
            loop_route,
            reverse,
            start_mode,
            rider_pos,
        );
        let summary = runner.to_ui_summary();
        let rec = runner.to_session_record();
        self.active = Some(runner);
        self.needs_udp_send = true;
        self.pending_session_records.push(rec);
        Ok(summary)
    }

    pub fn stop_route(&mut self) {
        self.active = None;
        self.needs_udp_send = true;
        self.pending_session_records.push(SessionRecord::Route {
            route_id: None,
            current_index: 0,
            visited_count: 0,
            loop_route: false,
            reverse: false,
        });
    }

    pub fn update_active(&mut self, pos_x: f32, pos_y: f32, actual_speed_mps: f32) -> bool {
        let Some(runner) = self.active.as_mut() else {
            return false;
        };
        let changed = runner.update(pos_x, pos_y, actual_speed_mps);
        if changed {
            self.needs_udp_send = true;
            self.pending_session_records
                .push(runner.to_session_record());
        }
        changed
    }

    /// Snap anchors using the loaded `RoadGraph` if available, or fall back to direct chord
    /// geometry so `/api/routes/snap` never fails even in ephemeral/offline mode.
    #[cfg(test)]
    pub fn snap_route(
        &self,
        anchors: &[RouteAnchor],
        loop_route: bool,
    ) -> Result<SnappedRouteResponse, String> {
        snap_route_with_graph(self.road_graph(), anchors, loop_route)
    }

    pub fn build_route_from_geometry(
        &self,
        id: String,
        name: String,
        description: String,
        loop_route: bool,
        reverse: bool,
        anchors: Vec<RouteAnchor>,
        geometry: Vec<RoutePoint>,
        existing_created_at: Option<u64>,
    ) -> RouteDefinition {
        let now = now_unix_s();
        let waypoints = decimate_to_waypoints(
            &geometry,
            DEFAULT_WP_MIN_SPACING_M as f32,
            DEFAULT_WP_MAX_SPACING_M as f32,
            DEFAULT_WP_HEADING_DEG as f32,
        );
        let (total_distance_m, elev_gain_m) = compute_path_stats(&geometry);
        let profile_samples = build_profile_samples(&geometry, DEFAULT_PROFILE_SAMPLES);
        RouteDefinition {
            id,
            name,
            description,
            loop_route,
            reverse,
            anchors,
            waypoints,
            geometry,
            total_distance_m,
            elev_gain_m,
            profile_samples,
            surface: SurfaceBreakdown::default(),
            surface_spans: Vec::new(),
            routing: RoutingOptions::default(),
            created_at_unix_s: existing_created_at.unwrap_or(now),
            updated_at_unix_s: now,
        }
    }

    pub fn list_recordings(&self) -> Vec<RecordingInfo> {
        let Ok(entries) = fs::read_dir(&self.out_dir) else {
            return Vec::new();
        };
        let mut items = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            if !ext.eq_ignore_ascii_case("gpx") {
                continue;
            }
            let Some(filename) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let modified_unix_s = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            items.push(RecordingInfo {
                filename: filename.to_string(),
                size_bytes: meta.len(),
                modified_unix_s,
            });
        }
        items.sort_by(|a, b| {
            b.modified_unix_s
                .cmp(&a.modified_unix_s)
                .then_with(|| b.filename.cmp(&a.filename))
        });
        items
    }
}

/// Snap anchors using an optional `Arc<RoadGraph>`, or fall back to direct chord geometry.
/// Designed to run inside `tokio::task::spawn_blocking` so heavy A* searches never stall Tokio.
#[cfg(test)]
pub fn snap_route_with_graph(
    graph: Option<Arc<RoadGraph>>,
    anchors: &[RouteAnchor],
    loop_route: bool,
) -> Result<SnappedRouteResponse, String> {
    snap_route_with_graph_and_options(graph, anchors, loop_route, RoutingOptions::default())
}

/// Snap anchors using an optional `Arc<RoadGraph>` and configurable, admissible [`RoutingOptions`],
/// or fall back to direct chord geometry when no road graph is loaded.
pub fn snap_route_with_graph_and_options(
    graph: Option<Arc<RoadGraph>>,
    anchors: &[RouteAnchor],
    loop_route: bool,
    options: RoutingOptions,
) -> Result<SnappedRouteResponse, String> {
    if anchors.is_empty() {
        return Err("at least one anchor is required".to_string());
    }
    let options = options.sanitized();
    if let Some(graph) = graph {
        let snapped = graph.snap_route_with_options(anchors, loop_route, options)?;
        return Ok(SnappedRouteResponse {
            anchors: snapped.anchors,
            waypoints: snapped.waypoints,
            geometry: snapped.geometry,
            total_distance_m: snapped.total_distance_m,
            elev_gain_m: snapped.elev_gain_m,
            profile_samples: snapped.profile_samples,
            surface: snapped.surface,
            surface_spans: snapped.surface_spans,
            leg_geom_offsets: snapped.leg_geom_offsets,
            snapped_to_graph: snapped.snapped_to_graph,
            unsnapped_legs: snapped.unsnapped_legs,
            warnings: snapped.warnings,
            routing: snapped.routing,
        });
    }

    let normalized_anchors: Vec<RouteAnchor> = anchors
        .iter()
        .map(|a| RouteAnchor {
            x: a.x,
            y: a.y,
            z: Some(a.z.unwrap_or(0.0)),
            name: a.name.clone(),
        })
        .collect();

    let mut geometry: Vec<RoutePoint> = normalized_anchors
        .iter()
        .map(|a| RoutePoint {
            x: a.x,
            y: a.y,
            z: a.z.unwrap_or(0.0),
        })
        .collect();
    if loop_route && geometry.len() >= 2 {
        let first = geometry[0];
        geometry.push(first);
    }

    let leg_geom_offsets: Vec<usize> = (0..normalized_anchors.len()).collect();
    let leg_count = if normalized_anchors.len() < 2 {
        0
    } else if loop_route {
        normalized_anchors.len()
    } else {
        normalized_anchors.len() - 1
    };
    let unsnapped_legs: Vec<usize> = (0..leg_count).collect();

    let waypoints = decimate_to_waypoints(
        &geometry,
        DEFAULT_WP_MIN_SPACING_M as f32,
        DEFAULT_WP_MAX_SPACING_M as f32,
        DEFAULT_WP_HEADING_DEG as f32,
    );
    let (total_distance_m, elev_gain_m) = compute_path_stats(&geometry);
    let profile_samples = build_profile_samples(&geometry, DEFAULT_PROFILE_SAMPLES);

    Ok(SnappedRouteResponse {
        anchors: normalized_anchors,
        waypoints,
        geometry,
        total_distance_m,
        elev_gain_m,
        profile_samples,
        surface: SurfaceBreakdown::default(),
        surface_spans: Vec::new(),
        leg_geom_offsets,
        snapped_to_graph: false,
        unsnapped_legs,
        warnings: Vec::new(),
        routing: options,
    })
}

/// Downsample a route polyline to at most `max_points` normalized `[px, py]` vertices
/// preserving true 1:1 aspect ratio centered inside `0..=255`.
///
/// `px` increases west-to-east (`0..=255`) and `py` increases north-to-south (`0` = north,
/// `255` = south), ready directly for SVG `viewBox="0 0 255 255"` with zero flipping.
pub fn build_shape_preview(geometry: &[RoutePoint], max_points: usize) -> Vec<[u8; 2]> {
    if geometry.len() < 2 || max_points < 2 {
        return Vec::new();
    }

    let finite: Vec<RoutePoint> = geometry
        .iter()
        .copied()
        .filter(|p| p.x.is_finite() && p.y.is_finite())
        .collect();
    if finite.len() < 2 {
        return Vec::new();
    }

    let sampled: Vec<RoutePoint> = if finite.len() <= max_points {
        finite
    } else {
        let last_idx = finite.len() - 1;
        let denom = max_points - 1;
        (0..max_points)
            .map(|i| finite[(i * last_idx) / denom])
            .collect()
    };

    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for p in &sampled {
        min_x = min_x.min(p.x);
        max_x = max_x.max(p.x);
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
    }

    let span = (max_x - min_x).max(max_y - min_y).max(1.0);
    let cx = (min_x + max_x) * 0.5;
    let cy = (min_y + max_y) * 0.5;

    sampled
        .into_iter()
        .map(|p| {
            let px = (((p.x - cx) / span) + 0.5) * 255.0;
            let py = (((cy - p.y) / span) + 0.5) * 255.0;
            [
                px.round().clamp(0.0, 255.0) as u8,
                py.round().clamp(0.0, 255.0) as u8,
            ]
        })
        .collect()
}

/// Downsample a world-space ride breadcrumb track to at most `max_points` `[x, y]` pairs,
/// always preserving the first and last point when downsampling occurs.
pub fn downsample_trail(track: &[RoutePoint], max_points: usize) -> Vec<[f32; 2]> {
    if max_points == 0 || track.is_empty() {
        return Vec::new();
    }
    if track.len() <= max_points {
        return track.iter().map(|p| [p.x, p.y]).collect();
    }
    if max_points == 1 {
        return vec![[track[0].x, track[0].y]];
    }
    let last_idx = track.len() - 1;
    let denom = max_points - 1;
    (0..max_points)
        .map(|i| {
            let idx = (i * last_idx) / denom;
            let p = track[idx];
            [p.x, p.y]
        })
        .collect()
}

/// Build representative anchors (start, end, plus evenly spaced intermediates up to 12 total).
pub fn anchors_from_geometry(geometry: &[RoutePoint]) -> Vec<RouteAnchor> {
    if geometry.is_empty() {
        return Vec::new();
    }
    if geometry.len() <= 2 {
        return geometry
            .iter()
            .map(|p| RouteAnchor {
                x: p.x,
                y: p.y,
                z: Some(p.z),
                name: None,
            })
            .collect();
    }
    let max_anchors = 12usize;
    let count = geometry.len().min(max_anchors);
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let idx = (i * (geometry.len() - 1)) / (count - 1);
        let p = geometry[idx];
        out.push(RouteAnchor {
            x: p.x,
            y: p.y,
            z: Some(p.z),
            name: None,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_route(loop_route: bool, reverse: bool) -> RouteDefinition {
        RouteDefinition {
            id: "test-loop".to_string(),
            name: "Test Loop".to_string(),
            description: "300m straight line".to_string(),
            loop_route,
            reverse,
            anchors: vec![
                RouteAnchor {
                    x: 0.0,
                    y: 0.0,
                    z: Some(0.0),
                    name: Some("Start".into()),
                },
                RouteAnchor {
                    x: 300.0,
                    y: 0.0,
                    z: Some(10.0),
                    name: Some("End".into()),
                },
            ],
            waypoints: vec![
                RouteWaypoint {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    radius_m: 20.0,
                },
                RouteWaypoint {
                    x: 100.0,
                    y: 0.0,
                    z: 0.0,
                    radius_m: 20.0,
                },
                RouteWaypoint {
                    x: 200.0,
                    y: 0.0,
                    z: 0.0,
                    radius_m: 20.0,
                },
                RouteWaypoint {
                    x: 300.0,
                    y: 0.0,
                    z: 0.0,
                    radius_m: 20.0,
                },
            ],
            geometry: vec![
                RoutePoint {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                },
                RoutePoint {
                    x: 300.0,
                    y: 0.0,
                    z: 0.0,
                },
            ],
            total_distance_m: 300.0,
            elev_gain_m: 0.0,
            profile_samples: vec![10, 80, 160, 240],
            surface: SurfaceBreakdown::default(),
            surface_spans: Vec::new(),
            routing: RoutingOptions::default(),
            created_at_unix_s: 100,
            updated_at_unix_s: 200,
        }
    }

    #[test]
    fn speed_scaled_lookahead_advances_smoothly_and_finishes() {
        let mut runner = ActiveRouteRunner::new(sample_route(false, false), None, None);

        // Start 55 m away from wp[0] at 0 m/s: threshold is max(20, 45, 0) = 45 m -> no advance.
        assert!(!runner.update(-55.0, 0.0, 0.0));
        assert_eq!(runner.current_index, 0);
        assert!((runner.distance_to_next_m - 55.0).abs() < 0.01);
        assert!((runner.distance_remaining_m - 300.0).abs() < 0.01);
        assert_eq!(runner.distance_done_m, 0.0);

        // Move to 40 m before wp[0] at 15 m/s: lookahead = 82.5 m -> advances to wp[1] (100, 0).
        assert!(runner.update(-40.0, 0.0, 15.0));
        assert_eq!(runner.current_index, 1);
        assert_eq!(runner.visited_count, 1);
        assert!(!runner.finished);

        // At x = 50 (50 m before wp[1]), speed = 5 m/s -> threshold = 45 m -> no advance.
        assert!(!runner.update(50.0, 0.0, 5.0));
        assert_eq!(runner.current_index, 1);
        assert!((runner.distance_to_next_m - 50.0).abs() < 0.01);
        assert!((runner.distance_remaining_m - 250.0).abs() < 0.01);
        assert!((runner.distance_done_m - 50.0).abs() < 0.01);

        // Pass wp[1] at x = 95 (within 55 m lookahead at 10 m/s) -> advances to wp[2] (200, 0).
        assert!(runner.update(95.0, 0.0, 10.0));
        assert_eq!(runner.current_index, 2);

        // At x = 180 (20 m before wp[2]): advances to wp[3] (300, 0).
        assert!(runner.update(180.0, 0.0, 10.0));
        assert_eq!(runner.current_index, 3);
        assert!(!runner.finished);

        // Final waypoint does NOT finish at 20 m away (strict 12 m threshold).
        assert!(!runner.update(280.0, 0.0, 12.0));
        assert!(!runner.finished);
        assert!((runner.distance_remaining_m - 20.0).abs() < 0.01);
        assert!((runner.distance_done_m - 280.0).abs() < 0.01);

        // Finishes when within 12 m of final waypoint.
        assert!(runner.update(289.0, 0.0, 8.0));
        assert!(runner.finished);
        assert_eq!(runner.distance_remaining_m, 0.0);
        assert_eq!(runner.distance_done_m, 300.0);
        assert_eq!(runner.distance_to_next_m, 0.0);

        let target = runner.to_protocol_target();
        assert!(!target.active);
        assert!(target.is_final);
        assert_eq!(target.profile_samples, vec![10, 80, 160, 240]);

        // Subsequent updates after finish are no-ops.
        assert!(!runner.update(289.0, 0.0, 0.0));
    }

    #[test]
    fn fast_downhill_advances_early_on_straight_and_caps_at_max() {
        let mut route = sample_route(false, false);
        route.waypoints = vec![
            RouteWaypoint { x: 0.0, y: 0.0, z: 0.0, radius_m: 20.0 },
            RouteWaypoint { x: 300.0, y: 0.0, z: 0.0, radius_m: 20.0 },
            RouteWaypoint { x: 600.0, y: 0.0, z: 0.0, radius_m: 20.0 },
            RouteWaypoint { x: 900.0, y: 0.0, z: 0.0, radius_m: 20.0 },
        ];
        route.geometry = route
            .waypoints
            .iter()
            .map(|w| RoutePoint { x: w.x, y: w.y, z: w.z })
            .collect();
        route.total_distance_m = 900.0;

        let mut runner = ActiveRouteRunner::new(route, None, None);
        // Advance past wp[0] to wp[1].
        assert!(runner.update(0.0, 0.0, 0.0));
        assert_eq!(runner.current_index, 1);

        // At 18 m/s on a straight: lookahead = 18 * 5.5 = 99 m.
        assert!(!runner.update(200.0, 0.0, 18.0)); // 100 m away -> no advance.
        assert_eq!(runner.current_index, 1);
        assert!(runner.update(201.5, 0.0, 18.0)); // 98.5 m away -> advances to wp[2].
        assert_eq!(runner.current_index, 2);

        // At 40 m/s: raw 40 * 5.5 = 220 m is capped at MAX_LOOKAHEAD_RADIUS_M (180 m).
        assert!(!runner.update(419.0, 0.0, 40.0)); // 181 m before wp[2] -> no advance.
        assert_eq!(runner.current_index, 2);
        assert!(runner.update(421.0, 0.0, 40.0)); // 179 m before wp[2] -> advances to wp[3].
        assert_eq!(runner.current_index, 3);
    }

    #[test]
    fn sharp_hairpin_caps_lookahead_at_50m() {
        // 150° switchback at wp[1] = (200, 0): incoming (+1, 0), outgoing (-cos 30°, sin 30°).
        let cos30 = 3.0_f32.sqrt() * 0.5;
        let sin30 = 0.5_f32;
        let wp1 = RouteWaypoint { x: 200.0, y: 0.0, z: 0.0, radius_m: 20.0 };
        let wp2 = RouteWaypoint {
            x: 200.0 - 200.0 * cos30,
            y: 200.0 * sin30,
            z: 0.0,
            radius_m: 20.0,
        };
        let mut route = sample_route(false, false);
        route.waypoints = vec![
            RouteWaypoint { x: 0.0, y: 0.0, z: 0.0, radius_m: 20.0 },
            wp1,
            wp2,
            RouteWaypoint {
                x: wp2.x - 200.0,
                y: wp2.y,
                z: 0.0,
                radius_m: 20.0,
            },
        ];
        route.geometry = route
            .waypoints
            .iter()
            .map(|w| RoutePoint { x: w.x, y: w.y, z: w.z })
            .collect();
        route.total_distance_m = 600.0;

        let mut runner = ActiveRouteRunner::new(route, None, None);
        assert!(runner.update(0.0, 0.0, 0.0));
        assert_eq!(runner.current_index, 1);

        // At 18 m/s (uncapped lookahead = 99 m), 150° switchback caps threshold at 50 m.
        assert!(!runner.update(115.0, 0.0, 18.0)); // 85 m away -> must NOT skip hairpin.
        assert_eq!(runner.current_index, 1);
        assert!(!runner.update(149.0, 0.0, 18.0)); // 51 m away -> still capped at 50 m.
        assert_eq!(runner.current_index, 1);
        assert!(runner.update(152.0, 0.0, 18.0)); // 48 m away -> advances cleanly to wp[2].
        assert_eq!(runner.current_index, 2);
    }

    #[test]
    fn loop_wraparound_and_reverse_indexing() {
        let mut runner = ActiveRouteRunner::new(sample_route(true, false), None, None);
        assert!(runner.update(0.0, 0.0, 10.0));
        assert_eq!(runner.current_index, 1);
        assert!(runner.update(100.0, 0.0, 10.0));
        assert_eq!(runner.current_index, 2);
        assert!(runner.update(200.0, 0.0, 10.0));
        assert_eq!(runner.current_index, 3);
        // wp[3] is within 30 m of (295, 0) so on a loop it wraps to wp[0]!
        assert!(runner.update(295.0, 0.0, 10.0));
        assert_eq!(runner.current_index, 0);
        assert!(!runner.finished);
        assert_eq!(runner.visited_count, 4);
        assert!((runner.distance_done_m - 295.0).abs() < 1e-2);
        assert!((runner.distance_remaining_m - 5.0).abs() < 1e-2);

        // Reverse route starts at (300, 0) and ends at (0, 0), reversing profile samples too.
        let mut rev = ActiveRouteRunner::new(sample_route(false, true), None, None);
        let eff = rev.effective_waypoints();
        assert_eq!(eff[0].x, 300.0);
        assert_eq!(eff[3].x, 0.0);
        assert_eq!(rev.effective_profile_samples(), vec![240, 160, 80, 10]);

        let target = rev.to_protocol_target();
        assert!(target.active);
        assert_eq!(target.target_x, 300.0);
        assert_eq!(target.wp_index, 0);
        assert_eq!(target.wp_total, 4);

        assert!(rev.update(295.0, 0.0, 5.0));
        assert_eq!(rev.current_index, 1);
        assert_eq!(rev.to_protocol_target().target_x, 200.0);

        assert!(rev.update(200.0, 0.0, 5.0));
        assert_eq!(rev.current_index, 2);
        assert!(rev.update(100.0, 0.0, 5.0));
        assert_eq!(rev.current_index, 3);
        assert!(rev.update(5.0, 0.0, 5.0));
        assert!(rev.finished);
        assert_eq!(rev.distance_done_m, 300.0);
    }

    #[test]
    fn route_manager_ephemeral_crud_and_chord_fallback() {
        let mut mgr = RouteManager::new(
            None,
            PathBuf::from("missing-map"),
            PathBuf::from("missing-out"),
        );

        let snapped = mgr
            .snap_route(
                &[
                    RouteAnchor {
                        x: 0.0,
                        y: 0.0,
                        z: Some(5.0),
                        name: None,
                    },
                    RouteAnchor {
                        x: 400.0,
                        y: 0.0,
                        z: Some(15.0),
                        name: None,
                    },
                ],
                false,
            )
            .expect("chord fallback must succeed");
        assert!(!snapped.snapped_to_graph);
        assert_eq!(snapped.geometry.len(), 2);
        assert!(snapped.total_distance_m > 400.0);
        assert_eq!(snapped.profile_samples.len(), DEFAULT_PROFILE_SAMPLES);

        let id = mgr.unique_route_id("Ocean Drive!");
        assert_eq!(id, "ocean-drive");
        let route = mgr.build_route_from_geometry(
            id.clone(),
            "Ocean Drive!".to_string(),
            "Scenic".to_string(),
            false,
            false,
            snapped.anchors,
            snapped.geometry,
            None,
        );
        mgr.save_route(&route).unwrap();
        assert_eq!(mgr.unique_route_id("Ocean Drive!"), "ocean-drive-2");
        assert_eq!(mgr.list_routes().len(), 1);
        assert_eq!(mgr.load_route(&id).unwrap().name, "Ocean Drive!");

        let summary = mgr
            .activate_route_with_mode(&id, Some(true), Some(false), RouteStartMode::Start, None)
            .unwrap();
        assert_eq!(summary.id, id);
        assert!(summary.loop_route);
        assert!(mgr.take_udp_send_needed());
        assert!(!mgr.take_udp_send_needed());
        assert_eq!(mgr.take_pending_session_records().len(), 1);

        mgr.delete_route(&id).unwrap();
        assert!(mgr.active.is_none());
        assert!(mgr.list_routes().is_empty());
        assert!(mgr.take_udp_send_needed());
    }

    #[test]
    fn route_manager_snaps_with_synthetic_road_graph() {
        let g = RoadGraph::from_raw_nodes(
            vec![
                (0.0, 0.0, 2.0, vec![1 << 1]),
                (100.0, 50.0, 6.0, vec![2 << 1]),
                (200.0, 0.0, 4.0, vec![]),
            ],
            vec![],
        )
        .unwrap();
        let mut mgr = RouteManager::new(
            None,
            PathBuf::from("missing-map"),
            PathBuf::from("missing-out"),
        );
        mgr.set_graph_ready(Arc::new(g));
        let snapped = mgr
            .snap_route(
                &[
                    RouteAnchor {
                        x: 1.0,
                        y: 1.0,
                        z: None,
                        name: None,
                    },
                    RouteAnchor {
                        x: 199.0,
                        y: -1.0,
                        z: None,
                        name: None,
                    },
                ],
                false,
            )
            .unwrap();
        assert!(snapped.snapped_to_graph);
        assert_eq!(snapped.geometry.len(), 3);
        assert!((snapped.geometry[1].y - 50.0).abs() < 1e-4);
    }

    #[test]
    fn build_shape_preview_preserves_aspect_ratio_and_handles_edge_cases() {
        // Empty / single-point / too-small max_points yield empty previews.
        assert!(build_shape_preview(&[], 40).is_empty());
        assert!(build_shape_preview(
            &[RoutePoint {
                x: 10.0,
                y: 20.0,
                z: 0.0,
            }],
            40
        )
        .is_empty());
        assert!(build_shape_preview(
            &[
                RoutePoint {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                },
                RoutePoint {
                    x: 10.0,
                    y: 0.0,
                    z: 0.0,
                },
            ],
            1
        )
        .is_empty());

        // 200x100 horizontal rectangle: width spans 0..=255, height spans centered 64..=191
        // (north y=100 -> py=64, south y=0 -> py=191, preserving 2:1 aspect ratio).
        let rect = vec![
            RoutePoint {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            RoutePoint {
                x: 200.0,
                y: 0.0,
                z: 0.0,
            },
            RoutePoint {
                x: 200.0,
                y: 100.0,
                z: 0.0,
            },
            RoutePoint {
                x: 0.0,
                y: 100.0,
                z: 0.0,
            },
        ];
        assert_eq!(
            build_shape_preview(&rect, 40),
            vec![[0, 191], [255, 191], [255, 64], [0, 64]]
        );

        // Tall 50x200 vertical rectangle: height spans 0..=255, width centered around 128.
        let tall = vec![
            RoutePoint {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            RoutePoint {
                x: 50.0,
                y: 200.0,
                z: 0.0,
            },
        ];
        let tall_preview = build_shape_preview(&tall, 40);
        assert_eq!(tall_preview, vec![[96, 255], [159, 0]]);

        // Straight horizontal line stays centered vertically at 128.
        let horiz = vec![
            RoutePoint {
                x: -50.0,
                y: 42.0,
                z: 0.0,
            },
            RoutePoint {
                x: 50.0,
                y: 42.0,
                z: 0.0,
            },
        ];
        assert_eq!(build_shape_preview(&horiz, 40), vec![[0, 128], [255, 128]]);

        // Zero-length degenerate points center cleanly at [128, 128] without NaN.
        let degen = vec![
            RoutePoint {
                x: 12.0,
                y: -34.0,
                z: 5.0,
            },
            RoutePoint {
                x: 12.0,
                y: -34.0,
                z: 5.0,
            },
        ];
        assert_eq!(build_shape_preview(&degen, 40), vec![[128, 128], [128, 128]]);

        // Non-finite coordinates are filtered safely without panicking or corrupting bounds.
        let with_nan = vec![
            RoutePoint {
                x: f32::NAN,
                y: 0.0,
                z: 0.0,
            },
            RoutePoint {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            RoutePoint {
                x: f32::INFINITY,
                y: 10.0,
                z: 0.0,
            },
            RoutePoint {
                x: 0.0,
                y: 100.0,
                z: 0.0,
            },
        ];
        assert_eq!(
            build_shape_preview(&with_nan, 40),
            vec![[128, 255], [128, 0]]
        );

        // Downsampling respects max_points and preserves first & last vertices.
        let dense: Vec<RoutePoint> = (0..100)
            .map(|i| RoutePoint {
                x: i as f32 * 10.0,
                y: (i as f32 * 0.1).sin() * 200.0,
                z: 0.0,
            })
            .collect();
        let ds = build_shape_preview(&dense, 40);
        assert_eq!(ds.len(), 40);
        assert_eq!(ds.first().unwrap()[0], 0);
        assert_eq!(ds.last().unwrap()[0], 255);

        // RouteSummary::from falls back to anchors when geometry has < 2 points.
        let mut route = sample_route(false, false);
        assert_eq!(RouteSummary::from(&route).shape_preview, vec![[0, 128], [255, 128]]);
        route.geometry.truncate(1);
        route.anchors = vec![
            RouteAnchor {
                x: 0.0,
                y: 0.0,
                z: Some(0.0),
                name: None,
            },
            RouteAnchor {
                x: 0.0,
                y: 100.0,
                z: Some(0.0),
                name: None,
            },
        ];
        assert_eq!(RouteSummary::from(&route).shape_preview, vec![[128, 255], [128, 0]]);
    }

    #[test]
    fn upcoming_elevation_forward_reversed_and_looping() {
        let mut route = sample_route(false, false);
        route.geometry = vec![
            RoutePoint { x: 0.0, y: 0.0, z: 0.0 },
            RoutePoint { x: 150.0, y: 0.0, z: 15.0 },
            RoutePoint { x: 300.0, y: 0.0, z: 30.0 },
        ];
        route.total_distance_m = compute_path_stats(&route.geometry).0;

        // Forward non-loop: starts at z=0, climbs toward z=30 on 25 m world-anchored stations.
        let fwd = ActiveRouteRunner::new(route.clone(), Some(false), Some(false));
        let fwd_ui = fwd.to_ui_summary();
        let fwd_pkt = fwd.to_protocol_target();
        assert_eq!(fwd_ui.upcoming_step_m, 25);
        assert_eq!(fwd_pkt.upcoming_step_m, 25);
        assert_eq!(fwd_ui.upcoming_origin_m, 0.0);
        assert_eq!(fwd_pkt.upcoming_origin_m, 0.0);
        assert_eq!(fwd_ui.upcoming_elev_m.len(), fwd_pkt.upcoming_elev_dm.len());
        assert!(fwd_ui.upcoming_elev_m.len() >= 13);
        assert!((fwd_ui.upcoming_elev_m[0] - 0.0).abs() < 1e-3);
        assert!((*fwd_ui.upcoming_elev_m.last().unwrap() - 30.0).abs() < 1e-3);
        assert_eq!(fwd_pkt.upcoming_elev_dm[0], 0);
        assert_eq!(*fwd_pkt.upcoming_elev_dm.last().unwrap(), 300);

        // Reversed non-loop: starts at z=30, descends toward z=0.
        let rev = ActiveRouteRunner::new(route.clone(), Some(false), Some(true));
        let rev_ui = rev.to_ui_summary();
        let rev_pkt = rev.to_protocol_target();
        assert_eq!(rev_ui.upcoming_step_m, 25);
        assert_eq!(rev_pkt.upcoming_step_m, 25);
        assert_eq!(rev_ui.upcoming_origin_m, 0.0);
        assert_eq!(rev_pkt.upcoming_origin_m, 0.0);
        assert!((rev_ui.upcoming_elev_m[0] - 30.0).abs() < 1e-3);
        assert!((*rev_ui.upcoming_elev_m.last().unwrap() - 0.0).abs() < 1e-3);
        assert_eq!(rev_pkt.upcoming_elev_dm[0], 300);
        assert_eq!(*rev_pkt.upcoming_elev_dm.last().unwrap(), 0);

        // Looping route fills full 2 km window at 25 m step and wraps phase-locked across start.
        let mut lp = ActiveRouteRunner::new(route.clone(), Some(true), Some(false));
        lp.distance_done_m = lp.route.total_distance_m - 50.0;
        let lp_ui = lp.to_ui_summary();
        let lp_pkt = lp.to_protocol_target();
        assert_eq!(lp_ui.upcoming_step_m, 25);
        assert!(lp_ui.upcoming_origin_m <= 0.0 && lp_ui.upcoming_origin_m > -25.0);
        assert_eq!(lp_ui.upcoming_origin_m, lp_pkt.upcoming_origin_m);
        assert!(lp_ui.upcoming_elev_m.len() >= 81);
        assert_eq!(lp_ui.upcoming_elev_m.len(), lp_pkt.upcoming_elev_dm.len());
        assert!(lp_ui.upcoming_elev_m[0] > 24.0 && lp_ui.upcoming_elev_m[0] < 26.0);
        assert!(lp_ui.upcoming_elev_m[1] > 26.5 && lp_ui.upcoming_elev_m[1] < 28.5);
        assert!(lp_ui.upcoming_elev_m[2] > 29.0 && lp_ui.upcoming_elev_m[2] <= 30.0);
        assert!(lp_ui.upcoming_elev_m[3] > 1.5 && lp_ui.upcoming_elev_m[3] < 3.5);

        // Finished route clears upcoming elevation cleanly.
        let mut fin = ActiveRouteRunner::new(route, Some(false), Some(false));
        fin.finished = true;
        let fin_ui = fin.to_ui_summary();
        let fin_pkt = fin.to_protocol_target();
        assert_eq!(fin_ui.upcoming_step_m, 0);
        assert_eq!(fin_ui.upcoming_origin_m, 0.0);
        assert!(fin_ui.upcoming_elev_m.is_empty());
        assert_eq!(fin_pkt.upcoming_step_m, 0);
        assert_eq!(fin_pkt.upcoming_origin_m, 0.0);
        assert!(fin_pkt.upcoming_elev_dm.is_empty());
    }

    #[test]
    fn start_mode_start_ignores_midpoint_rider_pos() {
        let runner = ActiveRouteRunner::new_with_start_mode(
            sample_route(false, false),
            None,
            None,
            RouteStartMode::Start,
            Some((115.0, 0.0)),
        );
        assert_eq!(runner.current_index, 0);
        assert_eq!(runner.visited_count, 0);
        assert_eq!(runner.distance_done_m, 0.0);
        assert!((runner.distance_remaining_m - 300.0).abs() < 1e-3);
        assert_eq!(runner.distance_to_next_m, 0.0);
    }

    #[test]
    fn start_mode_nearest_joins_midpoint_and_avoids_uturn() {
        // Waypoints at x = 0, 100, 200, 300 (total = 300 m).
        // Slightly behind wp[1] (x = 92) -> stays on wp[1].
        let behind = ActiveRouteRunner::new_with_start_mode(
            sample_route(false, false),
            None,
            None,
            RouteStartMode::Nearest,
            Some((92.0, 3.0)),
        );
        assert_eq!(behind.current_index, 1);
        assert_eq!(behind.visited_count, 1);
        assert!((behind.distance_to_next_m - (64.0_f32 + 9.0).sqrt()).abs() < 1e-3);
        assert!((behind.distance_done_m - 92.0).abs() < 1e-3);
        assert!((behind.distance_remaining_m - 208.0).abs() < 1e-3);

        // Slightly past wp[1] (x = 115) -> advances forward to wp[2] (200, 0).
        let ahead = ActiveRouteRunner::new_with_start_mode(
            sample_route(false, false),
            None,
            None,
            RouteStartMode::Nearest,
            Some((115.0, 4.0)),
        );
        assert_eq!(ahead.current_index, 2);
        assert_eq!(ahead.visited_count, 2);
        let expected_d = (85.0_f32 * 85.0 + 16.0).sqrt();
        assert!((ahead.distance_to_next_m - expected_d).abs() < 1e-3);
        assert!((ahead.distance_done_m - 115.0).abs() < 1e-3);
        assert!((ahead.distance_remaining_m - 185.0).abs() < 1e-3);

        // Past the last waypoint on a non-loop stays on the final waypoint.
        let past_end = ActiveRouteRunner::new_with_start_mode(
            sample_route(false, false),
            None,
            None,
            RouteStartMode::Nearest,
            Some((325.0, 0.0)),
        );
        assert_eq!(past_end.current_index, 3);
        assert_eq!(past_end.visited_count, 3);
        assert!((past_end.distance_to_next_m - 25.0).abs() < 1e-3);
        assert!((past_end.distance_done_m - 300.0).abs() < 1e-3);
        assert!((past_end.distance_remaining_m - 0.0).abs() < 1e-3);
    }

    #[test]
    fn start_mode_nearest_respects_reverse_waypoint_order() {
        // Reversed waypoints: [0]=(300,0), [1]=(200,0), [2]=(100,0), [3]=(0,0).
        // Rider at (185, 0) is closest to eff[1]=(200,0) and already past it heading toward (100,0),
        // so forward-join advances to eff[2]=(100,0).
        let runner = ActiveRouteRunner::new_with_start_mode(
            sample_route(false, true),
            None,
            None,
            RouteStartMode::Nearest,
            Some((185.0, 0.0)),
        );
        assert_eq!(runner.current_index, 2);
        assert_eq!(runner.visited_count, 2);
        assert_eq!(runner.to_protocol_target().target_x, 100.0);
        assert!((runner.distance_to_next_m - 85.0).abs() < 1e-3);
        assert!((runner.distance_done_m - 115.0).abs() < 1e-3);
        assert!((runner.distance_remaining_m - 185.0).abs() < 1e-3);

        // Rider at (215, 0) is behind eff[1]=(200,0) in reverse direction -> joins eff[1]=(200,0).
        let before = ActiveRouteRunner::new_with_start_mode(
            sample_route(false, true),
            None,
            None,
            RouteStartMode::Nearest,
            Some((215.0, 0.0)),
        );
        assert_eq!(before.current_index, 1);
        assert_eq!(before.to_protocol_target().target_x, 200.0);
    }

    #[test]
    fn start_mode_nearest_handles_loop_wraparound() {
        // Square loop: [0]=(0,0), [1]=(100,0), [2]=(100,100), [3]=(0,100).
        let mut route = sample_route(true, false);
        route.waypoints = vec![
            RouteWaypoint { x: 0.0, y: 0.0, z: 0.0, radius_m: 20.0 },
            RouteWaypoint { x: 100.0, y: 0.0, z: 0.0, radius_m: 20.0 },
            RouteWaypoint { x: 100.0, y: 100.0, z: 0.0, radius_m: 20.0 },
            RouteWaypoint { x: 0.0, y: 100.0, z: 0.0, radius_m: 20.0 },
        ];
        route.geometry = vec![
            RoutePoint { x: 0.0, y: 0.0, z: 0.0 },
            RoutePoint { x: 100.0, y: 0.0, z: 0.0 },
            RoutePoint { x: 100.0, y: 100.0, z: 0.0 },
            RoutePoint { x: 0.0, y: 100.0, z: 0.0 },
            RoutePoint { x: 0.0, y: 0.0, z: 0.0 },
        ];
        route.total_distance_m = 400.0;

        // Rider at (0, 80) is closest to wp[3]=(0,100) and already past it toward wp[0]=(0,0)
        // along the closing segment (0, -1), so it wraps cleanly to join_idx = 0.
        let wrapped = ActiveRouteRunner::new_with_start_mode(
            route.clone(),
            Some(true),
            Some(false),
            RouteStartMode::Nearest,
            Some((0.0, 80.0)),
        );
        assert_eq!(wrapped.current_index, 0);
        assert_eq!(wrapped.visited_count, 0);
        assert!((wrapped.distance_to_next_m - 80.0).abs() < 1e-3);
        assert!((wrapped.distance_done_m - 320.0).abs() < 1e-3);
        assert!((wrapped.distance_remaining_m - 80.0).abs() < 1e-3);

        // Rider at (15, 100) is approaching wp[3]=(0,100) (before it) -> joins at wp[3].
        let approaching = ActiveRouteRunner::new_with_start_mode(
            route,
            Some(true),
            Some(false),
            RouteStartMode::Nearest,
            Some((15.0, 100.0)),
        );
        assert_eq!(approaching.current_index, 3);
        assert_eq!(approaching.visited_count, 3);
        assert!((approaching.distance_to_next_m - 15.0).abs() < 1e-3);
    }

    fn build_curved_climbing_route() -> RouteDefinition {
        let mut geometry = Vec::new();
        let steps = 400usize;
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let x = t * 4000.0;
            // Winding serpentine curve so decimated waypoint chords cut substantial distance.
            let y = (t * std::f32::consts::TAU * 6.0).sin() * 140.0;
            // Climb then descend steeply so any distance overshoot produces a large Z cliff.
            let z = 10.0 + (t * std::f32::consts::PI).sin() * 120.0 + (t * 25.0).sin() * 8.0;
            geometry.push(RoutePoint { x, y, z });
        }
        let waypoints = decimate_to_waypoints(
            &geometry,
            DEFAULT_WP_MIN_SPACING_M as f32,
            DEFAULT_WP_MAX_SPACING_M as f32,
            DEFAULT_WP_HEADING_DEG as f32,
        );
        let (total_distance_m, elev_gain_m) = compute_path_stats(&geometry);
        let profile_samples = build_profile_samples(&geometry, DEFAULT_PROFILE_SAMPLES);
        RouteDefinition {
            id: "curved-climb".to_string(),
            name: "Curved Climb".to_string(),
            description: "Serpentine climb/descent regression fixture".to_string(),
            loop_route: false,
            reverse: false,
            anchors: anchors_from_geometry(&geometry),
            waypoints,
            geometry,
            total_distance_m,
            elev_gain_m,
            profile_samples,
            surface: SurfaceBreakdown::default(),
            surface_spans: Vec::new(),
            routing: RoutingOptions::default(),
            created_at_unix_s: 1,
            updated_at_unix_s: 1,
        }
    }

    #[test]
    fn curved_route_uses_dense_arc_length_with_zero_elevation_cliff() {
        let route = build_curved_climbing_route();
        let wp_chord_len: f64 = route
            .waypoints
            .windows(2)
            .map(|p| {
                dist_3d_wp(p[0], p[1]) as f64
            })
            .sum();
        let geom_pts: Vec<[f32; 3]> = route.geometry.iter().map(|p| [p.x, p.y, p.z]).collect();
        let cum = cumulative_distances_3d(&geom_pts);
        let geom_total = *cum.last().unwrap();
        assert!(
            geom_total - wp_chord_len > 100.0,
            "fixture must have significant chord loss: geom={geom_total:.2} wp={wp_chord_len:.2}"
        );

        let interp_now = |step_m: u16, origin_m: f32, elev: &[f32]| -> f32 {
            let t = (-origin_m / f32::from(step_m)).clamp(0.0, 1.0);
            elev[0] + (elev[1] - elev[0]) * t
        };

        // Forward: Start at wp[0] and update at wp[0] must stay at distance 0 with exact Z.
        let mut fwd = ActiveRouteRunner::new_with_start_mode(
            route.clone(),
            Some(false),
            Some(false),
            RouteStartMode::Start,
            None,
        );
        assert_eq!(fwd.distance_done_m, 0.0);
        assert!(((fwd.distance_done_m + fwd.distance_remaining_m) as f64 - geom_total).abs() < 1e-2);
        let (start_step, start_origin, start_elev) = fwd.effective_upcoming_elevation();
        assert!((interp_now(start_step, start_origin, &start_elev) - route.geometry[0].z).abs() < 0.15);

        fwd.update(route.geometry[0].x, route.geometry[0].y, 0.0);
        assert!(
            fwd.distance_done_m.abs() < 1e-2,
            "wp[0] update jumped forward by chord loss: {}",
            fwd.distance_done_m
        );
        assert!(((fwd.distance_done_m + fwd.distance_remaining_m) as f64 - geom_total).abs() < 1e-2);
        let (t1_step, t1_origin, tick1_elev) = fwd.effective_upcoming_elevation();
        assert!(
            (interp_now(t1_step, t1_origin, &tick1_elev) - route.geometry[0].z).abs() < 0.15,
            "NOW elev cliff at wp[0]: {} vs {}",
            interp_now(t1_step, t1_origin, &tick1_elev),
            route.geometry[0].z
        );

        // Advance smoothly at fast speed (25 m/s -> 137.5 m lookahead!) through the midpoint.
        let mid_idx = route.geometry.len() / 2;
        for &p in &route.geometry[1..=mid_idx] {
            fwd.update(p.x, p.y, 25.0);
        }
        let mid_pt = route.geometry[mid_idx];
        assert!(
            ((fwd.distance_done_m + fwd.distance_remaining_m) as f64 - geom_total).abs() < 1e-2,
            "sum mismatch at midpoint: {} + {} vs {}",
            fwd.distance_done_m,
            fwd.distance_remaining_m,
            geom_total
        );
        assert!(
            (fwd.distance_done_m as f64 - cum[mid_idx]).abs() < 0.5,
            "midpoint arc mismatch: {} vs {}",
            fwd.distance_done_m,
            cum[mid_idx]
        );
        let (mid_step, mid_origin, mid_elev) = fwd.effective_upcoming_elevation();
        assert!(
            (interp_now(mid_step, mid_origin, &mid_elev) - mid_pt.z).abs() < 0.25,
            "NOW elev cliff at midpoint: {} vs {}",
            interp_now(mid_step, mid_origin, &mid_elev),
            mid_pt.z
        );

        // Off-route (> 60 m away) falls back cleanly to wp_geom_dist[current_index].
        let wp_idx = fwd.current_index;
        let expected_wp_arc = fwd.wp_geom_dist[wp_idx];
        let wp = fwd.effective_waypoints()[wp_idx];
        fwd.update(wp.x, wp.y + 120.0, 0.0);
        assert!(
            (fwd.distance_done_m as f64 - expected_wp_arc).abs() < 1e-2,
            "off-route fallback mismatch: {} vs {}",
            fwd.distance_done_m,
            expected_wp_arc
        );
        assert!(((fwd.distance_done_m + fwd.distance_remaining_m) as f64 - geom_total).abs() < 1e-2);

        // Restore at midpoint waypoint uses dense arc-length with zero chord-loss jump.
        let restore_wp = route.waypoints.len() / 2;
        let restored = ActiveRouteRunner::restore(route.clone(), restore_wp, restore_wp, false, false);
        let restored_wp = route.waypoints[restore_wp];
        assert!(((restored.distance_done_m + restored.distance_remaining_m) as f64 - geom_total).abs() < 1e-2);
        let (rest_step, rest_origin, rest_elev) = restored.effective_upcoming_elevation();
        assert!((interp_now(rest_step, rest_origin, &rest_elev) - restored_wp.z).abs() < 0.25);

        // Reverse: wp[0] is geometry.last(), zero jump and exact Z at start and midpoint.
        let mut rev = ActiveRouteRunner::new_with_start_mode(
            route.clone(),
            Some(false),
            Some(true),
            RouteStartMode::Start,
            None,
        );
        let last_pt = *route.geometry.last().unwrap();
        assert_eq!(rev.distance_done_m, 0.0);
        rev.update(last_pt.x, last_pt.y, 0.0);
        assert!(rev.distance_done_m.abs() < 1e-2);
        assert!(((rev.distance_done_m + rev.distance_remaining_m) as f64 - geom_total).abs() < 1e-2);
        let (rs_step, rs_origin, rev_start_elev) = rev.effective_upcoming_elevation();
        assert!((interp_now(rs_step, rs_origin, &rev_start_elev) - last_pt.z).abs() < 0.15);

        for &p in route.geometry.iter().rev().skip(1).take(mid_idx) {
            rev.update(p.x, p.y, 20.0);
        }
        let rev_mid_pt = route.geometry[route.geometry.len() - 1 - mid_idx];
        assert!(((rev.distance_done_m + rev.distance_remaining_m) as f64 - geom_total).abs() < 1e-2);
        let (rm_step, rm_origin, rev_mid_elev) = rev.effective_upcoming_elevation();
        assert!(
            (interp_now(rm_step, rm_origin, &rev_mid_elev) - rev_mid_pt.z).abs() < 0.25,
            "reverse NOW elev cliff at midpoint: {} vs {}",
            interp_now(rm_step, rm_origin, &rev_mid_elev),
            rev_mid_pt.z
        );
    }

    #[test]
    fn curved_loop_wraps_smoothly_across_closing_leg() {
        // Dense circular loop (radius 300 m, ~1.88 km circumference) with distinct undulating Z.
        let n = 180usize;
        let radius = 300.0f32;
        let mut geometry = Vec::with_capacity(n + 1);
        for i in 0..=n {
            let ang = (i as f32 / n as f32) * std::f32::consts::TAU;
            let x = ang.cos() * radius;
            let y = ang.sin() * radius;
            let z = 25.0 + (ang * 2.0).sin() * 20.0;
            geometry.push(RoutePoint { x, y, z });
        }
        // Keep wp[last] ~80 m before wp[0] so wrapping to wp[0] enters the closing leg before lap end.
        let mut waypoints = decimate_to_waypoints(
            &geometry,
            DEFAULT_WP_MIN_SPACING_M as f32,
            DEFAULT_WP_MAX_SPACING_M as f32,
            DEFAULT_WP_HEADING_DEG as f32,
        );
        if waypoints.len() > 2 && dist_2d(waypoints.last().unwrap().x, waypoints.last().unwrap().y, waypoints[0].x, waypoints[0].y) < 10.0 {
            waypoints.pop();
        }
        let geom_pts: Vec<[f32; 3]> = geometry.iter().map(|p| [p.x, p.y, p.z]).collect();
        let cum = cumulative_distances_3d(&geom_pts);
        let geom_total = *cum.last().unwrap();
        let (total_distance_m, elev_gain_m) = compute_path_stats(&geometry);
        let route = RouteDefinition {
            id: "curved-loop".to_string(),
            name: "Curved Loop".to_string(),
            description: "Loop wrap regression".to_string(),
            loop_route: true,
            reverse: false,
            anchors: anchors_from_geometry(&geometry),
            waypoints,
            geometry,
            total_distance_m,
            elev_gain_m,
            profile_samples: vec![128; DEFAULT_PROFILE_SAMPLES],
            surface: SurfaceBreakdown::default(),
            surface_spans: Vec::new(),
            routing: RoutingOptions::default(),
            created_at_unix_s: 1,
            updated_at_unix_s: 1,
        };
        let wp_len = route.waypoints.len();

        let mut runner = ActiveRouteRunner::new(route.clone(), Some(true), Some(false));
        let mut prev_done = 0.0f32;
        for step in 0..=(n + 25) {
            let idx = step % n;
            let p = route.geometry[idx];
            runner.update(p.x, p.y, 12.0);
            let lap_done_delta = runner.distance_done_m - prev_done;
            assert!(
                lap_done_delta > -5.0 && lap_done_delta < 120.0,
                "discontinuity at step={step} idx={idx}: prev={prev_done:.2} now={:.2} wp={}/{wp_len} visited={}",
                runner.distance_done_m,
                runner.current_index,
                runner.visited_count
            );
            prev_done = runner.distance_done_m;
            let (step_m, origin_m, elev) = runner.effective_upcoming_elevation();
            let t = (-origin_m / f32::from(step_m)).clamp(0.0, 1.0);
            let now_elev = elev[0] + (elev[1] - elev[0]) * t;
            assert!(
                (now_elev - p.z).abs() < 0.2,
                "elev mismatch at step={step} idx={idx}: {now_elev} vs {} (done={:.2}, total={geom_total:.2})",
                p.z,
                runner.distance_done_m
            );
            let lap_done = (runner.distance_done_m as f64).rem_euclid(geom_total);
            let rem_sum = (lap_done + runner.distance_remaining_m as f64) % geom_total;
            assert!(
                rem_sum < 1e-2 || (geom_total - rem_sum) < 1e-2,
                "lap sum mismatch at step={step}: done={:.2} rem={:.2} total={geom_total:.2}",
                runner.distance_done_m,
                runner.distance_remaining_m
            );
        }
        assert!(runner.distance_done_m > geom_total as f32);

        // Restoring right after wrapping onto the closing leg stays on lap 0 (no +1 lap jump).
        let restored = ActiveRouteRunner::restore(route, 0, wp_len, true, false);
        assert!(
            (restored.distance_done_m as f64) < geom_total,
            "restore on closing leg jumped a full lap: {} vs {}",
            restored.distance_done_m,
            geom_total
        );
        assert!(
            ((restored.distance_done_m + restored.distance_remaining_m) as f64 - geom_total).abs() < 1e-2
        );
    }
}
