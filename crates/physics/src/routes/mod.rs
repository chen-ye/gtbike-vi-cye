//! Route data model, elevation/profile helpers, waypoint decimation, RDP simplification,
//! and Leonida road-graph A* snap-to-road router with curved shape expansion.

mod geometry;
mod graph;
mod overlay;
mod router;
mod snap;
mod types;

pub use geometry::{
    build_profile_samples, compute_path_stats, cumulative_distances_3d, decimate_to_waypoints,
    sample_upcoming_elevation, sample_upcoming_elevation_with_cum_dist, simplify_rdp,
};
pub use graph::RoadGraph;
pub use types::{
    EdgeId, EdgeSnapCandidate, NodeFlags, NodeId, OnewayDir, RoadClass, RoadOverlayByClass,
    RoadOverlayLines, RouteAnchor, RouteDefinition, RoutePoint, RouteWaypoint, RoutingOptions,
    SnapCandidate, SnappedRoute, SurfaceBreakdown, SurfacePreference, SurfaceSpan,
    DEFAULT_ALLEY_PENALTY, DEFAULT_BACKTRACK_PENALTY, DEFAULT_HIGHWAY_PENALTY,
    DEFAULT_ONEWAY_PENALTY, DEFAULT_PROFILE_SAMPLES, DEFAULT_UTURN_PENALTY_M,
    DEFAULT_WP_HEADING_DEG, DEFAULT_WP_MAX_SPACING_M, DEFAULT_WP_MIN_SPACING_M, FLAG_ELEVATED,
    FLAG_NO_GPS, FLAG_OFF_MAIN, FLAG_RAIL, FLAG_SERVICE_OR_ALLEY, FLAG_TUNNEL, ROAD_CLASS_DIRT,
    ROAD_CLASS_HIGHWAY, ROAD_CLASS_PAVED, ROAD_CLASS_RAIL, ROAD_CLASS_TUNNEL, ROAD_CLASS_WATER,
    ROAD_OVERLAY_CLASS_NAMES,
};
