pub mod gpx;
pub mod routes;
pub mod sterzo;
pub mod trainer;

pub use gpx::{
    export_route_gpx, parse_gpx_points, project_to_wgs84, wgs84_to_world, GpxRecorder,
    RecorderSnapshot, SampleOutcome, TrackPoint, Wgs84, WorldPos,
};
pub use routes::{
    build_profile_samples, compute_path_stats, cumulative_distances_3d, decimate_to_waypoints,
    sample_upcoming_elevation, sample_upcoming_elevation_with_cum_dist, simplify_rdp, BikeKind,
    BikeOverlayLines, DownhillRoute, EdgeId, EdgeSnapCandidate, HazardOverlayLines, HazardPoint,
    NodeFlags, NodeId, OnewayDir, RoadClass, RoadGraph, RoadOverlayByClass, RoadOverlayLines,
    RouteAnchor, RouteDefinition, RoutePoint, RouteWarning, RouteWarningKind, RouteWaypoint,
    RoutingOptions, SnapCandidate, SnappedRoute, SurfaceBreakdown, SurfacePreference, SurfaceSpan, DEFAULT_ALLEY_PENALTY,
    DEFAULT_BACKTRACK_PENALTY, DEFAULT_HIGHWAY_PENALTY, DEFAULT_ONEWAY_PENALTY,
    DEFAULT_PROFILE_SAMPLES, DEFAULT_UTURN_PENALTY_M, DEFAULT_WP_HEADING_DEG,
    DEFAULT_WP_MAX_SPACING_M, DEFAULT_WP_MIN_SPACING_M, EDGE_FLAG_BIT10, EDGE_FLAG_BIT6,
    EDGE_FLAG_SINGLE_TRACK, FLAG_ARTERIAL, FLAG_BIKE_PATH, FLAG_DERELICT_SPAN, FLAG_DRAWBRIDGE,
    FLAG_ELEVATED, FLAG_HAS_BIKE_LANE, FLAG_JUNCTION, FLAG_NAMED_STREET, FLAG_NO_GPS,
    FLAG_OFF_MAIN, FLAG_RACE_TRACK, FLAG_RAIL, FLAG_ROAD_STREET, FLAG_ROAD_TRAIL,
    FLAG_ROUGH_SURFACE, FLAG_SERVICE_OR_ALLEY, FLAG_TUNNEL, FLAG_UNPROMOTED, FLAG_WATER,
    ROAD_CLASS_DIRT, ROAD_CLASS_HIGHWAY, ROAD_CLASS_PAVED, ROAD_CLASS_RAIL, ROAD_CLASS_TUNNEL,
    ROAD_CLASS_WATER, ROAD_META_VERSION, ROAD_OVERLAY_CLASS_NAMES,
};
pub use sterzo::{sterzo_challenge_reply, SterzoCalibration};
pub use trainer::{solve_cubic, TrainerConfig, VirtualTrainer};
