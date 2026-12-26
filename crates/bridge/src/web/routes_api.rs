//! HTTP REST API handlers for state, controls, desktop autostart, map cache, routes, and plugins.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Path as AxumPath, State};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::Json;
use gtbikevi_physics::{
    build_profile_samples, compute_path_stats, decimate_to_waypoints, export_route_gpx,
    parse_gpx_points, simplify_rdp, RoadOverlayLines, RouteAnchor, RouteDefinition, RoutePoint,
    RouteWaypoint, RoutingOptions, SurfaceBreakdown, SurfaceSpan, DEFAULT_PROFILE_SAMPLES,
    DEFAULT_WP_HEADING_DEG, DEFAULT_WP_MAX_SPACING_M, DEFAULT_WP_MIN_SPACING_M,
};
use serde::{Deserialize, Serialize};

use crate::config::{ControlPatch, ControlState, GameState};
use crate::map_sync::{HIGHWAY_SHIELDS_FILE, LANDMARKS_FILE, REGIONS_FILE};
use crate::plugin_deploy::{self, PluginDeployStatus};
use crate::routes::{
    anchors_from_geometry, downsample_trail, snap_route_with_graph_and_options, ActiveRouteSummary,
    MapGraphState, RouteDetailResponse, RouteStartMode, RouteSummary,
};
use crate::storage;
use crate::tunnel::TunnelStatus;

use super::{ActionKind, ActionWireKind, BridgeAction, UiSnapshot, WebState};

const EMPTY_ROADS_JSON: &str = r#"{"has_meta":false,"classes":["paved","highway","dirt","tunnel","rail"],"lines":{"paved":[],"highway":[],"dirt":[],"tunnel":[],"rail":[]},"bike":{"bike_lane":[],"paved_path":[],"unpaved_trail":[],"downhill_routes":[]},"hazards":{"derelict_spans":[],"drawbridges":[],"stunt_jumps":[]}}"#;
const MAX_TRAIL_POINTS: usize = 600;

#[derive(Debug, Deserialize)]
pub(super) struct ActionBody {
    action: ActionWireKind,
    #[serde(default)]
    arg: u8,
    #[serde(default)]
    bike_index: Option<u8>,
}

#[derive(Debug, Serialize)]
pub(super) struct MapConfigResponse {
    graph_loaded: bool,
    graph_loading: bool,
    graph_nodes: usize,
    graph_source: String,
    has_basemap: bool,
    has_road_meta: bool,
    has_bike_meta: bool,
    can_build_local_graph: bool,
    has_landmarks: bool,
    has_shields: bool,
    map_sync_status: String,
    map_sync_error: Option<String>,
    tile_versions: serde_json::Value,
    regions: serde_json::Value,
}

fn default_tile_versions() -> serde_json::Value {
    serde_json::json!({
        "latest": "v4",
        "versions": {
            "v4": {
                "day": "https://map-tiles.b-cdn.net/assets/gtavi/day_v4.pmtiles",
                "night": "https://map-tiles.b-cdn.net/assets/gtavi/night_v4.pmtiles"
            }
        }
    })
}

fn io_error_status(err: &io::Error) -> StatusCode {
    match err.kind() {
        io::ErrorKind::InvalidInput | io::ErrorKind::InvalidData => StatusCode::BAD_REQUEST,
        io::ErrorKind::NotFound => StatusCode::NOT_FOUND,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

fn serve_cached_json_array(map_dir: &Path, filename: &str) -> impl IntoResponse {
    let path = map_dir.join(filename);
    match fs::read(path) {
        Ok(bytes) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "application/json"),
                (header::CACHE_CONTROL, "public, max-age=3600"),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "application/json"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            b"[]".to_vec(),
        )
            .into_response(),
    }
}

