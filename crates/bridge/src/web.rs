//! Embedded HTTP + WebSocket server for the GTBikeVI companion Web UI.

use std::fs;
use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU16, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path as AxumPath, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use gtbikevi_physics::{
    build_profile_samples, compute_path_stats, decimate_to_waypoints, export_route_gpx,
    parse_gpx_points, simplify_rdp, RoadOverlayLines, RouteAnchor, RouteDefinition, RoutePoint,
    RouteWaypoint, SurfaceBreakdown, SurfaceSpan, DEFAULT_PROFILE_SAMPLES,
};
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc, watch, Notify, RwLock};
use tower_http::services::ServeDir;

use crate::plugin_deploy::{self, PluginDeployStatus};
use crate::routes::{
    anchors_from_geometry, downsample_trail, snap_route_with_graph, ActiveRouteSummary,
    RouteManager, RouteSummary,
};
use crate::sensors::{
    BleScanAction, BleScanSnapshot, DeviceStatus, NativeBleAction, SensorKind, ServerClientNotice,
    SimTargetSnapshot, WebBtSensorEvent,
};
use crate::storage;
use crate::tunnel::{TunnelManager, TunnelStatus};

/// Lookup function for runtime web assets compiled into the binary (e.g. `GTBikeVI.exe`).
pub type EmbeddedAssetLookup = fn(&str) -> Option<(&'static [u8], &'static str)>;

static NEXT_WS_CONN_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ControlState {
    pub mock_enabled: bool,
    pub mock_ftms: bool,
    pub mock_hrm: bool,
    pub mock_sterzo: bool,
    pub mock_watts: f32,
    pub mock_cadence: f32,
    pub mock_hr: f32,
    pub mock_steer_deg: f32,
    pub mock_brake: f32,
    pub mock_grade_override: bool,
    pub mock_grade_pct: f32,
    pub rider_weight_kg: f32,
    pub bike_weight_override_kg: Option<f32>,
    pub ftp_w: f32,
    pub trainer_difficulty_pct: f32,
    pub slope_scale: f32,
    pub steer_mode: String,
    pub invert_steer: bool,
    pub steer_deadband_deg: f32,
    pub steer_scale: f32,
    pub autopilot_mode: String,
    pub units: String,
    pub trainer_filter: Option<String>,
    pub hrm_filter: Option<String>,
    pub sterzo_filter: Option<String>,
    pub out_dir: String,
    pub min_distance_m: f32,
    pub web_addr: String,
}

fn deserialize_optional_string<'de, D>(deserializer: D) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(Some)
}

fn deserialize_optional_f32<'de, D>(deserializer: D) -> Result<Option<Option<f32>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<f32>::deserialize(deserializer).map(Some)
}

