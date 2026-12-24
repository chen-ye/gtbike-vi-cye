//! Route data model, elevation/profile helpers, waypoint decimation, RDP simplification,
//! and Leonida road-graph A* snap-to-road router with curved shape expansion.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use serde::{Deserialize, Serialize};

const CELL_SIZE_M: f32 = 200.0;
const SNAP_MAX_DIST_M: f32 = 500.0;
const SNAP_CANDIDATE_WINDOW_M: f32 = 40.0;
const LONG_EDGE_BOTH_ENDPOINTS_M: f32 = 25.0;
const SERVICE_ALLEY_NEARBY_NON_ALLEY_M: f32 = 12.0;
const SERVICE_ALLEY_BIAS_M: f32 = 15.0;
const VITERBI_K_SHORT: usize = 6;
const VITERBI_K_LONG: usize = 3;
const VITERBI_LONG_ROUTE_ANCHORS: usize = 24;
// Strongly penalize wrong-way edges to align with GTA VI `native_ai` legal-direction routing
// while still allowing short connectors when an anchor lands on a one-way ramp.
const REVERSE_ONEWAY_PENALTY: f32 = 4.5;
const NO_GPS_PENALTY: f32 = 3.0;
// Penalize retracing edges traversed by the immediately preceding leg while keeping multipliers
// >= 1.0 so the 2D Euclidean A* heuristic remains admissible.
const BACKTRACK_EDGE_PENALTY: f32 = 2.2;
// Gentle penalty applied to edges from earlier legs on loop closing legs only.
const EARLIER_LEG_BACKTRACK_PENALTY: f32 = 1.35;
// Penalize parking lots, garages, and alleys (when edge is not dirt) so urban routes stay on streets.
const SERVICE_ALLEY_PENALTY: f32 = 2.2;
// Penalize immediate >120° U-turns leaving a leg's start node when a short alternative exists.
const UTURN_DOT_THRESHOLD: f32 = -0.5;
const UTURN_PENALTY_M: f32 = 80.0;
const DEFAULT_WAYPOINT_RADIUS_M: f32 = 20.0;
const DEFAULT_TURN_RADIUS_M: f32 = 16.0;
const DEFAULT_MIN_WP_SPACING_M: f32 = 120.0;
const DEFAULT_MAX_WP_SPACING_M: f32 = 180.0;
const DEFAULT_TURN_ANGLE_DEG: f32 = 22.0;
const SHARP_TURN_ANGLE_DEG: f32 = 50.0;
const SHARP_TURN_MIN_SPACING_M: f32 = 12.0;
const TURN_LOOK_DIST_M: f32 = 15.0;
const ANCHOR_WP_DEDUP_M: f32 = 2.0;
pub const DEFAULT_PROFILE_SAMPLES: usize = 24;

pub const ROAD_CLASS_PAVED: u8 = 0;
pub const ROAD_CLASS_HIGHWAY: u8 = 1;
pub const ROAD_CLASS_DIRT: u8 = 2;
pub const ROAD_CLASS_TUNNEL: u8 = 3;
pub const ROAD_CLASS_WATER: u8 = 4;
pub const ROAD_CLASS_RAIL: u8 = 5;

/// Raw node flag bit 0 (`b[0]&0x01`): off-GPS / non-routable shortcut.
pub const FLAG_NO_GPS: u16 = 0x0001;
/// Raw node flag bit 5 (`b[0]&0x20`): road tunnel / covered structure.
pub const FLAG_TUNNEL: u16 = 0x0004;
/// Raw node flag bit 41 (`b[5]&0x02`): elevated bridge / viaduct / upper deck.
pub const FLAG_ELEVATED: u16 = 0x0008;
/// Raw node flag bit 12 (`b[1]&0x10`): secondary / non-primary network.
pub const FLAG_OFF_MAIN: u16 = 0x0020;
/// Raw `_0xBDA79497 in {9, 10}`: parking lot / garage / alley / yard.
pub const FLAG_SERVICE_OR_ALLEY: u16 = 0x0080;
/// Raw `_0xBDA79497 == 11`: rail / Metrorail / shuttle.
pub const FLAG_RAIL: u16 = 0x0800;

const RAIL_EDGE_PENALTY: f32 = 10.0;

pub const ROAD_OVERLAY_CLASS_NAMES: [&str; 5] = ["paved", "highway", "dirt", "tunnel", "rail"];

/// Distance breakdown (meters) across road surface/class tiers.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SurfaceBreakdown {
    pub paved_m: f64,
    pub highway_m: f64,
    pub dirt_m: f64,
    pub tunnel_m: f64,
    pub rail_m: f64,
}

impl SurfaceBreakdown {
    pub fn total_m(&self) -> f64 {
        self.paved_m + self.highway_m + self.dirt_m + self.tunnel_m + self.rail_m
    }

    pub fn is_empty(&self) -> bool {
        self.total_m() <= 0.0
    }

    pub fn add_distance(&mut self, class: u8, dist_m: f64) {
        if !dist_m.is_finite() || dist_m <= 0.0 {
            return;
        }
        match class {
            ROAD_CLASS_HIGHWAY => self.highway_m += dist_m,
            ROAD_CLASS_DIRT => self.dirt_m += dist_m,
            ROAD_CLASS_TUNNEL => self.tunnel_m += dist_m,
            ROAD_CLASS_RAIL => self.rail_m += dist_m,
            _ => self.paved_m += dist_m,
        }
    }
}

/// Contiguous distance span along a route sharing a single road surface/class tier.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SurfaceSpan {
    pub start_m: f64,
    pub end_m: f64,
    pub class: u8,
}

/// Flattened integer world-meter polylines (`[x0, y0, x1, y1, ...]`) grouped by road class.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoadOverlayByClass {
    pub paved: Vec<Vec<i32>>,
    pub highway: Vec<Vec<i32>>,
    pub dirt: Vec<Vec<i32>>,
    pub tunnel: Vec<Vec<i32>>,
    pub rail: Vec<Vec<i32>>,
}

/// Compact vector road-graph overlay payload grouped by class.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RoadOverlayLines {
    pub has_meta: bool,
    pub classes: Vec<&'static str>,
    pub lines: RoadOverlayByClass,
}

impl RoadOverlayLines {
    pub fn empty(has_meta: bool) -> Self {
        Self {
            has_meta,
            classes: ROAD_OVERLAY_CLASS_NAMES.to_vec(),
            lines: RoadOverlayByClass::default(),
        }
    }
}

/// User-clicked control point on the map.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouteAnchor {
    pub x: f32,
    pub y: f32,
    pub z: Option<f32>,
    pub name: Option<String>,
}

/// Dense road-snapped polyline vertex with elevation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RoutePoint {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

/// Navigable turn/lookahead waypoint fed to GTA VI `native_ai`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RouteWaypoint {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub radius_m: f32,
}

/// Complete persisted route definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouteDefinition {
    pub id: String,
    pub name: String,
    pub description: String,
    pub loop_route: bool,
    pub reverse: bool,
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
    pub created_at_unix_s: u64,
    pub updated_at_unix_s: u64,
}

/// Output of snapping a list of anchors onto the road graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnappedRoute {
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
    #[serde(default)]
    pub snapped_to_graph: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unsnapped_legs: Vec<usize>,
}

/// Candidate graph node generated from edge-polyline projection for multi-candidate snapping.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SnapCandidate {
    pub node: usize,
    pub snap_dist_m: f32,
    pub bias_m: f32,
}

/// Full mid-edge polyline projection candidate for true edge splitting and Viterbi DP.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeSnapCandidate {
    /// Index into `valid_edges`; `None` only for the zero-edge synthetic vertex fallback.
    pub edge_id: Option<usize>,
    /// Canonical endpoints of the undirected edge (`u < v` for graph edges; `u == v` for fallback).
    pub u: usize,
    pub v: usize,
    /// Exact 3D projected point on the curved or straight polyline (linearly interpolated Z).
    pub proj_pos: [f32; 3],
    /// Polyline 3D arc length (meters) from `u` to `proj_pos`.
    pub dist_from_u: f64,
    /// Polyline 3D arc length (meters) from `proj_pos` to `v`.
    pub dist_to_v: f64,
    /// 2D distance from click coordinates to `proj_pos` (meters).
    pub snap_dist_m: f64,
    /// Bias penalty (e.g. `+15.0 m` for service/alley edges near a street).
    pub bias_m: f64,
}

#[inline]
fn dist_3d_f64(a: [f32; 3], b: [f32; 3]) -> f64 {
    let dx = (b[0] - a[0]) as f64;
    let dy = (b[1] - a[1]) as f64;
    let dz = (b[2] - a[2]) as f64;
    (dx * dx + dy * dy + dz * dz).sqrt()
}

#[inline]
fn polyline_len_3d(pts: &[[f32; 3]]) -> f64 {
    pts.windows(2).map(|w| dist_3d_f64(w[0], w[1])).sum()
}

#[inline]
fn lerp_pos_3d(a: [f32; 3], b: [f32; 3], t: f64) -> [f32; 3] {
    let tf = t as f32;
    [
        a[0] + (b[0] - a[0]) * tf,
        a[1] + (b[1] - a[1]) * tf,
        a[2] + (b[2] - a[2]) * tf,
    ]
}

#[inline]
fn dist_3d(a: RoutePoint, b: RoutePoint) -> f32 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let dz = b.z - a.z;
    (dx * dx + dy * dy + dz * dz).sqrt()
}

#[inline]
fn dist_2d_coords(ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let dx = bx - ax;
    let dy = by - ay;
    (dx * dx + dy * dy).sqrt()
}

#[inline]
fn edge_key(from: u32, to: u32) -> u64 {
    ((from as u64) << 32) | (to as u64)
}

#[inline]
fn undirected_edge_key(a: u32, b: u32) -> u64 {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    ((lo as u64) << 32) | (hi as u64)
}

#[inline]
fn unit_dir_2d(ax: f32, ay: f32, bx: f32, by: f32) -> Option<(f32, f32)> {
    let dx = bx - ax;
    let dy = by - ay;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-4 || !len.is_finite() {
        return None;
    }
    Some((dx / len, dy / len))
}

/// Compute total 3D path distance (meters) and cumulative positive elevation gain (meters).
pub fn compute_path_stats(geometry: &[RoutePoint]) -> (f32, f32) {
    if geometry.len() < 2 {
        return (0.0, 0.0);
    }
    let mut dist = 0.0f32;
    let mut gain = 0.0f32;
    for pair in geometry.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let step = dist_3d(a, b);
        if step.is_finite() {
            dist += step;
        }
        let dz = b.z - a.z;
        if dz.is_finite() && dz > 0.0 {
            gain += dz;
        }
    }
    (dist, gain)
}

