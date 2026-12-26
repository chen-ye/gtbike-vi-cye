//! Shared route DTOs, road classification types, constants, and internal graph structures.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use serde::{Deserialize, Serialize};

pub(super) const CELL_SIZE_M: f32 = 200.0;
pub(super) const SNAP_MAX_DIST_M: f32 = 500.0;
pub(super) const SNAP_CANDIDATE_WINDOW_M: f32 = 40.0;
pub(super) const LONG_EDGE_BOTH_ENDPOINTS_M: f32 = 25.0;
pub(super) const SERVICE_ALLEY_NEARBY_NON_ALLEY_M: f32 = 12.0;
pub(super) const SERVICE_ALLEY_BIAS_M: f32 = 15.0;
pub(super) const VITERBI_K_SHORT: usize = 6;
pub(super) const VITERBI_K_LONG: usize = 3;
pub(super) const VITERBI_LONG_ROUTE_ANCHORS: usize = 24;
pub(super) const NO_GPS_PENALTY: f32 = 3.0;
// Penalize immediate >120° U-turns leaving a leg's start node when a short alternative exists.
pub(super) const UTURN_DOT_THRESHOLD: f32 = -0.5;
pub(super) const PREFER_PAVED_DIRT_PENALTY: f32 = 2.8;
pub(super) const PREFER_DIRT_PAVED_PENALTY: f32 = 2.6;
pub const DEFAULT_HIGHWAY_PENALTY: f64 = 1.0;
// Strongly penalize wrong-way edges to align with GTA VI `native_ai` legal-direction routing
// while still allowing short connectors when an anchor lands on a one-way ramp.
pub const DEFAULT_ONEWAY_PENALTY: f64 = 4.5;
// Penalize parking lots, garages, and alleys (when edge is not dirt) so urban routes stay on streets.
pub const DEFAULT_ALLEY_PENALTY: f64 = 2.2;
// Penalize retracing edges traversed by the immediately preceding leg while keeping multipliers
// >= 1.0 so the 2D Euclidean A* heuristic remains admissible.
pub const DEFAULT_BACKTRACK_PENALTY: f64 = 2.2;
pub const DEFAULT_UTURN_PENALTY_M: f64 = 80.0;
pub(super) const DEFAULT_WAYPOINT_RADIUS_M: f32 = 20.0;
pub(super) const DEFAULT_TURN_RADIUS_M: f32 = 16.0;
pub const DEFAULT_WP_MIN_SPACING_M: f64 = 120.0;
pub const DEFAULT_WP_MAX_SPACING_M: f64 = 180.0;
pub const DEFAULT_WP_HEADING_DEG: f64 = 22.0;
pub(super) const SHARP_TURN_ANGLE_DEG: f32 = 50.0;
pub(super) const SHARP_TURN_MIN_SPACING_M: f32 = 12.0;
pub(super) const TURN_LOOK_DIST_M: f32 = 15.0;
pub(super) const ANCHOR_WP_DEDUP_M: f32 = 2.0;
pub const DEFAULT_PROFILE_SAMPLES: usize = 24;
pub(super) const RAIL_EDGE_PENALTY: f32 = 10.0;
pub(super) const DERELICT_SPAN_PENALTY: f32 = 50.0;
pub(super) const NON_BIKE_LANE_PENALTY: f32 = 1.25;
pub(super) const DERELICT_SNAP_BIAS_M: f64 = 25.0;
pub(super) const DERELICT_NEARBY_INTACT_M: f64 = 40.0;
pub(super) const STUNT_JUMP_WARN_RADIUS_M: f64 = 25.0;
pub(super) const STUNT_JUMP_DERELICT_SUPPRESS_M: f64 = 25.0;
pub(super) const ENDPOINT_EPS_M: f64 = 1e-4;

pub const ROAD_CLASS_PAVED: u8 = 0;
pub const ROAD_CLASS_HIGHWAY: u8 = 1;
pub const ROAD_CLASS_DIRT: u8 = 2;
pub const ROAD_CLASS_TUNNEL: u8 = 3;
pub const ROAD_CLASS_WATER: u8 = 4;
pub const ROAD_CLASS_RAIL: u8 = 5;

