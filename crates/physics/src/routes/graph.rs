//! `RoadGraph` CSR storage, file/JSON loading, optional `road-meta.json` validation,
//! connected-component analysis, and 200 m edge spatial hash grid construction.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use serde::Deserialize;

use super::geometry::edge_length_m;
use super::types::{
    edge_key, grid_cell, undirected_edge_key, BikeKind, DownhillRoute, GraphEdge, GraphNode,
    NodeFlags, OnewayDir, RoadClass, UndirectedEdge, NO_GPS_PENALTY, ROAD_CLASS_DIRT,
    ROAD_CLASS_HIGHWAY, ROAD_CLASS_PAVED, ROAD_CLASS_RAIL, ROAD_CLASS_TUNNEL, ROAD_CLASS_WATER,
};

pub const ROAD_META_VERSION: u32 = 2;

type RawRoadNode = (f32, f32, f32, Vec<u32>);

const POLARITY_CELL_M: f32 = 60.0;
const POLARITY_MIN_EDGE_LEN_M: f32 = 15.0;
const POLARITY_MAX_DOT: f32 = -0.95;
const POLARITY_MIN_LAT_M: f32 = 5.0;
const POLARITY_MAX_LAT_M: f32 = 45.0;
const POLARITY_MAX_ALONG_M: f32 = 30.0;
const POLARITY_MAX_DZ_M: f32 = 5.0;
const POLARITY_MIN_PAIRS: usize = 100;

#[derive(Deserialize)]
struct RawRoadGraph {
    regions: HashMap<String, RawRegion>,
}

#[derive(Deserialize)]
struct RawRegion {
    nodes: Vec<RawRoadNode>,
}

#[derive(Deserialize)]
struct RawRoadShapes {
    shapes: Vec<(u32, u32, Vec<[f32; 3]>)>,
}

#[derive(Deserialize)]
struct RawRoadMeta {
    version: u32,
    #[serde(default)]
    source_kind: String,
    #[serde(default)]
    node_count: usize,
    node_class: Vec<u8>,
    #[serde(default)]
    node_flags: Vec<u32>,
    #[serde(default)]
    node_speed_mph: Vec<u8>,
    #[serde(default)]
    node_lanes: Vec<u8>,
    #[serde(default)]
    node_width_dm: Vec<u16>,
    #[serde(default)]
    edge_flags: Vec<[u32; 3]>,
    #[serde(default)]
    stunt_jumps: Vec<[f32; 3]>,
    #[serde(default)]
    downhill_routes: Vec<DownhillRoute>,
}

#[derive(Debug, Default)]
struct LoadedRoadMeta {
    source_kind: String,
    node_class: Vec<u8>,
    node_flags: Vec<u32>,
    node_speed_mph: Vec<u8>,
    node_lanes: Vec<u8>,
    node_width_dm: Vec<u16>,
    edge_flags: HashMap<u64, u8>,
    stunt_jumps: Vec<[f32; 3]>,
    downhill_routes: Vec<DownhillRoute>,
}

/// Leonida road graph with connected-component filtering, 200 m edge/polyline spatial hash grid,
/// reverse wrong-way edges for bicycles, optional curved shape expansion, optional road
/// surface/class & flag metadata (v2), and multi-candidate Viterbi + A* routing.
#[derive(Debug, Clone)]
pub struct RoadGraph {
    pub(super) nodes: Vec<GraphNode>,
    pub(super) edge_offsets: Vec<u32>,
    pub(super) edges: Vec<GraphEdge>,
    pub(super) shapes: HashMap<u64, Vec<[f32; 3]>>,
    pub(super) grid: HashMap<(i32, i32), Vec<u32>>,
    pub(super) source_kind: String,
    pub(super) node_class: Vec<u8>,
    pub(super) node_flags: Vec<u32>,
    pub(super) node_speed_mph: Vec<u8>,
    pub(super) node_lanes: Vec<u8>,
    pub(super) node_width_dm: Vec<u16>,
    pub(super) edge_flags: HashMap<u64, u8>,
    pub(super) stunt_jumps: Vec<[f32; 3]>,
    pub(super) downhill_routes: Vec<DownhillRoute>,
    pub(super) node_component: Vec<u32>,
    pub(super) main_component: u32,
    pub(super) valid_edges: Vec<UndirectedEdge>,
    pub(super) edge_grid: HashMap<(i32, i32), Vec<u32>>,
    /// Directed pairs `(u, v)` present in raw input; used to detect one-way edges.
    pub(super) raw_oneway_edges: HashMap<u64, OnewayDir>,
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

        let mut raw_nodes = extract_main_region_nodes(raw_graph)?;

        let raw_shapes = if let Some(sp) = shapes_path {
            let shapes_file = File::open(sp)
                .map_err(|e| format!("failed to open road shapes {}: {e}", sp.display()))?;
            let parsed: RawRoadShapes = serde_json::from_reader(BufReader::new(shapes_file))
                .map_err(|e| format!("failed to parse road shapes {}: {e}", sp.display()))?;
            parsed.shapes
        } else {
            Vec::new()
        };