fn normalize_filter(raw: Option<String>) -> Option<String> {
    raw.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ControlPatch {
    pub mock_enabled: Option<bool>,
    pub mock_ftms: Option<bool>,
    pub mock_hrm: Option<bool>,
    pub mock_sterzo: Option<bool>,
    pub mock_watts: Option<f32>,
    pub mock_cadence: Option<f32>,
    pub mock_hr: Option<f32>,
    pub mock_steer_deg: Option<f32>,
    pub mock_brake: Option<f32>,
    pub mock_grade_override: Option<bool>,
    pub mock_grade_pct: Option<f32>,
    pub rider_weight_kg: Option<f32>,
    #[serde(default, deserialize_with = "deserialize_optional_f32")]
    pub bike_weight_override_kg: Option<Option<f32>>,
    pub ftp_w: Option<f32>,
    pub trainer_difficulty_pct: Option<f32>,
    pub slope_scale: Option<f32>,
    pub steer_mode: Option<String>,
    pub invert_steer: Option<bool>,
    pub steer_deadband_deg: Option<f32>,
    pub steer_scale: Option<f32>,
    pub autopilot_mode: Option<String>,
    pub units: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_string")]
    pub trainer_filter: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_optional_string")]
    pub hrm_filter: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_optional_string")]
    pub sterzo_filter: Option<Option<String>>,
    pub out_dir: Option<String>,
    pub min_distance_m: Option<f32>,
    pub web_addr: Option<String>,
}

impl ControlState {
    pub fn apply_patch(&mut self, patch: ControlPatch) {
        if let Some(v) = patch.mock_enabled {
            self.mock_ftms = v;
            self.mock_hrm = v;
            self.mock_sterzo = v;
        }
        if let Some(v) = patch.mock_ftms {
            self.mock_ftms = v;
        }
        if let Some(v) = patch.mock_hrm {
            self.mock_hrm = v;
        }
        if let Some(v) = patch.mock_sterzo {
            self.mock_sterzo = v;
        }
        self.mock_enabled = self.mock_ftms && self.mock_hrm && self.mock_sterzo;
        if let Some(v) = patch.mock_watts {
            if v.is_finite() {
                self.mock_watts = v.clamp(0.0, 2000.0);
            }
        }
        if let Some(v) = patch.mock_cadence {
            if v.is_finite() {
                self.mock_cadence = v.clamp(0.0, 200.0);
            }
        }
        if let Some(v) = patch.mock_hr {
            if v.is_finite() {
                self.mock_hr = v.clamp(0.0, 240.0);
            }
        }
        if let Some(v) = patch.mock_steer_deg {
            if v.is_finite() {
                self.mock_steer_deg = v.clamp(-45.0, 45.0);
            }
        }
        if let Some(v) = patch.mock_brake {
            if v.is_finite() {
                self.mock_brake = v.clamp(0.0, 1.0);
            }
        }
        if let Some(v) = patch.mock_grade_override {
            self.mock_grade_override = v;
        }
        if let Some(v) = patch.mock_grade_pct {
            if v.is_finite() {
                self.mock_grade_pct = v.clamp(-20.0, 25.0);
            }
        }
        if let Some(v) = patch.rider_weight_kg {
            if v.is_finite() {
                self.rider_weight_kg = v.clamp(30.0, 200.0);
            }
        }
        if let Some(v) = patch.bike_weight_override_kg {
            self.bike_weight_override_kg = match v {
                None => None,
                Some(w) if w.is_finite() && w <= 0.0 => None,
                Some(w) if w.is_finite() => Some(w.clamp(3.0, 40.0)),
                Some(_) => self.bike_weight_override_kg,
            };
        }
        if let Some(v) = patch.ftp_w {
            if v.is_finite() {
                self.ftp_w = v.clamp(50.0, 1000.0);
            }
        }
        if let Some(v) = patch.trainer_difficulty_pct {
            if v.is_finite() {
                self.trainer_difficulty_pct = v.clamp(0.0, 100.0);
            }
        }
        if let Some(v) = patch.slope_scale {
            if v.is_finite() {
                self.slope_scale = v.clamp(0.0, 2.0);
            }
        }
        if let Some(v) = patch.steer_mode {
            match v.as_str() {
                "native" | "pipe" | "both" => self.steer_mode = v,
                _ => {}
            }
        }
        if let Some(v) = patch.invert_steer {
            self.invert_steer = v;
        }
        if let Some(v) = patch.steer_deadband_deg {
            if v.is_finite() {
                self.steer_deadband_deg = v.clamp(0.0, 15.0);
            }
        }
        if let Some(v) = patch.steer_scale {
            if v.is_finite() {
                self.steer_scale = v.clamp(0.1, 3.0);
            }
        }
        if let Some(v) = patch.autopilot_mode {
            match v.as_str() {
                "road_follower" | "native_ai" => self.autopilot_mode = v,
                _ => {}
            }
        }
        if let Some(v) = patch.units {
            match v.as_str() {
                "metric" | "imperial" => self.units = v,
                _ => {}
            }
        }
        if let Some(v) = patch.trainer_filter {
            self.trainer_filter = normalize_filter(v);
        }
        if let Some(v) = patch.hrm_filter {
            self.hrm_filter = normalize_filter(v);
        }
        if let Some(v) = patch.sterzo_filter {
            self.sterzo_filter = normalize_filter(v);
        }
        if let Some(v) = patch.out_dir {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                self.out_dir = trimmed.to_string();
            }
        }
        if let Some(v) = patch.min_distance_m {
            if v.is_finite() {
                self.min_distance_m = v.max(0.0);
            }
        }
        if let Some(v) = patch.web_addr {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                self.web_addr = trimmed.to_string();
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    SaveGpx,
    ResetRide,
    ZeroSterzo,
    SpawnBike,
    CycleBike,
    SelectBike,
    ToggleOverride,
    ToggleAutopilot,
    ToggleHud,
    SetHudMode,
    RespawnAtLastPos { bike_index: Option<u8> },
    ConfirmProfile,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ActionWireKind {
    SaveGpx,
    ResetRide,
    ZeroSterzo,
    SpawnBike,
    CycleBike,
    SelectBike,
    ToggleOverride,
    ToggleAutopilot,
    ToggleHud,
    SetHudMode,
    RespawnAtLastPos,
    ConfirmProfile,
}

impl ActionWireKind {
    fn into_action_kind(self, bike_index: Option<u8>) -> ActionKind {
        match self {
            Self::SaveGpx => ActionKind::SaveGpx,
            Self::ResetRide => ActionKind::ResetRide,
            Self::ZeroSterzo => ActionKind::ZeroSterzo,
            Self::SpawnBike => ActionKind::SpawnBike,
            Self::CycleBike => ActionKind::CycleBike,
            Self::SelectBike => ActionKind::SelectBike,
            Self::ToggleOverride => ActionKind::ToggleOverride,
            Self::ToggleAutopilot => ActionKind::ToggleAutopilot,
            Self::ToggleHud => ActionKind::ToggleHud,
            Self::SetHudMode => ActionKind::SetHudMode,
            Self::RespawnAtLastPos => ActionKind::RespawnAtLastPos { bike_index },
            Self::ConfirmProfile => ActionKind::ConfirmProfile,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct BridgeAction {
    pub kind: ActionKind,
    pub arg: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct UiHistoryPoint {
    pub power_w: f32,
    pub hr_bpm: f32,
    pub elev_m: f32,
    pub grade_pct: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BikeCatalogItem {
    pub index: usize,
    pub id: String,
    pub brand: String,
    pub name: String,
    pub archetype: String,
    pub weight_kg: f32,
    pub cda: f32,
    pub paved_crr_mult: f32,
    pub offroad_crr_mult: f32,
}

pub fn bike_catalog() -> Vec<BikeCatalogItem> {
    gtbikevi_protocol::BIKE_PROFILES
        .iter()
        .enumerate()
        .map(|(index, p)| BikeCatalogItem {
            index,
            id: p.id.to_string(),
            brand: p.brand.to_string(),
            name: p.name.to_string(),
            archetype: p.archetype.to_string(),
            weight_kg: p.weight_kg,
            cda: p.cda,
            paved_crr_mult: p.paved_crr_mult,
            offroad_crr_mult: p.offroad_crr_mult,
        })
        .collect()
}

#[derive(Debug, Clone, Serialize)]
pub struct UiSnapshot {
    pub game_state: String,
    pub on_bike: bool,
    pub in_air: bool,
    pub override_enabled: bool,
    pub autopilot: bool,
    pub show_hud: bool,
    pub hud_mode: String,
    pub bike_model: String,
    pub active_bike_brand: String,
    pub active_bike_name: String,
    pub active_bike_archetype: String,
    pub bike_index: usize,
    pub effective_bike_weight_kg: f32,
    pub effective_bike_cda: f32,
    pub bike_catalog: Vec<BikeCatalogItem>,
    pub plugin_status: PluginDeployStatus,
    pub pipe_connected: bool,
    pub trainer_connected: bool,
    pub sterzo_connected: bool,
    pub hr_connected: bool,
    pub ftms_status: DeviceStatus,
    pub hrm_status: DeviceStatus,
    pub sterzo_status: DeviceStatus,
    pub sim_target: SimTargetSnapshot,
    pub web_clients: usize,
    pub ble_scan: BleScanSnapshot,
    pub recording: bool,
    pub power_w: f32,
    pub cadence_rpm: f32,
    pub heart_rate_bpm: f32,
    pub target_speed_kmh: f32,
    pub actual_speed_kmh: f32,
    pub raw_grade_pct: f32,
    pub trainer_grade_pct: f32,
    pub surface_name: String,
    pub steer_angle_deg: f32,
    pub steer_norm: f32,
    pub distance_m: f32,
    pub elapsed_s: u32,
    pub trackpoints: usize,
    pub last_saved_gpx: Option<String>,
    pub last_ride_pos: Option<[f32; 3]>,
    pub config_path: Option<String>,
    pub config_exists: bool,
    pub remote_tunnel: TunnelStatus,
    pub session_resumed: bool,
    pub pos_x: f32,
    pub pos_y: f32,
    pub heading_rad: f32,
    pub active_route: Option<ActiveRouteSummary>,
    pub history: Vec<UiHistoryPoint>,
    pub control: ControlState,
}

#[derive(Clone)]
pub struct WebState {
    pub control_tx: watch::Sender<ControlState>,
    pub snapshot_rx: watch::Receiver<UiSnapshot>,
    pub action_tx: mpsc::Sender<BridgeAction>,
    pub webbt_tx: mpsc::Sender<WebBtSensorEvent>,
    pub ble_cmd_tx: mpsc::Sender<NativeBleAction>,
    pub notice_tx: broadcast::Sender<ServerClientNotice>,
    pub ws_clients_count: Arc<AtomicUsize>,
    pub route_manager: Arc<RwLock<RouteManager>>,
    pub route_notify: Arc<Notify>,
    pub persist_enabled: bool,
    pub tunnel_manager: Arc<TunnelManager>,
    pub tunnel_bin_dir: Option<PathBuf>,
    pub local_web_port: Arc<AtomicU16>,
    pub embedded_asi: Option<&'static [u8]>,
    pub plugin_status_tx: watch::Sender<PluginDeployStatus>,
}

#[derive(Debug, Deserialize)]
struct ActionBody {
    action: ActionWireKind,
    #[serde(default)]
    arg: u8,
    #[serde(default)]
    bike_index: Option<u8>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum WsInbound {
    Patch {
        patch: ControlPatch,
    },
    Action {
        action: ActionWireKind,
        #[serde(default)]
        arg: u8,
        #[serde(default)]
        bike_index: Option<u8>,
    },
    SensorClaim {
        sensor: SensorKind,
        claimed: bool,
        #[serde(default)]
        device_name: Option<String>,
    },
    SensorReading {
        sensor: SensorKind,
        connected: bool,
        #[serde(default)]
        device_name: Option<String>,
        #[serde(default)]
        power_w: Option<f32>,
        #[serde(default)]
        cadence_rpm: Option<f32>,
        #[serde(default)]
        speed_mps: Option<f32>,
        #[serde(default)]
        heart_rate_bpm: Option<f32>,
        #[serde(default)]
        angle_deg: Option<f32>,
    },
    BleScan {
        action: BleScanAction,
        #[serde(default)]
        filter: Option<SensorKind>,
    },
    NativeConnect {
        sensor: SensorKind,
        device_id: String,
        device_name: String,
    },
    NativeDisconnect {
        sensor: SensorKind,
    },
    NativeAuto {
        sensor: SensorKind,
    },
    ReleaseWebbt {
        sensor: SensorKind,
    },
}

fn serve_embedded_asset(lookup: EmbeddedAssetLookup, raw_path: &str) -> Response {
    let trimmed = raw_path.trim_start_matches('/');
    if trimmed.contains("..") || trimmed.contains('\\') {
        return (
            StatusCode::NOT_FOUND,
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            "Not Found",
        )
            .into_response();
    }
    let key = if trimmed.is_empty() || trimmed.ends_with('/') {
        format!("{trimmed}index.html")
    } else {
        trimmed.to_string()
    };
    if let Some((bytes, content_type)) = lookup(&key) {
        let cache_control = if key == "index.html" || content_type.starts_with("text/html") {
            "no-cache"
        } else {
            "public, max-age=3600"
        };
        return (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, content_type),
                (header::CACHE_CONTROL, cache_control),
            ],
            bytes,
        )
            .into_response();
    }
    (
        StatusCode::NOT_FOUND,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        "Not Found",
    )
        .into_response()
}

pub fn build_router(
    web_dir: PathBuf,
    embedded_web: Option<EmbeddedAssetLookup>,
    state: WebState,
) -> Router {
    let router = Router::new()
        .route("/api/state", get(get_state))
        .route("/api/control", post(post_control))
        .route("/api/action", post(post_action))
        .route("/api/config/confirm", post(post_confirm_config))
        .route("/api/plugin/status", get(get_plugin_status))
        .route("/api/plugin/install", post(post_plugin_install))
        .route("/api/tunnel/status", get(get_tunnel_status))
        .route("/api/tunnel/start", post(post_tunnel_start))
        .route("/api/tunnel/stop", post(post_tunnel_stop))
        .route("/api/map/config", get(get_map_config))
        .route("/api/map/sync", post(post_map_sync))
        .route("/api/map/basemap", get(get_map_basemap))
        .route("/api/map/roads", get(get_map_roads))
        .route("/api/routes", get(get_routes).post(post_save_route))
        .route("/api/routes/snap", post(post_snap_route))
        .route(
            "/api/routes/import-gpx",
            post(post_import_gpx).layer(DefaultBodyLimit::max(8 * 1024 * 1024)),
        )
        .route("/api/routes/from-recording", post(post_route_from_recording))
        .route("/api/routes/activate", post(post_activate_route))
        .route("/api/routes/stop", post(post_stop_route))
        .route(
            "/api/routes/{id}",
            get(get_route_by_id).delete(delete_route_by_id),
        )
        .route("/api/routes/{id}/gpx", get(get_route_gpx))
        .route("/api/recordings", get(get_recordings))
        .route("/api/ride/trail", get(get_ride_trail))
        .route("/ws", get(ws_handler));

    let use_disk = web_dir.join("index.html").is_file();
    let router = if !use_disk {
        if let Some(lookup) = embedded_web {
            router.fallback(get(move |uri: axum::http::Uri| async move {
                serve_embedded_asset(lookup, uri.path())
            }))
        } else {
            router.fallback_service(ServeDir::new(&web_dir))
        }
    } else {
        router.fallback_service(ServeDir::new(&web_dir))
    };

    router
        .layer(middleware::from_fn_with_state(
            state.clone(),
            tunnel_auth_middleware,
        ))
        .with_state(state)
}

pub async fn run_web_server(
    addr: SocketAddr,
    web_dir: PathBuf,
    embedded_web: Option<EmbeddedAssetLookup>,
    state: WebState,
) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let bound_addr = listener.local_addr()?;
    state
        .local_web_port
        .store(bound_addr.port(), Ordering::Relaxed);
    let source_label = if web_dir.join("index.html").is_file() {
        web_dir.display().to_string()
    } else if embedded_web.is_some() {
        "embedded assets".to_string()
    } else {
        web_dir.display().to_string()
    };
    let app = build_router(web_dir, embedded_web, state);
    eprintln!("[WEB] UI available at http://{bound_addr} (serving {source_label})");
    axum::serve(listener, app).await?;
    Ok(())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        let ab = a.get(i).copied().unwrap_or(0);
        let bb = b.get(i).copied().unwrap_or(0);
        diff |= (ab ^ bb) as usize;
    }
    diff == 0
}

fn is_cloudflare_proxied(headers: &HeaderMap) -> bool {
    headers.contains_key("cf-connecting-ip") || headers.contains_key("cf-ray")
}

fn extract_query_param<'a>(query: Option<&'a str>, key: &str) -> Option<&'a str> {
    let query = query?;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(v);
            }
        }
    }
    None
}