/// Raw node flag bit 0 (`b[0]&0x01`): off-GPS / non-routable shortcut.
pub const FLAG_NO_GPS: u32 = 0x0001;
/// Raw node flag bit 4 (`b[0]&0x10`): junction node (degree >= 3).
pub const FLAG_JUNCTION: u32 = 0x0002;
/// Raw node flag bit 5 (`b[0]&0x20`): road tunnel / covered structure.
pub const FLAG_TUNNEL: u32 = 0x0004;
/// Raw node flag bit 41 (`b[5]&0x02`): elevated bridge / viaduct / upper deck.
pub const FLAG_ELEVATED: u32 = 0x0008;
/// Raw node flag bit 3 (`b[0]&0x08`): water / boat path (dropped from road graph).
pub const FLAG_WATER: u32 = 0x0010;
/// Raw node flag bit 12 (`b[1]&0x10`): secondary / non-primary network.
pub const FLAG_OFF_MAIN: u32 = 0x0020;
/// Raw `_0xBDA79497 == 1`: major arterial road.
pub const FLAG_ARTERIAL: u32 = 0x0040;
/// Raw `_0xBDA79497 in {9, 10}`: parking lot / garage / alley / yard.
pub const FLAG_SERVICE_OR_ALLEY: u32 = 0x0080;
/// Raw `_0xBDA79497 == 12`: dedicated bike / foot / boardwalk / trail path.
pub const FLAG_BIKE_PATH: u32 = 0x0100;
/// Raw `_0xBD3CA0C8 >= 3`: rough / dirt / mud / swamp surface.
pub const FLAG_ROUGH_SURFACE: u32 = 0x0200;
/// Raw node flag bit 24 (`b[3]&0x01`, `PNF_IsRaceTrack`): race track / speedway strip.
pub const FLAG_RACE_TRACK: u32 = 0x0400;
/// Raw `_0xBDA79497 == 11`: rail / Metrorail / shuttle.
pub const FLAG_RAIL: u32 = 0x0800;
/// Raw `_0xD2CFA3BC != 0`: node carries a non-zero street name hash.
pub const FLAG_NAMED_STREET: u32 = 0x1000;
/// Raw node flag bit 23 (`b[2]&0x80`, `PNF_HasBikeLane`).
pub const FLAG_HAS_BIKE_LANE: u32 = 0x2000;
/// Raw node flag bit 37 or bit 47 (`DrawBridge` / `DrawBridgeDeck`).
pub const FLAG_DRAWBRIDGE: u32 = 0x4000;
/// Raw `_0xBDA79497 == 13 && bit 6`: derelict / collapsed bridge span gap.
pub const FLAG_DERELICT_SPAN: u32 = 0x8000;
/// Raw node flag `!bit 8`: unpromoted node retained for cycling, hazard, or attribute transitions.
pub const FLAG_UNPROMOTED: u32 = 0x0001_0000;
/// Raw `_0xBDA79497 in 1..=4`: street / arterial class (pairs with `FLAG_HAS_BIKE_LANE` -> `BikeLane`).
pub const FLAG_ROAD_STREET: u32 = 0x0002_0000;
/// Raw `_0xBDA79497 in 5..=6`: dirt / trail class (pairs with `FLAG_HAS_BIKE_LANE` -> `UnpavedTrail`).
pub const FLAG_ROAD_TRAIL: u32 = 0x0004_0000;

/// Raw link flag bit 5 (`0x20`): single-track link.
pub const EDGE_FLAG_SINGLE_TRACK: u8 = 0x01;
/// Raw link flag bit 6 (`0x40`).
pub const EDGE_FLAG_BIT6: u8 = 0x02;
/// Raw link flag bit 10 (`0x400`).
pub const EDGE_FLAG_BIT10: u8 = 0x04;

pub const ROAD_OVERLAY_CLASS_NAMES: [&str; 5] = ["paved", "highway", "dirt", "tunnel", "rail"];

/// Pure game-coded cycling infrastructure category (no sidepath heuristic).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BikeKind {
    BikeLane,
    PavedPath,
    UnpavedTrail,
}

/// Typed road surface/class tier stored in `road-meta.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum RoadClass {
    Paved = ROAD_CLASS_PAVED,
    Highway = ROAD_CLASS_HIGHWAY,
    Dirt = ROAD_CLASS_DIRT,
    Tunnel = ROAD_CLASS_TUNNEL,
    Water = ROAD_CLASS_WATER,
    Rail = ROAD_CLASS_RAIL,
}