pub(super) async fn get_map_config(State(state): State<WebState>) -> Json<MapConfigResponse> {
    let (
        graph_loaded,
        graph_loading,
        graph_nodes,
        graph_source,
        graph_has_meta,
        has_bike_meta,
        map_sync_status,
        map_sync_error,
        map_dir,
    ) = {
        let mgr = state.route_manager.read().await;
        (
            mgr.graph_loaded(),
            mgr.graph_loading(),
            mgr.graph_nodes(),
            mgr.graph_source().to_string(),
            mgr.graph_has_meta(),
            mgr.graph_has_bike_meta(),
            mgr.map_sync_status().to_string(),
            mgr.map_sync_error(),
            mgr.map_dir.clone(),
        )
    };
    let can_build_local_graph = tokio::task::spawn_blocking(|| {
        crate::road_builder::detect_local_build_sources(None, None).available
    })
    .await
    .unwrap_or(false);
    let has_basemap = map_dir.join("leonida-basemap.json").is_file();
    let has_road_meta = graph_has_meta || map_dir.join("road-meta.json").is_file();
    let has_landmarks = map_dir.join(LANDMARKS_FILE).is_file();
    let has_shields = map_dir.join(HIGHWAY_SHIELDS_FILE).is_file();
    let tile_versions = fs::read_to_string(map_dir.join("tile-versions.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .unwrap_or_else(default_tile_versions);
    let regions = fs::read_to_string(map_dir.join(REGIONS_FILE))
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .unwrap_or_else(|| serde_json::json!([]));

    Json(MapConfigResponse {
        graph_loaded,
        graph_loading,
        graph_nodes,
        graph_source,
        has_basemap,
        has_road_meta,
        has_bike_meta,
        can_build_local_graph,
        has_landmarks,
        has_shields,
        map_sync_status,
        map_sync_error,
        tile_versions,
        regions,
    })
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum MapSyncMode {
    #[default]
    Auto,
    Local,
    Remote,
}

#[derive(Debug, Default, Deserialize)]
struct MapSyncBody {
    #[serde(default)]
    force: bool,
    #[serde(default)]
    mode: MapSyncMode,
}

pub(super) async fn post_map_sync(State(state): State<WebState>, body: Bytes) -> impl IntoResponse {
    let req = if body.iter().all(|b| b.is_ascii_whitespace()) {
        MapSyncBody::default()
    } else {
        match serde_json::from_slice::<MapSyncBody>(&body) {
            Ok(b) => b,
            Err(err) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(serde_json::json!({ "error": format!("invalid request body: {err}") })),
                )
                    .into_response();
            }
        }
    };

    if !state.persist_enabled {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "error": "map sync is disabled in ephemeral mode (--no-config / --sim-native-ble)"
            })),
        )
            .into_response();
    }

    {
        let mgr = state.route_manager.read().await;
        if mgr.graph_state.is_loading() {
            return (
                StatusCode::ACCEPTED,
                Json(serde_json::json!({ "status": "syncing" })),
            )
                .into_response();
        }
    }

    if req.mode == MapSyncMode::Local {
        let local_ok = tokio::task::spawn_blocking(|| {
            crate::road_builder::detect_local_build_sources(None, None).available
        })
        .await
        .unwrap_or(false);
        if !local_ok {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({
                    "error": "local GTA VI game files (levels.rpf) and vicerpf are required for mode=\"local\""
                })),
            )
                .into_response();
        }
    }

    let map_dir = {
        let mut mgr = state.route_manager.write().await;
        if mgr.graph_state.is_loading() {
            return (
                StatusCode::ACCEPTED,
                Json(serde_json::json!({ "status": "syncing" })),
            )
                .into_response();
        }
        mgr.graph_state = MapGraphState::Downloading;
        mgr.map_dir.clone()
    };

    let rm = state.route_manager.clone();
    let force = req.force;
    let mode = req.mode;
    tokio::task::spawn_blocking(move || {
        let sync_res = match mode {
            MapSyncMode::Local => {
                let opts = crate::road_builder::RoadBuildOptions {
                    out_dir: map_dir.clone(),
                    ..Default::default()
                };
                crate::road_builder::build_road_network(&opts).map(|report| {
                    eprintln!(
                        "[MAP] Local build finished ({} nodes, {} edges, {} shapes, {} stunt jumps, {} downhill routes)",
                        report.output_nodes,
                        report.output_undirected_edges,
                        report.output_shapes,
                        report.stunt_jumps,
                        report.downhill_routes,
                    );
                })
            }
            MapSyncMode::Remote | MapSyncMode::Auto => {
                let remote_only = mode == MapSyncMode::Remote;
                crate::map_sync::sync_map_cache_with_options(&map_dir, force, remote_only).map(
                    |report| {
                        eprintln!(
                            "[MAP] Sync finished (downloaded: {}, skipped: {})",
                            if report.downloaded.is_empty() {
                                "none".to_string()
                            } else {
                                report.downloaded.join(", ")
                            },
                            if report.skipped.is_empty() {
                                "none".to_string()
                            } else {
                                report.skipped.join(", ")
                            },
                        );
                    },
                )
            }
        };
        match sync_res {
            Ok(()) => {
                {
                    let mut mgr = rm.blocking_write();
                    mgr.graph_state = MapGraphState::LoadingGraph;
                }
                match gtbikevi_physics::RoadGraph::load_from_dir(&map_dir) {
                    Ok(graph) => {
                        let nodes = graph.node_count();
                        let mut mgr = rm.blocking_write();
                        mgr.set_graph_ready(Arc::new(graph));
                        eprintln!("[ROUTE] Loaded synced Leonida road graph ({nodes} nodes)");
                    }
                    Err(err) => {
                        let mut mgr = rm.blocking_write();
                        mgr.graph_state =
                            MapGraphState::Failed(format!("failed to load road graph: {err}"));
                        eprintln!("[ROUTE] Failed to load synced road graph: {err}");
                    }
                }
            }
            Err(err) => {
                let mut mgr = rm.blocking_write();
                mgr.graph_state = MapGraphState::Failed(err.to_string());
                eprintln!("[MAP] Sync failed: {err}");
            }
        }
    });

    (
        StatusCode::ACCEPTED,
        Json(serde_json::json!({ "status": "syncing" })),
    )
        .into_response()
}