/// Resample elevation along cumulative path distance and normalize into `0..=255` bytes.
///
/// Flat paths (elevation span `< 1e-3 m`) return midline `128` bytes.
pub fn build_profile_samples(geometry: &[RoutePoint], count: usize) -> Vec<u8> {
    if count == 0 {
        return Vec::new();
    }
    if geometry.is_empty() {
        return vec![0; count];
    }
    if geometry.len() == 1 {
        return vec![128; count];
    }

    let mut cum_dist = Vec::with_capacity(geometry.len());
    cum_dist.push(0.0f32);
    let mut total = 0.0f32;
    for pair in geometry.windows(2) {
        let step = dist_3d(pair[0], pair[1]);
        if step.is_finite() {
            total += step;
        }
        cum_dist.push(total);
    }

    let mut sampled = Vec::with_capacity(count);
    if total < 1e-6 {
        sampled.resize(count, geometry[0].z);
    } else {
        let mut seg = 0usize;
        for i in 0..count {
            let target = if count == 1 {
                total * 0.5
            } else {
                total * (i as f32 / (count - 1) as f32)
            };
            while seg + 1 < cum_dist.len() - 1 && cum_dist[seg + 1] < target {
                seg += 1;
            }
            let d0 = cum_dist[seg];
            let d1 = cum_dist[seg + 1];
            let z0 = geometry[seg].z;
            let z1 = geometry[seg + 1].z;
            let z = if d1 - d0 < 1e-6 {
                z0
            } else {
                let t = ((target - d0) / (d1 - d0)).clamp(0.0, 1.0);
                z0 + (z1 - z0) * t
            };
            sampled.push(z);
        }
    }

    let mut min_z = f32::INFINITY;
    let mut max_z = f32::NEG_INFINITY;
    for &z in &sampled {
        if z.is_finite() {
            min_z = min_z.min(z);
            max_z = max_z.max(z);
        }
    }

    let span = max_z - min_z;
    if !span.is_finite() || span < 1e-3 {
        return vec![128; count];
    }

    sampled
        .into_iter()
        .map(|z| (((z - min_z) / span) * 255.0).round().clamp(0.0, 255.0) as u8)
        .collect()
}

/// Sample linearly interpolated elevation (meters) along a 3D polyline starting at
/// `distance_done_m` and stepping by `step_m` up to `window_m` ahead.
///
/// When `loop_route` is `true`, sample distances wrap modulo the total polyline length.
/// When `loop_route` is `false`, sampling stops cleanly at `total_dist` (appending the exact
/// final elevation when the last regular step fell more than `1.0 m` short of the finish).
pub fn sample_upcoming_elevation(
    geometry: &[[f32; 3]],
    distance_done_m: f64,
    window_m: f64,
    step_m: f64,
    loop_route: bool,
) -> Vec<f32> {
    if geometry.len() < 2
        || !window_m.is_finite()
        || !step_m.is_finite()
        || window_m <= 0.0
        || step_m <= 0.0
    {
        return Vec::new();
    }

    let mut cum_dist = Vec::with_capacity(geometry.len());
    cum_dist.push(0.0f64);
    let mut total_dist = 0.0f64;
    for pair in geometry.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let dx = (b[0] - a[0]) as f64;
        let dy = (b[1] - a[1]) as f64;
        let dz = (b[2] - a[2]) as f64;
        let step = (dx * dx + dy * dy + dz * dz).sqrt();
        if step.is_finite() && step > 0.0 {
            total_dist += step;
        }
        cum_dist.push(total_dist);
    }

    if !total_dist.is_finite() || total_dist <= 1e-3 {
        return Vec::new();
    }

    let sample_z_at = |d: f64| -> f32 {
        if d <= 0.0 {
            return geometry[0][2];
        }
        if d >= total_dist {
            return geometry[geometry.len() - 1][2];
        }
        let hi = cum_dist.partition_point(|&x| x < d);
        if hi == 0 {
            return geometry[0][2];
        }
        let d0 = cum_dist[hi - 1];
        let d1 = cum_dist[hi];
        let z0 = geometry[hi - 1][2];
        let z1 = geometry[hi][2];
        let span = d1 - d0;
        if span <= 1e-9 {
            return z0;
        }
        let t = ((d - d0) / span).clamp(0.0, 1.0) as f32;
        z0 + (z1 - z0) * t
    };

    let done = if distance_done_m.is_finite() {
        distance_done_m
    } else {
        0.0
    };

    if loop_route {
        let base = done.rem_euclid(total_dist);
        let max_steps = ((window_m / step_m) + 1e-9).floor() as usize;
        let mut out = Vec::with_capacity(max_steps + 1);
        for i in 0..=max_steps {
            let off = (i as f64) * step_m;
            if off > window_m + 1e-6 {
                break;
            }
            let d = (base + off).rem_euclid(total_dist);
            out.push(sample_z_at(d));
        }
        return out;
    }

    let start_d = done.max(0.0);
    if start_d >= total_dist - 1e-3 {
        return Vec::new();
    }

    let max_d = (start_d + window_m).min(total_dist);
    let max_steps = (((max_d - start_d) / step_m) + 1e-9).floor() as usize;
    let mut out = Vec::with_capacity(max_steps + 2);
    let mut last_d = start_d;
    for i in 0..=max_steps {
        let d = start_d + (i as f64) * step_m;
        if d > max_d + 1e-6 {
            break;
        }
        let clamped_d = d.min(total_dist);
        out.push(sample_z_at(clamped_d));
        last_d = clamped_d;
    }

    if (max_d - total_dist).abs() <= 1e-3 && total_dist - last_d > 1.0 {
        out.push(sample_z_at(total_dist));
    }

    out
}

/// Decimate a dense road-snapped polyline into navigable waypoints spaced between
/// `min_spacing_m` and `max_spacing_m`, or earlier on turns exceeding `turn_angle_deg`
/// measured using a local tangent (~15 m backward and forward along the polyline).
pub fn decimate_to_waypoints(
    geometry: &[RoutePoint],
    min_spacing_m: f32,
    max_spacing_m: f32,
    turn_angle_deg: f32,
) -> Vec<RouteWaypoint> {
    decimate_to_waypoints_with_anchors(geometry, &[], min_spacing_m, max_spacing_m, turn_angle_deg)
}

fn decimate_to_waypoints_with_anchors(
    geometry: &[RoutePoint],
    anchor_geom_indices: &[usize],
    min_spacing_m: f32,
    max_spacing_m: f32,
    turn_angle_deg: f32,
) -> Vec<RouteWaypoint> {
    if geometry.is_empty() {
        return Vec::new();
    }
    if geometry.len() == 1 {
        let p = geometry[0];
        return vec![RouteWaypoint {
            x: p.x,
            y: p.y,
            z: p.z,
            radius_m: DEFAULT_WAYPOINT_RADIUS_M,
        }];
    }

    let min_sp = min_spacing_m.max(1.0);
    let max_sp = max_spacing_m.max(min_sp);
    let gentle_min_sp = (min_sp * 0.3).max(20.0).min(min_sp);
    let sharp_min_sp = SHARP_TURN_MIN_SPACING_M.min(gentle_min_sp);
    let turn_rad = turn_angle_deg.max(0.0).to_radians();
    let sharp_turn_rad = SHARP_TURN_ANGLE_DEG.max(turn_angle_deg.max(0.0)).to_radians();

    let mut out: Vec<(usize, RouteWaypoint)> = Vec::new();
    let start = geometry[0];
    out.push((
        0,
        RouteWaypoint {
            x: start.x,
            y: start.y,
            z: start.z,
            radius_m: DEFAULT_WAYPOINT_RADIUS_M,
        },
    ));

    let mut last_emitted = start;
    let mut dist_since_last = 0.0f32;

    for i in 1..(geometry.len() - 1) {
        let prev = geometry[i - 1];
        let cur = geometry[i];
        dist_since_last += dist_3d(prev, cur);

        let emit_for_max = dist_since_last >= max_sp;
        let emit_for_turn = if !emit_for_max && dist_since_last >= sharp_min_sp {
            let p_prev = walk_backward_2d(geometry, i, TURN_LOOK_DIST_M);
            let p_next = walk_forward_2d(geometry, i, TURN_LOOK_DIST_M);
            let angle = heading_change_rad(p_prev, cur, p_next);
            angle >= sharp_turn_rad || (dist_since_last >= gentle_min_sp && angle >= turn_rad)
        } else {
            false
        };

        if emit_for_max || emit_for_turn {
            out.push((
                i,
                RouteWaypoint {
                    x: cur.x,
                    y: cur.y,
                    z: cur.z,
                    radius_m: if emit_for_turn {
                        DEFAULT_TURN_RADIUS_M
                    } else {
                        DEFAULT_WAYPOINT_RADIUS_M
                    },
                },
            ));
            last_emitted = cur;
            dist_since_last = 0.0;
        }
    }

    let last_idx = geometry.len() - 1;
    let end = geometry[last_idx];
    if dist_3d(last_emitted, end) > 1.0 || out.len() == 1 {
        out.push((
            last_idx,
            RouteWaypoint {
                x: end.x,
                y: end.y,
                z: end.z,
                radius_m: DEFAULT_WAYPOINT_RADIUS_M,
            },
        ));
    }

    // Preserve every snapped anchor point as a waypoint (deduped within 2 m) in route order.
    if !anchor_geom_indices.is_empty() {
        for &gidx in anchor_geom_indices {
            let Some(&pt) = geometry.get(gidx) else {
                continue;
            };
            let covered = out
                .iter()
                .any(|(_, wp)| dist_2d_coords(wp.x, wp.y, pt.x, pt.y) <= ANCHOR_WP_DEDUP_M);
            if covered {
                continue;
            }
            let insert_pos = out
                .iter()
                .position(|&(existing_idx, _)| existing_idx > gidx)
                .unwrap_or(out.len());
            out.insert(
                insert_pos,
                (
                    gidx,
                    RouteWaypoint {
                        x: pt.x,
                        y: pt.y,
                        z: pt.z,
                        radius_m: DEFAULT_WAYPOINT_RADIUS_M,
                    },
                ),
            );
        }
    }

    out.into_iter().map(|(_, wp)| wp).collect()
}

fn walk_backward_2d(geometry: &[RoutePoint], idx: usize, target_dist_m: f32) -> RoutePoint {
    let mut k = idx;
    let mut dist = 0.0f32;
    while k > 0 && dist < target_dist_m {
        dist += dist_2d_coords(
            geometry[k].x,
            geometry[k].y,
            geometry[k - 1].x,
            geometry[k - 1].y,
        );
        k -= 1;
    }
    geometry[k]
}

