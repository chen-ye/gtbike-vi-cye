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
// Strongly penalize wrong-way edges to align with GTA VI `native_ai` legal-direction routing
// while still allowing short connectors when an anchor lands on a one-way ramp.
const REVERSE_ONEWAY_PENALTY: f32 = 4.5;
const NO_GPS_PENALTY: f32 = 3.0;
// Penalize retracing edges already traversed by earlier legs while keeping multipliers >= 1.0
// so the 2D Euclidean A* heuristic remains admissible.
const BACKTRACK_EDGE_PENALTY: f32 = 3.5;
// Penalize immediate >120° U-turns leaving a leg's start node when an alternative exists.
const UTURN_DOT_THRESHOLD: f32 = -0.5;
const UTURN_PENALTY_M: f32 = 250.0;
const DEFAULT_WAYPOINT_RADIUS_M: f32 = 20.0;
const DEFAULT_TURN_RADIUS_M: f32 = 16.0;
const DEFAULT_MIN_WP_SPACING_M: f32 = 120.0;
const DEFAULT_MAX_WP_SPACING_M: f32 = 180.0;
const DEFAULT_TURN_ANGLE_DEG: f32 = 22.0;
pub const DEFAULT_PROFILE_SAMPLES: usize = 24;

pub const ROAD_CLASS_PAVED: u8 = 0;
pub const ROAD_CLASS_HIGHWAY: u8 = 1;
pub const ROAD_CLASS_DIRT: u8 = 2;
pub const ROAD_CLASS_TUNNEL: u8 = 3;
pub const ROAD_CLASS_WATER: u8 = 4;
pub const ROAD_CLASS_RAIL: u8 = 5;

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

/// Decimate a dense road-snapped polyline into navigable waypoints spaced between
/// `min_spacing_m` and `max_spacing_m`, or earlier on turns exceeding `turn_angle_deg`.
pub fn decimate_to_waypoints(
    geometry: &[RoutePoint],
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
    let sharp_min_sp = (min_sp * 0.3).max(20.0).min(min_sp);
    let turn_rad = turn_angle_deg.max(0.0).to_radians();

    let mut out = Vec::new();
    let start = geometry[0];
    out.push(RouteWaypoint {
        x: start.x,
        y: start.y,
        z: start.z,
        radius_m: DEFAULT_WAYPOINT_RADIUS_M,
    });

    let mut last_emitted = start;
    let mut dist_since_last = 0.0f32;

    for i in 1..(geometry.len() - 1) {
        let prev = geometry[i - 1];
        let cur = geometry[i];
        dist_since_last += dist_3d(prev, cur);

        let emit_for_max = dist_since_last >= max_sp;
        let emit_for_turn = if !emit_for_max && dist_since_last >= sharp_min_sp {
            // Look ahead slightly (~20 m) so smooth curved corners still register their true bend.
            let mut look = i + 1;
            let mut ahead = dist_2d_coords(cur.x, cur.y, geometry[look].x, geometry[look].y);
            while look + 1 < geometry.len() && ahead < 20.0 {
                look += 1;
                ahead +=
                    dist_2d_coords(geometry[look - 1].x, geometry[look - 1].y, geometry[look].x, geometry[look].y);
            }
            let next = geometry[look];
            heading_change_rad(last_emitted, cur, next) >= turn_rad
        } else {
            false
        };

        if emit_for_max || emit_for_turn {
            out.push(RouteWaypoint {
                x: cur.x,
                y: cur.y,
                z: cur.z,
                radius_m: if emit_for_turn {
                    DEFAULT_TURN_RADIUS_M
                } else {
                    DEFAULT_WAYPOINT_RADIUS_M
                },
            });
            last_emitted = cur;
            dist_since_last = 0.0;
        }
    }

    let end = *geometry.last().unwrap();
    if dist_3d(last_emitted, end) > 1.0 || out.len() == 1 {
        out.push(RouteWaypoint {
            x: end.x,
            y: end.y,
            z: end.z,
            radius_m: DEFAULT_WAYPOINT_RADIUS_M,
        });
    }

    out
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
}