pub(super) async fn get_map_regions(State(state): State<WebState>) -> impl IntoResponse {
    let map_dir = state.route_manager.read().await.map_dir.clone();
    serve_cached_json_array(&map_dir, REGIONS_FILE)
}

pub(super) async fn get_map_landmarks(State(state): State<WebState>) -> impl IntoResponse {
    let map_dir = state.route_manager.read().await.map_dir.clone();
    serve_cached_json_array(&map_dir, LANDMARKS_FILE)
}

pub(super) async fn get_map_shields(State(state): State<WebState>) -> impl IntoResponse {
    let map_dir = state.route_manager.read().await.map_dir.clone();
    serve_cached_json_array(&map_dir, HIGHWAY_SHIELDS_FILE)
}

pub(super) async fn post_confirm_config(State(state): State<WebState>) -> impl IntoResponse {
    if !state.persist_enabled {
        return (
            StatusCode::OK,
            Json(serde_json::json!({ "ok": true, "config_exists": true })),
        );
    }
    match state
        .action_tx
        .send(BridgeAction {
            kind: ActionKind::ConfirmProfile,
            arg: 0,
        })
        .await
    {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({ "ok": true }))),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "ok": false, "error": "bridge loop closed" })),
        ),
    }
}

#[derive(Debug, Default, Deserialize)]
struct PluginInstallBody {
    #[serde(default)]
    mods_dir: Option<String>,
}

pub(super) async fn get_plugin_status(State(state): State<WebState>) -> Json<PluginDeployStatus> {
    let embedded = state.embedded_asi;
    let tx = state.plugin_status_tx.clone();
    let saved_mods_dir = state
        .control_tx
        .borrow()
        .persisted
        .plugin_mods_dir
        .as_deref()
        .map(PathBuf::from);
    let status = tokio::task::spawn_blocking(move || {
        plugin_deploy::inspect_status(embedded, saved_mods_dir.as_deref())
    })
    .await
    .unwrap_or_else(|_| tx.borrow().clone());
    let _ = state.plugin_status_tx.send_if_modified(|cur| {
        if *cur != status {
            *cur = status.clone();
            true
        } else {
            false
        }
    });
    Json(status)
}

pub(super) async fn post_plugin_install(
    State(state): State<WebState>,
    body: Bytes,
) -> impl IntoResponse {
    let explicit_mods_dir = if body.iter().all(|b| b.is_ascii_whitespace()) {
        None
    } else {
        match serde_json::from_slice::<PluginInstallBody>(&body) {
            Ok(b) => b
                .mods_dir
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            Err(err) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(serde_json::json!({ "error": format!("invalid request body: {err}") })),
                )
                    .into_response();
            }
        }
    };

    let Some(embedded) = state.embedded_asi else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "error": "GTBikeVI.asi is not bundled in this build"
            })),
        )
            .into_response();
    };

    let target_mods_dir = explicit_mods_dir
        .clone()
        .or_else(|| state.control_tx.borrow().persisted.plugin_mods_dir.clone())
        .map(PathBuf::from);

    match tokio::task::spawn_blocking(move || {
        plugin_deploy::install_plugin(embedded, target_mods_dir.as_deref())
    })
    .await
    {
        Ok(Ok(status)) => {
            if state.persist_enabled {
                if let Some(dir) = explicit_mods_dir {
                    state.control_tx.send_modify(|cur| {
                        cur.persisted.plugin_mods_dir = Some(dir);
                    });
                }
            }
            let _ = state.plugin_status_tx.send(status.clone());
            (StatusCode::OK, Json(status)).into_response()
        }
        Ok(Err(err)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": format!("plugin install task failed: {err}") })),
        )
            .into_response(),
    }
}

