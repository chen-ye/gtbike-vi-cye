//! Polyline math, elevation profile sampling, waypoint decimation, RDP simplification,
//! and edge polyline slicing helpers.

use std::collections::HashMap;

use super::graph::RoadGraph;
use super::types::{
    edge_key, GraphNode, RoutePoint, RouteWaypoint, SurfaceBreakdown, SurfaceSpan,
    ANCHOR_WP_DEDUP_M, DEFAULT_TURN_RADIUS_M, DEFAULT_WAYPOINT_RADIUS_M, SHARP_TURN_ANGLE_DEG,
    SHARP_TURN_MIN_SPACING_M, TURN_LOOK_DIST_M,
};

#[inline]
pub(super) fn dist_3d_f64(a: [f32; 3], b: [f32; 3]) -> f64 {
    let dx = (b[0] - a[0]) as f64;
    let dy = (b[1] - a[1]) as f64;
    let dz = (b[2] - a[2]) as f64;
    (dx * dx + dy * dy + dz * dz).sqrt()
}

#[inline]
pub(super) fn polyline_len_3d(pts: &[[f32; 3]]) -> f64 {
    pts.windows(2).map(|w| dist_3d_f64(w[0], w[1])).sum()
}

#[inline]
pub(super) fn lerp_pos_3d(a: [f32; 3], b: [f32; 3], t: f64) -> [f32; 3] {
    let tf = t as f32;
    [
        a[0] + (b[0] - a[0]) * tf,
        a[1] + (b[1] - a[1]) * tf,
        a[2] + (b[2] - a[2]) * tf,
    ]
}

#[inline]
pub(super) fn dist_3d(a: RoutePoint, b: RoutePoint) -> f32 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let dz = b.z - a.z;
    (dx * dx + dy * dy + dz * dz).sqrt()
}

#[inline]
pub(super) fn dist_2d_coords(ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let dx = bx - ax;
    let dy = by - ay;
    (dx * dx + dy * dy).sqrt()
}

#[inline]
pub(super) fn unit_dir_2d(ax: f32, ay: f32, bx: f32, by: f32) -> Option<(f32, f32)> {
    let dx = bx - ax;
    let dy = by - ay;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-4 || !len.is_finite() {
        return None;
    }
    Some((dx / len, dy / len))
}