fn extract_cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    for raw in headers.get_all(header::COOKIE).iter() {
        let Ok(text) = raw.to_str() else {
            continue;
        };
        for part in text.split(';') {
            if let Some((k, v)) = part.trim().split_once('=') {
                if k.trim() == name {
                    return Some(v.trim());
                }
            }
        }
    }
    None
}

async fn tunnel_auth_middleware(
    State(state): State<WebState>,
    req: Request,
    next: Next,
) -> Response {
    if is_cloudflare_proxied(req.headers()) {
        if let Some(expected) = state.tunnel_manager.active_token() {
            let expected_bytes = expected.as_bytes();
            if let Some(tok) = extract_query_param(req.uri().query(), "token") {
                if constant_time_eq(tok.as_bytes(), expected_bytes) {
                    let cookie = format!(
                        "gtbikevi_session={expected}; HttpOnly; Secure; SameSite=Lax; Path=/"
                    );
                    return (
                        StatusCode::FOUND,
                        [
                            (header::LOCATION, "/".to_string()),
                            (header::SET_COOKIE, cookie),
                        ],
                    )
                        .into_response();
                }
            }
            if let Some(cookie_tok) = extract_cookie(req.headers(), "gtbikevi_session") {
                if constant_time_eq(cookie_tok.as_bytes(), expected_bytes) {
                    return next.run(req).await;
                }
            }
            return (
                StatusCode::UNAUTHORIZED,
                [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
                "Unauthorized",
            )
                .into_response();
        }
    }
    next.run(req).await
}

#[derive(Debug, Serialize)]
struct MapConfigResponse {
    graph_loaded: bool,
    graph_nodes: usize,
    has_basemap: bool,
    has_road_meta: bool,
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

async fn get_map_config(State(state): State<WebState>) -> Json<MapConfigResponse> {
    let (graph_loaded, graph_nodes, graph_has_meta, map_sync_status, map_sync_error, map_dir) = {
        let mgr = state.route_manager.read().await;
        (
            mgr.graph_loaded(),
            mgr.graph_nodes(),
            mgr.graph_has_meta(),
            mgr.map_sync_status.clone(),
            mgr.map_sync_error.clone(),
            mgr.map_dir.clone(),
        )
    };
    let has_basemap = map_dir.join("leonida-basemap.json").is_file();
    let has_road_meta = graph_has_meta || map_dir.join("road-meta.json").is_file();
    let tile_versions = fs::read_to_string(map_dir.join("tile-versions.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .unwrap_or_else(default_tile_versions);
    let regions = fs::read_to_string(map_dir.join("regions.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .unwrap_or_else(|| serde_json::json!([]));

    Json(MapConfigResponse {
        graph_loaded,
        graph_nodes,
        has_basemap,
        has_road_meta,
        map_sync_status,
        map_sync_error,
        tile_versions,
        regions,
    })
}

#[derive(Debug, Default, Deserialize)]
struct MapSyncBody {
    #[serde(default)]
    force: bool,
}

async fn post_map_sync(State(state): State<WebState>, body: Bytes) -> impl IntoResponse {
    let force = if body.iter().all(|b| b.is_ascii_whitespace()) {
        false
    } else {
        match serde_json::from_slice::<MapSyncBody>(&body) {
            Ok(b) => b.force,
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

    let map_dir = {
        let mut mgr = state.route_manager.write().await;
        if mgr.map_sync_status == "syncing" {
            return (
                StatusCode::ACCEPTED,
                Json(serde_json::json!({ "status": "syncing" })),
            )
                .into_response();
        }
        mgr.map_sync_status = "syncing".to_string();
        mgr.map_sync_error = None;
        mgr.graph_loading = true;
        mgr.map_dir.clone()
    };

    let rm = state.route_manager.clone();
    tokio::task::spawn_blocking(move || match crate::map_sync::sync_map_cache(&map_dir, force) {
        Ok(report) => {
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
            match gtbikevi_physics::RoadGraph::load_from_dir(&map_dir) {
                Ok(graph) => {
                    let nodes = graph.node_count();
                    let mut mgr = rm.blocking_write();
                    mgr.road_graph = Some(Arc::new(graph));
                    mgr.roads_json_cache = Arc::new(OnceLock::new());
                    mgr.graph_loading = false;
                    mgr.map_sync_status = "idle".to_string();
                    mgr.map_sync_error = None;
                    eprintln!("[ROUTE] Loaded synced Leonida road graph ({nodes} nodes)");
                }
                Err(err) => {
                    let mut mgr = rm.blocking_write();
                    mgr.graph_loading = false;
                    mgr.map_sync_status = "error".to_string();
                    mgr.map_sync_error = Some(format!("failed to load road graph: {err}"));
                    eprintln!("[ROUTE] Failed to load synced road graph: {err}");
                }
            }
        }
        Err(err) => {
            let mut mgr = rm.blocking_write();
            mgr.graph_loading = false;
            mgr.map_sync_status = "error".to_string();
            mgr.map_sync_error = Some(err.to_string());
            eprintln!("[MAP] Sync failed: {err}");
        }
    });

    (
        StatusCode::ACCEPTED,
        Json(serde_json::json!({ "status": "syncing" })),
    )
        .into_response()
}

async fn post_confirm_config(State(state): State<WebState>) -> impl IntoResponse {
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
        Ok(()) => (
            StatusCode::OK,
            Json(serde_json::json!({ "ok": true })),
        ),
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

async fn get_plugin_status(State(state): State<WebState>) -> Json<PluginDeployStatus> {
    let embedded = state.embedded_asi;
    let tx = state.plugin_status_tx.clone();
    let status = tokio::task::spawn_blocking(move || plugin_deploy::inspect_status(embedded, None))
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

async fn post_plugin_install(State(state): State<WebState>, body: Bytes) -> impl IntoResponse {
    let mods_dir = if body.iter().all(|b| b.is_ascii_whitespace()) {
        None
    } else {
        match serde_json::from_slice::<PluginInstallBody>(&body) {
            Ok(b) => b
                .mods_dir
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from),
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

    match tokio::task::spawn_blocking(move || {
        plugin_deploy::install_plugin(embedded, mods_dir.as_deref())
    })
    .await
    {
        Ok(Ok(status)) => {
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

async fn get_tunnel_status(State(state): State<WebState>) -> Json<TunnelStatus> {
    Json(state.tunnel_manager.status())
}

async fn post_tunnel_start(State(state): State<WebState>) -> impl IntoResponse {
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

async fn post_tunnel_stop(State(state): State<WebState>) -> Json<TunnelStatus> {
    state.tunnel_manager.stop();
    Json(state.tunnel_manager.status())
}

const EMPTY_ROADS_JSON: &str = r#"{"has_meta":false,"classes":["paved","highway","dirt","tunnel","rail"],"lines":{"paved":[],"highway":[],"dirt":[],"tunnel":[],"rail":[]}}"#;

async fn get_map_roads(State(state): State<WebState>) -> impl IntoResponse {
    let (graph_opt, graph_loading, cache) = {
        let mgr = state.route_manager.read().await;
        (
            mgr.road_graph.clone(),
            mgr.graph_loading,
            mgr.roads_json_cache.clone(),
        )
    };

    if let Some(cached) = cache.get() {
        return (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "application/json"),
                (header::CACHE_CONTROL, "public, max-age=3600"),
            ],
            cached.clone(),
        )
            .into_response();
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
        cache
            .get_or_init(|| {
                let overlay = graph.export_road_lines();
                serde_json::to_string(&overlay).unwrap_or_else(|_| {
                    serde_json::to_string(&RoadOverlayLines::empty(false))
                        .unwrap_or_else(|_| EMPTY_ROADS_JSON.to_string())
                })
            })
            .clone()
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

async fn get_map_basemap(State(state): State<WebState>) -> impl IntoResponse {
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
struct RouteListResponse {
    routes: Vec<RouteSummary>,
    active_id: Option<String>,
    graph_loaded: bool,
}

async fn get_routes(State(state): State<WebState>) -> Json<RouteListResponse> {
    let mgr = state.route_manager.read().await;
    let routes: Vec<RouteSummary> = mgr.list_routes().iter().map(RouteSummary::from).collect();
    let active_id = mgr.active.as_ref().map(|a| a.route.id.clone());
    let graph_loaded = mgr.graph_loaded();
    Json(RouteListResponse {
        routes,
        active_id,
        graph_loaded,
    })
}

async fn get_route_by_id(
    State(state): State<WebState>,
    AxumPath(id): AxumPath<String>,
) -> impl IntoResponse {
    let mgr = state.route_manager.read().await;
    match mgr.load_route(&id) {
        Ok(route) => (StatusCode::OK, Json(route)).into_response(),
        Err(err) => (
            io_error_status(&err),
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct SnapRouteBody {
    anchors: Vec<RouteAnchor>,
    #[serde(default)]
    loop_route: bool,
}

async fn post_snap_route(
    State(state): State<WebState>,
    Json(body): Json<SnapRouteBody>,
) -> impl IntoResponse {
    let graph = {
        let mgr = state.route_manager.read().await;
        mgr.road_graph.clone()
    };
    let anchors = body.anchors;
    let loop_route = body.loop_route;
    let snapped = tokio::task::spawn_blocking(move || {
        snap_route_with_graph(graph, &anchors, loop_route)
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
struct SaveRouteBody {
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
}

async fn post_save_route(
    State(state): State<WebState>,
    Json(body): Json<SaveRouteBody>,
) -> impl IntoResponse {
    let name = body.name.trim().to_string();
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
        let wps = body
            .waypoints
            .filter(|w| !w.is_empty())
            .unwrap_or_else(|| decimate_to_waypoints(&geom, 120.0, 180.0, 22.0));
        let (dist, gain) = compute_path_stats(&geom);
        let prof = build_profile_samples(&geom, DEFAULT_PROFILE_SAMPLES);
        let surface = body.surface.unwrap_or_default();
        let surface_spans = body.surface_spans.unwrap_or_default();
        (anchors, geom, wps, dist, gain, prof, surface, surface_spans)
    } else {
        let graph = {
            let mgr = state.route_manager.read().await;
            mgr.road_graph.clone()
        };
        let anchors = body.anchors;
        let loop_route = body.loop_route;
        let snapped = match tokio::task::spawn_blocking(move || {
            snap_route_with_graph(graph, &anchors, loop_route)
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

async fn delete_route_by_id(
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

async fn get_route_gpx(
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
struct ImportGpxBody {
    name: String,
    gpx: String,
    #[serde(default)]
    loop_route: bool,
}

async fn post_import_gpx(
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

async fn get_recordings(State(state): State<WebState>) -> Json<serde_json::Value> {
    let recordings = {
        let mgr = state.route_manager.read().await;
        mgr.list_recordings()
    };
    Json(serde_json::json!({ "recordings": recordings }))
}

const MAX_TRAIL_POINTS: usize = 600;

async fn get_ride_trail(State(state): State<WebState>) -> Json<serde_json::Value> {
    let points = {
        let mgr = state.route_manager.read().await;
        downsample_trail(&mgr.live_track, MAX_TRAIL_POINTS)
    };
    Json(serde_json::json!({ "points": points }))
}

#[derive(Debug, Deserialize)]
struct FromRecordingBody {
    #[serde(default)]
    filename: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    loop_route: bool,
}

async fn post_route_from_recording(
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
struct ActivateRouteBody {
    id: String,
    #[serde(default)]
    loop_route: Option<bool>,
    #[serde(default)]
    reverse: Option<bool>,
}

async fn post_activate_route(
    State(state): State<WebState>,
    Json(body): Json<ActivateRouteBody>,
) -> impl IntoResponse {
    let res = {
        let mut mgr = state.route_manager.write().await;
        mgr.activate_route(&body.id, body.loop_route, body.reverse)
    };
    match res {
        Ok(summary) => {
            state.route_notify.notify_one();
            (StatusCode::OK, Json(summary)).into_response()
        }
        Err(err) => (
            io_error_status(&err),
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn post_stop_route(State(state): State<WebState>) -> impl IntoResponse {
    {
        let mut mgr = state.route_manager.write().await;
        mgr.stop_route();
    }
    state.route_notify.notify_one();
    (StatusCode::OK, Json(serde_json::json!({ "ok": true })))
}

async fn get_state(State(state): State<WebState>) -> Json<UiSnapshot> {
    Json(state.snapshot_rx.borrow().clone())
}

async fn post_control(
    State(state): State<WebState>,
    Json(patch): Json<ControlPatch>,
) -> Json<ControlState> {
    let mut updated = state.control_tx.borrow().clone();
    updated.apply_patch(patch);
    let _ = state.control_tx.send(updated.clone());
    Json(updated)
}

async fn post_action(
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

async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<WebState>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ws(socket, state))
}

struct ClientCountGuard(Arc<AtomicUsize>);

impl Drop for ClientCountGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

async fn handle_ws(mut socket: WebSocket, state: WebState) {
    let conn_id = NEXT_WS_CONN_ID.fetch_add(1, Ordering::Relaxed);
    state.ws_clients_count.fetch_add(1, Ordering::Relaxed);
    let _guard = ClientCountGuard(state.ws_clients_count.clone());

    let welcome = serde_json::json!({
        "type": "welcome",
        "client_id": conn_id,
    })
    .to_string();
    if socket.send(Message::Text(welcome.into())).await.is_err() {
        return;
    }

    let mut snap_rx = state.snapshot_rx.clone();
    let mut notice_rx = state.notice_tx.subscribe();
    let initial = serde_json::to_string(&*snap_rx.borrow_and_update()).unwrap_or_default();
    if socket.send(Message::Text(initial.into())).await.is_err() {
        return;
    }

    loop {
        tokio::select! {
            changed = snap_rx.changed() => {
                if changed.is_err() {
                    break;
                }
                let payload = serde_json::to_string(&*snap_rx.borrow_and_update()).unwrap_or_default();
                if socket.send(Message::Text(payload.into())).await.is_err() {
                    break;
                }
            }
            notice = notice_rx.recv() => {
                if let Ok(ServerClientNotice::SensorReleased { target_conn_id, sensor, reason }) = notice {
                    if target_conn_id == conn_id {
                        let msg = serde_json::json!({
                            "type": "sensor_released",
                            "sensor": sensor,
                            "reason": reason,
                        })
                        .to_string();
                        if socket.send(Message::Text(msg.into())).await.is_err() {
                            break;
                        }
                    }
                }
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        if let Ok(msg) = serde_json::from_str::<WsInbound>(&text) {
                            match msg {
                                WsInbound::Patch { patch } => {
                                    let mut updated = state.control_tx.borrow().clone();
                                    updated.apply_patch(patch);
                                    let _ = state.control_tx.send(updated);
                                }
                                WsInbound::Action {
                                    action,
                                    arg,
                                    bike_index,
                                } => {
                                    let _ = state
                                        .action_tx
                                        .send(BridgeAction {
                                            kind: action.into_action_kind(bike_index),
                                            arg,
                                        })
                                        .await;
                                }
                                WsInbound::SensorClaim {
                                    sensor,
                                    claimed,
                                    device_name,
                                } => {
                                    let _ = state
                                        .webbt_tx
                                        .send(WebBtSensorEvent::Claim {
                                            conn_id,
                                            sensor,
                                            claimed,
                                            device_name,
                                        })
                                        .await;
                                }
                                WsInbound::SensorReading {
                                    sensor,
                                    connected,
                                    device_name,
                                    power_w,
                                    cadence_rpm,
                                    speed_mps,
                                    heart_rate_bpm,
                                    angle_deg,
                                } => {
                                    let _ = state
                                        .webbt_tx
                                        .send(WebBtSensorEvent::Reading {
                                            conn_id,
                                            sensor,
                                            connected,
                                            device_name,
                                            power_w,
                                            cadence_rpm,
                                            speed_mps,
                                            heart_rate_bpm,
                                            angle_deg,
                                        })
                                        .await;
                                }
                                WsInbound::BleScan { action, filter } => {
                                    let _ = state
                                        .ble_cmd_tx
                                        .send(NativeBleAction::Scan { action, filter })
                                        .await;
                                }
                                WsInbound::NativeConnect {
                                    sensor,
                                    device_id,
                                    device_name,
                                } => {
                                    let _ = state
                                        .ble_cmd_tx
                                        .send(NativeBleAction::NativeConnect {
                                            sensor,
                                            device_id,
                                            device_name,
                                        })
                                        .await;
                                }
                                WsInbound::NativeDisconnect { sensor } => {
                                    let _ = state
                                        .ble_cmd_tx
                                        .send(NativeBleAction::NativeDisconnect { sensor })
                                        .await;
                                }
                                WsInbound::NativeAuto { sensor } => {
                                    let _ = state
                                        .ble_cmd_tx
                                        .send(NativeBleAction::NativeAuto { sensor })
                                        .await;
                                }
                                WsInbound::ReleaseWebbt { sensor } => {
                                    let _ = state
                                        .ble_cmd_tx
                                        .send(NativeBleAction::ReleaseWebbt { sensor })
                                        .await;
                                }
                            }
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    _ => {}
                }
            }
        }
    }

    let _ = state
        .webbt_tx
        .send(WebBtSensorEvent::Disconnected { conn_id })
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routes::SnappedRouteResponse;

    fn default_ctrl() -> ControlState {
        ControlState {
            mock_enabled: true,
            mock_ftms: true,
            mock_hrm: true,
            mock_sterzo: true,
            mock_watts: 200.0,
            mock_cadence: 85.0,
            mock_hr: 140.0,
            mock_steer_deg: 0.0,
            mock_brake: 0.0,
            mock_grade_override: false,
            mock_grade_pct: 0.0,
            rider_weight_kg: 75.0,
            bike_weight_override_kg: None,
            ftp_w: 250.0,
            trainer_difficulty_pct: 100.0,
            slope_scale: 0.5,
            steer_mode: "native".to_string(),
            invert_steer: false,
            steer_deadband_deg: 1.5,
            steer_scale: 1.0,
            autopilot_mode: "road_follower".to_string(),
            units: "metric".to_string(),
            trainer_filter: None,
            hrm_filter: None,
            sterzo_filter: None,
            out_dir: "recordings".to_string(),
            min_distance_m: 50.0,
            web_addr: storage::DEFAULT_WEB_ADDR.to_string(),
        }
    }

    #[test]
    fn apply_patch_supports_granular_and_bulk_mock_flags() {
        let mut ctrl = default_ctrl();

        // Turn off FTMS only.
        ctrl.apply_patch(ControlPatch {
            mock_ftms: Some(false),
            ..Default::default()
        });
        assert!(!ctrl.mock_ftms);
        assert!(ctrl.mock_hrm);
        assert!(ctrl.mock_sterzo);
        assert!(!ctrl.mock_enabled);

        // Bulk enable sets all three.
        ctrl.apply_patch(ControlPatch {
            mock_enabled: Some(false),
            ..Default::default()
        });
        assert!(!ctrl.mock_ftms && !ctrl.mock_hrm && !ctrl.mock_sterzo && !ctrl.mock_enabled);

        // Bulk + specific override in same patch: specific wins.
        ctrl.apply_patch(ControlPatch {
            mock_enabled: Some(true),
            mock_hrm: Some(false),
            ..Default::default()
        });
        assert!(ctrl.mock_ftms);
        assert!(!ctrl.mock_hrm);
        assert!(ctrl.mock_sterzo);
        assert!(!ctrl.mock_enabled);

        // Re-enabling last remaining flag sets mock_enabled true.
        ctrl.apply_patch(ControlPatch {
            mock_hrm: Some(true),
            ..Default::default()
        });
        assert!(ctrl.mock_enabled);
    }

    #[test]
    fn apply_patch_validates_autopilot_mode_and_units() {
        let mut ctrl = default_ctrl();

        ctrl.apply_patch(ControlPatch {
            autopilot_mode: Some("native_ai".to_string()),
            units: Some("imperial".to_string()),
            ..Default::default()
        });
        assert_eq!(ctrl.autopilot_mode, "native_ai");
        assert_eq!(ctrl.units, "imperial");

        // Invalid values are ignored.
        ctrl.apply_patch(ControlPatch {
            autopilot_mode: Some("bogus".to_string()),
            units: Some("furlongs".to_string()),
            ..Default::default()
        });
        assert_eq!(ctrl.autopilot_mode, "native_ai");
        assert_eq!(ctrl.units, "imperial");

        ctrl.apply_patch(ControlPatch {
            autopilot_mode: Some("road_follower".to_string()),
            units: Some("metric".to_string()),
            ..Default::default()
        });
        assert_eq!(ctrl.autopilot_mode, "road_follower");
        assert_eq!(ctrl.units, "metric");
    }

    #[test]
    fn apply_patch_clamps_steer_deadband_and_scale() {
        let mut ctrl = default_ctrl();

        ctrl.apply_patch(ControlPatch {
            steer_deadband_deg: Some(4.5),
            steer_scale: Some(1.6),
            ..Default::default()
        });
        assert_eq!(ctrl.steer_deadband_deg, 4.5);
        assert_eq!(ctrl.steer_scale, 1.6);

        ctrl.apply_patch(ControlPatch {
            steer_deadband_deg: Some(-5.0),
            steer_scale: Some(0.0),
            ..Default::default()
        });
        assert_eq!(ctrl.steer_deadband_deg, 0.0);
        assert_eq!(ctrl.steer_scale, 0.1);

        ctrl.apply_patch(ControlPatch {
            steer_deadband_deg: Some(99.0),
            steer_scale: Some(10.0),
            ..Default::default()
        });
        assert_eq!(ctrl.steer_deadband_deg, 15.0);
        assert_eq!(ctrl.steer_scale, 3.0);
    }

    #[test]
    fn apply_patch_clamps_and_validates_ftp_w() {
        let mut ctrl = default_ctrl();
        assert_eq!(ctrl.ftp_w, 250.0);

        ctrl.apply_patch(ControlPatch {
            ftp_w: Some(315.0),
            ..Default::default()
        });
        assert_eq!(ctrl.ftp_w, 315.0);

        ctrl.apply_patch(ControlPatch {
            ftp_w: Some(10.0),
            ..Default::default()
        });
        assert_eq!(ctrl.ftp_w, 50.0);

        ctrl.apply_patch(ControlPatch {
            ftp_w: Some(2500.0),
            ..Default::default()
        });
        assert_eq!(ctrl.ftp_w, 1000.0);

        // Non-finite values are ignored.
        ctrl.apply_patch(ControlPatch {
            ftp_w: Some(f32::NAN),
            ..Default::default()
        });
        assert_eq!(ctrl.ftp_w, 1000.0);

        ctrl.apply_patch(ControlPatch {
            ftp_w: Some(f32::INFINITY),
            ..Default::default()
        });
        assert_eq!(ctrl.ftp_w, 1000.0);
    }

    #[test]
    fn apply_patch_handles_absent_null_empty_and_trimmed_filters() {
        let mut ctrl = default_ctrl();

        // Absent fields leave existing values intact.
        ctrl.trainer_filter = Some("KICKR".to_string());
        ctrl.hrm_filter = Some("TICKR".to_string());
        ctrl.sterzo_filter = Some("STERZO".to_string());
        let patch: ControlPatch = serde_json::from_str(r#"{"ftp_w":280}"#).unwrap();
        ctrl.apply_patch(patch);
        assert_eq!(ctrl.ftp_w, 280.0);
        assert_eq!(ctrl.trainer_filter.as_deref(), Some("KICKR"));
        assert_eq!(ctrl.hrm_filter.as_deref(), Some("TICKR"));
        assert_eq!(ctrl.sterzo_filter.as_deref(), Some("STERZO"));

        // Explicit empty string clears trainer_filter; explicit null clears hrm_filter;
        // whitespace-trimmed string updates sterzo_filter.
        let patch: ControlPatch = serde_json::from_str(
            r#"{"trainer_filter":"","hrm_filter":null,"sterzo_filter":"  Elite  ","out_dir":"~/rides","min_distance_m":15.5,"web_addr":"127.0.0.1:48080"}"#,
        )
        .unwrap();
        ctrl.apply_patch(patch);
        assert_eq!(ctrl.trainer_filter, None);
        assert_eq!(ctrl.hrm_filter, None);
        assert_eq!(ctrl.sterzo_filter.as_deref(), Some("Elite"));
        assert_eq!(ctrl.out_dir, "~/rides");
        assert_eq!(ctrl.min_distance_m, 15.5);
        assert_eq!(ctrl.web_addr, "127.0.0.1:48080");

        // Empty out_dir/web_addr and negative/NaN min_distance_m are ignored.
        let patch: ControlPatch =
            serde_json::from_str(r#"{"out_dir":"   ","web_addr":"","min_distance_m":-10}"#).unwrap();
        ctrl.apply_patch(patch);
        assert_eq!(ctrl.out_dir, "~/rides");
        assert_eq!(ctrl.web_addr, "127.0.0.1:48080");
        assert_eq!(ctrl.min_distance_m, 0.0);
    }

    #[test]
    fn ws_inbound_deserializes_set_hud_mode_action() {
        let msg: WsInbound =
            serde_json::from_str(r#"{"type":"action","action":"set_hud_mode","arg":2}"#)
                .expect("valid set_hud_mode action");
        match msg {
            WsInbound::Action {
                action,
                arg,
                bike_index,
            } => {
                assert_eq!(action.into_action_kind(bike_index), ActionKind::SetHudMode);
                assert_eq!(arg, 2);
            }
            other => panic!("expected WsInbound::Action, got {other:?}"),
        }
    }

    #[test]
    fn ws_inbound_deserializes_respawn_at_last_pos_action() {
        let msg_default: WsInbound =
            serde_json::from_str(r#"{"type":"action","action":"respawn_at_last_pos"}"#)
                .expect("valid respawn_at_last_pos action");
        match msg_default {
            WsInbound::Action {
                action,
                bike_index,
                ..
            } => {
                assert_eq!(
                    action.into_action_kind(bike_index),
                    ActionKind::RespawnAtLastPos { bike_index: None }
                );
            }
            other => panic!("expected WsInbound::Action, got {other:?}"),
        }

        let msg_with_bike: WsInbound = serde_json::from_str(
            r#"{"type":"action","action":"respawn_at_last_pos","bike_index":3}"#,
        )
        .expect("valid respawn_at_last_pos action with bike_index");
        match msg_with_bike {
            WsInbound::Action {
                action,
                bike_index,
                ..
            } => {
                assert_eq!(
                    action.into_action_kind(bike_index),
                    ActionKind::RespawnAtLastPos {
                        bike_index: Some(3)
                    }
                );
            }
            other => panic!("expected WsInbound::Action, got {other:?}"),
        }
    }

    async fn http_req_with_extra_headers(
        addr: SocketAddr,
        method: &str,
        path: &str,
        body: Option<&str>,
        extra_headers: &[(&str, &str)],
    ) -> (u16, String, String) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let mut extras = String::new();
        for (k, v) in extra_headers {
            extras.push_str(&format!("{k}: {v}\r\n"));
        }
        let req = match body {
            Some(b) => format!(
                "{method} {path} HTTP/1.1\r\nHost: localhost\r\n{extras}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                b.len()
            ),
            None => format!(
                "{method} {path} HTTP/1.1\r\nHost: localhost\r\n{extras}Connection: close\r\n\r\n"
            ),
        };
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).await.unwrap();
        let text = String::from_utf8(raw).unwrap();
        let (head, resp_body) = text.split_once("\r\n\r\n").unwrap();
        let status: u16 = head
            .lines()
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        (status, head.to_string(), resp_body.to_string())
    }

    async fn http_req_with_headers(
        addr: SocketAddr,
        method: &str,
        path: &str,
        body: Option<&str>,
    ) -> (u16, String, String) {
        http_req_with_extra_headers(addr, method, path, body, &[]).await
    }

    async fn http_req(
        addr: SocketAddr,
        method: &str,
        path: &str,
        body: Option<&str>,
    ) -> (u16, String) {
        let (status, _, body) = http_req_with_headers(addr, method, path, body).await;
        (status, body)
    }

    fn make_test_web_state(map_dir: PathBuf, out_dir: PathBuf) -> WebState {
        let ctrl = default_ctrl();
        let (control_tx, _) = watch::channel(ctrl.clone());
        let (plugin_status_tx, _) = watch::channel(PluginDeployStatus::not_bundled());
        let p0 = gtbikevi_protocol::bike_profile(0);
        let snapshot = UiSnapshot {
            game_state: "WAIT".to_string(),
            on_bike: false,
            in_air: false,
            override_enabled: true,
            autopilot: false,
            show_hud: true,
            hud_mode: "full".to_string(),
            bike_model: p0.id.to_string(),
            active_bike_brand: p0.brand.to_string(),
            active_bike_name: p0.name.to_string(),
            active_bike_archetype: p0.archetype.to_string(),
            bike_index: 0,
            effective_bike_weight_kg: p0.weight_kg,
            effective_bike_cda: p0.cda,
            bike_catalog: bike_catalog(),
            plugin_status: PluginDeployStatus::not_bundled(),
            pipe_connected: false,
            trainer_connected: false,
            sterzo_connected: false,
            hr_connected: false,
            ftms_status: DeviceStatus::default(),
            hrm_status: DeviceStatus::default(),
            sterzo_status: DeviceStatus::default(),
            sim_target: SimTargetSnapshot::default(),
            web_clients: 0,
            ble_scan: BleScanSnapshot::default(),
            recording: false,
            power_w: 0.0,
            cadence_rpm: 0.0,
            heart_rate_bpm: 0.0,
            target_speed_kmh: 0.0,
            actual_speed_kmh: 0.0,
            raw_grade_pct: 0.0,
            trainer_grade_pct: 0.0,
            surface_name: "tarmac".to_string(),
            steer_angle_deg: 0.0,
            steer_norm: 0.0,
            distance_m: 0.0,
            elapsed_s: 0,
            trackpoints: 0,
            last_saved_gpx: None,
            last_ride_pos: None,
            config_path: None,
            config_exists: true,
            remote_tunnel: TunnelStatus::default(),
            session_resumed: false,
            pos_x: 0.0,
            pos_y: 0.0,
            heading_rad: 0.0,
            active_route: None,
            history: vec![],
            control: ctrl,
        };
        let (_, snapshot_rx) = watch::channel(snapshot);
        let (action_tx, _) = mpsc::channel(8);
        let (webbt_tx, _) = mpsc::channel(8);
        let (ble_cmd_tx, _) = mpsc::channel(8);
        let (notice_tx, _) = broadcast::channel(8);
        let mut mgr = RouteManager::new(None, map_dir, out_dir);
        mgr.live_track = vec![
            RoutePoint { x: 0.0, y: 0.0, z: 2.0 },
            RoutePoint { x: 250.0, y: 0.0, z: 5.0 },
        ];
        WebState {
            control_tx,
            snapshot_rx,
            action_tx,
            webbt_tx,
            ble_cmd_tx,
            notice_tx,
            ws_clients_count: Arc::new(AtomicUsize::new(0)),
            route_manager: Arc::new(RwLock::new(mgr)),
            route_notify: Arc::new(Notify::new()),
            persist_enabled: false,
            tunnel_manager: Arc::new(TunnelManager::new()),
            tunnel_bin_dir: None,
            local_web_port: Arc::new(AtomicU16::new(47612)),
            embedded_asi: None,
            plugin_status_tx,
        }
    }

    #[tokio::test]
    async fn routes_and_map_rest_endpoints_end_to_end() {
        let state = make_test_web_state(
            PathBuf::from("nonexistent-map-dir"),
            PathBuf::from("nonexistent-out-dir"),
        );
        let app = build_router(PathBuf::from("."), None, state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        // GET /api/map/config returns safe v4 defaults without cached files.
        let (status, body) = http_req(addr, "GET", "/api/map/config", None).await;
        assert_eq!(status, 200);
        let cfg: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(cfg["graph_loaded"], false);
        assert_eq!(cfg["has_basemap"], false);
        assert_eq!(cfg["has_road_meta"], false);
        assert_eq!(cfg["map_sync_status"], "idle");
        assert!(cfg["map_sync_error"].is_null());
        assert_eq!(cfg["tile_versions"]["latest"], "v4");

        // GET /api/map/roads returns empty 5-class payload with Cache-Control when absent.
        let (status, headers, body) = http_req_with_headers(addr, "GET", "/api/map/roads", None).await;
        assert_eq!(status, 200);
        assert!(
            headers.to_ascii_lowercase().contains("cache-control: public, max-age=3600"),
            "missing cache-control header: {headers}"
        );
        let roads: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(roads["has_meta"], false);
        assert_eq!(
            roads["classes"],
            serde_json::json!(["paved", "highway", "dirt", "tunnel", "rail"])
        );
        for cls in ["paved", "highway", "dirt", "tunnel", "rail"] {
            assert_eq!(roads["lines"][cls].as_array().unwrap().len(), 0);
        }

        // GET /api/map/basemap returns 404 when absent.
        let (status, _) = http_req(addr, "GET", "/api/map/basemap", None).await;
        assert_eq!(status, 404);

        // POST /api/routes/snap chord fallback.
        let (status, body) = http_req(
            addr,
            "POST",
            "/api/routes/snap",
            Some(r#"{"anchors":[{"x":0,"y":0,"z":2},{"x":300,"y":0,"z":8}],"loop_route":false}"#),
        )
        .await;
        assert_eq!(status, 200);
        let snapped: SnappedRouteResponse = serde_json::from_str(&body).unwrap();
        assert!(!snapped.snapped_to_graph);
        assert_eq!(snapped.unsnapped_legs, vec![0]);
        assert_eq!(snapped.leg_geom_offsets, vec![0, 1]);
        assert!(snapped.total_distance_m > 300.0);

        // POST /api/routes create.
        let (status, body) = http_req(
            addr,
            "POST",
            "/api/routes",
            Some(r#"{"name":"Beach Sprint","anchors":[{"x":0,"y":0,"z":1},{"x":400,"y":0,"z":5}],"loop_route":false,"reverse":false}"#),
        )
        .await;
        assert_eq!(status, 200);
        let created: RouteDefinition = serde_json::from_str(&body).unwrap();
        assert_eq!(created.id, "beach-sprint");

        // GET /api/routes list omits dense geometry.
        let (status, body) = http_req(addr, "GET", "/api/routes", None).await;
        assert_eq!(status, 200);
        let list: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(list["routes"].as_array().unwrap().len(), 1);
        assert!(list["routes"][0].get("geometry").is_none());

        // GET /api/routes/{id} returns full definition.
        let (status, body) = http_req(addr, "GET", "/api/routes/beach-sprint", None).await;
        assert_eq!(status, 200);
        let loaded: RouteDefinition = serde_json::from_str(&body).unwrap();
        assert_eq!(loaded.geometry.len(), 2);

        // GET /api/routes/{id}/gpx returns GPX 1.1.
        let (status, gpx_xml) = http_req(addr, "GET", "/api/routes/beach-sprint/gpx", None).await;
        assert_eq!(status, 200);
        assert!(gpx_xml.contains("<gpx"));
        assert!(gpx_xml.contains("Beach Sprint"));

        // POST /api/routes/import-gpx round-trips exported GPX.
        let import_body = serde_json::json!({
            "name": "Imported Copy",
            "gpx": gpx_xml,
            "loop_route": true
        })
        .to_string();
        let (status, body) = http_req(addr, "POST", "/api/routes/import-gpx", Some(&import_body)).await;
        assert_eq!(status, 200);
        let imported: RouteDefinition = serde_json::from_str(&body).unwrap();
        assert_eq!(imported.id, "imported-copy");
        assert!(imported.loop_route);

        // POST /api/routes/from-recording converts live_track.
        let (status, body) = http_req(
            addr,
            "POST",
            "/api/routes/from-recording",
            Some(r#"{"name":"Live Snapshot"}"#),
        )
        .await;
        assert_eq!(status, 200);
        let from_live: RouteDefinition = serde_json::from_str(&body).unwrap();
        assert_eq!(from_live.id, "live-snapshot");

        // GET /api/recordings returns empty list when out_dir absent.
        let (status, body) = http_req(addr, "GET", "/api/recordings", None).await;
        assert_eq!(status, 200);
        let recs: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(recs["recordings"].as_array().unwrap().len(), 0);

        // GET /api/ride/trail returns exact live_track points when <= 600.
        let (status, body) = http_req(addr, "GET", "/api/ride/trail", None).await;
        assert_eq!(status, 200);
        let trail: serde_json::Value = serde_json::from_str(&body).unwrap();
        let pts = trail["points"].as_array().unwrap();
        assert_eq!(pts.len(), 2);
        assert_eq!(pts[0], serde_json::json!([0.0, 0.0]));
        assert_eq!(pts[1], serde_json::json!([250.0, 0.0]));

        // GET /api/ride/trail downsamples > 600 points to 600 keeping first & last.
        {
            let mut mgr = state.route_manager.write().await;
            mgr.live_track = (0..1500)
                .map(|i| RoutePoint {
                    x: i as f32,
                    y: (i as f32) * 0.5,
                    z: 0.0,
                })
                .collect();
        }
        let (status, body) = http_req(addr, "GET", "/api/ride/trail", None).await;
        assert_eq!(status, 200);
        let trail: serde_json::Value = serde_json::from_str(&body).unwrap();
        let pts = trail["points"].as_array().unwrap();
        assert_eq!(pts.len(), 600);
        assert_eq!(pts[0], serde_json::json!([0.0, 0.0]));
        assert_eq!(pts[599], serde_json::json!([1499.0, 749.5]));

        // POST /api/routes/activate & /stop.
        let (status, body) = http_req(
            addr,
            "POST",
            "/api/routes/activate",
            Some(r#"{"id":"beach-sprint","reverse":true}"#),
        )
        .await;
        assert_eq!(status, 200);
        let active: ActiveRouteSummary = serde_json::from_str(&body).unwrap();
        assert_eq!(active.id, "beach-sprint");
        assert!(active.reverse);
        assert!(state.route_manager.read().await.active.is_some());

        let (status, _) = http_req(addr, "POST", "/api/routes/stop", Some("{}")).await;
        assert_eq!(status, 200);
        assert!(state.route_manager.read().await.active.is_none());

        // Path traversal rejected.
        let (status, _) = http_req(addr, "GET", "/api/routes/foo..bar", None).await;
        assert_eq!(status, 400);

        // DELETE /api/routes/{id}.
        let (status, _) = http_req(addr, "DELETE", "/api/routes/beach-sprint", None).await;
        assert_eq!(status, 200);
        let (status, _) = http_req(addr, "GET", "/api/routes/beach-sprint", None).await;
        assert_eq!(status, 404);

        server.abort();
    }

    #[tokio::test]
    async fn map_roads_and_surface_breakdown_roundtrip() {
        use gtbikevi_physics::{RoadGraph, ROAD_CLASS_DIRT, ROAD_CLASS_HIGHWAY, ROAD_CLASS_PAVED};

        let state = make_test_web_state(
            PathBuf::from("nonexistent-map-dir"),
            PathBuf::from("nonexistent-out-dir"),
        );
        {
            let g = RoadGraph::from_raw_nodes(
                vec![
                    (0.0, 0.0, 0.0, vec![1 << 1]),
                    (100.0, 0.0, 0.0, vec![0 << 1, 2 << 1]),
                    (200.0, 0.0, 0.0, vec![1 << 1]),
                ],
                vec![],
            )
            .unwrap()
            .with_node_classes(vec![ROAD_CLASS_HIGHWAY, ROAD_CLASS_HIGHWAY, ROAD_CLASS_DIRT]);
            let mut mgr = state.route_manager.write().await;
            mgr.road_graph = Some(Arc::new(g));
        }

        let app = build_router(PathBuf::from("."), None, state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        // GET /api/map/config reflects graph_has_meta == true.
        let (status, body) = http_req(addr, "GET", "/api/map/config", None).await;
        assert_eq!(status, 200);
        let cfg: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(cfg["graph_loaded"], true);
        assert_eq!(cfg["has_road_meta"], true);

        // GET /api/map/roads returns polylines grouped by class and caches serialized JSON.
        let (status, headers, body) = http_req_with_headers(addr, "GET", "/api/map/roads", None).await;
        assert_eq!(status, 200);
        assert!(headers.to_ascii_lowercase().contains("cache-control: public, max-age=3600"));
        let roads: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(roads["has_meta"], true);
        assert_eq!(roads["lines"]["highway"].as_array().unwrap().len(), 1);
        assert_eq!(roads["lines"]["dirt"].as_array().unwrap().len(), 1);
        assert_eq!(roads["lines"]["paved"].as_array().unwrap().len(), 0);
        assert!(state.route_manager.read().await.roads_json_cache.get().is_some());

        // Second request hits the cache identically.
        let (status2, _, body2) = http_req_with_headers(addr, "GET", "/api/map/roads", None).await;
        assert_eq!(status2, 200);
        assert_eq!(body2, body);

        // POST /api/routes with snapped anchors persists surface & surface_spans.
        let (status, body) = http_req(
            addr,
            "POST",
            "/api/routes",
            Some(r#"{"name":"Mixed Surface","anchors":[{"x":0,"y":0},{"x":200,"y":0}],"loop_route":false}"#),
        )
        .await;
        assert_eq!(status, 200);
        let created: RouteDefinition = serde_json::from_str(&body).unwrap();
        assert!((created.surface.highway_m - 100.0).abs() < 1e-3);
        assert!((created.surface.dirt_m - 100.0).abs() < 1e-3);
        assert_eq!(created.surface_spans.len(), 2);

        // POST /api/routes with explicit geometry preserves caller-provided surface & surface_spans.
        let (status, body) = http_req(
            addr,
            "POST",
            "/api/routes",
            Some(
                r#"{"name":"Custom Surface","geometry":[{"x":0,"y":0,"z":0},{"x":150,"y":0,"z":0}],"surface":{"paved_m":50,"highway_m":0,"dirt_m":100,"tunnel_m":0,"rail_m":0},"surface_spans":[{"start_m":0,"end_m":50,"class":0},{"start_m":50,"end_m":150,"class":2}]}"#,
            ),
        )
        .await;
        assert_eq!(status, 200);
        let custom: RouteDefinition = serde_json::from_str(&body).unwrap();
        assert!((custom.surface.paved_m - 50.0).abs() < 1e-3);
        assert!((custom.surface.dirt_m - 100.0).abs() < 1e-3);
        assert_eq!(custom.surface_spans[0].class, ROAD_CLASS_PAVED);
        assert_eq!(custom.surface_spans[1].class, ROAD_CLASS_DIRT);

        // GET /api/routes returns RouteSummary with surface breakdown populated.
        let (status, body) = http_req(addr, "GET", "/api/routes", None).await;
        assert_eq!(status, 200);
        let list: serde_json::Value = serde_json::from_str(&body).unwrap();
        let routes = list["routes"].as_array().unwrap();
        let mixed = routes.iter().find(|r| r["id"] == "mixed-surface").unwrap();
        assert_eq!(mixed["surface"]["highway_m"], 100.0);
        assert_eq!(mixed["surface"]["dirt_m"], 100.0);
        let custom_s = routes.iter().find(|r| r["id"] == "custom-surface").unwrap();
        assert_eq!(custom_s["surface"]["paved_m"], 50.0);
        assert_eq!(custom_s["surface"]["dirt_m"], 100.0);

        // POST /api/routes/snap propagates leg_geom_offsets, snapped_to_graph, and unsnapped_legs.
        let (status, body) = http_req(
            addr,
            "POST",
            "/api/routes/snap",
            Some(r#"{"anchors":[{"x":0,"y":0},{"x":200,"y":0}],"loop_route":false}"#),
        )
        .await;
        assert_eq!(status, 200);
        let ok_snap: SnappedRouteResponse = serde_json::from_str(&body).unwrap();
        assert!(ok_snap.snapped_to_graph);
        assert!(ok_snap.unsnapped_legs.is_empty());
        assert_eq!(ok_snap.leg_geom_offsets, vec![0, 2]);

        let (status, body) = http_req(
            addr,
            "POST",
            "/api/routes/snap",
            Some(r#"{"anchors":[{"x":0,"y":0},{"x":5000,"y":5000}],"loop_route":false}"#),
        )
        .await;
        assert_eq!(status, 200);
        let miss_snap: SnappedRouteResponse = serde_json::from_str(&body).unwrap();
        assert!(!miss_snap.snapped_to_graph);
        assert_eq!(miss_snap.unsnapped_legs, vec![0]);
        assert!(miss_snap.surface.is_empty());

        server.abort();
    }

    #[test]
    fn apply_patch_handles_bike_weight_override_clearing_and_clamping() {
        let mut ctrl = default_ctrl();
        assert_eq!(ctrl.bike_weight_override_kg, None);

        // Absent field leaves existing override untouched.
        let p: ControlPatch = serde_json::from_str(r#"{"bike_weight_override_kg":8.5}"#).unwrap();
        ctrl.apply_patch(p);
        assert_eq!(ctrl.bike_weight_override_kg, Some(8.5));

        let p: ControlPatch = serde_json::from_str(r#"{"ftp_w":260}"#).unwrap();
        ctrl.apply_patch(p);
        assert_eq!(ctrl.bike_weight_override_kg, Some(8.5));

        // Positive finite values clamp to 3.0..=40.0.
        let p: ControlPatch = serde_json::from_str(r#"{"bike_weight_override_kg":1.2}"#).unwrap();
        ctrl.apply_patch(p);
        assert_eq!(ctrl.bike_weight_override_kg, Some(3.0));

        let p: ControlPatch = serde_json::from_str(r#"{"bike_weight_override_kg":55.0}"#).unwrap();
        ctrl.apply_patch(p);
        assert_eq!(ctrl.bike_weight_override_kg, Some(40.0));

        // 0 or negative clears override to None.
        let p: ControlPatch = serde_json::from_str(r#"{"bike_weight_override_kg":0}"#).unwrap();
        ctrl.apply_patch(p);
        assert_eq!(ctrl.bike_weight_override_kg, None);

        let p: ControlPatch = serde_json::from_str(r#"{"bike_weight_override_kg":9.0}"#).unwrap();
        ctrl.apply_patch(p);
        assert_eq!(ctrl.bike_weight_override_kg, Some(9.0));

        let p: ControlPatch = serde_json::from_str(r#"{"bike_weight_override_kg":-3.5}"#).unwrap();
        ctrl.apply_patch(p);
        assert_eq!(ctrl.bike_weight_override_kg, None);

        // JSON null clears override to None.
        let p: ControlPatch = serde_json::from_str(r#"{"bike_weight_override_kg":10.5}"#).unwrap();
        ctrl.apply_patch(p);
        assert_eq!(ctrl.bike_weight_override_kg, Some(10.5));

        let p: ControlPatch = serde_json::from_str(r#"{"bike_weight_override_kg":null}"#).unwrap();
        ctrl.apply_patch(p);
        assert_eq!(ctrl.bike_weight_override_kg, None);

        // Non-finite values are ignored.
        ctrl.apply_patch(ControlPatch {
            bike_weight_override_kg: Some(Some(12.0)),
            ..Default::default()
        });
        ctrl.apply_patch(ControlPatch {
            bike_weight_override_kg: Some(Some(f32::NAN)),
            ..Default::default()
        });
        assert_eq!(ctrl.bike_weight_override_kg, Some(12.0));
    }

    #[test]
    fn ws_inbound_deserializes_confirm_profile_action() {
        let msg: WsInbound =
            serde_json::from_str(r#"{"type":"action","action":"confirm_profile"}"#)
                .expect("valid confirm_profile action");
        match msg {
            WsInbound::Action {
                action, bike_index, ..
            } => {
                assert_eq!(action.into_action_kind(bike_index), ActionKind::ConfirmProfile);
            }
            other => panic!("expected WsInbound::Action, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn tunnel_auth_middleware_enforces_token_and_cookie_for_cf_requests() {
        let state = make_test_web_state(
            PathBuf::from("nonexistent-map-dir"),
            PathBuf::from("nonexistent-out-dir"),
        );
        let secret = "0123456789abcdef0123456789abcdef";
        state.tunnel_manager.set_token_for_test(Some(secret.to_string()));

        let app = build_router(PathBuf::from("."), None, state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        // Local / LAN / Tailscale request (no Cloudflare headers) bypasses auth completely.
        let (status, _, body) = http_req_with_extra_headers(
            addr,
            "GET",
            "/api/state",
            None,
            &[("X-Tailscale-User", "rider")],
        )
        .await;
        assert_eq!(status, 200);
        let snap: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(snap["effective_bike_weight_kg"], 7.5);
        assert_eq!(snap["active_bike_brand"], "Endurex");
        assert_eq!(snap["active_bike_name"], "Aerobike");
        assert_eq!(snap["active_bike_archetype"], "Road");
        assert!((snap["effective_bike_cda"].as_f64().unwrap() - 0.36).abs() < 1e-5);
        assert_eq!(snap["bike_catalog"].as_array().unwrap().len(), 5);
        assert_eq!(snap["plugin_status"]["status"], "not_bundled");
        assert_eq!(snap["config_exists"], true);

        // Cloudflare-proxied request without token or cookie -> 401 Unauthorized.
        let (status, _, body) = http_req_with_extra_headers(
            addr,
            "GET",
            "/api/state",
            None,
            &[("Cf-Connecting-Ip", "203.0.113.10")],
        )
        .await;
        assert_eq!(status, 401);
        assert_eq!(body, "Unauthorized");

        // CF-Ray header alone also triggers auth.
        let (status, _, _) = http_req_with_extra_headers(
            addr,
            "GET",
            "/api/state",
            None,
            &[("CF-Ray", "deadbeef-SJC")],
        )
        .await;
        assert_eq!(status, 401);

        // Wrong ?token= -> 401.
        let (status, _, _) = http_req_with_extra_headers(
            addr,
            "GET",
            "/?token=wrongtoken",
            None,
            &[("Cf-Connecting-Ip", "203.0.113.10")],
        )
        .await;
        assert_eq!(status, 401);

        // Matching ?token= -> 302 redirect to / with HttpOnly; Secure; SameSite=Lax cookie.
        let (status, headers, _) = http_req_with_extra_headers(
            addr,
            "GET",
            &format!("/?token={secret}"),
            None,
            &[("Cf-Connecting-Ip", "203.0.113.10")],
        )
        .await;
        assert_eq!(status, 302);
        let lower_headers = headers.to_ascii_lowercase();
        assert!(lower_headers.contains("location: /"), "headers: {headers}");
        assert!(
            lower_headers.contains(&format!(
                "set-cookie: gtbikevi_session={secret}; httponly; secure; samesite=lax; path=/"
            )),
            "headers: {headers}"
        );

        // Matching session cookie -> passes straight through to API.
        let (status, _, _) = http_req_with_extra_headers(
            addr,
            "GET",
            "/api/state",
            None,
            &[
                ("Cf-Connecting-Ip", "203.0.113.10"),
                ("Cookie", &format!("other=1; gtbikevi_session={secret}")),
            ],
        )
        .await;
        assert_eq!(status, 200);

        // Wrong session cookie -> 401.
        let (status, _, _) = http_req_with_extra_headers(
            addr,
            "GET",
            "/api/state",
            None,
            &[
                ("CF-Ray", "deadbeef-SJC"),
                ("Cookie", "gtbikevi_session=bad"),
            ],
        )
        .await;
        assert_eq!(status, 401);

        server.abort();
    }

    #[tokio::test]
    async fn map_sync_tunnel_and_confirm_endpoints_respect_ephemeral_and_guards() {
        let mut state = make_test_web_state(
            PathBuf::from("nonexistent-map-dir"),
            PathBuf::from("nonexistent-out-dir"),
        );
        // Ephemeral mode (--no-config / --sim-native-ble): persist_enabled = false.
        let app = build_router(PathBuf::from("."), None, state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let (status, _) = http_req(addr, "POST", "/api/map/sync", None).await;
        assert_eq!(status, 400);

        let (status, _) = http_req(addr, "POST", "/api/tunnel/start", None).await;
        assert_eq!(status, 400);

        let (status, body) = http_req(addr, "GET", "/api/tunnel/status", None).await;
        assert_eq!(status, 200);
        let t: TunnelStatus = serde_json::from_str(&body).unwrap();
        assert_eq!(t.state, "off");

        let (status, body) = http_req(addr, "POST", "/api/tunnel/stop", None).await;
        assert_eq!(status, 200);
        let t: TunnelStatus = serde_json::from_str(&body).unwrap();
        assert_eq!(t.state, "off");

        let (status, body) = http_req(addr, "POST", "/api/config/confirm", None).await;
        assert_eq!(status, 200);
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["config_exists"], true);

        server.abort();

        // When persist_enabled = true and already syncing, POST /api/map/sync returns 202 without spawning another.
        let (action_tx, mut action_rx) = mpsc::channel(8);
        state.persist_enabled = true;
        state.action_tx = action_tx;
        state.route_manager.write().await.map_sync_status = "syncing".to_string();

        let app2 = build_router(PathBuf::from("."), None, state);
        let listener2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr2 = listener2.local_addr().unwrap();
        let server2 = tokio::spawn(async move {
            axum::serve(listener2, app2).await.unwrap();
        });

        let (status, body) = http_req(addr2, "POST", "/api/map/sync", Some(r#"{"force":true}"#)).await;
        assert_eq!(status, 202);
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["status"], "syncing");

        let (status, _) = http_req(addr2, "POST", "/api/config/confirm", None).await;
        assert_eq!(status, 200);
        let act = action_rx.try_recv().expect("ConfirmProfile action sent");
        assert_eq!(act.kind, ActionKind::ConfirmProfile);

        server2.abort();
    }

    fn fake_embedded_lookup(path: &str) -> Option<(&'static [u8], &'static str)> {
        match path {
            "index.html" => Some((b"<!doctype html><title>Embedded</title>", "text/html; charset=utf-8")),
            "styles.css" => Some((b"body{color:#fff}", "text/css; charset=utf-8")),
            _ => None,
        }
    }

    #[tokio::test]
    async fn embedded_web_fallback_and_disk_priority() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp_root = std::env::temp_dir().join(format!(
            "gtbikevi_web_embed_test_{}_{nanos}",
            std::process::id()
        ));
        let absent_dir = tmp_root.join("no-web-here");
        let state = make_test_web_state(tmp_root.join("map"), tmp_root.join("out"));

        // Absent disk web_dir -> falls back to embedded assets.
        let app = build_router(absent_dir, Some(fake_embedded_lookup), state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let (status, headers, body) = http_req_with_headers(addr, "GET", "/", None).await;
        assert_eq!(status, 200);
        assert!(headers.to_ascii_lowercase().contains("content-type: text/html"));
        assert!(headers.to_ascii_lowercase().contains("cache-control: no-cache"));
        assert!(body.contains("Embedded"));

        let (status, headers, body) = http_req_with_headers(addr, "GET", "/styles.css", None).await;
        assert_eq!(status, 200);
        assert!(headers.to_ascii_lowercase().contains("content-type: text/css"));
        assert!(headers.to_ascii_lowercase().contains("cache-control: public, max-age=3600"));
        assert_eq!(body, "body{color:#fff}");

        let (status, _) = http_req(addr, "GET", "/missing.js", None).await;
        assert_eq!(status, 404);
        let (status, _) = http_req(addr, "GET", "/../secret.txt", None).await;
        assert_eq!(status, 404);
        server.abort();

        // Present disk web_dir with index.html -> serves from disk, NOT embedded.
        let disk_dir = tmp_root.join("disk-web");
        fs::create_dir_all(&disk_dir).unwrap();
        fs::write(disk_dir.join("index.html"), "<!doctype html><title>Disk</title>").unwrap();
        let app2 = build_router(disk_dir, Some(fake_embedded_lookup), state);
        let listener2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr2 = listener2.local_addr().unwrap();
        let server2 = tokio::spawn(async move {
            axum::serve(listener2, app2).await.unwrap();
        });

        let (status, body) = http_req(addr2, "GET", "/", None).await;
        assert_eq!(status, 200);
        assert!(body.contains("Disk"));
        server2.abort();

        let _ = fs::remove_dir_all(&tmp_root);
    }

    #[tokio::test]
    async fn plugin_status_and_install_endpoints_work() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp_mods = std::env::temp_dir().join(format!(
            "gtbikevi_web_plugin_test_{}_{nanos}",
            std::process::id()
        ));

        // Not bundled -> GET returns not_bundled, POST returns 400.
        let unbundled = make_test_web_state(tmp_mods.join("map"), tmp_mods.join("out"));
        let app = build_router(PathBuf::from("nonexistent"), None, unbundled);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let (status, body) = http_req(addr, "GET", "/api/plugin/status", None).await;
        assert_eq!(status, 200);
        let ps: PluginDeployStatus = serde_json::from_str(&body).unwrap();
        assert!(!ps.embedded_available);
        assert_eq!(ps.status, "not_bundled");

        let (status, _) = http_req(addr, "POST", "/api/plugin/install", Some("{}")).await;
        assert_eq!(status, 400);
        server.abort();

        // Bundled -> POST installs atomically to specified mods_dir and updates watch channel.
        static FAKE_ASI: &[u8] = b"FAKE-GTBIKEVI-ASI-PAYLOAD";
        let mut bundled = make_test_web_state(tmp_mods.join("map"), tmp_mods.join("out"));
        let status_rx = bundled.plugin_status_tx.subscribe();
        bundled.embedded_asi = Some(FAKE_ASI);

        let app2 = build_router(PathBuf::from("nonexistent"), None, bundled);
        let listener2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr2 = listener2.local_addr().unwrap();
        let server2 = tokio::spawn(async move {
            axum::serve(listener2, app2).await.unwrap();
        });

        let body_json = serde_json::json!({ "mods_dir": tmp_mods }).to_string();
        let (status, body) = http_req(addr2, "POST", "/api/plugin/install", Some(&body_json)).await;
        assert_eq!(status, 200);
        let ps: PluginDeployStatus = serde_json::from_str(&body).unwrap();
        assert!(ps.embedded_available);
        assert_eq!(ps.status, "up_to_date");
        assert_eq!(status_rx.borrow().status, "up_to_date");
        assert_eq!(fs::read(tmp_mods.join("GTBikeVI.asi")).unwrap(), FAKE_ASI);

        server2.abort();
        let _ = fs::remove_dir_all(&tmp_mods);
    }
}