#[derive(Debug, Serialize)]
struct AutostartStatusResponse {
    supported: bool,
    enabled: bool,
}

#[derive(Debug, Deserialize)]
pub(super) struct AutostartBody {
    enabled: bool,
}

pub(super) async fn get_desktop_autostart(State(state): State<WebState>) -> impl IntoResponse {
    let Some(bridge) = state.autostart.clone() else {
        return (
            StatusCode::OK,
            Json(AutostartStatusResponse {
                supported: false,
                enabled: false,
            }),
        )
            .into_response();
    };
    let tx = state.autostart_enabled_tx.clone();
    match tokio::task::spawn_blocking(move || bridge.is_enabled()).await {
        Ok(Ok(enabled)) => {
            tx.send_if_modified(|cur| {
                if *cur != enabled {
                    *cur = enabled;
                    true
                } else {
                    false
                }
            });
            (
                StatusCode::OK,
                Json(AutostartStatusResponse {
                    supported: true,
                    enabled,
                }),
            )
                .into_response()
        }
        Ok(Err(err)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": format!("autostart task failed: {err}") })),
        )
            .into_response(),
    }
}

pub(super) async fn post_desktop_autostart(
    State(state): State<WebState>,
    Json(body): Json<AutostartBody>,
) -> impl IntoResponse {
    let Some(bridge) = state.autostart.clone() else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "supported": false,
                "enabled": false,
                "error": "autostart is only supported in the GTBikeVI desktop app"
            })),
        )
            .into_response();
    };
    let desired = body.enabled;
    let tx = state.autostart_enabled_tx.clone();
    match tokio::task::spawn_blocking(move || bridge.set_enabled(desired)).await {
        Ok(Ok(enabled)) => {
            let _ = tx.send(enabled);
            (
                StatusCode::OK,
                Json(AutostartStatusResponse {
                    supported: true,
                    enabled,
                }),
            )
                .into_response()
        }
        Ok(Err(err)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": format!("autostart task failed: {err}") })),
        )
            .into_response(),
    }
}

pub(super) async fn get_tunnel_status(State(state): State<WebState>) -> Json<TunnelStatus> {
    Json(state.tunnel_manager.status())
}

pub(super) async fn post_tunnel_start(State(state): State<WebState>) -> impl IntoResponse {
    if !state.persist_enabled {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "error": "remote tunnel is disabled in ephemeral mode (--no-config / --sim-native-ble)"
            })),
        )
            .into_response();
    }
    let port = state.local_web_port.load(Ordering::Relaxed);
    match state
        .tunnel_manager
        .start(port, state.tunnel_bin_dir.clone())
    {
        Ok(status) => (StatusCode::OK, Json(status)).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": err })),
        )
            .into_response(),
    }
}

pub(super) async fn post_tunnel_stop(State(state): State<WebState>) -> Json<TunnelStatus> {
    state.tunnel_manager.stop();
    Json(state.tunnel_manager.status())
}