impl RoadClass {
    pub const fn from_raw(raw: u8) -> Self {
        match raw {
            ROAD_CLASS_HIGHWAY => Self::Highway,
            ROAD_CLASS_DIRT => Self::Dirt,
            ROAD_CLASS_TUNNEL => Self::Tunnel,
            ROAD_CLASS_WATER => Self::Water,
            ROAD_CLASS_RAIL => Self::Rail,
            _ => Self::Paved,
        }
    }

    pub const fn as_u8(self) -> u8 {
        self as u8
    }
}

/// Bitflag wrapper for packed per-node road flags from `road-meta.json` v2.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NodeFlags(pub u32);

impl NodeFlags {
    pub const fn raw(self) -> u32 {
        self.0
    }

    pub const fn contains(self, mask: u32) -> bool {
        (self.0 & mask) != 0
    }

    pub const fn is_no_gps(self) -> bool {
        self.contains(FLAG_NO_GPS)
    }

    pub const fn is_junction(self) -> bool {
        self.contains(FLAG_JUNCTION)
    }

    pub const fn is_tunnel(self) -> bool {
        self.contains(FLAG_TUNNEL)
    }

    pub const fn is_elevated(self) -> bool {
        self.contains(FLAG_ELEVATED)
    }

    pub const fn is_water(self) -> bool {
        self.contains(FLAG_WATER)
    }

    pub const fn is_off_main(self) -> bool {
        self.contains(FLAG_OFF_MAIN)
    }

    pub const fn is_arterial(self) -> bool {
        self.contains(FLAG_ARTERIAL)
    }

    pub const fn is_service_or_alley(self) -> bool {
        self.contains(FLAG_SERVICE_OR_ALLEY)
    }

    pub const fn is_bike_path(self) -> bool {
        self.contains(FLAG_BIKE_PATH)
    }

    pub const fn is_rough_surface(self) -> bool {
        self.contains(FLAG_ROUGH_SURFACE)
    }

    pub const fn is_race_track(self) -> bool {
        self.contains(FLAG_RACE_TRACK)
    }

    pub const fn is_rail(self) -> bool {
        self.contains(FLAG_RAIL)
    }

    pub const fn is_named_street(self) -> bool {
        self.contains(FLAG_NAMED_STREET)
    }

    pub const fn has_bike_lane(self) -> bool {
        self.contains(FLAG_HAS_BIKE_LANE)
    }

    pub const fn is_drawbridge(self) -> bool {
        self.contains(FLAG_DRAWBRIDGE)
    }

    pub const fn is_derelict_span(self) -> bool {
        self.contains(FLAG_DERELICT_SPAN)
    }

    pub const fn is_unpromoted(self) -> bool {
        self.contains(FLAG_UNPROMOTED)
    }

    /// Derive the pure game-coded cycling category for a single node.
    pub const fn bike_kind(self) -> Option<BikeKind> {
        if self.contains(FLAG_BIKE_PATH) {
            return Some(if self.contains(FLAG_ROUGH_SURFACE) {
                BikeKind::UnpavedTrail
            } else {
                BikeKind::PavedPath
            });
        }
        if self.contains(FLAG_HAS_BIKE_LANE) {
            if self.contains(FLAG_ROAD_TRAIL) {
                return Some(BikeKind::UnpavedTrail);
            }
            if self.contains(FLAG_ROAD_STREET) {
                return Some(BikeKind::BikeLane);
            }
        }
        None
    }
}

/// Raw one-way direction relative to an undirected edge's canonical `(u < v)` endpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i8)]
pub enum OnewayDir {
    Reverse = -1,
    TwoWay = 0,
    Forward = 1,
}

impl OnewayDir {
    pub const fn from_raw(raw: i8) -> Self {
        if raw > 0 {
            Self::Forward
        } else if raw < 0 {
            Self::Reverse
        } else {
            Self::TwoWay
        }
    }

    pub const fn as_i8(self) -> i8 {
        self as i8
    }
}

/// Strongly-typed index into [`super::RoadGraph`] nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub u32);

impl NodeId {
    pub const fn as_u32(self) -> u32 {
        self.0
    }

    pub const fn as_usize(self) -> usize {
        self.0 as usize
    }
}

/// Strongly-typed index into [`super::RoadGraph`] undirected valid edges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EdgeId(pub u32);

impl EdgeId {
    pub const fn as_u32(self) -> u32 {
        self.0
    }