        let meta = meta_path
            .map(|mp| load_optional_meta(mp, raw_nodes.len()))
            .unwrap_or_default();

        normalize_raw_oneway_polarity(&mut raw_nodes, &meta.node_class, &meta.node_flags);
        Self::from_raw_nodes_with_loaded_meta(raw_nodes, raw_shapes, meta)
    }

    /// Construct a `RoadGraph` from raw JSON strings (handy for unit tests).
    /// Invalid, non-v2, or length-mismatched `meta_json` degrades gracefully to empty metadata.
    pub fn load_from_json_with_meta(
        graph_json: &str,
        shapes_json: Option<&str>,
        meta_json: Option<&str>,
    ) -> Result<Self, String> {
        let raw_graph: RawRoadGraph = serde_json::from_str(graph_json)
            .map_err(|e| format!("failed to parse road graph json: {e}"))?;
        let mut raw_nodes = extract_main_region_nodes(raw_graph)?;
        let raw_shapes = match shapes_json {
            Some(sj) => serde_json::from_str::<RawRoadShapes>(sj)
                .map_err(|e| format!("failed to parse road shapes json: {e}"))?
                .shapes,
            None => Vec::new(),
        };
        let meta = meta_json
            .map(|mj| parse_optional_meta_str(mj, raw_nodes.len()))
            .unwrap_or_default();
        normalize_raw_oneway_polarity(&mut raw_nodes, &meta.node_class, &meta.node_flags);
        Self::from_raw_nodes_with_loaded_meta(raw_nodes, raw_shapes, meta)
    }

    /// Attach per-node road class metadata (clears `node_flags`). Ignored if length does not
    /// match `node_count()`. Rebuilds the valid edge spatial index.
    pub fn with_node_classes(self, node_class: Vec<u8>) -> Self {
        self.with_node_meta(node_class, Vec::new())
    }

    /// Attach per-node road class and packed flag metadata. Mismatched lengths degrade to empty.
    /// Rebuilds the valid edge spatial index so rail/service flags take effect immediately.
    pub fn with_node_meta(mut self, node_class: Vec<u8>, node_flags: Vec<u32>) -> Self {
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
        Self::from_raw_nodes_with_loaded_meta(raw_nodes, raw_shapes, LoadedRoadMeta::default())
    }

    fn from_raw_nodes_with_loaded_meta(
        raw_nodes: Vec<(f32, f32, f32, Vec<u32>)>,
        raw_shapes: Vec<(u32, u32, Vec<[f32; 3]>)>,
        meta: LoadedRoadMeta,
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
                adj[u_idx].push(GraphEdge {
                    to: v,
                    cost,
                    is_reverse_oneway: false,
                });
            }
        }

        // Second pass: add reverse wrong-way edges for bicycles where the opposite direction
        // does not exist in the raw graph, recording one-way orientation per undirected pair.
        // Wrong-way penalty is applied dynamically via `RoutingOptions::oneway_penalty` in A*.
        let mut raw_oneway_edges: HashMap<u64, OnewayDir> = HashMap::new();
        for (u_idx, &(_, _, _, ref enc_edges)) in raw_nodes.iter().enumerate() {
            let u = u_idx as u32;
            for &enc in enc_edges {
                let v = enc >> 1;
                if (v as usize) >= node_count || v == u {
                    continue;
                }
                let rev_key = edge_key(v, u);
                if directed_set.insert(rev_key) {
                    let (lo, hi, dir) = if u < v {
                        (u, v, OnewayDir::Forward)
                    } else {
                        (v, u, OnewayDir::Reverse)
                    };
                    raw_oneway_edges.insert(undirected_edge_key(lo, hi), dir);
                    let no_gps = (enc & 1) != 0;
                    let len = edge_length_m(&nodes, &shapes, v, u);
                    let cost = if no_gps { len * NO_GPS_PENALTY } else { len };
                    adj[v as usize].push(GraphEdge {
                        to: u,
                        cost,
                        is_reverse_oneway: true,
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

        let valid_class = if meta.node_class.len() == node_count {
            meta.node_class
        } else {
            Vec::new()
        };
        let valid_flags = if meta.node_flags.len() == node_count {
            meta.node_flags
        } else {
            Vec::new()
        };
        let valid_speed = if meta.node_speed_mph.len() == node_count {
            meta.node_speed_mph
        } else {
            Vec::new()
        };
        let valid_lanes = if meta.node_lanes.len() == node_count {
            meta.node_lanes
        } else {
            Vec::new()
        };
        let valid_width = if meta.node_width_dm.len() == node_count {
            meta.node_width_dm
        } else {
            Vec::new()
        };

        let mut graph = Self {
            nodes,
            edge_offsets,
            edges,
            shapes,
            grid,
            source_kind: meta.source_kind,
            node_class: valid_class,
            node_flags: valid_flags,
            node_speed_mph: valid_speed,
            node_lanes: valid_lanes,
            node_width_dm: valid_width,
            edge_flags: meta.edge_flags,
            stunt_jumps: meta.stunt_jumps,
            downhill_routes: meta.downhill_routes,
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
                    .unwrap_or(OnewayDir::TwoWay);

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

    pub fn has_bike_meta(&self) -> bool {
        !self.node_flags.is_empty()
    }

    pub fn source_kind(&self) -> Option<&str> {
        (!self.source_kind.is_empty()).then_some(self.source_kind.as_str())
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

    pub fn node_flags(&self, n: usize) -> u32 {
        self.node_flags.get(n).copied().unwrap_or(0)
    }

    pub fn node_flags_typed(&self, n: usize) -> NodeFlags {
        NodeFlags(self.node_flags(n))
    }

    pub fn node_speed_mph(&self, n: usize) -> Option<u8> {
        self.node_speed_mph.get(n).copied()
    }

    pub fn node_lanes(&self, n: usize) -> Option<u8> {
        self.node_lanes.get(n).copied()
    }

    pub fn node_width_dm(&self, n: usize) -> Option<u16> {
        self.node_width_dm.get(n).copied()
    }

    pub fn edge_flags(&self, u: u32, v: u32) -> u8 {
        self.edge_flags
            .get(&undirected_edge_key(u, v))
            .copied()
            .unwrap_or(0)
    }

    pub fn stunt_jumps(&self) -> &[[f32; 3]] {
        &self.stunt_jumps
    }

    pub fn downhill_routes(&self) -> &[DownhillRoute] {
        &self.downhill_routes
    }

    /// Return the pure game-coded cycling infrastructure kind for undirected edge `(u, v)`.
    /// Requires both endpoints to carry a cycling designation so cross-streets do not bleed.
    pub fn edge_bike_kind(&self, u: u32, v: u32) -> Option<BikeKind> {
        let a = self.node_flags_typed(u as usize).bike_kind()?;
        let b = self.node_flags_typed(v as usize).bike_kind()?;
        if a == b {
            return Some(a);
        }
        Some(match (a, b) {
            (BikeKind::UnpavedTrail, _) | (_, BikeKind::UnpavedTrail) => BikeKind::UnpavedTrail,
            (BikeKind::PavedPath, _) | (_, BikeKind::PavedPath) => BikeKind::PavedPath,
            _ => BikeKind::BikeLane,
        })
    }

    /// True if either endpoint of undirected edge `(u, v)` is marked as a derelict bridge span.
    pub fn is_derelict_span(&self, u: u32, v: u32) -> bool {
        self.node_flags_typed(u as usize).is_derelict_span()
            || self.node_flags_typed(v as usize).is_derelict_span()
    }

    /// True if either endpoint of undirected edge `(u, v)` is marked as a drawbridge deck/span.
    pub fn is_drawbridge(&self, u: u32, v: u32) -> bool {
        self.node_flags_typed(u as usize).is_drawbridge()
            || self.node_flags_typed(v as usize).is_drawbridge()
    }

    /// True if node `n` is classified as rail (`node_class == 5`) or carries `FLAG_RAIL`
    /// (catches underground Metrorail nodes misclassified as road tunnel in older metadata).
    pub fn is_rail_node(&self, n: usize) -> bool {
        let cls = self.node_class.get(n).copied().unwrap_or(ROAD_CLASS_PAVED);
        cls == ROAD_CLASS_RAIL || self.node_flags_typed(n).is_rail()
    }

    #[inline]
    pub(super) fn is_penalized_service_alley(&self, u: u32, v: u32) -> bool {
        if self.node_flags.is_empty() {
            return false;
        }
        if self.edge_class(u, v) == ROAD_CLASS_DIRT {
            return false;
        }
        self.node_flags_typed(u as usize).is_service_or_alley()
            || self.node_flags_typed(v as usize).is_service_or_alley()
    }

    /// Classify an undirected edge `(u, v)` using per-node road class and flag metadata.
    pub fn edge_class(&self, u: u32, v: u32) -> u8 {
        self.edge_class_typed(u, v).as_u8()
    }

    /// Classify an undirected edge `(u, v)` as a typed [`RoadClass`].
    pub fn edge_class_typed(&self, u: u32, v: u32) -> RoadClass {
        if self.node_class.is_empty() && self.node_flags.is_empty() {
            return RoadClass::Paved;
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
            RoadClass::Rail
        } else if ca == ROAD_CLASS_TUNNEL && cb == ROAD_CLASS_TUNNEL {
            RoadClass::Tunnel
        } else if ca == ROAD_CLASS_DIRT || cb == ROAD_CLASS_DIRT {
            RoadClass::Dirt
        } else if ca == ROAD_CLASS_HIGHWAY && cb == ROAD_CLASS_HIGHWAY {
            RoadClass::Highway
        } else if ca == ROAD_CLASS_WATER || cb == ROAD_CLASS_WATER {
            RoadClass::Water
        } else {
            RoadClass::Paved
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

    /// Return all strictly one-way directed edges `(from, to)` in their legal forward direction.
    pub fn oneway_edges(&self) -> Vec<(u32, u32)> {
        let mut out = Vec::with_capacity(self.raw_oneway_edges.len());
        for (&key, &dir) in &self.raw_oneway_edges {
            let lo = (key >> 32) as u32;
            let hi = key as u32;
            match dir {
                OnewayDir::Forward => out.push((lo, hi)),
                OnewayDir::Reverse => out.push((hi, lo)),
                OnewayDir::TwoWay => {}
            }
        }
        out
    }
}

fn extract_main_region_nodes(mut raw_graph: RawRoadGraph) -> Result<Vec<RawRoadNode>, String> {
    if let Some(main) = raw_graph.regions.remove("main") {
        return Ok(main.nodes);
    }
    let first_key = raw_graph
        .regions
        .keys()
        .min()
        .cloned()
        .ok_or_else(|| "road graph contains no regions".to_string())?;
    Ok(raw_graph
        .regions
        .remove(&first_key)
        .expect("selected region key exists")
        .nodes)
}

#[inline]
fn is_rail_raw(node_idx: usize, node_class: &[u8], node_flags: &[u32]) -> bool {
    node_class.get(node_idx).copied() == Some(ROAD_CLASS_RAIL)
        || node_flags
            .get(node_idx)
            .copied()
            .is_some_and(|f| NodeFlags(f).is_rail())
}

/// Detect and transpose globally inverted (LHD) one-way road graphs back to US RHD polarity.
///
/// Upstream `GTAVIMap` emitted strictly one-way links from GTA VI's `LanesFromOtherNode`
/// (`B -> A`) instead of `LanesToOtherNode` (`A -> B`), placing opposing divided-highway
/// carriageways on the right (`cross < 0`) instead of the left (`cross > 0`).
///
/// Counts antiparallel, nearby strictly one-way edge pairs (skipping rail nodes when metadata
/// is available). Transposes all directed links in-place only when at least 100 pairs are
/// observed and inverted pairs exceed RHD pairs by more than 3x, leaving synthetic fixtures
/// untouched and remaining idempotent if upstream fixes its exporter.
fn normalize_raw_oneway_polarity(
    raw_nodes: &mut [RawRoadNode],
    node_class: &[u8],
    node_flags: &[u32],
) -> bool {
    let node_count = raw_nodes.len();
    if node_count == 0 || node_count > u32::MAX as usize {
        return false;
    }

    let mut directed_set: HashSet<u64> = HashSet::new();
    for (u_idx, &(_, _, _, ref enc_edges)) in raw_nodes.iter().enumerate() {
        let u = u_idx as u32;
        for &enc in enc_edges {
            let v = enc >> 1;
            if (v as usize) < node_count && v != u {
                directed_set.insert(edge_key(u, v));
            }
        }
    }

    struct OnewaySeg {
        mx: f32,
        my: f32,
        mz: f32,
        dx: f32,
        dy: f32,
    }

    let mut segs: Vec<OnewaySeg> = Vec::new();
    let mut seg_seen: HashSet<u64> = HashSet::new();
    let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();

    for (u_idx, &(ax, ay, az, ref enc_edges)) in raw_nodes.iter().enumerate() {
        if is_rail_raw(u_idx, node_class, node_flags) || !ax.is_finite() || !ay.is_finite() || !az.is_finite() {
            continue;
        }
        let u = u_idx as u32;
        for &enc in enc_edges {
            let v = enc >> 1;
            let v_idx = v as usize;
            if v_idx >= node_count || v == u || is_rail_raw(v_idx, node_class, node_flags) {
                continue;
            }
            if directed_set.contains(&edge_key(v, u)) || !seg_seen.insert(edge_key(u, v)) {
                continue;
            }
            let (bx, by, bz, _) = raw_nodes[v_idx];
            if !bx.is_finite() || !by.is_finite() || !bz.is_finite() {
                continue;
            }
            let vx = bx - ax;
            let vy = by - ay;
            let len = vx.hypot(vy);
            if !len.is_finite() || len < POLARITY_MIN_EDGE_LEN_M {
                continue;
            }
            let mx = (ax + bx) * 0.5;
            let my = (ay + by) * 0.5;
            let mz = (az + bz) * 0.5;
            let cell = (
                (mx / POLARITY_CELL_M).floor() as i32,
                (my / POLARITY_CELL_M).floor() as i32,
            );
            let seg_idx = segs.len();
            segs.push(OnewaySeg {
                mx,
                my,
                mz,
                dx: vx / len,
                dy: vy / len,
            });
            grid.entry(cell).or_default().push(seg_idx);
        }
    }
    drop(directed_set);
    drop(seg_seen);

    let mut left_count = 0usize;
    let mut right_count = 0usize;
    for (i, seg) in segs.iter().enumerate() {
        let cx = (seg.mx / POLARITY_CELL_M).floor() as i32;
        let cy = (seg.my / POLARITY_CELL_M).floor() as i32;
        for oy in -1..=1 {
            for ox in -1..=1 {
                let Some(bucket) = grid.get(&(cx + ox, cy + oy)) else {
                    continue;
                };
                for &j in bucket {
                    if j <= i {
                        continue;
                    }
                    let other = &segs[j];
                    if (other.mz - seg.mz).abs() > POLARITY_MAX_DZ_M {
                        continue;
                    }
                    if seg.dx * other.dx + seg.dy * other.dy >= POLARITY_MAX_DOT {
                        continue;
                    }
                    let rx = other.mx - seg.mx;
                    let ry = other.my - seg.my;
                    let along = rx * seg.dx + ry * seg.dy;
                    if along.abs() >= POLARITY_MAX_ALONG_M {
                        continue;
                    }
                    let cross = seg.dx * ry - seg.dy * rx;
                    let lat = cross.abs();
                    if !(POLARITY_MIN_LAT_M..=POLARITY_MAX_LAT_M).contains(&lat) {
                        continue;
                    }
                    if cross > 0.0 {
                        left_count += 1;
                    } else {
                        right_count += 1;
                    }
                }
            }
        }
    }

    if (left_count + right_count) < POLARITY_MIN_PAIRS
        || right_count <= left_count.saturating_mul(3)
    {
        return false;
    }

    let mut transposed: Vec<Vec<u32>> = vec![Vec::new(); node_count];
    for (u_idx, &(_, _, _, ref enc_edges)) in raw_nodes.iter().enumerate() {
        let u = u_idx as u32;
        for &enc in enc_edges {
            let v = enc >> 1;
            if (v as usize) >= node_count || v == u {
                continue;
            }
            let flag = enc & 1;
            transposed[v as usize].push((u << 1) | flag);
        }
    }
    for (node, links) in raw_nodes.iter_mut().zip(transposed) {
        node.3 = links;
    }
    true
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

fn load_optional_meta(meta_path: &Path, expected_nodes: usize) -> LoadedRoadMeta {
    let file = match File::open(meta_path) {
        Ok(f) => f,
        Err(err) => {
            eprintln!(
                "[ROUTE] Failed to open road metadata {}: {err}",
                meta_path.display()
            );
            return LoadedRoadMeta::default();
        }
    };
    let raw = match serde_json::from_reader::<_, RawRoadMeta>(BufReader::new(file)) {
        Ok(r) => r,
        Err(err) => {
            eprintln!(
                "[ROUTE] Ignoring incompatible or invalid road-meta.json at {} ({err}); run `GTBikeVI.exe map build` to rebuild.",
                meta_path.display()
            );
            return LoadedRoadMeta::default();
        }
    };
    validate_raw_meta(raw, expected_nodes, Some(meta_path))
}

fn parse_optional_meta_str(meta_json: &str, expected_nodes: usize) -> LoadedRoadMeta {
    let raw = match serde_json::from_str::<RawRoadMeta>(meta_json) {
        Ok(r) => r,
        Err(err) => {
            eprintln!(
                "[ROUTE] Ignoring invalid road-meta.json ({err}); run `GTBikeVI.exe map build` to rebuild."
            );
            return LoadedRoadMeta::default();
        }
    };
    validate_raw_meta(raw, expected_nodes, None)
}

fn validate_raw_meta(
    raw: RawRoadMeta,
    expected_nodes: usize,
    source_path: Option<&Path>,
) -> LoadedRoadMeta {
    if raw.version != ROAD_META_VERSION {
        let loc = source_path
            .map(|p| format!(" at {}", p.display()))
            .unwrap_or_default();
        eprintln!(
            "[ROUTE] Ignoring road-meta.json{loc} with version {} (expected {ROAD_META_VERSION}); run `GTBikeVI.exe map build` to rebuild.",
            raw.version
        );
        return LoadedRoadMeta::default();
    }
    if raw.node_class.len() != expected_nodes {
        return LoadedRoadMeta::default();
    }
    if raw.node_count != 0 && raw.node_count != expected_nodes {
        return LoadedRoadMeta::default();
    }
    let node_flags = if raw.node_flags.len() == expected_nodes {
        raw.node_flags
    } else {
        Vec::new()
    };
    let node_speed_mph = if raw.node_speed_mph.len() == expected_nodes {
        raw.node_speed_mph
    } else {
        Vec::new()
    };
    let node_lanes = if raw.node_lanes.len() == expected_nodes {
        raw.node_lanes
    } else {
        Vec::new()
    };
    let node_width_dm = if raw.node_width_dm.len() == expected_nodes {
        raw.node_width_dm
    } else {
        Vec::new()
    };
    let mut edge_flags = HashMap::with_capacity(raw.edge_flags.len());
    for [u, v, flags] in raw.edge_flags {
        if (u as usize) < expected_nodes && (v as usize) < expected_nodes && u != v && flags != 0 {
            edge_flags.insert(undirected_edge_key(u, v), (flags & 0xFF) as u8);
        }
    }
    let stunt_jumps = raw
        .stunt_jumps
        .into_iter()
        .filter(|p| p[0].is_finite() && p[1].is_finite() && p[2].is_finite())
        .collect();
    let downhill_routes = raw
        .downhill_routes
        .into_iter()
        .filter(|r| {
            r.points.len() >= 2
                && r.length_m.is_finite()
                && r.drop_m.is_finite()
                && r.avg_grade_pct.is_finite()
                && r.points
                    .iter()
                    .all(|p| p[0].is_finite() && p[1].is_finite() && p[2].is_finite())
        })
        .collect();
    LoadedRoadMeta {
        source_kind: raw.source_kind,
        node_class: raw.node_class,
        node_flags,
        node_speed_mph,
        node_lanes,
        node_width_dm,
        edge_flags,
        stunt_jumps,
        downhill_routes,
    }
}

#[cfg(test)]
mod tests {
    use super::super::types::FLAG_RAIL;
    use super::*;

    #[test]
    fn road_meta_edge_class_precedence_and_graceful_fallback() {
        let g_no_meta = RoadGraph::from_raw_nodes(
            vec![
                (0.0, 0.0, 0.0, vec![1 << 1]),
                (10.0, 0.0, 0.0, vec![]),
            ],
            vec![],
        )
        .unwrap();
        assert!(!g_no_meta.has_meta());
        assert_eq!(g_no_meta.edge_class(0, 1), ROAD_CLASS_PAVED);

        // Precedence: rail (5 or FLAG_RAIL) > tunnel (3&&3) > dirt (2||2) > highway (1&&1) > water (4||4) > paved (0).
        let g = RoadGraph::from_raw_nodes(
            vec![
                (0.0, 0.0, 0.0, vec![]), // 0: paved
                (1.0, 0.0, 0.0, vec![]), // 1: highway
                (2.0, 0.0, 0.0, vec![]), // 2: highway
                (3.0, 0.0, 0.0, vec![]), // 3: dirt
                (4.0, 0.0, 0.0, vec![]), // 4: tunnel
                (5.0, 0.0, 0.0, vec![]), // 5: tunnel
                (6.0, 0.0, 0.0, vec![]), // 6: rail
                (7.0, 0.0, 0.0, vec![]), // 7: water
                (8.0, 0.0, 0.0, vec![]), // 8: tunnel class + FLAG_RAIL (legacy Metrorail)
            ],
            vec![],
        )
        .unwrap()
        .with_node_meta(
            vec![
                ROAD_CLASS_PAVED,
                ROAD_CLASS_HIGHWAY,
                ROAD_CLASS_HIGHWAY,
                ROAD_CLASS_DIRT,
                ROAD_CLASS_TUNNEL,
                ROAD_CLASS_TUNNEL,
                ROAD_CLASS_RAIL,
                ROAD_CLASS_WATER,
                ROAD_CLASS_TUNNEL,
            ],
            vec![0, 0, 0, 0, 0, 0, 0, 0, FLAG_RAIL],
        );
        assert!(g.has_meta());
        assert!(g.has_node_flags());
        assert!(g.is_rail_node(6));
        assert!(g.is_rail_node(8));
        assert!(!g.is_rail_node(4));
        assert_eq!(g.edge_class(6, 0), ROAD_CLASS_RAIL);
        assert_eq!(g.edge_class(6, 4), ROAD_CLASS_RAIL);
        assert_eq!(g.edge_class(6, 3), ROAD_CLASS_RAIL);
        assert_eq!(g.edge_class(6, 1), ROAD_CLASS_RAIL);
        assert_eq!(g.edge_class(8, 4), ROAD_CLASS_RAIL);
        assert_eq!(g.edge_class(4, 5), ROAD_CLASS_TUNNEL);
        assert_eq!(g.edge_class(4, 3), ROAD_CLASS_DIRT); // tunnel + dirt -> dirt (not both tunnel)
        assert_eq!(g.edge_class(4, 0), ROAD_CLASS_PAVED); // tunnel + paved -> paved
        assert_eq!(g.edge_class(3, 1), ROAD_CLASS_DIRT);
        assert_eq!(g.edge_class(3, 0), ROAD_CLASS_DIRT);
        assert_eq!(g.edge_class(1, 2), ROAD_CLASS_HIGHWAY);
        assert_eq!(g.edge_class(1, 0), ROAD_CLASS_PAVED);
        assert_eq!(g.edge_class(7, 0), ROAD_CLASS_WATER);
        assert_eq!(g.edge_class(7, 7), ROAD_CLASS_WATER);

        // Reject v1 cleanly (no compatibility shim), invalid JSON, and mismatched node_class length.
        let graph_json = r#"{"regions":{"main":{"nodes":[[0,0,0,[2]],[10,0,0,[]]]}}}"#;
        let v1_rejected = RoadGraph::load_from_json_with_meta(
            graph_json,
            None,
            Some(r#"{"version":1,"node_count":2,"node_class":[1,1]}"#),
        )
        .unwrap();
        assert!(!v1_rejected.has_meta());
        assert!(!v1_rejected.has_bike_meta());

        let bad_len = RoadGraph::load_from_json_with_meta(
            graph_json,
            None,
            Some(r#"{"version":2,"node_count":2,"node_class":[1]}"#),
        )
        .unwrap();
        assert!(!bad_len.has_meta());

        let bad_json = RoadGraph::load_from_json_with_meta(graph_json, None, Some("{bad")).unwrap();
        assert!(!bad_json.has_meta());

        let good = RoadGraph::load_from_json_with_meta(
            graph_json,
            None,
            Some(r#"{"version":2,"node_count":2,"node_class":[1,1]}"#),
        )
        .unwrap();
        assert!(good.has_meta());
        assert!(!good.has_node_flags());
        assert!(!good.has_bike_meta());
        assert_eq!(good.edge_class(0, 1), ROAD_CLASS_HIGHWAY);

        let mismatched_flags = RoadGraph::load_from_json_with_meta(
            graph_json,
            None,
            Some(r#"{"version":2,"node_count":2,"node_class":[1,1],"node_flags":[128]}"#),
        )
        .unwrap();
        assert!(mismatched_flags.has_meta());
        assert!(!mismatched_flags.has_node_flags());

        // Full v2 metadata round-trip: bike kinds, hazards, speed/lanes/width, edge_flags, stunt_jumps.
        let v2_flags_lane = super::super::types::FLAG_HAS_BIKE_LANE | super::super::types::FLAG_ROAD_STREET;
        let v2_flags_path = super::super::types::FLAG_BIKE_PATH;
        let v2_flags_trail_lane = super::super::types::FLAG_HAS_BIKE_LANE | super::super::types::FLAG_ROAD_TRAIL;
        let v2_flags_trail_path = super::super::types::FLAG_BIKE_PATH | super::super::types::FLAG_ROUGH_SURFACE;
        let v2_flags_alley_b23 = super::super::types::FLAG_HAS_BIKE_LANE | super::super::types::FLAG_SERVICE_OR_ALLEY;
        let v2_flags_derelict = super::super::types::FLAG_DERELICT_SPAN;
        let v2_flags_db = super::super::types::FLAG_DRAWBRIDGE;
        let v2_graph_json = r#"{"regions":{"main":{"nodes":[[0,0,0,[2]],[10,0,0,[4]],[20,0,0,[6]],[30,0,0,[8]],[40,0,0,[10]],[50,0,0,[12]],[60,0,0,[14]],[70,0,0,[]]]}}}"#;
        let v2_meta = format!(
            r#"{{"version":2,"source_kind":"local","node_count":8,"node_class":[0,0,0,0,2,0,0,0],"node_flags":[{v2_flags_lane},{v2_flags_lane},{v2_flags_path},{v2_flags_trail_path},{v2_flags_trail_lane},{v2_flags_alley_b23},{v2_flags_derelict},{v2_flags_db}],"node_speed_mph":[25,25,15,10,15,10,20,30],"node_lanes":[2,2,1,1,1,1,2,2],"node_width_dm":[80,80,20,16,30,40,60,70],"edge_flags":[[2,3,5],[99,1,1]],"stunt_jumps":[[1.0,2.0,3.0]]}}"#
        );
        let gv2 = RoadGraph::load_from_json_with_meta(v2_graph_json, None, Some(&v2_meta)).unwrap();
        assert!(gv2.has_bike_meta());
        assert_eq!(gv2.source_kind(), Some("local"));
        assert_eq!(gv2.node_speed_mph(0), Some(25));
        assert_eq!(gv2.node_lanes(2), Some(1));
        assert_eq!(gv2.node_width_dm(0), Some(80));
        assert_eq!(gv2.edge_flags(2, 3), 5);
        assert_eq!(gv2.edge_flags(3, 2), 5);
        assert_eq!(gv2.edge_flags(0, 1), 0);
        assert_eq!(gv2.stunt_jumps(), &[[1.0, 2.0, 3.0]]);
        assert_eq!(gv2.edge_bike_kind(0, 1), Some(BikeKind::BikeLane));
        assert_eq!(gv2.edge_bike_kind(1, 2), Some(BikeKind::PavedPath));
        assert_eq!(gv2.edge_bike_kind(2, 3), Some(BikeKind::UnpavedTrail));
        assert_eq!(gv2.edge_bike_kind(3, 4), Some(BikeKind::UnpavedTrail));
        assert_eq!(gv2.edge_bike_kind(4, 5), None); // alley with bit23 is NOT a bike lane
        assert!(gv2.is_derelict_span(5, 6));
        assert!(gv2.is_derelict_span(6, 7));
        assert!(!gv2.is_derelict_span(0, 1));
        assert!(gv2.is_drawbridge(6, 7));
        assert!(!gv2.is_drawbridge(5, 6));
    }

    fn make_divided_corridor(pairs: usize, rhd: bool, no_gps_flag: u32) -> Vec<RawRoadNode> {
        let mut nodes = Vec::with_capacity(pairs * 4);
        for i in 0..pairs {
            let base = (i * 4) as u32;
            let y = i as f32 * 200.0;
            let flag = no_gps_flag & 1;
            if rhd {
                // Lower carriageway goes East (+X); opposing upper carriageway sits on LEFT (+Y).
                nodes.push((0.0, y, 0.0, vec![((base + 1) << 1) | flag]));
                nodes.push((30.0, y, 0.0, vec![]));
                nodes.push((0.0, y + 20.0, 0.0, vec![]));
                nodes.push((30.0, y + 20.0, 0.0, vec![((base + 2) << 1) | flag]));
            } else {
                // Inverted LHD: lower carriageway goes West (-X); opposing upper sits on RIGHT (+Y).
                nodes.push((0.0, y, 0.0, vec![]));
                nodes.push((30.0, y, 0.0, vec![(base << 1) | flag]));
                nodes.push((0.0, y + 20.0, 0.0, vec![((base + 3) << 1) | flag]));
                nodes.push((30.0, y + 20.0, 0.0, vec![]));
            }
        }
        nodes
    }

    #[test]
    fn normalize_oneway_polarity_transposes_lhd_is_idempotent_and_skips_rhd_small_and_rail() {
        // Inverted LHD fixture (>= 100 pairs) transposes to RHD, preserves no_gps bit, and is idempotent.
        let mut lhd = make_divided_corridor(120, false, 1);
        assert!(normalize_raw_oneway_polarity(&mut lhd, &[], &[]));
        assert_eq!(lhd[0].3, vec![(1 << 1) | 1]);
        assert!(lhd[1].3.is_empty());
        assert!(lhd[2].3.is_empty());
        assert_eq!(lhd[3].3, vec![(2 << 1) | 1]);
        // Second call sees RHD and leaves links untouched.
        let after_first = lhd.clone();
        assert!(!normalize_raw_oneway_polarity(&mut lhd, &[], &[]));
        assert_eq!(lhd, after_first);

        // Already-correct RHD fixture stays untouched.
        let mut rhd = make_divided_corridor(120, true, 0);
        let rhd_before = rhd.clone();
        assert!(!normalize_raw_oneway_polarity(&mut rhd, &[], &[]));
        assert_eq!(rhd, rhd_before);

        // Small synthetic inverted fixture (< 100 pairs) stays untouched.
        let mut small = make_divided_corridor(50, false, 0);
        let small_before = small.clone();
        assert!(!normalize_raw_oneway_polarity(&mut small, &[], &[]));
        assert_eq!(small, small_before);

        // Rail-classified nodes are ignored when metadata is provided (both ROAD_CLASS_RAIL and FLAG_RAIL).
        let mut rail_cls = make_divided_corridor(120, false, 0);
        let all_rail = vec![ROAD_CLASS_RAIL; rail_cls.len()];
        let rail_cls_before = rail_cls.clone();
        assert!(!normalize_raw_oneway_polarity(&mut rail_cls, &all_rail, &[]));
        assert_eq!(rail_cls, rail_cls_before);

        let mut rail_flag = make_divided_corridor(120, false, 0);
        let all_paved = vec![ROAD_CLASS_PAVED; rail_flag.len()];
        let all_flag_rail = vec![FLAG_RAIL; rail_flag.len()];
        let rail_flag_before = rail_flag.clone();
        assert!(!normalize_raw_oneway_polarity(&mut rail_flag, &all_paved, &all_flag_rail));
        assert_eq!(rail_flag, rail_flag_before);

        // Loader normalizes inverted LHD JSON while `from_raw_nodes` stays canonical.
        let raw_lhd = make_divided_corridor(110, false, 0);
        let canonical = RoadGraph::from_raw_nodes(raw_lhd.clone(), vec![]).unwrap();
        let canonical_ow: HashSet<(u32, u32)> = canonical.oneway_edges().into_iter().collect();
        assert!(canonical_ow.contains(&(1, 0)));
        assert!(canonical_ow.contains(&(2, 3)));

        let json_nodes = serde_json::to_string(&raw_lhd).unwrap();
        let graph_json = format!(r#"{{"regions":{{"main":{{"nodes":{json_nodes}}}}}}}"#);
        let loaded = RoadGraph::load_from_json_with_meta(&graph_json, None, None).unwrap();
        let loaded_ow: HashSet<(u32, u32)> = loaded.oneway_edges().into_iter().collect();
        assert!(loaded_ow.contains(&(0, 1)));
        assert!(loaded_ow.contains(&(3, 2)));
        assert!(!loaded_ow.contains(&(1, 0)));
        assert!(!loaded_ow.contains(&(2, 3)));
    }
}