fn walk_forward_2d(geometry: &[RoutePoint], idx: usize, target_dist_m: f32) -> RoutePoint {
    let mut k = idx;
    let mut dist = 0.0f32;
    while k + 1 < geometry.len() && dist < target_dist_m {
        dist += dist_2d_coords(
            geometry[k].x,
            geometry[k].y,
            geometry[k + 1].x,
            geometry[k + 1].y,
        );
        k += 1;
    }
    geometry[k]
}

fn heading_change_rad(a: RoutePoint, b: RoutePoint, c: RoutePoint) -> f32 {
    let v1x = b.x - a.x;
    let v1y = b.y - a.y;
    let v2x = c.x - b.x;
    let v2y = c.y - b.y;
    let l1 = (v1x * v1x + v1y * v1y).sqrt();
    let l2 = (v2x * v2x + v2y * v2y).sqrt();
    if l1 < 1e-4 || l2 < 1e-4 {
        return 0.0;
    }
    let dot = ((v1x * v2x + v1y * v2y) / (l1 * l2)).clamp(-1.0, 1.0);
    dot.acos()
}

/// Iterative Ramer-Douglas-Peucker polyline simplification (3D perpendicular distance in meters).
pub fn simplify_rdp(pts: &[(f32, f32, f32)], epsilon_m: f32) -> Vec<RoutePoint> {
    if pts.len() <= 2 || epsilon_m <= 0.0 {
        return pts
            .iter()
            .map(|&(x, y, z)| RoutePoint { x, y, z })
            .collect();
    }

    let mut keep = vec![false; pts.len()];
    keep[0] = true;
    keep[pts.len() - 1] = true;

    let mut stack = vec![(0usize, pts.len() - 1)];
    while let Some((start, end)) = stack.pop() {
        if end <= start + 1 {
            continue;
        }
        let a = pts[start];
        let b = pts[end];
        let mut max_dist = -1.0f32;
        let mut max_idx = start;

        for (i, &p) in pts.iter().enumerate().take(end).skip(start + 1) {
            let d = point_to_segment_dist_3d(p, a, b);
            if d > max_dist {
                max_dist = d;
                max_idx = i;
            }
        }

        if max_dist > epsilon_m && max_idx > start && max_idx < end {
            keep[max_idx] = true;
            stack.push((start, max_idx));
            stack.push((max_idx, end));
        }
    }

    pts.iter()
        .enumerate()
        .filter_map(|(i, &(x, y, z))| keep[i].then_some(RoutePoint { x, y, z }))
        .collect()
}

fn point_to_segment_dist_3d(p: (f32, f32, f32), a: (f32, f32, f32), b: (f32, f32, f32)) -> f32 {
    let abx = b.0 - a.0;
    let aby = b.1 - a.1;
    let abz = b.2 - a.2;
    let len_sq = abx * abx + aby * aby + abz * abz;
    if len_sq < 1e-12 {
        let dx = p.0 - a.0;
        let dy = p.1 - a.1;
        let dz = p.2 - a.2;
        return (dx * dx + dy * dy + dz * dz).sqrt();
    }
    let t = (((p.0 - a.0) * abx + (p.1 - a.1) * aby + (p.2 - a.2) * abz) / len_sq).clamp(0.0, 1.0);
    let dx = p.0 - (a.0 + t * abx);
    let dy = p.1 - (a.1 + t * aby);
    let dz = p.2 - (a.2 + t * abz);
    (dx * dx + dy * dy + dz * dz).sqrt()
}

#[derive(Debug, Clone, Copy)]
struct GraphNode {
    x: f32,
    y: f32,
    z: f32,
}

#[derive(Debug, Clone, Copy)]
struct GraphEdge {
    to: u32,
    cost: f32,
}

#[derive(Deserialize)]
struct RawRoadGraph {
    regions: HashMap<String, RawRegion>,
}

#[derive(Deserialize)]
struct RawRegion {
    nodes: Vec<(f32, f32, f32, Vec<u32>)>,
}

#[derive(Deserialize)]
struct RawRoadShapes {
    shapes: Vec<(u32, u32, Vec<[f32; 3]>)>,
}

#[derive(Deserialize)]
struct RawRoadMeta {
    #[serde(default)]
    node_count: usize,
    node_class: Vec<u8>,
    #[serde(default)]
    node_flags: Vec<u16>,
}

#[derive(Debug, Clone, Copy)]
struct UndirectedEdge {
    u: u32,
    v: u32,
    length_m: f32,
    is_service_or_alley: bool,
    /// `1` if raw graph only has `u -> v`, `-1` if only `v -> u`, `0` if two-way.
    oneway_dir: i8,
}

/// Reusable A* scratch buffers using a generation counter for O(1) resets across
/// multi-candidate Viterbi searches on large graphs.
struct AStarScratch {
    g_score: Vec<f32>,
    came_from: Vec<u32>,
    gen: Vec<u32>,
    cur_gen: u32,
    heap: BinaryHeap<AStarState>,
}

impl AStarScratch {
    fn new(node_count: usize) -> Self {
        Self {
            g_score: vec![f32::INFINITY; node_count],
            came_from: vec![u32::MAX; node_count],
            gen: vec![0u32; node_count],
            cur_gen: 0,
            heap: BinaryHeap::new(),
        }
    }

    fn reset(&mut self) {
        self.cur_gen = self.cur_gen.wrapping_add(1);
        if self.cur_gen == 0 {
            self.gen.fill(0);
            self.cur_gen = 1;
        }
        self.heap.clear();
    }

    #[inline]
    fn get_g(&self, node: usize) -> f32 {
        if self.gen[node] == self.cur_gen {
            self.g_score[node]
        } else {
            f32::INFINITY
        }
    }

    #[inline]
    fn set_g(&mut self, node: usize, g: f32, parent: u32) {
        self.gen[node] = self.cur_gen;
        self.g_score[node] = g;
        self.came_from[node] = parent;
    }
}

/// Leonida road graph with connected-component filtering, 200 m edge/polyline spatial hash grid,
/// reverse wrong-way edges for bicycles, optional curved shape expansion, optional road
/// surface/class & flag metadata, and multi-candidate Viterbi + A* routing.
#[derive(Debug, Clone)]
pub struct RoadGraph {
    nodes: Vec<GraphNode>,
    edge_offsets: Vec<u32>,
    edges: Vec<GraphEdge>,
    shapes: HashMap<u64, Vec<[f32; 3]>>,
    grid: HashMap<(i32, i32), Vec<u32>>,
    node_class: Vec<u8>,
    node_flags: Vec<u16>,
    node_component: Vec<u32>,
    main_component: u32,
    valid_edges: Vec<UndirectedEdge>,
    edge_grid: HashMap<(i32, i32), Vec<u32>>,
    /// Directed pairs `(u, v)` present in raw input; used to detect one-way edges.
    raw_oneway_edges: HashMap<u64, i8>,
}

impl RoadGraph {
    /// Load `road-graph.json`, optional `road-shapes.json`, and optional `road-meta.json`
    /// from a map directory. Missing or invalid `road-meta.json` degrades gracefully.
    pub fn load_from_dir(dir: &Path) -> Result<Self, String> {
        let graph_path = dir.join("road-graph.json");
        let shapes_path = dir.join("road-shapes.json");
        let meta_path = dir.join("road-meta.json");
        let shapes_opt = shapes_path.is_file().then_some(shapes_path.as_path());
        let meta_opt = meta_path.is_file().then_some(meta_path.as_path());
        Self::load_from_files_with_meta(&graph_path, shapes_opt, meta_opt)
    }

    /// Load `road-graph.json` and optional `road-shapes.json` from disk.
    pub fn load_from_files(graph_path: &Path, shapes_path: Option<&Path>) -> Result<Self, String> {
        Self::load_from_files_with_meta(graph_path, shapes_path, None)
    }

    /// Load `road-graph.json`, optional `road-shapes.json`, and optional `road-meta.json` from disk.
    pub fn load_from_files_with_meta(
        graph_path: &Path,
        shapes_path: Option<&Path>,
        meta_path: Option<&Path>,
    ) -> Result<Self, String> {
        let graph_file = File::open(graph_path)
            .map_err(|e| format!("failed to open road graph {}: {e}", graph_path.display()))?;
        let raw_graph: RawRoadGraph = serde_json::from_reader(BufReader::new(graph_file))
            .map_err(|e| format!("failed to parse road graph {}: {e}", graph_path.display()))?;

        let region = if let Some(main) = raw_graph.regions.get("main") {
            main
        } else {
            let first_key = raw_graph
                .regions
                .keys()
                .min()
                .ok_or_else(|| "road graph contains no regions".to_string())?;
            &raw_graph.regions[first_key]
        };

        let raw_shapes = if let Some(sp) = shapes_path {
            let shapes_file = File::open(sp)
                .map_err(|e| format!("failed to open road shapes {}: {e}", sp.display()))?;
            let parsed: RawRoadShapes = serde_json::from_reader(BufReader::new(shapes_file))
                .map_err(|e| format!("failed to parse road shapes {}: {e}", sp.display()))?;
            parsed.shapes
        } else {
            Vec::new()
        };

        let (node_class, node_flags) = meta_path
            .map(|mp| load_optional_meta(mp, region.nodes.len()))
            .unwrap_or_default();

        Self::from_raw_nodes_with_meta(region.nodes.clone(), raw_shapes, node_class, node_flags)
    }

    /// Construct a `RoadGraph` from raw JSON strings (handy for unit tests).
    /// Invalid or length-mismatched `meta_json` degrades gracefully to empty classes.
    pub fn load_from_json_with_meta(
        graph_json: &str,
        shapes_json: Option<&str>,
        meta_json: Option<&str>,
    ) -> Result<Self, String> {
        let raw_graph: RawRoadGraph = serde_json::from_str(graph_json)
            .map_err(|e| format!("failed to parse road graph json: {e}"))?;
        let region = if let Some(main) = raw_graph.regions.get("main") {
            main
        } else {
            let first_key = raw_graph
                .regions
                .keys()
                .min()
                .ok_or_else(|| "road graph contains no regions".to_string())?;
            &raw_graph.regions[first_key]
        };
        let raw_shapes = match shapes_json {
            Some(sj) => serde_json::from_str::<RawRoadShapes>(sj)
                .map_err(|e| format!("failed to parse road shapes json: {e}"))?
                .shapes,
            None => Vec::new(),
        };
        let (node_class, node_flags) = meta_json
            .map(|mj| parse_optional_meta_str(mj, region.nodes.len()))
            .unwrap_or_default();
        Self::from_raw_nodes_with_meta(region.nodes.clone(), raw_shapes, node_class, node_flags)
    }

    /// Attach per-node road class metadata (clears `node_flags`). Ignored if length does not
    /// match `node_count()`. Rebuilds the valid edge spatial index.
    pub fn with_node_classes(self, node_class: Vec<u8>) -> Self {
        self.with_node_meta(node_class, Vec::new())
    }