pub(super) async fn get_map_roads(State(state): State<WebState>) -> impl IntoResponse {
    let (graph_opt, graph_gen, graph_loading, cache) = {
        let mgr = state.route_manager.read().await;
        (
            mgr.road_graph(),
            mgr.graph_generation,
            mgr.graph_loading(),
            mgr.roads_json_cache.clone(),
        )
    };

    if let Ok(guard) = cache.read() {
        if let Some((cached_gen, ref json)) = *guard {
            if cached_gen == graph_gen {
                return (
                    StatusCode::OK,
                    [
                        (header::CONTENT_TYPE, "application/json"),
                        (header::CACHE_CONTROL, "public, max-age=3600"),
                    ],
                    json.as_ref().clone(),
                )
                    .into_response();
            }
        }
    }

    let Some(graph) = graph_opt else {
        let cache_control = if graph_loading {
            "no-store"
        } else {
            "public, max-age=3600"
        };
        return (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "application/json"),
                (header::CACHE_CONTROL, cache_control),
            ],
            EMPTY_ROADS_JSON.to_string(),
        )
            .into_response();
    };

    let json = tokio::task::spawn_blocking(move || {
        if let Ok(guard) = cache.read() {
            if let Some((cached_gen, ref json)) = *guard {
                if cached_gen == graph_gen {
                    return json.as_ref().clone();
                }
            }
        }
        let overlay = graph.export_road_lines();
        let serialized = serde_json::to_string(&overlay).unwrap_or_else(|_| {
            serde_json::to_string(&RoadOverlayLines::empty(false))
                .unwrap_or_else(|_| EMPTY_ROADS_JSON.to_string())
        });
        if let Ok(mut guard) = cache.write() {
            if guard.as_ref().is_none_or(|(g, _)| *g <= graph_gen) {
                *guard = Some((graph_gen, Arc::new(serialized.clone())));
            }
        }
        serialized
    })
    .await
    .unwrap_or_else(|_| EMPTY_ROADS_JSON.to_string());

    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        json,
    )
        .into_response()
}

pub(super) async fn get_map_basemap(State(state): State<WebState>) -> impl IntoResponse {
    let map_dir = {
        let mgr = state.route_manager.read().await;
        mgr.map_dir.clone()
    };
    let path = map_dir.join("leonida-basemap.json");
    match fs::read(path) {
        Ok(bytes) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json")],
            bytes,
        )
            .into_response(),
        Err(_) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "basemap not available" })),
        )
            .into_response(),
    }
}

#[derive(Debug, Serialize)]
pub(super) struct RouteListResponse {
    routes: Vec<RouteSummary>,
    active_id: Option<String>,
    graph_loaded: bool,
}

pub(super) async fn get_routes(State(state): State<WebState>) -> Json<RouteListResponse> {
    let (raw_routes, active_id, graph_opt) = {
        let mgr = state.route_manager.read().await;
        (
            mgr.list_routes(),
            mgr.active.as_ref().map(|a| a.route.id.clone()),
            mgr.road_graph(),
        )
    };
    let graph_loaded = graph_opt.is_some();
    let routes: Vec<RouteSummary> = if let Some(graph) = graph_opt {
        tokio::task::spawn_blocking(move || {
            raw_routes
                .iter()
                .map(|r| RouteSummary::from_with_graph(r, Some(graph.as_ref())))
                .collect()
        })
        .await
        .unwrap_or_default()
    } else {
        raw_routes.iter().map(RouteSummary::from).collect()
    };
    Json(RouteListResponse {
        routes,
        active_id,
        graph_loaded,
    })
}