    pub const fn as_usize(self) -> usize {
        self.0 as usize
    }
}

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
        match RoadClass::from_raw(class) {
            RoadClass::Highway => self.highway_m += dist_m,
            RoadClass::Dirt => self.dirt_m += dist_m,
            RoadClass::Tunnel => self.tunnel_m += dist_m,
            RoadClass::Rail => self.rail_m += dist_m,
            RoadClass::Paved | RoadClass::Water => self.paved_m += dist_m,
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

/// Real 3D downhill mountain bike polyline extracted from `waypointrec.rpf`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownhillRoute {
    pub id: String,
    pub label: String,
    pub drop_m: f32,
    pub length_m: f32,
    pub avg_grade_pct: f32,
    pub points: Vec<[f32; 3]>,
}

/// Single badge anchor summarizing a contiguous bridge hazard span.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HazardPoint {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub length_m: f32,
}

/// Compact vector road-graph overlay payload grouped by class, cycling infrastructure, and hazards.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RoadOverlayLines {
    pub has_meta: bool,
    pub classes: Vec<&'static str>,
    pub lines: RoadOverlayByClass,
    pub bike: BikeOverlayLines,
    pub hazards: HazardOverlayLines,
}

impl RoadOverlayLines {
    pub fn empty(has_meta: bool) -> Self {
        Self {
            has_meta,
            classes: ROAD_OVERLAY_CLASS_NAMES.to_vec(),
            lines: RoadOverlayByClass::default(),
            bike: BikeOverlayLines::default(),
            hazards: HazardOverlayLines::default(),
        }
    }
}

/// Cycling infrastructure polylines (2D world meters) and 3D downhill MTB routes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BikeOverlayLines {
    pub bike_lane: Vec<Vec<[f32; 2]>>,
    pub paved_path: Vec<Vec<[f32; 2]>>,
    pub unpaved_trail: Vec<Vec<[f32; 2]>>,
    pub downhill_routes: Vec<DownhillRoute>,
}

/// Badge-only hazard overlay payload (clustered bridge spans + stunt jumps).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HazardOverlayLines {
    pub derelict_spans: Vec<HazardPoint>,
    pub drawbridges: Vec<HazardPoint>,
    pub stunt_jumps: Vec<[f32; 3]>,
}

/// Hazard / alert classification encountered along a planned route.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteWarningKind {
    DerelictBridgeGap,
    Drawbridge,
    StuntJump,
}

impl RouteWarningKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::DerelictBridgeGap => "Derelict bridge gap",
            Self::Drawbridge => "Drawbridge",
            Self::StuntJump => "Stunt jump nearby",
        }
    }
}

/// Contiguous distance-anchored route warning entry emitted by routing or route auditing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouteWarning {
    pub kind: RouteWarningKind,
    pub start_m: f64,
    pub end_m: f64,
    pub x: f32,
    pub y: f32,
    pub label: String,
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

/// Surface bias applied by the A* pathfinder while preserving strict heuristic admissibility.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SurfacePreference {
    #[default]
    Balanced,
    PreferPaved,
    PreferDirt,
}

fn default_true() -> bool {
    true
}

/// Configurable, admissible pathfinder penalties stored on routes and accepted by `/api/routes/snap`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoutingOptions {
    pub surface_preference: SurfacePreference,
    pub highway_penalty: f64,
    pub oneway_penalty: f64,
    pub alley_penalty: f64,
    pub backtrack_penalty: f64,
    pub uturn_penalty_m: f64,
    #[serde(default = "default_true")]
    pub avoid_stunt_jumps: bool,
    #[serde(default = "default_true")]
    pub prefer_bike_lanes: bool,
}

impl Default for RoutingOptions {
    fn default() -> Self {
        Self {
            surface_preference: SurfacePreference::Balanced,
            highway_penalty: DEFAULT_HIGHWAY_PENALTY,
            oneway_penalty: DEFAULT_ONEWAY_PENALTY,
            alley_penalty: DEFAULT_ALLEY_PENALTY,
            backtrack_penalty: DEFAULT_BACKTRACK_PENALTY,
            uturn_penalty_m: DEFAULT_UTURN_PENALTY_M,
            avoid_stunt_jumps: true,
            prefer_bike_lanes: true,
        }
    }
}

fn sanitize_range(value: f64, default: f64, min: f64, max: f64) -> f64 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        default
    }
}