/// Leonida road graph with spatial hash grid, reverse wrong-way edges for bicycles,
/// optional curved shape expansion, optional road surface/class metadata, and A* routing.
#[derive(Debug, Clone)]
pub struct RoadGraph {
    nodes: Vec<GraphNode>,
    edge_offsets: Vec<u32>,
    edges: Vec<GraphEdge>,
    shapes: HashMap<u64, Vec<[f32; 3]>>,
    grid: HashMap<(i32, i32), Vec<u32>>,
    node_class: Vec<u8>,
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

        let node_class = meta_path
            .map(|mp| load_optional_meta(mp, region.nodes.len()))
            .unwrap_or_default();

        Ok(Self::from_raw_nodes(region.nodes.clone(), raw_shapes)?.with_node_classes(node_class))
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
        let node_class = meta_json
            .map(|mj| parse_optional_meta_str(mj, region.nodes.len()))
            .unwrap_or_default();
        Ok(Self::from_raw_nodes(region.nodes.clone(), raw_shapes)?.with_node_classes(node_class))
    }

    /// Attach per-node road class metadata. Ignored if length does not match `node_count()`.
    pub fn with_node_classes(mut self, node_class: Vec<u8>) -> Self {
        if node_class.len() == self.nodes.len() {
            self.node_class = node_class;
        } else {
            self.node_class.clear();
        }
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
        // does not exist in the raw graph.
        for (u_idx, &(_, _, _, ref enc_edges)) in raw_nodes.iter().enumerate() {
            let u = u_idx as u32;
            for &enc in enc_edges {
                let v = enc >> 1;
                if (v as usize) >= node_count || v == u {
                    continue;
                }
                let rev_key = edge_key(v, u);
                if directed_set.insert(rev_key) {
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

        Ok(Self {
            nodes,
            edge_offsets,
            edges,
            shapes,
            grid,
            node_class: Vec::new(),
        })
    }

    pub fn has_meta(&self) -> bool {
        !self.node_class.is_empty()
    }

    /// Classify an undirected edge `(u, v)` using per-node road class metadata.
    pub fn edge_class(&self, u: u32, v: u32) -> u8 {
        if self.node_class.is_empty() {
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
        if ca == ROAD_CLASS_RAIL || cb == ROAD_CLASS_RAIL {
            ROAD_CLASS_RAIL
        } else if ca == ROAD_CLASS_TUNNEL && cb == ROAD_CLASS_TUNNEL {
            ROAD_CLASS_TUNNEL
        } else if ca == ROAD_CLASS_DIRT || cb == ROAD_CLASS_DIRT {
            ROAD_CLASS_DIRT
        } else if ca == ROAD_CLASS_HIGHWAY && cb == ROAD_CLASS_HIGHWAY {
            ROAD_CLASS_HIGHWAY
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

    /// Find the nearest road node within the default snap radius (500 m).
    pub fn nearest_node(&self, x: f32, y: f32) -> Option<usize> {
        self.nearest_node_within(x, y, SNAP_MAX_DIST_M)
    }

    /// Find the nearest road node within `max_dist_m` meters using the 2D spatial hash grid.
    pub fn nearest_node_within(&self, x: f32, y: f32, max_dist_m: f32) -> Option<usize> {
        if self.nodes.is_empty() || max_dist_m <= 0.0 || !x.is_finite() || !y.is_finite() {
            return None;
        }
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

    /// Snap anchors onto the road graph, run A* between consecutive pairs (and back to start
    /// when `loop_route && anchors.len() >= 2`), expand curved edge shapes, and compute
    /// waypoints + elevation profile sparkline.
    pub fn snap_route(
        &self,
        anchors: &[RouteAnchor],
        loop_route: bool,
    ) -> Result<SnappedRoute, String> {
        if anchors.is_empty() {
            return Err("at least one anchor is required".to_string());
        }

        let mut snapped_indices = Vec::with_capacity(anchors.len());
        let mut snapped_anchors = Vec::with_capacity(anchors.len());
        for a in anchors {
            let idx = self.nearest_node(a.x, a.y);
            if let Some(i) = idx {
                let n = self.nodes[i];
                snapped_anchors.push(RouteAnchor {
                    x: n.x,
                    y: n.y,
                    z: Some(n.z),
                    name: a.name.clone(),
                });
            } else {
                snapped_anchors.push(a.clone());
            }
            snapped_indices.push(idx);
        }

        let mut geometry: Vec<RoutePoint> = Vec::new();
        let mut surface = SurfaceBreakdown::default();
        let mut surface_spans: Vec<SurfaceSpan> = Vec::new();
        let mut surface_cursor_m = 0.0f64;
        if anchors.len() == 1 {
            let a = &snapped_anchors[0];
            geometry.push(RoutePoint {
                x: a.x,
                y: a.y,
                z: a.z.unwrap_or(0.0),
            });
        } else {
            let mut legs: Vec<(usize, usize)> = Vec::with_capacity(anchors.len());
            for i in 0..(anchors.len() - 1) {
                legs.push((i, i + 1));
            }
            if loop_route {
                legs.push((anchors.len() - 1, 0));
            }

            let mut visited_undirected: HashSet<u64> = HashSet::new();
            let mut prev_arrival_dir: Option<(f32, f32)> = None;

            for (i, j) in legs {
                let mut routed = false;
                if let (Some(u), Some(v)) = (snapped_indices[i], snapped_indices[j]) {
                    if u == v {
                        let n = self.nodes[u];
                        push_dedup(&mut geometry, RoutePoint { x: n.x, y: n.y, z: n.z });
                        routed = true;
                    } else {
                        let visited_opt =
                            (!visited_undirected.is_empty()).then_some(&visited_undirected);
                        if let Some(path) =
                            self.astar_with_penalties(u, v, visited_opt, prev_arrival_dir)
                        {
                            if path.len() >= 2 {
                                for pair in path.windows(2) {
                                    let eu = pair[0] as u32;
                                    let ev = pair[1] as u32;
                                    visited_undirected.insert(undirected_edge_key(eu, ev));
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
                                let prev = path[path.len() - 2] as u32;
                                let last = path[path.len() - 1] as u32;
                                prev_arrival_dir = self.edge_arrival_dir(prev, last);
                            }
                            self.expand_path(&path, &mut geometry);
                            routed = true;
                        }
                    }
                }
                if !routed {
                    prev_arrival_dir = None;
                    let a = &snapped_anchors[i];
                    let b = &snapped_anchors[j];
                    let pa = RoutePoint {
                        x: a.x,
                        y: a.y,
                        z: a.z.unwrap_or(0.0),
                    };
                    let pb = RoutePoint {
                        x: b.x,
                        y: b.y,
                        z: b.z.unwrap_or(0.0),
                    };
                    push_dedup(&mut geometry, pa);
                    push_dedup(&mut geometry, pb);
                    push_surface_span(
                        &mut surface,
                        &mut surface_spans,
                        &mut surface_cursor_m,
                        ROAD_CLASS_PAVED,
                        dist_3d(pa, pb) as f64,
                    );
                }
            }
        }

        let waypoints = decimate_to_waypoints(
            &geometry,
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
        })
    }

    /// Run binary-heap A* from `start` to `goal` using Euclidean 2D distance heuristic.
    pub fn astar(&self, start: usize, goal: usize) -> Option<Vec<usize>> {
        self.astar_with_penalties(start, goal, None, None)
    }

    /// Run binary-heap A* from `start` to `goal` using Euclidean 2D distance heuristic,
    /// optionally penalizing already-traversed undirected edges and immediate U-turns
    /// leaving `start`.
    ///
    /// Both penalties are strictly non-negative / `>= 1.0`, so the 2D Euclidean heuristic
    /// remains admissible.
    pub fn astar_with_penalties(
        &self,
        start: usize,
        goal: usize,
        visited_undirected: Option<&HashSet<u64>>,
        prev_arrival_dir: Option<(f32, f32)>,
    ) -> Option<Vec<usize>> {
        let n = self.nodes.len();
        if start >= n || goal >= n {
            return None;
        }
        if start == goal {
            return Some(vec![start]);
        }

        let goal_node = self.nodes[goal];
        let mut g_score = vec![f32::INFINITY; n];
        let mut came_from = vec![u32::MAX; n];
        let mut heap = BinaryHeap::new();

        g_score[start] = 0.0;
        let h0 = dist_2d_coords(
            self.nodes[start].x,
            self.nodes[start].y,
            goal_node.x,
            goal_node.y,
        );
        heap.push(AStarState {
            node: start as u32,
            g: 0.0,
            f: h0,
        });

        while let Some(cur) = heap.pop() {
            let u = cur.node as usize;
            if u == goal {
                let mut path = Vec::new();
                let mut step = goal as u32;
                path.push(goal);
                while step != start as u32 {
                    let prev = came_from[step as usize];
                    if prev == u32::MAX {
                        return None;
                    }
                    path.push(prev as usize);
                    step = prev;
                }
                path.reverse();
                return Some(path);
            }

            if cur.g > g_score[u] {
                continue;
            }

            let e_start = self.edge_offsets[u] as usize;
            let e_end = self.edge_offsets[u + 1] as usize;
            for &edge in &self.edges[e_start..e_end] {
                let v = edge.to as usize;
                let mut step_cost = edge.cost;
                if self.edge_class(u as u32, edge.to) == ROAD_CLASS_RAIL {
                    step_cost *= RAIL_EDGE_PENALTY;
                }
                if let Some(visited) = visited_undirected {
                    if visited.contains(&undirected_edge_key(u as u32, edge.to)) {
                        step_cost *= BACKTRACK_EDGE_PENALTY;
                    }
                }
                if u == start {
                    if let Some((dx, dy)) = prev_arrival_dir {
                        if let Some((ox, oy)) = self.edge_departure_dir(u as u32, edge.to) {
                            if dx * ox + dy * oy < UTURN_DOT_THRESHOLD {
                                step_cost += UTURN_PENALTY_M;
                            }
                        }
                    }
                }
                let tentative_g = cur.g + step_cost;
                if tentative_g < g_score[v] {
                    g_score[v] = tentative_g;
                    came_from[v] = u as u32;
                    let vn = self.nodes[v];
                    let h = dist_2d_coords(vn.x, vn.y, goal_node.x, goal_node.y);
                    heap.push(AStarState {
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

fn load_optional_meta(meta_path: &Path, expected_nodes: usize) -> Vec<u8> {
    let Ok(file) = File::open(meta_path) else {
        return Vec::new();
    };
    let Ok(raw) = serde_json::from_reader::<_, RawRoadMeta>(BufReader::new(file)) else {
        return Vec::new();
    };
    validate_raw_meta(raw, expected_nodes)
}

fn parse_optional_meta_str(meta_json: &str, expected_nodes: usize) -> Vec<u8> {
    let Ok(raw) = serde_json::from_str::<RawRoadMeta>(meta_json) else {
        return Vec::new();
    };
    validate_raw_meta(raw, expected_nodes)
}

fn validate_raw_meta(raw: RawRoadMeta, expected_nodes: usize) -> Vec<u8> {
    if raw.node_class.len() != expected_nodes {
        return Vec::new();
    }
    if raw.node_count != 0 && raw.node_count != expected_nodes {
        return Vec::new();
    }
    raw.node_class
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