    /// Attach per-node road class and packed flag metadata. Mismatched lengths degrade to empty.
    /// Rebuilds the valid edge spatial index so rail/service flags take effect immediately.
    pub fn with_node_meta(mut self, node_class: Vec<u8>, node_flags: Vec<u16>) -> Self {
        if node_class.len() == self.nodes.len() {
            self.node_class = node_class;
        } else {
            self.node_class.clear();
        }
        if node_flags.len() == self.nodes.len() {
            self.node_flags = node_flags;
        } else {
            self.node_flags.clear();
        }
        self.rebuild_edge_index();
        self
    }

    /// Construct a `RoadGraph` directly from raw `(x, y, z, encoded_edges)` node tuples and
    /// `(from, to, via_points)` shape tuples.
    ///
    /// Each encoded edge stores `target_idx = edge >> 1` and `no_gps = (edge & 1) != 0`.
    pub fn from_raw_nodes(
        raw_nodes: Vec<(f32, f32, f32, Vec<u32>)>,
        raw_shapes: Vec<(u32, u32, Vec<[f32; 3]>)>,
    ) -> Result<Self, String> {
        Self::from_raw_nodes_with_meta(raw_nodes, raw_shapes, Vec::new(), Vec::new())
    }

    fn from_raw_nodes_with_meta(
        raw_nodes: Vec<(f32, f32, f32, Vec<u32>)>,
        raw_shapes: Vec<(u32, u32, Vec<[f32; 3]>)>,
        node_class: Vec<u8>,
        node_flags: Vec<u16>,
    ) -> Result<Self, String> {
        let node_count = raw_nodes.len();
        if node_count > u32::MAX as usize {
            return Err("road graph exceeds u32 node index limit".to_string());
        }

        let mut nodes = Vec::with_capacity(node_count);
        let mut grid: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
        for (idx, &(x, y, z, _)) in raw_nodes.iter().enumerate() {
            nodes.push(GraphNode { x, y, z });
            let cell = grid_cell(x, y);
            grid.entry(cell).or_default().push(idx as u32);
        }

        let mut shapes: HashMap<u64, Vec<[f32; 3]>> = HashMap::with_capacity(raw_shapes.len());
        for (from, to, via) in raw_shapes {
            if (from as usize) < node_count && (to as usize) < node_count && !via.is_empty() {
                shapes.insert(edge_key(from, to), via);
            }
        }

        // First pass: collect directed edges to detect one-way links cleanly.
        let mut directed_set: HashSet<u64> = HashSet::new();
        let mut adj: Vec<Vec<GraphEdge>> = vec![Vec::new(); node_count];
        for (u_idx, &(_, _, _, ref enc_edges)) in raw_nodes.iter().enumerate() {
            let u = u_idx as u32;
            for &enc in enc_edges {
                let v = enc >> 1;
                if (v as usize) >= node_count || v == u {
                    continue;
                }
                let no_gps = (enc & 1) != 0;
                if !directed_set.insert(edge_key(u, v)) {
                    continue;
                }
                let len = edge_length_m(&nodes, &shapes, u, v);
                let cost = if no_gps { len * NO_GPS_PENALTY } else { len };
                adj[u_idx].push(GraphEdge { to: v, cost });
            }
        }

        // Second pass: add reverse wrong-way edges for bicycles where the opposite direction
        // does not exist in the raw graph, recording one-way orientation per undirected pair.
        let mut raw_oneway_edges: HashMap<u64, i8> = HashMap::new();
        for (u_idx, &(_, _, _, ref enc_edges)) in raw_nodes.iter().enumerate() {
            let u = u_idx as u32;
            for &enc in enc_edges {
                let v = enc >> 1;
                if (v as usize) >= node_count || v == u {
                    continue;
                }
                let rev_key = edge_key(v, u);
                if directed_set.insert(rev_key) {
                    let (lo, hi, dir) = if u < v { (u, v, 1i8) } else { (v, u, -1i8) };
                    raw_oneway_edges.insert(undirected_edge_key(lo, hi), dir);
                    let no_gps = (enc & 1) != 0;
                    let len = edge_length_m(&nodes, &shapes, v, u);
                    let mut mult = REVERSE_ONEWAY_PENALTY;
                    if no_gps {
                        mult *= NO_GPS_PENALTY;
                    }
                    adj[v as usize].push(GraphEdge {
                        to: u,
                        cost: len * mult,
                    });
                }
            }
        }
        drop(directed_set);

        let total_edges: usize = adj.iter().map(|list| list.len()).sum();
        if total_edges > u32::MAX as usize {
            return Err("road graph exceeds u32 edge offset limit".to_string());
        }

        let mut edge_offsets = Vec::with_capacity(node_count + 1);
        let mut edges = Vec::with_capacity(total_edges);
        for list in adj {
            edge_offsets.push(edges.len() as u32);
            edges.extend(list);
        }
        edge_offsets.push(edges.len() as u32);

        let (node_component, main_component) = compute_components(node_count, &edge_offsets, &edges);

        let valid_class = if node_class.len() == node_count {
            node_class
        } else {
            Vec::new()
        };
        let valid_flags = if node_flags.len() == node_count {
            node_flags
        } else {
            Vec::new()
        };

        let mut graph = Self {
            nodes,
            edge_offsets,
            edges,
            shapes,
            grid,
            node_class: valid_class,
            node_flags: valid_flags,
            node_component,
            main_component,
            valid_edges: Vec::new(),
            edge_grid: HashMap::new(),
            raw_oneway_edges,
        };
        graph.rebuild_edge_index();
        Ok(graph)
    }

    fn rebuild_edge_index(&mut self) {
        self.valid_edges.clear();
        self.edge_grid.clear();

        let node_count = self.nodes.len();
        if node_count == 0 {
            return;
        }

        for u_idx in 0..node_count {
            if !self.is_main_component_node(u_idx) || self.is_rail_node(u_idx) {
                continue;
            }
            let u = u_idx as u32;
            let nu = self.nodes[u_idx];
            let e_start = self.edge_offsets[u_idx] as usize;
            let e_end = self.edge_offsets[u_idx + 1] as usize;
            for &edge in &self.edges[e_start..e_end] {
                let v = edge.to;
                let v_idx = v as usize;
                // Graph adjacency is symmetric (reverse edges are added for all directed links),
                // so u < v visits every undirected edge exactly once.
                if v_idx <= u_idx {
                    continue;
                }
                if !self.is_main_component_node(v_idx) || self.is_rail_node(v_idx) {
                    continue;
                }
                let nv = self.nodes[v_idx];
                let mut min_x = nu.x.min(nv.x);
                let mut max_x = nu.x.max(nv.x);
                let mut min_y = nu.y.min(nv.y);
                let mut max_y = nu.y.max(nv.y);
                if let Some(via) = self
                    .shapes
                    .get(&edge_key(u, v))
                    .or_else(|| self.shapes.get(&edge_key(v, u)))
                {
                    for &[vx, vy, _] in via {
                        min_x = min_x.min(vx);
                        max_x = max_x.max(vx);
                        min_y = min_y.min(vy);
                        max_y = max_y.max(vy);
                    }
                }
                if !min_x.is_finite()
                    || !max_x.is_finite()
                    || !min_y.is_finite()
                    || !max_y.is_finite()
                {
                    continue;
                }

                let length_m = edge_length_m(&self.nodes, &self.shapes, u, v);
                let is_service_or_alley = self.is_penalized_service_alley(u, v);
                let oneway_dir = self
                    .raw_oneway_edges
                    .get(&undirected_edge_key(u, v))
                    .copied()
                    .unwrap_or(0);

                let edge_idx = self.valid_edges.len() as u32;
                self.valid_edges.push(UndirectedEdge {
                    u,
                    v,
                    length_m,
                    is_service_or_alley,
                    oneway_dir,
                });

                let (cmin_x, cmin_y) = grid_cell(min_x, min_y);
                let (cmax_x, cmax_y) = grid_cell(max_x, max_y);
                for cy in cmin_y..=cmax_y {
                    for cx in cmin_x..=cmax_x {
                        self.edge_grid.entry((cx, cy)).or_default().push(edge_idx);
                    }
                }
            }
        }
    }

    pub fn has_meta(&self) -> bool {
        !self.node_class.is_empty()
    }

    pub fn has_node_flags(&self) -> bool {
        !self.node_flags.is_empty()
    }

    pub fn main_component(&self) -> u32 {
        self.main_component
    }

    pub fn main_component_size(&self) -> usize {
        self.node_component
            .iter()
            .filter(|&&c| c == self.main_component)
            .count()
    }

    pub fn node_component(&self, n: usize) -> Option<u32> {
        self.node_component.get(n).copied()
    }

    pub fn is_main_component_node(&self, n: usize) -> bool {
        self.node_component.get(n).copied() == Some(self.main_component)
    }

    pub fn node_flags(&self, n: usize) -> u16 {
        self.node_flags.get(n).copied().unwrap_or(0)
    }

    /// True if node `n` is classified as rail (`node_class == 5`) or carries `FLAG_RAIL`
    /// (catches underground Metrorail nodes misclassified as road tunnel in older metadata).
    pub fn is_rail_node(&self, n: usize) -> bool {
        let cls = self.node_class.get(n).copied().unwrap_or(ROAD_CLASS_PAVED);
        let flags = self.node_flags.get(n).copied().unwrap_or(0);
        cls == ROAD_CLASS_RAIL || (flags & FLAG_RAIL) != 0
    }

    #[inline]
    fn is_service_or_alley_node(&self, n: usize) -> bool {
        (self.node_flags(n) & FLAG_SERVICE_OR_ALLEY) != 0
    }

    #[inline]
    fn is_penalized_service_alley(&self, u: u32, v: u32) -> bool {
        if self.node_flags.is_empty() {
            return false;
        }
        if self.edge_class(u, v) == ROAD_CLASS_DIRT {
            return false;
        }
        self.is_service_or_alley_node(u as usize) || self.is_service_or_alley_node(v as usize)
    }

