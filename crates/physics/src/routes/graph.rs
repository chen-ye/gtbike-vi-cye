//! `RoadGraph` CSR storage, file/JSON loading, optional `road-meta.json` validation,
//! connected-component analysis, and 200 m edge spatial hash grid construction.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use serde::Deserialize;

use super::geometry::edge_length_m;
use super::types::{
    edge_key, grid_cell, undirected_edge_key, GraphEdge, GraphNode, NodeFlags, OnewayDir,
    RoadClass, UndirectedEdge, NO_GPS_PENALTY, ROAD_CLASS_DIRT, ROAD_CLASS_HIGHWAY,
    ROAD_CLASS_PAVED, ROAD_CLASS_RAIL, ROAD_CLASS_TUNNEL, ROAD_CLASS_WATER,
};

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

/// Leonida road graph with connected-component filtering, 200 m edge/polyline spatial hash grid,
/// reverse wrong-way edges for bicycles, optional curved shape expansion, optional road
/// surface/class & flag metadata, and multi-candidate Viterbi + A* routing.
#[derive(Debug, Clone)]
pub struct RoadGraph {
    pub(super) nodes: Vec<GraphNode>,
    pub(super) edge_offsets: Vec<u32>,
    pub(super) edges: Vec<GraphEdge>,
    pub(super) shapes: HashMap<u64, Vec<[f32; 3]>>,
    pub(super) grid: HashMap<(i32, i32), Vec<u32>>,
    pub(super) node_class: Vec<u8>,
    pub(super) node_flags: Vec<u16>,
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

    pub fn node_flags_typed(&self, n: usize) -> NodeFlags {
        NodeFlags(self.node_flags(n))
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

        // Graceful fallback on invalid JSON or mismatched node_class length.
        let graph_json = r#"{"regions":{"main":{"nodes":[[0,0,0,[2]],[10,0,0,[]]]}}}"#;
        let bad_len = RoadGraph::load_from_json_with_meta(
            graph_json,
            None,
            Some(r#"{"version":1,"node_count":2,"node_class":[1]}"#),
        )
        .unwrap();
        assert!(!bad_len.has_meta());

        let bad_json = RoadGraph::load_from_json_with_meta(graph_json, None, Some("{bad")).unwrap();
        assert!(!bad_json.has_meta());

        let good = RoadGraph::load_from_json_with_meta(
            graph_json,
            None,
            Some(r#"{"version":1,"node_count":2,"node_class":[1,1]}"#),
        )
        .unwrap();
        assert!(good.has_meta());
        assert!(!good.has_node_flags());
        assert_eq!(good.edge_class(0, 1), ROAD_CLASS_HIGHWAY);

        let mismatched_flags = RoadGraph::load_from_json_with_meta(
            graph_json,
            None,
            Some(r#"{"version":1,"node_count":2,"node_class":[1,1],"node_flags":[128]}"#),
        )
        .unwrap();
        assert!(mismatched_flags.has_meta());
        assert!(!mismatched_flags.has_node_flags());
    }
}