impl RoutingOptions {
    /// Replace non-finite values with defaults and clamp multipliers into `1.0..=10.0`
    /// (and `uturn_penalty_m` into `0.0..=500.0`) so the 2D Euclidean A* heuristic remains
    /// strictly admissible.
    pub fn sanitized(self) -> Self {
        Self {
            surface_preference: self.surface_preference,
            highway_penalty: sanitize_range(self.highway_penalty, DEFAULT_HIGHWAY_PENALTY, 1.0, 10.0),
            oneway_penalty: sanitize_range(self.oneway_penalty, DEFAULT_ONEWAY_PENALTY, 1.0, 10.0),
            alley_penalty: sanitize_range(self.alley_penalty, DEFAULT_ALLEY_PENALTY, 1.0, 10.0),
            backtrack_penalty: sanitize_range(
                self.backtrack_penalty,
                DEFAULT_BACKTRACK_PENALTY,
                1.0,
                10.0,
            ),
            uturn_penalty_m: sanitize_range(
                self.uturn_penalty_m,
                DEFAULT_UTURN_PENALTY_M,
                0.0,
                500.0,
            ),
            avoid_stunt_jumps: self.avoid_stunt_jumps,
            prefer_bike_lanes: self.prefer_bike_lanes,
        }
    }

    pub fn is_default(&self) -> bool {
        let s = self.sanitized();
        let d = Self::default();
        s == d
    }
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
    #[serde(default)]
    pub routing: RoutingOptions,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<RouteWarning>,
    #[serde(default)]
    pub routing: RoutingOptions,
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

#[derive(Debug, Clone, Copy)]
pub(super) struct GraphNode {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct GraphEdge {
    pub to: u32,
    pub cost: f32,
    pub is_reverse_oneway: bool,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct UndirectedEdge {
    pub u: u32,
    pub v: u32,
    pub length_m: f32,
    pub is_service_or_alley: bool,
    pub oneway_dir: OnewayDir,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct EdgeProjection {
    pub d_2d: f64,
    pub proj_pos: [f32; 3],
    pub dist_from_u: f64,
    pub dist_to_v: f64,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct EndpointOption {
    pub node: usize,
    pub arc_m: f64,
    pub dist_m: f64,
}

pub(super) enum LegRoute {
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

/// Reusable A* scratch buffers using a generation counter for O(1) resets across
/// multi-candidate Viterbi searches on large graphs.
pub(super) struct AStarScratch {
    g_score: Vec<f32>,
    pub came_from: Vec<u32>,
    gen: Vec<u32>,
    cur_gen: u32,
    pub heap: BinaryHeap<AStarState>,
}

impl AStarScratch {
    pub fn new(node_count: usize) -> Self {
        Self {
            g_score: vec![f32::INFINITY; node_count],
            came_from: vec![u32::MAX; node_count],
            gen: vec![0u32; node_count],
            cur_gen: 0,
            heap: BinaryHeap::new(),
        }
    }

    pub fn reset(&mut self) {
        self.cur_gen = self.cur_gen.wrapping_add(1);
        if self.cur_gen == 0 {
            self.gen.fill(0);
            self.cur_gen = 1;
        }
        self.heap.clear();
    }

    #[inline]
    pub fn get_g(&self, node: usize) -> f32 {
        if self.gen[node] == self.cur_gen {
            self.g_score[node]
        } else {
            f32::INFINITY
        }
    }

    #[inline]
    pub fn set_g(&mut self, node: usize, g: f32, parent: u32) {
        self.gen[node] = self.cur_gen;
        self.g_score[node] = g;
        self.came_from[node] = parent;
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct AStarState {
    pub node: u32,
    pub g: f32,
    pub f: f32,
}

impl PartialEq for AStarState {
    fn eq(&self, other: &Self) -> bool {
        self.node == other.node
            && self.f.total_cmp(&other.f).is_eq()
            && self.g.total_cmp(&other.g).is_eq()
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
pub(super) fn edge_key(from: u32, to: u32) -> u64 {
    ((from as u64) << 32) | (to as u64)
}

#[inline]
pub(super) fn undirected_edge_key(a: u32, b: u32) -> u64 {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    ((lo as u64) << 32) | (hi as u64)
}

#[inline]
pub(super) fn grid_cell(x: f32, y: f32) -> (i32, i32) {
    (
        (x / CELL_SIZE_M).floor() as i32,
        (y / CELL_SIZE_M).floor() as i32,
    )
}