    /// Classify an undirected edge `(u, v)` using per-node road class and flag metadata.
    pub fn edge_class(&self, u: u32, v: u32) -> u8 {
        if self.node_class.is_empty() && self.node_flags.is_empty() {
            return ROAD_CLASS_PAVED;
        }
        let ca = self
            .node_class
            .get(u as usize)
            .copied()
            .unwrap_or(ROAD_CLASS_PAVED);
        let cb = self
            .node_class
            .get(v as usize)
            .copied()
            .unwrap_or(ROAD_CLASS_PAVED);
        if self.is_rail_node(u as usize) || self.is_rail_node(v as usize) {
            ROAD_CLASS_RAIL
        } else if ca == ROAD_CLASS_TUNNEL && cb == ROAD_CLASS_TUNNEL {
            ROAD_CLASS_TUNNEL
        } else if ca == ROAD_CLASS_DIRT || cb == ROAD_CLASS_DIRT {
            ROAD_CLASS_DIRT
        } else if ca == ROAD_CLASS_HIGHWAY && cb == ROAD_CLASS_HIGHWAY {
            ROAD_CLASS_HIGHWAY
        } else if ca == ROAD_CLASS_WATER || cb == ROAD_CLASS_WATER {
            ROAD_CLASS_WATER
        } else {
            ROAD_CLASS_PAVED
        }
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn edge_count(&self) -> usize {
        self.edges.len()
    }

    pub fn shape_count(&self) -> usize {
        self.shapes.len()
    }

    pub fn node_pos(&self, idx: usize) -> Option<[f32; 3]> {
        self.nodes.get(idx).map(|n| [n.x, n.y, n.z])
    }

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

    fn nearest_vertex_within(&self, x: f32, y: f32, max_dist_m: f32) -> Option<usize> {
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
        if self.valid_edges.is_empty()
            || max_dist_m <= 0.0
            || max_k == 0
            || !x.is_finite()
            || !y.is_finite()
        {
            return Vec::new();
        }

        let (cx, cy) = grid_cell(x, y);
        let max_rings = (max_dist_m / CELL_SIZE_M).ceil() as i32;

        let mut seen_edges: HashSet<u32> = HashSet::new();
        let mut projected: Vec<(u32, f32, f32)> = Vec::new(); // (edge_idx, d_edge, t)
        let mut best_d_edge = f32::INFINITY;

        for ring in 0..=max_rings {
            if best_d_edge.is_finite() && ring >= 2 {
                let min_possible = (ring - 1) as f32 * CELL_SIZE_M;
                let window_limit = (best_d_edge + SNAP_CANDIDATE_WINDOW_M).min(max_dist_m);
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
                            let (d_edge, t) = self.edge_point_to_polyline_dist(edge, x, y);
                            if d_edge <= max_dist_m {
                                if d_edge < best_d_edge {
                                    best_d_edge = d_edge;
                                }
                                projected.push((edge_idx, d_edge, t));
                            }
                        }
                    }
                }
            }
        }

        if projected.is_empty() || !best_d_edge.is_finite() {
            return Vec::new();
        }

        let cutoff = (best_d_edge + SNAP_CANDIDATE_WINDOW_M).min(max_dist_m);
        let has_nearby_non_alley = projected.iter().any(|&(edge_idx, d_edge, _)| {
            !self.valid_edges[edge_idx as usize].is_service_or_alley
                && d_edge <= best_d_edge + SERVICE_ALLEY_NEARBY_NON_ALLEY_M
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

        for (edge_idx, d_edge, t) in projected {
            if d_edge > cutoff {
                continue;
            }
            let edge = self.valid_edges[edge_idx as usize];
            let bias_m = if edge.is_service_or_alley && has_nearby_non_alley {
                SERVICE_ALLEY_BIAS_M
            } else {
                0.0
            };
            let oneway_vec = if edge.oneway_dir > 0 {
                let nu = self.nodes[edge.u as usize];
                let nv = self.nodes[edge.v as usize];
                unit_dir_2d(nu.x, nu.y, nv.x, nv.y)
            } else if edge.oneway_dir < 0 {
                let nu = self.nodes[edge.u as usize];
                let nv = self.nodes[edge.v as usize];
                unit_dir_2d(nv.x, nv.y, nu.x, nu.y)
            } else {
                None
            };

            let (closer, other) = if t <= 0.5 {
                (edge.u as usize, edge.v as usize)
            } else {
                (edge.v as usize, edge.u as usize)
            };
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

        // Ensure an opposite-carriageway parallel one-way twin within 40 m survives truncation.
        if list.len() > max_k && max_k >= 2 {
            if let Some((d0x, d0y)) = list[0].oneway_dir_vec {
                let has_opposite_in_top = list[..max_k].iter().any(|c| {
                    c.oneway_dir_vec
                        .is_some_and(|(dx, dy)| dx * d0x + dy * d0y < UTURN_DOT_THRESHOLD)
                });
                if !has_opposite_in_top {
                    if let Some(opp_pos) = list[max_k..].iter().position(|c| {
                        c.cand.snap_dist_m <= cutoff
                            && c.oneway_dir_vec
                                .is_some_and(|(dx, dy)| dx * d0x + dy * d0y < UTURN_DOT_THRESHOLD)
                    }) {
                        let swap_idx = max_k + opp_pos;
                        list.swap(max_k - 1, swap_idx);
                    }
                }
            }
        }

        list.truncate(max_k);
        list.into_iter().map(|s| s.cand).collect()
    }

    /// Build the ordered 3D polyline points `[u, via..., v]` for undirected edge `(u, v)`.
    fn edge_polyline_points(&self, u: usize, v: usize) -> Vec<[f32; 3]> {
        let Some(nu) = self.nodes.get(u) else {
            return Vec::new();
        };
        let Some(nv) = self.nodes.get(v) else {
            return Vec::new();
        };
        let mut pts = Vec::new();
        pts.push([nu.x, nu.y, nu.z]);
        if u == v {
            return pts;
        }
        let u32_u = u as u32;
        let u32_v = v as u32;
        if let Some(via) = self.shapes.get(&edge_key(u32_u, u32_v)) {
            pts.extend_from_slice(via);
        } else if let Some(via) = self.shapes.get(&edge_key(u32_v, u32_u)) {
            pts.extend(via.iter().rev().copied());
        }
        pts.push([nv.x, nv.y, nv.z]);
        pts
    }

    /// Extract the exact oriented 3D sub-polyline along undirected edge `(u, v)` between arc
    /// lengths `start_arc_m` and `end_arc_m` (both measured from `u` along the `u -> v` polyline).
    ///
    /// Supports both forward (`start_arc_m <= end_arc_m`) and backward (`start_arc_m > end_arc_m`)
    /// slicing, preserves all curved intermediate vertices strictly between the endpoints, and
    /// linearly interpolates 3D coordinates (including Z) at the start and end cuts.
    pub fn slice_edge_polyline(
        &self,
        u: usize,
        v: usize,
        start_arc_m: f64,
        end_arc_m: f64,
    ) -> Vec<[f32; 3]> {
        let pts = self.edge_polyline_points(u, v);
        if pts.len() <= 1 {
            return pts;
        }

        let mut cum = Vec::with_capacity(pts.len());
        cum.push(0.0f64);
        let mut total = 0.0f64;
        for w in pts.windows(2) {
            total += dist_3d_f64(w[0], w[1]);
            cum.push(total);
        }
        if !total.is_finite() || total <= 1e-9 {
            return vec![pts[0]];
        }

        let interp_at = |arc: f64| -> [f32; 3] {
            if arc <= 0.0 {
                return pts[0];
            }
            if arc >= total {
                return *pts.last().unwrap();
            }
            let hi = cum.partition_point(|&c| c < arc);
            if hi == 0 {
                return pts[0];
            }
            let idx = (hi - 1).min(pts.len() - 2);
            let d0 = cum[idx];
            let d1 = cum[idx + 1];
            let span = d1 - d0;
            if span <= 1e-12 {
                return pts[idx];
            }
            let t = ((arc - d0) / span).clamp(0.0, 1.0);
            lerp_pos_3d(pts[idx], pts[idx + 1], t)
        };

        let s = if start_arc_m.is_finite() {
            start_arc_m.clamp(0.0, total)
        } else {
            0.0
        };
        let e = if end_arc_m.is_finite() {
            end_arc_m.clamp(0.0, total)
        } else {
            0.0
        };
        let rev = s > e;
        let lo = s.min(e);
        let hi = s.max(e);

        let mut out = Vec::with_capacity(pts.len());
        out.push(interp_at(lo));
        if hi - lo > 1e-6 {
            for i in 1..(pts.len() - 1) {
                if cum[i] > lo + 1e-6 && cum[i] < hi - 1e-6 {
                    out.push(pts[i]);
                }
            }
            let end_pt = interp_at(hi);
            if let Some(&last) = out.last() {
                if dist_3d_f64(last, end_pt) > 1e-4 {
                    out.push(end_pt);
                }
            }
        }
        if rev {
            out.reverse();
        }
        out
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
        if self.valid_edges.is_empty()
            || max_dist_m <= 0.0
            || max_k == 0
            || !x.is_finite()
            || !y.is_finite()
        {
            return Vec::new();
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
            return Vec::new();
        }

        let cutoff = (best_d_edge + SNAP_CANDIDATE_WINDOW_M as f64).min(max_dist_f64);
        let has_nearby_non_alley = projected.iter().any(|&(edge_idx, proj)| {
            !self.valid_edges[edge_idx as usize].is_service_or_alley
                && proj.d_2d <= best_d_edge + SERVICE_ALLEY_NEARBY_NON_ALLEY_M as f64
        });

        #[derive(Clone, Copy)]
        struct ScoredEdgeCandidate {
            cand: EdgeSnapCandidate,
            oneway_dir_vec: Option<(f32, f32)>,
        }

        let mut list: Vec<ScoredEdgeCandidate> = Vec::new();
        for (edge_idx, proj) in projected {
            if proj.d_2d > cutoff {
                continue;
            }
            let edge = self.valid_edges[edge_idx as usize];
            let bias_m = if edge.is_service_or_alley && has_nearby_non_alley {
                SERVICE_ALLEY_BIAS_M as f64
            } else {
                0.0
            };
            let oneway_dir_vec = if edge.oneway_dir > 0 {
                let nu = self.nodes[edge.u as usize];
                let nv = self.nodes[edge.v as usize];
                unit_dir_2d(nu.x, nu.y, nv.x, nv.y)
            } else if edge.oneway_dir < 0 {
                let nu = self.nodes[edge.u as usize];
                let nv = self.nodes[edge.v as usize];
                unit_dir_2d(nv.x, nv.y, nu.x, nu.y)
            } else {
                None
            };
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
                oneway_dir_vec,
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

        // Ensure an opposite-carriageway parallel one-way twin within 40 m survives truncation.
        if deduped.len() > max_k && max_k >= 2 {
            if let Some((d0x, d0y)) = deduped[0].oneway_dir_vec {
                let has_opposite_in_top = deduped[..max_k].iter().any(|c| {
                    c.oneway_dir_vec
                        .is_some_and(|(dx, dy)| dx * d0x + dy * d0y < UTURN_DOT_THRESHOLD)
                });
                if !has_opposite_in_top {
                    if let Some(opp_pos) = deduped[max_k..].iter().position(|c| {
                        c.cand.snap_dist_m <= cutoff
                            && c.oneway_dir_vec
                                .is_some_and(|(dx, dy)| dx * d0x + dy * d0y < UTURN_DOT_THRESHOLD)
                    }) {
                        deduped.swap(max_k - 1, max_k + opp_pos);
                    }
                }
            }
        }

        deduped.truncate(max_k);
        deduped.into_iter().map(|s| s.cand).collect()
    }

    fn edge_project_point(&self, edge: UndirectedEdge, px: f32, py: f32) -> EdgeProjection {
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

    fn edge_point_to_polyline_dist(&self, edge: UndirectedEdge, px: f32, py: f32) -> (f32, f32) {
        let nu = self.nodes[edge.u as usize];
        let nv = self.nodes[edge.v as usize];
        let via_opt = self
            .shapes
            .get(&edge_key(edge.u, edge.v))
            .map(|s| (s, false))
            .or_else(|| self.shapes.get(&edge_key(edge.v, edge.u)).map(|s| (s, true)));

        let Some((via, rev)) = via_opt else {
            let (d, t) = point_to_segment_dist_t_2d(px, py, nu.x, nu.y, nv.x, nv.y);
            return (d, t);
        };

        let mut best_d = f32::INFINITY;
        let mut best_cum = 0.0f32;
        let mut cum = 0.0f32;
        let mut prev_x = nu.x;
        let mut prev_y = nu.y;

        let mut visit = |ax: f32, ay: f32, bx: f32, by: f32| {
            let seg_len = dist_2d_coords(ax, ay, bx, by);
            let (d, seg_t) = point_to_segment_dist_t_2d(px, py, ax, ay, bx, by);
            if d < best_d {
                best_d = d;
                best_cum = cum + seg_t * seg_len;
            }
            cum += seg_len;
        };

        if rev {
            for &[vx, vy, _] in via.iter().rev() {
                visit(prev_x, prev_y, vx, vy);
                prev_x = vx;
                prev_y = vy;
            }
        } else {
            for &[vx, vy, _] in via {
                visit(prev_x, prev_y, vx, vy);
                prev_x = vx;
                prev_y = vy;
            }
        }
        visit(prev_x, prev_y, nv.x, nv.y);

        let t = if cum > 1e-4 {
            (best_cum / cum).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (best_d, t)
    }

    #[inline]
    fn edge_step_cost(
        &self,
        u: u32,
        v: u32,
        base_cost: f32,
        prev_leg_edges: Option<&HashSet<u64>>,
        earlier_leg_edges: Option<&HashSet<u64>>,
        start_node: usize,
        prev_arrival_dir: Option<(f32, f32)>,
    ) -> f32 {
        let mut step_cost = base_cost;
        if self.is_rail_node(u as usize) || self.is_rail_node(v as usize) {
            step_cost *= RAIL_EDGE_PENALTY;
        }
        if self.is_penalized_service_alley(u, v) {
            step_cost *= SERVICE_ALLEY_PENALTY;
        }
        let ukey = undirected_edge_key(u, v);
        if prev_leg_edges.is_some_and(|s| s.contains(&ukey)) {
            step_cost *= BACKTRACK_EDGE_PENALTY;
        } else if earlier_leg_edges.is_some_and(|s| s.contains(&ukey)) {
            step_cost *= EARLIER_LEG_BACKTRACK_PENALTY;
        }
        if u as usize == start_node {
            if let Some((dx, dy)) = prev_arrival_dir {
                if let Some((ox, oy)) = self.edge_departure_dir(u, v) {
                    if dx * ox + dy * oy < UTURN_DOT_THRESHOLD {
                        step_cost += UTURN_PENALTY_M;
                    }
                }
            }
        }
        step_cost
    }

    /// Snap anchors onto the road graph using true mid-edge polyline splitting with multi-candidate
    /// Viterbi DP, exact sub-edge cost comparison (direct slice vs routing around endpoints),
    /// curved shape expansion, scoped backtrack/U-turn penalties, and exact surface breakdowns.
    pub fn snap_route(
        &self,
        anchors: &[RouteAnchor],
        loop_route: bool,
    ) -> Result<SnappedRoute, String> {
        if anchors.is_empty() {
            return Err("at least one anchor is required".to_string());
        }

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
                    self.snap_edge_candidates(a.x, a.y, SNAP_MAX_DIST_M, k_limit)
                }
            })
            .collect();

        let mut scratch = AStarScratch::new(self.nodes.len());
        let chosen_cands =
            self.select_viterbi_edge_chain(anchors, &cand_sets, loop_route, &mut scratch);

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

                    if let Some(leg_route) = self.route_edge_pair(
                        &mut scratch,
                        &cand_a,
                        &cand_b,
                        prev_opt,
                        earlier_opt,
                        prev_arrival_dir,
                    ) {
                        if i == 0 && geometry.is_empty() {
                            leg_geom_offsets[0] = 0;
                        }
                        let mut current_leg_edges: HashSet<u64> = HashSet::new();
                        let mut new_arrival_dir = prev_arrival_dir;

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
                                for &pt in &slice {
                                    push_dedup(
                                        &mut geometry,
                                        RoutePoint {
                                            x: pt[0],
                                            y: pt[1],
                                            z: pt[2],
                                        },
                                    );
                                }
                                if (end_arc_m - start_arc_m).abs() > ENDPOINT_EPS_M
                                    && edge_u != edge_v
                                {
                                    current_leg_edges.insert(undirected_edge_key(edge_u, edge_v));
                                    let seg_len = polyline_len_3d(&slice);
                                    let class = self.edge_class(edge_u, edge_v);
                                    push_surface_span(
                                        &mut surface,
                                        &mut surface_spans,
                                        &mut surface_cursor_m,
                                        class,
                                        seg_len,
                                    );
                                    let (_, arr_dir) = slice_endpoints_dir(&slice);
                                    if arr_dir.is_some() {
                                        new_arrival_dir = arr_dir;
                                    }
                                }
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
                                    if mid_end - mid_start >= 2 && mid_path[mid_start + 1] == other_a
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
                                    if mid_end - mid_start >= 2 && mid_path[mid_end - 2] == other_b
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
                                    for &pt in &exit_slice {
                                        push_dedup(
                                            &mut geometry,
                                            RoutePoint {
                                                x: pt[0],
                                                y: pt[1],
                                                z: pt[2],
                                            },
                                        );
                                    }
                                    let au = cand_a.u as u32;
                                    let av = cand_a.v as u32;
                                    current_leg_edges.insert(undirected_edge_key(au, av));
                                    let seg_len = polyline_len_3d(&exit_slice);
                                    let class = self.edge_class(au, av);
                                    push_surface_span(
                                        &mut surface,
                                        &mut surface_spans,
                                        &mut surface_cursor_m,
                                        class,
                                        seg_len,
                                    );
                                    let (_, arr_dir) = slice_endpoints_dir(&exit_slice);
                                    if arr_dir.is_some() {
                                        new_arrival_dir = arr_dir;
                                    }
                                } else {
                                    push_dedup(
                                        &mut geometry,
                                        RoutePoint {
                                            x: cand_a.proj_pos[0],
                                            y: cand_a.proj_pos[1],
                                            z: cand_a.proj_pos[2],
                                        },
                                    );
                                }

                                // 2. Intermediate A* edges
                                let trimmed_mid = &mid_path[mid_start..mid_end];
                                if trimmed_mid.len() >= 2 {
                                    for pair in trimmed_mid.windows(2) {
                                        let eu = pair[0] as u32;
                                        let ev = pair[1] as u32;
                                        current_leg_edges.insert(undirected_edge_key(eu, ev));
                                        let seg_len =
                                            edge_length_m(&self.nodes, &self.shapes, eu, ev) as f64;
                                        let class = self.edge_class(eu, ev);
                                        push_surface_span(
                                            &mut surface,
                                            &mut surface_spans,
                                            &mut surface_cursor_m,
                                            class,
                                            seg_len,
                                        );
                                    }
                                    let prev = trimmed_mid[trimmed_mid.len() - 2] as u32;
                                    let last = trimmed_mid[trimmed_mid.len() - 1] as u32;
                                    if let Some(arr) = self.edge_arrival_dir(prev, last) {
                                        new_arrival_dir = Some(arr);
                                    }
                                    self.expand_path(trimmed_mid, &mut geometry);
                                }

                                // 3. Entry sub-slice: enter.node -> B.proj_pos
                                if enter.dist_m > ENDPOINT_EPS_M && cand_b.edge_id.is_some() {
                                    let enter_slice = self.slice_edge_polyline(
                                        cand_b.u,
                                        cand_b.v,
                                        enter.arc_m,
                                        cand_b.dist_from_u,
                                    );
                                    for &pt in &enter_slice {
                                        push_dedup(
                                            &mut geometry,
                                            RoutePoint {
                                                x: pt[0],
                                                y: pt[1],
                                                z: pt[2],
                                            },
                                        );
                                    }
                                    let bu = cand_b.u as u32;
                                    let bv = cand_b.v as u32;
                                    current_leg_edges.insert(undirected_edge_key(bu, bv));
                                    let seg_len = polyline_len_3d(&enter_slice);
                                    let class = self.edge_class(bu, bv);
                                    push_surface_span(
                                        &mut surface,
                                        &mut surface_spans,
                                        &mut surface_cursor_m,
                                        class,
                                        seg_len,
                                    );
                                    let (_, arr_dir) = slice_endpoints_dir(&enter_slice);
                                    if arr_dir.is_some() {
                                        new_arrival_dir = arr_dir;
                                    }
                                } else {
                                    push_dedup(
                                        &mut geometry,
                                        RoutePoint {
                                            x: cand_b.proj_pos[0],
                                            y: cand_b.proj_pos[1],
                                            z: cand_b.proj_pos[2],
                                        },
                                    );
                                }
                            }
                        }

                        earlier_leg_edges.extend(prev_leg_edges.drain());
                        prev_leg_edges = current_leg_edges;
                        prev_arrival_dir = new_arrival_dir;
                        if j != 0 {
                            leg_geom_offsets[j] = geometry.len().saturating_sub(1);
                        }
                        routed = true;
                    }
                }
                if !routed {
                    unsnapped_legs.push(leg_idx);
                    prev_arrival_dir = None;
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
            DEFAULT_MIN_WP_SPACING_M,
            DEFAULT_MAX_WP_SPACING_M,
            DEFAULT_TURN_ANGLE_DEG,
        );
        let (total_distance_m, elev_gain_m) = compute_path_stats(&geometry);
        let profile_samples = build_profile_samples(&geometry, DEFAULT_PROFILE_SAMPLES);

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
        })
    }

    fn directed_edge_cost_per_m(
        &self,
        from: u32,
        to: u32,
        edge_len_m: f64,
        prev_leg_edges: Option<&HashSet<u64>>,
        earlier_leg_edges: Option<&HashSet<u64>>,
    ) -> f32 {
        let e_start = self.edge_offsets[from as usize] as usize;
        let e_end = self.edge_offsets[from as usize + 1] as usize;
        let mut base_cost = f32::INFINITY;
        for &e in &self.edges[e_start..e_end] {
            if e.to == to {
                base_cost = e.cost;
                break;
            }
        }
        if !base_cost.is_finite() {
            return f32::INFINITY;
        }
        let mut mult = if edge_len_m > 1e-6 {
            base_cost / (edge_len_m as f32)
        } else {
            1.0
        };
        if self.is_rail_node(from as usize) || self.is_rail_node(to as usize) {
            mult *= RAIL_EDGE_PENALTY;
        }
        if self.is_penalized_service_alley(from, to) {
            mult *= SERVICE_ALLEY_PENALTY;
        }
        let ukey = undirected_edge_key(from, to);
        if prev_leg_edges.is_some_and(|s| s.contains(&ukey)) {
            mult *= BACKTRACK_EDGE_PENALTY;
        } else if earlier_leg_edges.is_some_and(|s| s.contains(&ukey)) {
            mult *= EARLIER_LEG_BACKTRACK_PENALTY;
        }
        mult
    }

    fn direct_edge_cost(
        &self,
        a: &EdgeSnapCandidate,
        b: &EdgeSnapCandidate,
        prev_leg_edges: Option<&HashSet<u64>>,
        earlier_leg_edges: Option<&HashSet<u64>>,
        prev_arrival_dir: Option<(f32, f32)>,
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
        let mult = self.directed_edge_cost_per_m(from, to, edge_len, prev_leg_edges, earlier_leg_edges);
        if !mult.is_finite() {
            return None;
        }
        let mut cost = (len as f32) * mult;
        if let Some((dx, dy)) = prev_arrival_dir {
            let slice = self.slice_edge_polyline(a.u, a.v, a.dist_from_u, b.dist_from_u);
            if let (Some((ox, oy)), _) = slice_endpoints_dir(&slice) {
                if dx * ox + dy * oy < UTURN_DOT_THRESHOLD {
                    cost += UTURN_PENALTY_M;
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
        prev_leg_edges: Option<&HashSet<u64>>,
        earlier_leg_edges: Option<&HashSet<u64>>,
        prev_arrival_dir: Option<(f32, f32)>,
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
        if let Some(direct_cost) =
            self.direct_edge_cost(a, b, prev_leg_edges, earlier_leg_edges, prev_arrival_dir)
        {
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
                (0.0f32, prev_arrival_dir)
            } else {
                let from = if exit.node == a.u {
                    a.v as u32
                } else {
                    a.u as u32
                };
                let to = exit.node as u32;
                let mult = self.directed_edge_cost_per_m(
                    from,
                    to,
                    a_edge_len,
                    prev_leg_edges,
                    earlier_leg_edges,
                );
                if !mult.is_finite() {
                    continue;
                }
                let mut c = (exit.dist_m as f32) * mult;
                let exit_slice = self.slice_edge_polyline(a.u, a.v, a.dist_from_u, exit.arc_m);
                let (dep_dir, arr_dir) = slice_endpoints_dir(&exit_slice);
                if let (Some((dx, dy)), Some((ox, oy))) = (prev_arrival_dir, dep_dir) {
                    if dx * ox + dy * oy < UTURN_DOT_THRESHOLD {
                        c += UTURN_PENALTY_M;
                    }
                }
                (c, arr_dir)
            };

            if exit_cost >= best_cost {
                continue;
            }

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
                    let mult = self.directed_edge_cost_per_m(
                        from,
                        to,
                        b_edge_len,
                        prev_leg_edges,
                        earlier_leg_edges,
                    );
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
                                c += UTURN_PENALTY_M;
                            }
                        }
                    }
                    c
                };

                if exit_cost + enter_cost >= best_cost {
                    continue;
                }

                let Some((mid_path, mid_cost)) = self.astar_reconstruct_cost(
                    scratch,
                    exit.node,
                    enter.node,
                    prev_leg_edges,
                    earlier_leg_edges,
                    inner_arr_dir,
                ) else {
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
        scratch: &mut AStarScratch,
    ) -> Option<Vec<Vec<Option<f32>>>> {
        if src_cands.is_empty() || dst_cands.is_empty() {
            return None;
        }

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
            node_costs.push(self.astar_multi_target(scratch, src_node, &enter_nodes, None, None, None));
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
                    let mult = self.directed_edge_cost_per_m(from, opt.node as u32, a_edge_len, None, None);
                    a_exit_costs[idx] = (opt.dist_m as f32) * mult;
                }
            }

            let mut row = Vec::with_capacity(dst_cands.len());
            for b in dst_cands {
                let mut best: Option<f32> = self.direct_edge_cost(a, b, None, None, None);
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
                            let mult = self.directed_edge_cost_per_m(
                                b_opt.node as u32,
                                to,
                                b_edge_len,
                                None,
                                None,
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

        // Exact mid-edge snap penalty: along-edge travel distance is already accounted for in
        // the edge-to-edge transition costs, so only perpendicular distance + alley bias remain.
        let snap_penalty = |c: &EdgeSnapCandidate| -> f32 {
            (2.0 * (c.snap_dist_m + c.bias_m)) as f32
        };

        let mut leg_costs: Vec<Option<Vec<Vec<Option<f32>>>>> = Vec::with_capacity(m - 1);
        for k in 0..(m - 1) {
            leg_costs.push(self.compute_edge_leg_cost_matrix(
                &cand_sets[k],
                &cand_sets[k + 1],
                scratch,
            ));
        }

        let close_costs: Option<Vec<Vec<Option<f32>>>> = if loop_route {
            self.compute_edge_leg_cost_matrix(&cand_sets[m - 1], &cand_sets[0], scratch)
        } else {
            None
        };

        let full_loop_dp = loop_route
            && close_costs.is_some()
            && (0..(m - 1)).all(|k| leg_costs[k].is_some());

        if full_loop_dp {
            let close_mat = close_costs.as_ref().unwrap();
            let k0 = cand_sets[0].len();
            let mut best_total = f32::INFINITY;
            let mut best_chain: Option<Vec<usize>> = None;

            for start_idx in 0..k0 {
                let mut dp: Vec<Vec<f32>> = cand_sets
                    .iter()
                    .map(|cs| vec![f32::INFINITY; cs.len()])
                    .collect();
                let mut back: Vec<Vec<usize>> = cand_sets
                    .iter()
                    .map(|cs| vec![usize::MAX; cs.len()])
                    .collect();
                dp[0][start_idx] = snap_penalty(&cand_sets[0][start_idx]);

                for k in 0..(m - 1) {
                    let mat = leg_costs[k].as_ref().unwrap();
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

                for i in 0..cand_sets[m - 1].len() {
                    let tail = dp[m - 1][i];
                    if !tail.is_finite() {
                        continue;
                    }
                    let Some(cc) = close_mat[i][start_idx] else {
                        continue;
                    };
                    let total = tail + cc;
                    if total < best_total {
                        best_total = total;
                        let mut chain = vec![0usize; m];
                        let mut cur = i;
                        for k in (0..m).rev() {
                            chain[k] = cur;
                            if k > 0 {
                                cur = back[k][cur];
                            }
                        }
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
                let len = run_end - run_start + 1;
                let mut dp: Vec<Vec<f32>> = (0..len)
                    .map(|off| vec![f32::INFINITY; cand_sets[run_start + off].len()])
                    .collect();
                let mut back: Vec<Vec<usize>> = (0..len)
                    .map(|off| vec![usize::MAX; cand_sets[run_start + off].len()])
                    .collect();

                for (i, c) in cand_sets[run_start].iter().enumerate() {
                    dp[0][i] = snap_penalty(c);
                }

                for off in 0..(len - 1) {
                    let k = run_start + off;
                    let mat = leg_costs[k].as_ref().unwrap();
                    for i in 0..cand_sets[k].len() {
                        let prev = dp[off][i];
                        if !prev.is_finite() {
                            continue;
                        }
                        for j in 0..cand_sets[k + 1].len() {
                            let Some(rc) = mat[i][j] else {
                                continue;
                            };
                            let cand_cost = prev + rc + snap_penalty(&cand_sets[k + 1][j]);
                            if cand_cost < dp[off + 1][j] {
                                dp[off + 1][j] = cand_cost;
                                back[off + 1][j] = i;
                            }
                        }
                    }
                }

                let last_dp = &dp[len - 1];
                if let Some((mut cur, _)) = last_dp
                    .iter()
                    .enumerate()
                    .filter(|(_, v)| v.is_finite())
                    .min_by(|a, b| a.1.total_cmp(b.1))
                {
                    for off in (0..len).rev() {
                        let k = run_start + off;
                        chosen[k] = Some(cand_sets[k][cur]);
                        if off > 0 {
                            cur = back[off][cur];
                        }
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
        prev_leg_edges: Option<&HashSet<u64>>,
        earlier_leg_edges: Option<&HashSet<u64>>,
        prev_arrival_dir: Option<(f32, f32)>,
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
                let step_cost = self.edge_step_cost(
                    u as u32,
                    edge.to,
                    edge.cost,
                    prev_leg_edges,
                    earlier_leg_edges,
                    start,
                    prev_arrival_dir,
                );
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
        self.astar_reconstruct(
            &mut scratch,
            start,
            goal,
            visited_undirected,
            None,
            prev_arrival_dir,
        )
    }

    fn astar_reconstruct(
        &self,
        scratch: &mut AStarScratch,
        start: usize,
        goal: usize,
        prev_leg_edges: Option<&HashSet<u64>>,
        earlier_leg_edges: Option<&HashSet<u64>>,
        prev_arrival_dir: Option<(f32, f32)>,
    ) -> Option<Vec<usize>> {
        self.astar_reconstruct_cost(
            scratch,
            start,
            goal,
            prev_leg_edges,
            earlier_leg_edges,
            prev_arrival_dir,
        )
        .map(|(path, _)| path)
    }

    fn astar_reconstruct_cost(
        &self,
        scratch: &mut AStarScratch,
        start: usize,
        goal: usize,
        prev_leg_edges: Option<&HashSet<u64>>,
        earlier_leg_edges: Option<&HashSet<u64>>,
        prev_arrival_dir: Option<(f32, f32)>,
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
                let step_cost = self.edge_step_cost(
                    u as u32,
                    edge.to,
                    edge.cost,
                    prev_leg_edges,
                    earlier_leg_edges,
                    start,
                    prev_arrival_dir,
                );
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

    fn edge_departure_dir(&self, from: u32, to: u32) -> Option<(f32, f32)> {
        let a = self.nodes[from as usize];
        let target = if let Some(via) = self.shapes.get(&edge_key(from, to)) {
            via.iter()
                .find(|p| dist_2d_coords(a.x, a.y, p[0], p[1]) > 1e-3)
                .copied()
        } else if let Some(via) = self.shapes.get(&edge_key(to, from)) {
            via.iter()
                .rev()
                .find(|p| dist_2d_coords(a.x, a.y, p[0], p[1]) > 1e-3)
                .copied()
        } else {
            None
        };
        if let Some([tx, ty, _]) = target {
            unit_dir_2d(a.x, a.y, tx, ty)
        } else {
            let b = self.nodes[to as usize];
            unit_dir_2d(a.x, a.y, b.x, b.y)
        }
    }

    fn edge_arrival_dir(&self, from: u32, to: u32) -> Option<(f32, f32)> {
        let b = self.nodes[to as usize];
        let prev = if let Some(via) = self.shapes.get(&edge_key(from, to)) {
            via.iter()
                .rev()
                .find(|p| dist_2d_coords(p[0], p[1], b.x, b.y) > 1e-3)
                .copied()
        } else if let Some(via) = self.shapes.get(&edge_key(to, from)) {
            via.iter()
                .find(|p| dist_2d_coords(p[0], p[1], b.x, b.y) > 1e-3)
                .copied()
        } else {
            None
        };
        if let Some([fx, fy, _]) = prev {
            unit_dir_2d(fx, fy, b.x, b.y)
        } else {
            let a = self.nodes[from as usize];
            unit_dir_2d(a.x, a.y, b.x, b.y)
        }
    }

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
        let mut edges_list: Vec<(u32, u32, u8)> = Vec::new();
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
                    let class = self.edge_class(lo, hi);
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
        class: u8,
        edges_list: &[(u32, u32, u8)],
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

    fn expand_path(&self, path: &[usize], out: &mut Vec<RoutePoint>) {
        if path.is_empty() {
            return;
        }
        let first = self.nodes[path[0]];
        push_dedup(
            out,
            RoutePoint {
                x: first.x,
                y: first.y,
                z: first.z,
            },
        );
        for pair in path.windows(2) {
            let u = pair[0] as u32;
            let v = pair[1] as u32;
            if let Some(via) = self.shapes.get(&edge_key(u, v)) {
                for &[x, y, z] in via {
                    push_dedup(out, RoutePoint { x, y, z });
                }
            } else if let Some(via) = self.shapes.get(&edge_key(v, u)) {
                for &[x, y, z] in via.iter().rev() {
                    push_dedup(out, RoutePoint { x, y, z });
                }
            }
            let vn = self.nodes[v as usize];
            push_dedup(
                out,
                RoutePoint {
                    x: vn.x,
                    y: vn.y,
                    z: vn.z,
                },
            );
        }
    }
}

const ENDPOINT_EPS_M: f64 = 1e-4;

#[derive(Debug, Clone, Copy)]
struct EdgeProjection {
    d_2d: f64,
    proj_pos: [f32; 3],
    dist_from_u: f64,
    dist_to_v: f64,
}

#[derive(Debug, Clone, Copy)]
struct EndpointOption {
    node: usize,
    arc_m: f64,
    dist_m: f64,
}

enum LegRoute {
    Direct {
        edge_u: u32,
        edge_v: u32,
        start_arc_m: f64,
        end_arc_m: f64,
    },
    ViaGraph {
        exit: EndpointOption,
        mid_path: Vec<usize>,
        enter: EndpointOption,
    },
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

fn slice_endpoints_dir(slice: &[[f32; 3]]) -> (Option<(f32, f32)>, Option<(f32, f32)>) {
    if slice.len() < 2 {
        return (None, None);
    }
    let start = slice[0];
    let dep = slice[1..]
        .iter()
        .find_map(|p| {
            (dist_2d_coords(start[0], start[1], p[0], p[1]) > 1e-3)
                .then(|| unit_dir_2d(start[0], start[1], p[0], p[1]))
                .flatten()
        });
    let end = slice[slice.len() - 1];
    let arr = slice[..slice.len() - 1]
        .iter()
        .rev()
        .find_map(|p| {
            (dist_2d_coords(p[0], p[1], end[0], end[1]) > 1e-3)
                .then(|| unit_dir_2d(p[0], p[1], end[0], end[1]))
                .flatten()
        });
    (dep, arr)
}

#[derive(Debug, Clone, Copy)]
struct AStarState {
    node: u32,
    g: f32,
    f: f32,
}

impl PartialEq for AStarState {
    fn eq(&self, other: &Self) -> bool {
        self.node == other.node && self.f.total_cmp(&other.f).is_eq() && self.g.total_cmp(&other.g).is_eq()
    }
}

impl Eq for AStarState {}

impl Ord for AStarState {
    fn cmp(&self, other: &Self) -> Ordering {
        // Min-heap on `f`, tie-break by larger `g` so nodes closer to goal expand first.
        other
            .f
            .total_cmp(&self.f)
            .then_with(|| self.g.total_cmp(&other.g))
            .then_with(|| self.node.cmp(&other.node))
    }
}

impl PartialOrd for AStarState {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[inline]
fn grid_cell(x: f32, y: f32) -> (i32, i32) {
    (
        (x / CELL_SIZE_M).floor() as i32,
        (y / CELL_SIZE_M).floor() as i32,
    )
}

#[inline]
fn push_dedup(out: &mut Vec<RoutePoint>, pt: RoutePoint) {
    if let Some(&last) = out.last() {
        if dist_3d(last, pt) < 0.01 {
            return;
        }
    }
    out.push(pt);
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

fn push_overlay_polyline(lines: &mut RoadOverlayByClass, class: u8, poly: Vec<i32>) {
    if poly.len() < 4 {
        return;
    }
    match class {
        ROAD_CLASS_HIGHWAY => lines.highway.push(poly),
        ROAD_CLASS_DIRT => lines.dirt.push(poly),
        ROAD_CLASS_TUNNEL => lines.tunnel.push(poly),
        ROAD_CLASS_RAIL => lines.rail.push(poly),
        _ => lines.paved.push(poly),
    }
}

fn push_surface_span(
    breakdown: &mut SurfaceBreakdown,
    spans: &mut Vec<SurfaceSpan>,
    cursor_m: &mut f64,
    class: u8,
    len_m: f64,
) {
    if !len_m.is_finite() || len_m <= 0.0 {
        return;
    }
    breakdown.add_distance(class, len_m);
    let start_m = *cursor_m;
    let end_m = start_m + len_m;
    *cursor_m = end_m;
    if let Some(last) = spans.last_mut() {
        if last.class == class {
            last.end_m = end_m;
            return;
        }
    }
    spans.push(SurfaceSpan {
        start_m,
        end_m,
        class,
    });
}

fn compute_components(
    node_count: usize,
    edge_offsets: &[u32],
    edges: &[GraphEdge],
) -> (Vec<u32>, u32) {
    let mut comp = vec![u32::MAX; node_count];
    if node_count == 0 {
        return (comp, 0);
    }
    let mut best_comp = 0u32;
    let mut best_size = 0usize;
    let mut next_comp = 0u32;
    let mut stack: Vec<usize> = Vec::new();

    for start in 0..node_count {
        if comp[start] != u32::MAX {
            continue;
        }
        let cid = next_comp;
        next_comp += 1;
        comp[start] = cid;
        stack.push(start);
        let mut size = 0usize;

        while let Some(u) = stack.pop() {
            size += 1;
            let e_start = edge_offsets[u] as usize;
            let e_end = edge_offsets[u + 1] as usize;
            for &edge in &edges[e_start..e_end] {
                let v = edge.to as usize;
                if comp[v] == u32::MAX {
                    comp[v] = cid;
                    stack.push(v);
                }
            }
        }

        if size > best_size {
            best_size = size;
            best_comp = cid;
        }
    }

    (comp, best_comp)
}

#[inline]
fn point_to_segment_dist_t_2d(
    px: f32,
    py: f32,
    ax: f32,
    ay: f32,
    bx: f32,
    by: f32,
) -> (f32, f32) {
    let abx = bx - ax;
    let aby = by - ay;
    let len_sq = abx * abx + aby * aby;
    if len_sq < 1e-12 {
        return (dist_2d_coords(px, py, ax, ay), 0.0);
    }
    let t = (((px - ax) * abx + (py - ay) * aby) / len_sq).clamp(0.0, 1.0);
    let qx = ax + t * abx;
    let qy = ay + t * aby;
    (dist_2d_coords(px, py, qx, qy), t)
}

fn load_optional_meta(meta_path: &Path, expected_nodes: usize) -> (Vec<u8>, Vec<u16>) {
    let Ok(file) = File::open(meta_path) else {
        return (Vec::new(), Vec::new());
    };
    let Ok(raw) = serde_json::from_reader::<_, RawRoadMeta>(BufReader::new(file)) else {
        return (Vec::new(), Vec::new());
    };
    validate_raw_meta(raw, expected_nodes)
}

fn parse_optional_meta_str(meta_json: &str, expected_nodes: usize) -> (Vec<u8>, Vec<u16>) {
    let Ok(raw) = serde_json::from_str::<RawRoadMeta>(meta_json) else {
        return (Vec::new(), Vec::new());
    };
    validate_raw_meta(raw, expected_nodes)
}

fn validate_raw_meta(raw: RawRoadMeta, expected_nodes: usize) -> (Vec<u8>, Vec<u16>) {
    if raw.node_class.len() != expected_nodes {
        return (Vec::new(), Vec::new());
    }
    if raw.node_count != 0 && raw.node_count != expected_nodes {
        return (Vec::new(), Vec::new());
    }
    let node_flags = if raw.node_flags.len() == expected_nodes {
        raw.node_flags
    } else {
        Vec::new()
    };
    (raw.node_class, node_flags)
}

fn edge_length_m(
    nodes: &[GraphNode],
    shapes: &HashMap<u64, Vec<[f32; 3]>>,
    u: u32,
    v: u32,
) -> f32 {
    let nu = nodes[u as usize];
    let nv = nodes[v as usize];
    let a = RoutePoint {
        x: nu.x,
        y: nu.y,
        z: nu.z,
    };
    let b = RoutePoint {
        x: nv.x,
        y: nv.y,
        z: nv.z,
    };

    let via_opt = shapes
        .get(&edge_key(u, v))
        .map(|s| (s, false))
        .or_else(|| shapes.get(&edge_key(v, u)).map(|s| (s, true)));

    let Some((via, rev)) = via_opt else {
        return dist_3d(a, b);
    };

    let mut total = 0.0f32;
    let mut prev = a;
    if rev {
        for &[x, y, z] in via.iter().rev() {
            let p = RoutePoint { x, y, z };
            total += dist_3d(prev, p);
            prev = p;
        }
    } else {
        for &[x, y, z] in via {
            let p = RoutePoint { x, y, z };
            total += dist_3d(prev, p);
            prev = p;
        }
    }
    total + dist_3d(prev, b)
}