#[inline]
pub(super) fn point_to_segment_dist_t_2d(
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

#[inline]
pub(super) fn push_dedup(out: &mut Vec<RoutePoint>, pt: RoutePoint) {
    if let Some(&last) = out.last() {
        if dist_3d(last, pt) < 0.01 {
            return;
        }
    }
    out.push(pt);
}

pub(super) fn push_surface_span(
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

pub(super) fn slice_endpoints_dir(slice: &[[f32; 3]]) -> (Option<(f32, f32)>, Option<(f32, f32)>) {
    if slice.len() < 2 {
        return (None, None);
    }
    let start = slice[0];
    let dep = slice[1..].iter().find_map(|p| {
        (dist_2d_coords(start[0], start[1], p[0], p[1]) > 1e-3)
            .then(|| unit_dir_2d(start[0], start[1], p[0], p[1]))
            .flatten()
    });
    let end = slice[slice.len() - 1];
    let arr = slice[..slice.len() - 1].iter().rev().find_map(|p| {
        (dist_2d_coords(p[0], p[1], end[0], end[1]) > 1e-3)
            .then(|| unit_dir_2d(p[0], p[1], end[0], end[1]))
            .flatten()
    });
    (dep, arr)
}

pub(super) fn edge_length_m(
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

/// Compute cumulative 3D arc-length (meters) along a polyline starting at `0.0`.
pub fn cumulative_distances_3d(geometry: &[[f32; 3]]) -> Vec<f64> {
    if geometry.is_empty() {
        return Vec::new();
    }
    let mut cum_dist = Vec::with_capacity(geometry.len());
    cum_dist.push(0.0f64);
    let mut total_dist = 0.0f64;
    for pair in geometry.windows(2) {
        let step = dist_3d_f64(pair[0], pair[1]);
        if step.is_finite() && step > 0.0 {
            total_dist += step;
        }
        cum_dist.push(total_dist);
    }
    cum_dist
}

/// Sample linearly interpolated elevation (meters) on fixed world-anchored distance stations
/// `S_k = (base_idx + k) * step_m` covering `[distance_done_m, distance_done_m + window_m]`.
///
/// Returns `(origin_m, samples)` where `base_idx = (distance_done_m / step_m).floor()` and
/// `origin_m = base_idx * step_m - distance_done_m` (always in `(-step_m, 0.0]`).
///
/// When `loop_route` is `true`, each station wraps modulo `total_dist` (`S_k.rem_euclid(total_dist)`)
/// so samples stay phase-locked across loop seams. When `loop_route` is `false`, regular stations
/// are emitted while `S_k < min(d + window_m, total_dist)`, followed by one boundary sample
/// (`S_end.min(total_dist)` when `d + window_m < total_dist`, else `total_dist`).
pub fn sample_upcoming_elevation(
    geometry: &[[f32; 3]],
    distance_done_m: f64,
    window_m: f64,
    step_m: f64,
    loop_route: bool,
) -> (f32, Vec<f32>) {
    if geometry.len() < 2
        || !window_m.is_finite()
        || !step_m.is_finite()
        || window_m <= 0.0
        || step_m <= 0.0
    {
        return (0.0, Vec::new());
    }
    let cum_dist = cumulative_distances_3d(geometry);
    sample_upcoming_elevation_with_cum_dist(
        geometry,
        &cum_dist,
        distance_done_m,
        window_m,
        step_m,
        loop_route,
    )
}

/// Same as [`sample_upcoming_elevation`], reusing precomputed cumulative 3D arc-lengths
/// from [`cumulative_distances_3d`] to avoid reallocating on hot paths.
pub fn sample_upcoming_elevation_with_cum_dist(
    geometry: &[[f32; 3]],
    cum_dist: &[f64],
    distance_done_m: f64,
    window_m: f64,
    step_m: f64,
    loop_route: bool,
) -> (f32, Vec<f32>) {
    if geometry.len() < 2
        || cum_dist.len() != geometry.len()
        || !window_m.is_finite()
        || !step_m.is_finite()
        || window_m <= 0.0
        || step_m <= 0.0
    {
        return (0.0, Vec::new());
    }

    let total_dist = cum_dist[cum_dist.len() - 1];
    if !total_dist.is_finite() || total_dist <= 1e-3 {
        return (0.0, Vec::new());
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
        let base_idx = (done / step_m).floor() as i64;
        let mut origin_m = (base_idx as f64 * step_m - done).clamp(-step_m, 0.0) as f32;
        if origin_m == 0.0 {
            origin_m = 0.0;
        }
        let end_idx = (((done + window_m) / step_m) - 1e-9).ceil() as i64;
        let count = (end_idx - base_idx).max(0) as usize;
        let mut out = Vec::with_capacity(count + 1);
        for k in 0..=count {
            let s_k = ((base_idx + k as i64) as f64 * step_m).rem_euclid(total_dist);
            out.push(sample_z_at(s_k));
        }
        return (origin_m, out);
    }

    let start_d = done.max(0.0);
    if start_d >= total_dist - 1e-3 {
        return (0.0, Vec::new());
    }

    let base_idx = (start_d / step_m).floor() as i64;
    let mut origin_m = (base_idx as f64 * step_m - start_d).clamp(-step_m, 0.0) as f32;
    if origin_m == 0.0 {
        origin_m = 0.0;
    }
    let limit_d = (start_d + window_m).min(total_dist);
    let end_idx = ((limit_d / step_m) - 1e-9).ceil() as i64;
    let regular_count = (end_idx - base_idx).max(0) as usize;
    let mut out = Vec::with_capacity(regular_count + 1);
    for k in 0..regular_count {
        let s_k = (base_idx + k as i64) as f64 * step_m;
        if s_k < limit_d - 1e-9 {
            out.push(sample_z_at(s_k));
        }
    }

    let boundary_d = if start_d + window_m < total_dist {
        (end_idx as f64 * step_m).min(total_dist)
    } else {
        total_dist
    };
    out.push(sample_z_at(boundary_d));

    (origin_m, out)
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

pub(super) fn decimate_to_waypoints_with_anchors(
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
    let sharp_turn_rad = SHARP_TURN_ANGLE_DEG
        .max(turn_angle_deg.max(0.0))
        .to_radians();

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

impl RoadGraph {
    /// Build the ordered 3D polyline points `[u, via..., v]` for undirected edge `(u, v)`.
    pub(super) fn edge_polyline_points(&self, u: usize, v: usize) -> Vec<[f32; 3]> {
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

    pub(super) fn edge_departure_dir(&self, from: u32, to: u32) -> Option<(f32, f32)> {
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

    pub(super) fn edge_arrival_dir(&self, from: u32, to: u32) -> Option<(f32, f32)> {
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

    pub(super) fn expand_path(&self, path: &[usize], out: &mut Vec<RoutePoint>) {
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

#[cfg(test)]
mod tests {
    use super::super::types::{
        RouteAnchor, RouteDefinition, ROAD_CLASS_DIRT, ROAD_CLASS_HIGHWAY, ROAD_CLASS_PAVED,
    };
    use super::*;

    #[test]
    fn route_helpers_profile_stats_decimate_rdp_and_serde() {
        let climb = vec![
            RoutePoint { x: 0.0, y: 0.0, z: 10.0 },
            RoutePoint { x: 100.0, y: 0.0, z: 20.0 },
            RoutePoint { x: 200.0, y: 0.0, z: 15.0 },
            RoutePoint { x: 300.0, y: 0.0, z: 30.0 },
        ];
        let (dist, gain) = compute_path_stats(&climb);
        assert!(dist > 300.0 && dist < 305.0, "dist = {dist}");
        assert!((gain - 25.0).abs() < 1e-4, "gain = {gain}");

        let profile = build_profile_samples(&climb, 24);
        assert_eq!(profile.len(), 24);
        assert_eq!(*profile.first().unwrap(), 0);
        assert_eq!(*profile.last().unwrap(), 255);

        let flat = vec![
            RoutePoint { x: 0.0, y: 0.0, z: 5.0 },
            RoutePoint { x: 200.0, y: 0.0, z: 5.0 },
        ];
        assert!(build_profile_samples(&flat, 24).iter().all(|&b| b == 128));

        // Decimation on straight + sharp 90° turn.
        let mut path = Vec::new();
        for i in 0..=10 {
            path.push(RoutePoint {
                x: i as f32 * 50.0,
                y: 0.0,
                z: 0.0,
            });
        }
        // Turn 90° north at x = 500
        for j in 1..=6 {
            path.push(RoutePoint {
                x: 500.0,
                y: j as f32 * 50.0,
                z: 0.0,
            });
        }
        let wps = decimate_to_waypoints(&path, 120.0, 180.0, 22.0);
        assert!(wps.len() >= 4, "wps = {:?}", wps);
        assert!(
            wps.iter().any(|w| (w.x - 500.0).abs() < 1.0 && w.y.abs() < 1.0),
            "sharp corner waypoint must be preserved: {wps:?}"
        );

        // RDP simplification drops collinear interior points, keeps sharp bend & hill crest.
        let raw = vec![
            (0.0, 0.0, 0.0),
            (50.0, 0.0, 0.0),
            (100.0, 0.0, 0.0),
            (150.0, 40.0, 0.0),
            (200.0, 0.0, 0.0),
            (250.0, 0.0, 15.0),
            (300.0, 0.0, 0.0),
        ];
        let simp = simplify_rdp(&raw, 1.0);
        assert_eq!(simp.len(), 6, "simp = {simp:?}");
        assert!((simp[1].x - 100.0).abs() < 1e-4);
        assert!((simp[2].y - 40.0).abs() < 1e-4);
        assert!((simp[3].x - 200.0).abs() < 1e-4);
        assert!((simp[4].z - 15.0).abs() < 1e-4);

        // RouteDefinition JSON serde round-trip.
        let def = RouteDefinition {
            id: "r1".into(),
            name: "Bayfront".into(),
            description: "Fast flat loop".into(),
            loop_route: true,
            reverse: false,
            anchors: vec![RouteAnchor {
                x: 0.0,
                y: 0.0,
                z: Some(2.0),
                name: Some("Start".into()),
            }],
            waypoints: wps,
            geometry: climb,
            total_distance_m: dist,
            elev_gain_m: gain,
            profile_samples: profile,
            surface: SurfaceBreakdown {
                paved_m: 120.0,
                highway_m: 80.0,
                dirt_m: 100.0,
                tunnel_m: 0.0,
                rail_m: 0.0,
            },
            surface_spans: vec![
                SurfaceSpan { start_m: 0.0, end_m: 120.0, class: ROAD_CLASS_PAVED },
                SurfaceSpan { start_m: 120.0, end_m: 200.0, class: ROAD_CLASS_HIGHWAY },
                SurfaceSpan { start_m: 200.0, end_m: 300.0, class: ROAD_CLASS_DIRT },
            ],
            routing: super::super::types::RoutingOptions::default(),
            created_at_unix_s: 1700000000,
            updated_at_unix_s: 1700000001,
        };
        let json = serde_json::to_string(&def).unwrap();
        let back: RouteDefinition = serde_json::from_str(&json).unwrap();
        assert_eq!(back, def);

        // Legacy JSON without `surface` / `surface_spans` deserializes cleanly with defaults.
        let mut legacy_val: serde_json::Value = serde_json::to_value(&def).unwrap();
        legacy_val.as_object_mut().unwrap().remove("surface");
        legacy_val.as_object_mut().unwrap().remove("surface_spans");
        let legacy: RouteDefinition = serde_json::from_value(legacy_val).unwrap();
        assert!(legacy.surface.is_empty());
        assert!(legacy.surface_spans.is_empty());
    }

    #[test]
    fn sample_upcoming_elevation_handles_ramp_climb_loop_truncation_and_edges() {
        // Empty, single-point, zero-length, and non-positive window/step return (0.0, empty Vec).
        assert_eq!(sample_upcoming_elevation(&[], 0.0, 2000.0, 25.0, false), (0.0, Vec::new()));
        assert_eq!(
            sample_upcoming_elevation(&[[0.0, 0.0, 10.0]], 0.0, 2000.0, 25.0, false),
            (0.0, Vec::new())
        );
        assert_eq!(
            sample_upcoming_elevation(
                &[[1.0, 2.0, 3.0], [1.0, 2.0, 3.0]],
                0.0,
                2000.0,
                25.0,
                false
            ),
            (0.0, Vec::new())
        );
        let flat = [[0.0f32, 0.0, 10.0], [200.0, 0.0, 10.0]];
        assert!(sample_upcoming_elevation(&flat, 0.0, 0.0, 25.0, false).1.is_empty());
        assert!(sample_upcoming_elevation(&flat, 0.0, 200.0, 0.0, false).1.is_empty());
        assert!(sample_upcoming_elevation(&flat, 0.0, 200.0, -10.0, false).1.is_empty());

        // Flat ramp (0 -> 200 m horizontal, Z: 0 -> 20 m; 3D dist = sqrt(200^2 + 20^2) ≈ 200.9975 m).
        let ramp = [[0.0f32, 0.0, 0.0], [200.0, 0.0, 20.0]];
        let (ramp_origin, ramp_samples) = sample_upcoming_elevation(&ramp, 0.0, 2000.0, 50.0, false);
        assert_eq!(ramp_origin, 0.0);
        assert_eq!(ramp_samples.len(), 6); // 0, 50, 100, 150, 200, total_dist (200.9975)
        assert!((ramp_samples[0] - 0.0).abs() < 1e-4);
        assert!((ramp_samples[2] - 9.9504).abs() < 1e-2);
        assert!((ramp_samples[4] - 19.9007).abs() < 1e-2);
        assert!((ramp_samples[5] - 20.0).abs() < 1e-4);

        // Multi-segment climb with flat -> steep -> descent, full 2 km window at exact station 500 m -> 41 samples.
        let climb = [
            [0.0f32, 0.0, 0.0],
            [1000.0, 0.0, 0.0],
            [2000.0, 0.0, 100.0],
            [3000.0, 0.0, 50.0],
        ];
        let (full_origin, full_win) = sample_upcoming_elevation(&climb, 500.0, 2000.0, 50.0, false);
        assert_eq!(full_origin, 0.0);
        assert_eq!(full_win.len(), 41);
        assert!((full_win[0] - 0.0).abs() < 1e-3); // at 500 m (flat)
        assert!((full_win[10] - 0.0).abs() < 1e-3); // at 1000 m (crest start)
        assert!((full_win[20] - 49.75).abs() < 0.2); // ~1500 m (halfway up climb)
        assert!((full_win[30] - 99.50).abs() < 0.5); // ~2000 m (near peak)
        assert!(full_win[40] < full_win[31], "should descend past peak: {:?}", &full_win[30..]);

        // Near-finish truncation: 120 m remaining on 500 m ramp -> base_idx=7 (350 m), boundary=total_dist.
        let line = [[0.0f32, 0.0, 0.0], [500.0, 0.0, 50.0]];
        let total = compute_path_stats(&[
            RoutePoint { x: 0.0, y: 0.0, z: 0.0 },
            RoutePoint { x: 500.0, y: 0.0, z: 50.0 },
        ])
        .0 as f64;
        let (near_origin, near_end) = sample_upcoming_elevation(&line, total - 120.0, 2000.0, 50.0, false);
        assert!(near_origin <= 0.0 && near_origin > -50.0);
        assert_eq!(near_end.len(), 5); // 350, 400, 450, 500, total_dist (502.49)
        assert!((near_end[4] - 50.0).abs() < 1e-3);

        // At or past finish returns (0.0, empty Vec) for non-loop routes.
        assert_eq!(sample_upcoming_elevation(&line, total, 2000.0, 50.0, false), (0.0, Vec::new()));
        assert_eq!(sample_upcoming_elevation(&line, total + 10.0, 2000.0, 50.0, false), (0.0, Vec::new()));

        // Loop wraparound: 300 m route rising from Z=0 to Z=30, starting near 250 m wraps seamlessly.
        let loop_geom = [[0.0f32, 0.0, 0.0], [300.0, 0.0, 30.0]];
        let loop_total = compute_path_stats(&[
            RoutePoint { x: 0.0, y: 0.0, z: 0.0 },
            RoutePoint { x: 300.0, y: 0.0, z: 30.0 },
        ])
        .0 as f64;
        let (wrap_origin, wrapped) = sample_upcoming_elevation(&loop_geom, 250.0, 200.0, 50.0, true);
        assert_eq!(wrap_origin, 0.0);
        assert_eq!(wrapped.len(), 5); // 250, 300, 350, 400, 450 (mod loop_total ≈ 301.5)
        assert!(wrapped[0] > 24.0 && wrapped[0] < 26.0, "got {}", wrapped[0]);
        assert!(wrapped[1] > 29.0 && wrapped[1] <= 30.0, "got {}", wrapped[1]);
        assert!(wrapped[2] > 4.0 && wrapped[2] < 6.0, "got {}", wrapped[2]);
        assert!(wrapped[3] > 9.0 && wrapped[3] < 11.0, "got {}", wrapped[3]);
        assert!(wrapped[4] > 14.0 && wrapped[4] < 16.0, "got {}", wrapped[4]);

        // Phase-locked across non-multiple loop seam (loop_total ≈ 301.5 m, step 50 m):
        // advancing from 290 m to 310 m keeps base_idx=5 (250 m) and identical samples.
        let (pre_o, pre_s) = sample_upcoming_elevation(&loop_geom, 290.0, 200.0, 50.0, true);
        let (post_o, post_s) = sample_upcoming_elevation(&loop_geom, 299.0, 200.0, 50.0, true);
        assert!((pre_o - (-40.0)).abs() < 1e-4);
        assert!((post_o - (-49.0)).abs() < 1e-4);
        assert_eq!(pre_s.iter().map(|v| v.to_bits()).collect::<Vec<_>>(), post_s.iter().map(|v| v.to_bits()).collect::<Vec<_>>());
        let _ = loop_total;
    }

    #[test]
    fn world_anchored_25m_stations_stay_bit_identical_and_shift_cleanly() {
        let geom = [
            [0.0f32, 0.0, 10.0],
            [1000.0, 0.0, 50.0],
            [2000.0, 0.0, 15.0],
            [3500.0, 0.0, 80.0],
        ];
        // Non-loop: advancing from 10.0 to 24.0 stays inside station [0, 25).
        let (o10, s10) = sample_upcoming_elevation(&geom, 10.0, 2000.0, 25.0, false);
        let (o24, s24) = sample_upcoming_elevation(&geom, 24.0, 2000.0, 25.0, false);
        assert!((o10 - (-10.0)).abs() < 1e-5, "o10={o10}");
        assert!((o24 - (-24.0)).abs() < 1e-5, "o24={o24}");
        assert!(((o24 - o10) - (-14.0)).abs() < 1e-5);
        assert_eq!(s10.len(), 82); // 0, 25, ..., 2000, 2025
        assert_eq!(
            s10.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            s24.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            "samples must be bit-for-bit identical inside [0, 25)"
        );

        // Crossing 25.0 shifts samples left by 1 element cleanly.
        let (o25, s25) = sample_upcoming_elevation(&geom, 25.0, 2000.0, 25.0, false);
        assert_eq!(o25, 0.0);
        assert_eq!(s25.len(), 81); // 25, ..., 2025
        assert_eq!(
            s25.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            s10[1..].iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            "crossing 25 m must shift samples left by 1 element"
        );

        let (o26, s26) = sample_upcoming_elevation(&geom, 26.0, 2000.0, 25.0, false);
        assert!((o26 - (-1.0)).abs() < 1e-5);
        assert_eq!(s26.len(), 82); // 25, ..., 2050
        assert_eq!(
            s26[..81].iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            s10[1..].iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
        );

        // Loop route: same exact bit-identity inside [0, 25) and shift across 25.0.
        let (lo10, ls10) = sample_upcoming_elevation(&geom, 10.0, 2000.0, 25.0, true);
        let (lo24, ls24) = sample_upcoming_elevation(&geom, 24.0, 2000.0, 25.0, true);
        let (lo25, ls25) = sample_upcoming_elevation(&geom, 25.0, 2000.0, 25.0, true);
        assert!(((lo24 - lo10) - (-14.0)).abs() < 1e-5);
        assert_eq!(lo25, 0.0);
        assert_eq!(
            ls10.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            ls24.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
        );
        assert_eq!(
            ls25.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            ls10[1..].iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
        );

        // Non-loop boundary clamp when total_dist falls between start_d + window_m and S_end.
        let short = [[0.0f32, 0.0, 0.0], [2015.0, 0.0, 100.0]];
        let (_, ss) = sample_upcoming_elevation(&short, 10.0, 2000.0, 25.0, false);
        assert!((*ss.last().unwrap() - 100.0).abs() < 1e-3);
    }

    #[test]
    fn decimate_sharp_turns_local_tangent() {
        // Zig-zag of sharp 90° turns spaced 18 m apart (must all be preserved!).
        let zigzag = vec![
            RoutePoint { x: 0.0, y: 0.0, z: 0.0 },
            RoutePoint { x: 18.0, y: 0.0, z: 0.0 },
            RoutePoint { x: 18.0, y: 18.0, z: 0.0 },
            RoutePoint { x: 36.0, y: 18.0, z: 0.0 },
            RoutePoint { x: 36.0, y: 36.0, z: 0.0 },
        ];
        let wps = decimate_to_waypoints(&zigzag, 120.0, 180.0, 22.0);
        assert_eq!(wps.len(), 5, "all 18 m 90° turns must be kept: {wps:?}");
        for (wp, pt) in wps.iter().zip(zigzag.iter()) {
            assert!((wp.x - pt.x).abs() < 1e-3 && (wp.y - pt.y).abs() < 1e-3);
        }
    }
}