pub(super) async fn get_route_by_id(
    State(state): State<WebState>,
    AxumPath(id): AxumPath<String>,
) -> impl IntoResponse {
    let (res, graph_opt) = {
        let mgr = state.route_manager.read().await;
        (mgr.load_route(&id), mgr.road_graph())
    };
    match res {
        Ok(route) => {
            let warnings = if let Some(graph) = graph_opt {
                let geom = route.geometry.clone();
                tokio::task::spawn_blocking(move || graph.compute_route_warnings(&geom))
                    .await
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            (StatusCode::OK, Json(RouteDetailResponse { route, warnings })).into_response()
        }
        Err(err) => (
            io_error_status(&err),
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub(super) struct SnapRouteBody {
    anchors: Vec<RouteAnchor>,
    #[serde(default)]
    loop_route: bool,
    #[serde(default)]
    routing: RoutingOptions,
}

pub(super) async fn post_snap_route(
    State(state): State<WebState>,
    Json(body): Json<SnapRouteBody>,
) -> impl IntoResponse {
    let graph = {
        let mgr = state.route_manager.read().await;
        mgr.road_graph()
    };
    let anchors = body.anchors;
    let loop_route = body.loop_route;
    let routing = body.routing.sanitized();
    let snapped = tokio::task::spawn_blocking(move || {
        snap_route_with_graph_and_options(graph, &anchors, loop_route, routing)
    })
    .await;
    match snapped {
        Ok(Ok(res)) => (StatusCode::OK, Json(res)).into_response(),
        Ok(Err(err)) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": err })),
        )
            .into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": format!("snap task failed: {err}") })),
        )
            .into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub(super) struct SaveRouteBody {
    #[serde(default)]
    id: Option<String>,
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    loop_route: bool,
    #[serde(default)]
    reverse: bool,
    #[serde(default)]
    anchors: Vec<RouteAnchor>,
    #[serde(default)]
    waypoints: Option<Vec<RouteWaypoint>>,
    #[serde(default)]
    geometry: Option<Vec<RoutePoint>>,
    #[serde(default)]
    surface: Option<SurfaceBreakdown>,
    #[serde(default)]
    surface_spans: Option<Vec<SurfaceSpan>>,
    #[serde(default)]
    routing: RoutingOptions,
}

pub(super) async fn put_save_route(
    State(state): State<WebState>,
    AxumPath(id): AxumPath<String>,
    Json(mut body): Json<SaveRouteBody>,
) -> impl IntoResponse {
    body.id = Some(id);
    post_save_route(State(state), Json(body)).await
}

pub(super) async fn post_save_route(
    State(state): State<WebState>,
    Json(body): Json<SaveRouteBody>,
) -> impl IntoResponse {
    let name = body.name.trim().to_string();
    let routing = body.routing.sanitized();
    if name.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "route name is required" })),
        )
            .into_response();
    }

    let explicit_id = body
        .id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if let Some(ref raw_id) = explicit_id {
        if let Err(err) = storage::validate_safe_route_id(raw_id) {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": err.to_string() })),
            )
                .into_response();
        }
    }

    let provided_geom = body.geometry.filter(|g| !g.is_empty());
    let (
        anchors,
        geometry,
        waypoints,
        total_distance_m,
        elev_gain_m,
        profile_samples,
        surface,
        surface_spans,
    ) = if let Some(geom) = provided_geom {
        let anchors = if body.anchors.is_empty() {
            anchors_from_geometry(&geom)
        } else {
            body.anchors
        };
        let wps = body.waypoints.filter(|w| !w.is_empty()).unwrap_or_else(|| {
            decimate_to_waypoints(
                &geom,
                DEFAULT_WP_MIN_SPACING_M as f32,
                DEFAULT_WP_MAX_SPACING_M as f32,
                DEFAULT_WP_HEADING_DEG as f32,
            )
        });
        let (dist, gain) = compute_path_stats(&geom);
        let prof = build_profile_samples(&geom, DEFAULT_PROFILE_SAMPLES);
        let surface = body.surface.unwrap_or_default();
        let surface_spans = body.surface_spans.unwrap_or_default();
        (anchors, geom, wps, dist, gain, prof, surface, surface_spans)
    } else {
        let graph = {
            let mgr = state.route_manager.read().await;
            mgr.road_graph()
        };
        let anchors = body.anchors;
        let loop_route = body.loop_route;
        let snapped = match tokio::task::spawn_blocking(move || {
            snap_route_with_graph_and_options(graph, &anchors, loop_route, routing)
        })
        .await
        {
            Ok(Ok(s)) => s,
            Ok(Err(err)) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(serde_json::json!({ "error": err })),
                )
                    .into_response();
            }
            Err(err) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({ "error": format!("snap task failed: {err}") })),
                )
                    .into_response();
            }
        };
        let wps = body
            .waypoints
            .filter(|w| !w.is_empty())
            .unwrap_or(snapped.waypoints);
        let surface = body
            .surface
            .filter(|s| !s.is_empty())
            .unwrap_or(snapped.surface);
        let surface_spans = body
            .surface_spans
            .filter(|sp| !sp.is_empty())
            .unwrap_or(snapped.surface_spans);
        (
            snapped.anchors,
            snapped.geometry,
            wps,
            snapped.total_distance_m,
            snapped.elev_gain_m,
            snapped.profile_samples,
            surface,
            surface_spans,
        )
    };

    let mut mgr = state.route_manager.write().await;
    let (id, existing_created_at) = match explicit_id {
        Some(raw_id) => {
            let created = mgr.load_route(&raw_id).ok().map(|r| r.created_at_unix_s);
            (raw_id, created)
        }
        None => (mgr.unique_route_id(&name), None),
    };

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let route = RouteDefinition {
        id,
        name,
        description: body.description.unwrap_or_default(),
        loop_route: body.loop_route,
        reverse: body.reverse,
        anchors,
        waypoints,
        geometry,
        total_distance_m,
        elev_gain_m,
        profile_samples,
        surface,
        surface_spans,
        routing,
        created_at_unix_s: existing_created_at.unwrap_or(now),
        updated_at_unix_s: now,
    };

    match mgr.save_route(&route) {
        Ok(saved) => (StatusCode::OK, Json(saved)).into_response(),
        Err(err) => (
            io_error_status(&err),
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

pub(super) async fn delete_route_by_id(
    State(state): State<WebState>,
    AxumPath(id): AxumPath<String>,
) -> impl IntoResponse {
    let (res, notify_needed) = {
        let mut mgr = state.route_manager.write().await;
        let was_active = mgr.active.as_ref().is_some_and(|a| a.route.id == id);
        let res = mgr.delete_route(&id);
        let notify = was_active && res.is_ok();
        (res, notify)
    };
    if notify_needed {
        state.route_notify.notify_one();
    }
    match res {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({ "ok": true }))).into_response(),
        Err(err) => (
            io_error_status(&err),
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

pub(super) async fn get_route_gpx(
    State(state): State<WebState>,
    AxumPath(id): AxumPath<String>,
) -> impl IntoResponse {
    let route = {
        let mgr = state.route_manager.read().await;
        mgr.load_route(&id)
    };
    let route = match route {
        Ok(r) => r,
        Err(err) => {
            return (
                io_error_status(&err),
                Json(serde_json::json!({ "error": err.to_string() })),
            )
                .into_response();
        }
    };

    let mut pts: Vec<(f32, f32, f32)> = if !route.geometry.is_empty() {
        route.geometry.iter().map(|p| (p.x, p.y, p.z)).collect()
    } else {
        route.waypoints.iter().map(|w| (w.x, w.y, w.z)).collect()
    };
    if route.reverse {
        pts.reverse();
    }
    let xml = export_route_gpx(&route.name, &pts);
    let disp = format!("attachment; filename=\"{}.gpx\"", route.id);
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/gpx+xml".to_string()),
            (header::CONTENT_DISPOSITION, disp),
        ],
        xml,
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
pub(super) struct ImportGpxBody {
    name: String,
    gpx: String,
    #[serde(default)]
    loop_route: bool,
}

pub(super) async fn post_import_gpx(
    State(state): State<WebState>,
    Json(body): Json<ImportGpxBody>,
) -> impl IntoResponse {
    let name = body.name.trim().to_string();
    if name.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "route name is required" })),
        )
            .into_response();
    }
    let parsed = match parse_gpx_points(&body.gpx) {
        Ok(pts) => pts,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": err })),
            )
                .into_response();
        }
    };
    let raw: Vec<(f32, f32, f32)> = parsed
        .into_iter()
        .map(|(x, y, z)| (x, y, z.unwrap_or(0.0)))
        .collect();
    let geometry = simplify_rdp(&raw, 8.0);
    let anchors = anchors_from_geometry(&geometry);

    let mut mgr = state.route_manager.write().await;
    let id = mgr.unique_route_id(&name);
    let route = mgr.build_route_from_geometry(
        id,
        name,
        "Imported from GPX".to_string(),
        body.loop_route,
        false,
        anchors,
        geometry,
        None,
    );
    match mgr.save_route(&route) {
        Ok(saved) => (StatusCode::OK, Json(saved)).into_response(),
        Err(err) => (
            io_error_status(&err),
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

pub(super) async fn get_recordings(State(state): State<WebState>) -> Json<serde_json::Value> {
    let recordings = {
        let mgr = state.route_manager.read().await;
        mgr.list_recordings()
    };
    Json(serde_json::json!({ "recordings": recordings }))
}

pub(super) async fn get_ride_trail(State(state): State<WebState>) -> Json<serde_json::Value> {
    let points = {
        let mgr = state.route_manager.read().await;
        downsample_trail(&mgr.live_track, MAX_TRAIL_POINTS)
    };
    Json(serde_json::json!({ "points": points }))
}

#[derive(Debug, Deserialize)]
pub(super) struct FromRecordingBody {
    #[serde(default)]
    filename: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    loop_route: bool,
}

pub(super) async fn post_route_from_recording(
    State(state): State<WebState>,
    Json(body): Json<FromRecordingBody>,
) -> impl IntoResponse {
    let (raw_points, default_name): (Vec<(f32, f32, f32)>, String) =
        if let Some(filename) = body.filename.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            if let Err(err) = storage::validate_safe_gpx_filename(filename) {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(serde_json::json!({ "error": err.to_string() })),
                )
                    .into_response();
            }
            let out_dir = {
                let mgr = state.route_manager.read().await;
                mgr.out_dir.clone()
            };
            let path = out_dir.join(filename);
            let xml = match fs::read_to_string(&path) {
                Ok(text) => text,
                Err(err) => {
                    return (
                        io_error_status(&err),
                        Json(serde_json::json!({ "error": err.to_string() })),
                    )
                        .into_response();
                }
            };
            let parsed = match parse_gpx_points(&xml) {
                Ok(pts) => pts,
                Err(err) => {
                    return (
                        StatusCode::BAD_REQUEST,
                        Json(serde_json::json!({ "error": err })),
                    )
                        .into_response();
                }
            };
            let stem = filename
                .strip_suffix(".gpx")
                .or_else(|| filename.strip_suffix(".GPX"))
                .unwrap_or(filename)
                .to_string();
            (
                parsed
                    .into_iter()
                    .map(|(x, y, z)| (x, y, z.unwrap_or(0.0)))
                    .collect(),
                stem,
            )
        } else {
            let mgr = state.route_manager.read().await;
            let pts: Vec<(f32, f32, f32)> =
                mgr.live_track.iter().map(|p| (p.x, p.y, p.z)).collect();
            (pts, "Live Ride Route".to_string())
        };

    if raw_points.len() < 2 {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "recording needs at least 2 points" })),
        )
            .into_response();
    }

    let name = body
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or(default_name);
    let geometry = simplify_rdp(&raw_points, 8.0);
    let anchors = anchors_from_geometry(&geometry);

    let mut mgr = state.route_manager.write().await;
    let id = mgr.unique_route_id(&name);
    let route = mgr.build_route_from_geometry(
        id,
        name,
        "Converted from recording".to_string(),
        body.loop_route,
        false,
        anchors,
        geometry,
        None,
    );
    match mgr.save_route(&route) {
        Ok(saved) => (StatusCode::OK, Json(saved)).into_response(),
        Err(err) => (
            io_error_status(&err),
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub(super) struct ActivateRouteBody {
    id: String,
    #[serde(default)]
    loop_route: Option<bool>,
    #[serde(default)]
    reverse: Option<bool>,
    #[serde(default)]
    pub start_mode: RouteStartMode,
}

pub(super) async fn post_activate_route(
    State(state): State<WebState>,
    Json(body): Json<ActivateRouteBody>,
) -> impl IntoResponse {
    let rider_pos = {
        let snap = state.snapshot_rx.borrow();
        let live_pos = (snap.game_state != GameState::Wait
            && snap.pos_x.is_finite()
            && snap.pos_y.is_finite())
        .then_some((snap.pos_x, snap.pos_y));
        live_pos.or_else(|| {
            snap.last_ride_pos
                .filter(|[x, y, _]| x.is_finite() && y.is_finite())
                .map(|[x, y, _]| (x, y))
        })
    };
    let res = {
        let mut mgr = state.route_manager.write().await;
        mgr.activate_route_with_mode(
            &body.id,
            body.loop_route,
            body.reverse,
            body.start_mode,
            rider_pos,
        )
    };
    match res {
        Ok(summary) => {
            state.route_notify.notify_one();
            (StatusCode::OK, Json::<ActiveRouteSummary>(summary)).into_response()
        }
        Err(err) => (
            io_error_status(&err),
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

pub(super) async fn post_stop_route(State(state): State<WebState>) -> impl IntoResponse {
    {
        let mut mgr = state.route_manager.write().await;
        mgr.stop_route();
    }
    state.route_notify.notify_one();
    (StatusCode::OK, Json(serde_json::json!({ "ok": true })))
}

pub(super) async fn get_state(State(state): State<WebState>) -> Json<UiSnapshot> {
    Json(state.snapshot_rx.borrow().clone())
}

pub(super) async fn post_control(
    State(state): State<WebState>,
    Json(patch): Json<ControlPatch>,
) -> Json<ControlState> {
    let mut updated = None;
    state.control_tx.send_modify(|cur| {
        cur.apply_patch(patch);
        updated = Some(cur.clone());
    });
    Json(updated.expect("send_modify invokes closure"))
}

pub(super) async fn post_action(
    State(state): State<WebState>,
    Json(body): Json<ActionBody>,
) -> impl IntoResponse {
    match state
        .action_tx
        .send(BridgeAction {
            kind: body.action.into_action_kind(body.bike_index),
            arg: body.arg,
        })
        .await
    {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({ "ok": true }))),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "ok": false, "error": "bridge loop closed" })),
        ),
    }
}
