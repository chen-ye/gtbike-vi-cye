//! Embedded HTTP + WebSocket server for the GTBikeVI companion Web UI.

mod auth;
mod routes_api;
mod ws;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU16, AtomicUsize, Ordering};
use std::sync::Arc;

use axum::extract::DefaultBodyLimit;
use axum::http::{header, StatusCode};
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc, oneshot, watch, Notify, RwLock};
use tower_http::services::ServeDir;

use crate::config::{ControlState, GameState};
use crate::plugin_deploy::PluginDeployStatus;
use crate::routes::{ActiveRouteSummary, RouteManager};
use crate::sensors::{
    BleScanSnapshot, DeviceStatus, NativeBleAction, ServerClientNotice, SimTargetSnapshot,
    WebBtSensorEvent,
};
use crate::tunnel::{TunnelManager, TunnelStatus};
use crate::AutostartBridge;

/// Lookup function for runtime web assets compiled into the binary (e.g. `GTBikeVI.exe`).
pub type EmbeddedAssetLookup = fn(&str) -> Option<(&'static [u8], &'static str)>;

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
pub(super) enum ActionWireKind {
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
    pub(super) fn into_action_kind(self, bike_index: Option<u8>) -> ActionKind {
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
    pub distance_m: f32,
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
    pub game_state: GameState,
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
    pub autostart_supported: bool,
    pub autostart_enabled: bool,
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
    pub elev_m: f32,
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
    pub autostart: Option<Arc<dyn AutostartBridge>>,
    pub autostart_enabled_tx: watch::Sender<bool>,
}

fn static_cache_control(raw_path: &str) -> &'static str {
    let trimmed = raw_path.trim_start_matches('/');
    if trimmed.starts_with("node_modules/") || trimmed.starts_with("assets/glyphs/") {
        "public, max-age=3600"
    } else {
        "no-cache"
    }
}

async fn static_cache_control_middleware(
    req: axum::http::Request<axum::body::Body>,
    next: middleware::Next,
) -> Response {
    let path = req.uri().path().to_string();
    let is_static = !path.starts_with("/api/") && path != "/ws";
    let mut res = next.run(req).await;
    if is_static && !res.headers().contains_key(header::CACHE_CONTROL) {
        res.headers_mut().insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static(static_cache_control(&path)),
        );
    }
    res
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
        let cache_control = static_cache_control(&key);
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
        .route("/api/state", get(routes_api::get_state))
        .route("/api/control", post(routes_api::post_control))
        .route("/api/action", post(routes_api::post_action))
        .route("/api/config/confirm", post(routes_api::post_confirm_config))
        .route("/api/plugin/status", get(routes_api::get_plugin_status))
        .route("/api/plugin/install", post(routes_api::post_plugin_install))
        .route(
            "/api/desktop/autostart",
            get(routes_api::get_desktop_autostart).post(routes_api::post_desktop_autostart),
        )
        .route("/api/tunnel/status", get(routes_api::get_tunnel_status))
        .route("/api/tunnel/start", post(routes_api::post_tunnel_start))
        .route("/api/tunnel/stop", post(routes_api::post_tunnel_stop))
        .route("/api/map/config", get(routes_api::get_map_config))
        .route("/api/map/sync", post(routes_api::post_map_sync))
        .route("/api/map/basemap", get(routes_api::get_map_basemap))
        .route("/api/map/roads", get(routes_api::get_map_roads))
        .route("/api/map/regions", get(routes_api::get_map_regions))
        .route("/api/map/landmarks", get(routes_api::get_map_landmarks))
        .route("/api/map/shields", get(routes_api::get_map_shields))
        .route(
            "/api/routes",
            get(routes_api::get_routes)
                .post(routes_api::post_save_route)
                .layer(DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route(
            "/api/routes/snap",
            post(routes_api::post_snap_route).layer(DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route(
            "/api/routes/import-gpx",
            post(routes_api::post_import_gpx).layer(DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route(
            "/api/routes/from-recording",
            post(routes_api::post_route_from_recording),
        )
        .route("/api/routes/activate", post(routes_api::post_activate_route))
        .route("/api/routes/stop", post(routes_api::post_stop_route))
        .route(
            "/api/routes/{id}",
            get(routes_api::get_route_by_id)
                .put(routes_api::put_save_route)
                .delete(routes_api::delete_route_by_id)
                .layer(DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route("/api/routes/{id}/gpx", get(routes_api::get_route_gpx))
        .route("/api/recordings", get(routes_api::get_recordings))
        .route("/api/ride/trail", get(routes_api::get_ride_trail))
        .route("/ws", get(ws::ws_handler));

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
        .layer(middleware::from_fn(static_cache_control_middleware))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth::tunnel_auth_middleware,
        ))
        .with_state(state)
}

pub async fn run_web_server(
    addr: SocketAddr,
    web_dir: PathBuf,
    embedded_web: Option<EmbeddedAssetLookup>,
    state: WebState,
    ready_tx: Option<oneshot::Sender<SocketAddr>>,
) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let bound_addr = listener.local_addr()?;
    state
        .local_web_port
        .store(bound_addr.port(), Ordering::Relaxed);
    if let Some(tx) = ready_tx {
        let _ = tx.send(bound_addr);
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::Mutex;

    use gtbikevi_physics::{RouteDefinition, RoutePoint};

    use crate::config::{AutopilotMode, MockSensors, PersistedConfig};
    use crate::map_sync::{HIGHWAY_SHIELDS_FILE, LANDMARKS_FILE, REGIONS_FILE};
    use crate::routes::{MapGraphState, SnappedRouteResponse};
    use crate::web::ws::WsInbound;

    struct FakeAutostart(Mutex<bool>);

    impl AutostartBridge for FakeAutostart {
        fn is_enabled(&self) -> anyhow::Result<bool> {
            Ok(*self.0.lock().unwrap())
        }

        fn set_enabled(&self, enabled: bool) -> anyhow::Result<bool> {
            *self.0.lock().unwrap() = enabled;
            Ok(enabled)
        }
    }

    fn default_ctrl() -> ControlState {
        ControlState {
            mock: MockSensors {
                mock_ftms: true,
                mock_hrm: true,
                mock_sterzo: true,
                ..Default::default()
            },
            persisted: PersistedConfig {
                autopilot_mode: AutopilotMode::RoadFollower,
                ..Default::default()
            },
        }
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
                action, bike_index, ..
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
                action, bike_index, ..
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

    #[test]
    fn ws_inbound_deserializes_confirm_profile_action() {
        let msg: WsInbound =
            serde_json::from_str(r#"{"type":"action","action":"confirm_profile"}"#)
                .expect("valid confirm_profile action");
        match msg {
            WsInbound::Action {
                action, bike_index, ..
            } => {
                assert_eq!(
                    action.into_action_kind(bike_index),
                    ActionKind::ConfirmProfile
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
        let (autostart_enabled_tx, _) = watch::channel(false);
        let p0 = gtbikevi_protocol::bike_profile(0);
        let snapshot = UiSnapshot {
            game_state: GameState::Wait,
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
            autostart_supported: false,
            autostart_enabled: false,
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
            elev_m: 0.0,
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
            RoutePoint {
                x: 0.0,
                y: 0.0,
                z: 2.0,
            },
            RoutePoint {
                x: 250.0,
                y: 0.0,
                z: 5.0,
            },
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
            autostart: None,
            autostart_enabled_tx,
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

        let (status, body) = http_req(addr, "GET", "/api/map/config", None).await;
        assert_eq!(status, 200);
        let cfg: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(cfg["graph_loaded"], false);
        assert_eq!(cfg["graph_loading"], false);
        assert_eq!(cfg["graph_source"], "none");
        assert_eq!(cfg["has_basemap"], false);
        assert_eq!(cfg["has_road_meta"], false);
        assert_eq!(cfg["has_bike_meta"], false);
        assert!(cfg["can_build_local_graph"].is_boolean());
        assert_eq!(cfg["has_landmarks"], false);
        assert_eq!(cfg["has_shields"], false);
        assert_eq!(cfg["map_sync_status"], "idle");
        assert!(cfg["map_sync_error"].is_null());
        assert_eq!(cfg["tile_versions"]["latest"], "v4");

        // New cached JSON array endpoints return [] with no-store when missing.
        for path in ["/api/map/regions", "/api/map/landmarks", "/api/map/shields"] {
            let (st, hdrs, b) = http_req_with_headers(addr, "GET", path, None).await;
            assert_eq!(st, 200);
            assert!(hdrs.to_ascii_lowercase().contains("cache-control: no-store"));
            assert_eq!(b, "[]");
        }

        let (status, headers, body) =
            http_req_with_headers(addr, "GET", "/api/map/roads", None).await;
        assert_eq!(status, 200);
        assert!(
            headers
                .to_ascii_lowercase()
                .contains("cache-control: public, max-age=3600"),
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
        assert_eq!(roads["bike"]["bike_lane"].as_array().unwrap().len(), 0);
        assert_eq!(roads["bike"]["paved_path"].as_array().unwrap().len(), 0);
        assert_eq!(roads["bike"]["unpaved_trail"].as_array().unwrap().len(), 0);
        assert_eq!(roads["bike"]["downhill_routes"].as_array().unwrap().len(), 0);
        assert_eq!(roads["hazards"]["derelict_spans"].as_array().unwrap().len(), 0);
        assert_eq!(roads["hazards"]["drawbridges"].as_array().unwrap().len(), 0);
        assert_eq!(roads["hazards"]["stunt_jumps"].as_array().unwrap().len(), 0);

        let (status, _) = http_req(addr, "GET", "/api/map/basemap", None).await;
        assert_eq!(status, 404);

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

        let (status, body) = http_req(addr, "GET", "/api/routes", None).await;
        assert_eq!(status, 200);
        let list: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(list["routes"].as_array().unwrap().len(), 1);
        assert!(list["routes"][0].get("geometry").is_none());

        let (status, body) = http_req(addr, "GET", "/api/routes/beach-sprint", None).await;
        assert_eq!(status, 200);
        let loaded: RouteDefinition = serde_json::from_str(&body).unwrap();
        assert_eq!(loaded.geometry.len(), 2);

        let (status, gpx_xml) = http_req(addr, "GET", "/api/routes/beach-sprint/gpx", None).await;
        assert_eq!(status, 200);
        assert!(gpx_xml.contains("<gpx"));
        assert!(gpx_xml.contains("Beach Sprint"));

        let import_body = serde_json::json!({
            "name": "Imported Copy",
            "gpx": gpx_xml,
            "loop_route": true
        })
        .to_string();
        let (status, body) =
            http_req(addr, "POST", "/api/routes/import-gpx", Some(&import_body)).await;
        assert_eq!(status, 200);
        let imported: RouteDefinition = serde_json::from_str(&body).unwrap();
        assert_eq!(imported.id, "imported-copy");
        assert!(imported.loop_route);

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

        let (status, body) = http_req(addr, "GET", "/api/recordings", None).await;
        assert_eq!(status, 200);
        let recs: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(recs["recordings"].as_array().unwrap().len(), 0);

        let (status, body) = http_req(addr, "GET", "/api/ride/trail", None).await;
        assert_eq!(status, 200);
        let trail: serde_json::Value = serde_json::from_str(&body).unwrap();
        let pts = trail["points"].as_array().unwrap();
        assert_eq!(pts.len(), 2);
        assert_eq!(pts[0], serde_json::json!([0.0, 0.0]));
        assert_eq!(pts[1], serde_json::json!([250.0, 0.0]));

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

        let (status, _) = http_req(addr, "GET", "/api/routes/foo..bar", None).await;
        assert_eq!(status, 400);

        let (status, _) = http_req(addr, "DELETE", "/api/routes/beach-sprint", None).await;
        assert_eq!(status, 200);
        let (status, _) = http_req(addr, "GET", "/api/routes/beach-sprint", None).await;
        assert_eq!(status, 404);

        server.abort();
    }

    #[tokio::test]
    async fn map_cached_regions_landmarks_and_shields_serve_with_cache_header() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let map_dir = std::env::temp_dir().join(format!(
            "gtbikevi_map_assets_test_{}_{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&map_dir).unwrap();
        fs::write(map_dir.join(REGIONS_FILE), r#"[{"name":"Vice City"}]"#).unwrap();
        fs::write(
            map_dir.join(LANDMARKS_FILE),
            r#"[{"id":"a","name":"Pier","category":"native_waink_landmarks","x":1,"y":2,"z":3}]"#,
        )
        .unwrap();
        fs::write(
            map_dir.join(HIGHWAY_SHIELDS_FILE),
            r#"[{"ref":"I-97","kind":"interstate","x":-100,"y":200}]"#,
        )
        .unwrap();

        let state = make_test_web_state(map_dir.clone(), map_dir.join("out"));
        let app = build_router(PathBuf::from("."), None, state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let (st, body) = http_req(addr, "GET", "/api/map/config", None).await;
        assert_eq!(st, 200);
        let cfg: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(cfg["has_landmarks"], true);
        assert_eq!(cfg["has_shields"], true);

        for (path, expected_substr) in [
            ("/api/map/regions", "Vice City"),
            ("/api/map/landmarks", "Pier"),
            ("/api/map/shields", "I-97"),
        ] {
            let (st, hdrs, b) = http_req_with_headers(addr, "GET", path, None).await;
            assert_eq!(st, 200);
            assert!(hdrs
                .to_ascii_lowercase()
                .contains("cache-control: public, max-age=3600"));
            assert!(b.contains(expected_substr), "{path} body={b}");
        }

        server.abort();
        let _ = fs::remove_dir_all(&map_dir);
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
            mgr.set_graph_ready(Arc::new(g));
        }

        let app = build_router(PathBuf::from("."), None, state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let (status, body) = http_req(addr, "GET", "/api/map/config", None).await;
        assert_eq!(status, 200);
        let cfg: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(cfg["graph_loaded"], true);
        assert_eq!(cfg["graph_source"], "gtavimap");
        assert_eq!(cfg["has_road_meta"], true);
        assert_eq!(cfg["has_bike_meta"], false);

        let (status, headers, body) =
            http_req_with_headers(addr, "GET", "/api/map/roads", None).await;
        assert_eq!(status, 200);
        assert!(headers
            .to_ascii_lowercase()
            .contains("cache-control: public, max-age=3600"));
        let roads: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(roads["has_meta"], true);
        assert_eq!(roads["lines"]["highway"].as_array().unwrap().len(), 1);
        assert_eq!(roads["lines"]["dirt"].as_array().unwrap().len(), 1);
        assert_eq!(roads["lines"]["paved"].as_array().unwrap().len(), 0);
        assert!(state
            .route_manager
            .read()
            .await
            .roads_json_cache
            .read()
            .unwrap()
            .is_some());

        let (status2, _, body2) = http_req_with_headers(addr, "GET", "/api/map/roads", None).await;
        assert_eq!(status2, 200);
        assert_eq!(body2, body);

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

        let (status, body) = http_req(addr, "GET", "/api/routes", None).await;
        assert_eq!(status, 200);
        let list: serde_json::Value = serde_json::from_str(&body).unwrap();
        let routes = list["routes"].as_array().unwrap();
        let mixed = routes.iter().find(|r| r["id"] == "mixed-surface").unwrap();
        assert_eq!(mixed["surface"]["highway_m"], 100.0);
        assert_eq!(mixed["surface"]["dirt_m"], 100.0);
        let custom_s = routes
            .iter()
            .find(|r| r["id"] == "custom-surface")
            .unwrap();
        assert_eq!(custom_s["surface"]["paved_m"], 50.0);
        assert_eq!(custom_s["surface"]["dirt_m"], 100.0);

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

        // Swapping in a new local v2 graph immediately refreshes /api/map/roads and warnings!
        {
            use gtbikevi_physics::{FLAG_DERELICT_SPAN, FLAG_HAS_BIKE_LANE, FLAG_ROAD_STREET};
            let g2_json = r#"{"regions":{"main":{"nodes":[[0,0,0,[2]],[100,0,0,[0]]]}}}"#;
            let lane = FLAG_HAS_BIKE_LANE | FLAG_ROAD_STREET;
            let g2_meta = serde_json::json!({
                "version": 2,
                "source_kind": "local",
                "node_count": 2,
                "node_class": [0, 0],
                "node_flags": [lane | FLAG_DERELICT_SPAN, lane]
            })
            .to_string();
            let g2 = RoadGraph::load_from_json_with_meta(g2_json, None, Some(&g2_meta)).unwrap();
            state.route_manager.write().await.set_graph_ready(Arc::new(g2));
        }
        let (st, body) = http_req(addr, "GET", "/api/map/config", None).await;
        assert_eq!(st, 200);
        let cfg2: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(cfg2["graph_source"], "local_rpf");
        assert_eq!(cfg2["has_bike_meta"], true);

        let (st, body) = http_req(addr, "GET", "/api/map/roads", None).await;
        assert_eq!(st, 200);
        let roads2: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(roads2["bike"]["bike_lane"].as_array().unwrap().len(), 1);
        assert_eq!(roads2["hazards"]["derelict_spans"].as_array().unwrap().len(), 1);

        let (st, body) = http_req(addr, "GET", "/api/routes", None).await;
        assert_eq!(st, 200);
        let list2: serde_json::Value = serde_json::from_str(&body).unwrap();
        let mixed2 = list2["routes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == "mixed-surface")
            .unwrap();
        assert_eq!(mixed2["has_derelict_warning"], true);
        assert!(mixed2["warning_count"].as_u64().unwrap() >= 1);

        let (st, body) = http_req(addr, "GET", "/api/routes/mixed-surface", None).await;
        assert_eq!(st, 200);
        let detail: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert!(detail["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["kind"] == "derelict_bridge_gap"));

        server.abort();
    }

    #[tokio::test]
    async fn routes_routing_options_snap_save_put_and_get_roundtrip() {
        use gtbikevi_physics::{RoadGraph, SurfacePreference, ROAD_CLASS_DIRT, ROAD_CLASS_HIGHWAY};

        let state = make_test_web_state(
            PathBuf::from("nonexistent-map-dir"),
            PathBuf::from("nonexistent-out-dir"),
        );
        {
            // Shortest direct path is highway (0-1-2 = 200 m), slightly longer trail is dirt (0-3-4-2 = ~270 m).
            let g = RoadGraph::from_raw_nodes(
                vec![
                    (0.0, 0.0, 0.0, vec![1 << 1, 3 << 1]),
                    (100.0, 0.0, 0.0, vec![0 << 1, 2 << 1]),
                    (200.0, 0.0, 0.0, vec![1 << 1, 4 << 1]),
                    (50.0, 50.0, 0.0, vec![0 << 1, 4 << 1]),
                    (150.0, 50.0, 0.0, vec![3 << 1, 2 << 1]),
                ],
                vec![],
            )
            .unwrap()
            .with_node_classes(vec![
                ROAD_CLASS_HIGHWAY,
                ROAD_CLASS_HIGHWAY,
                ROAD_CLASS_HIGHWAY,
                ROAD_CLASS_DIRT,
                ROAD_CLASS_DIRT,
            ]);
            let mut mgr = state.route_manager.write().await;
            mgr.set_graph_ready(Arc::new(g));
        }

        let app = build_router(PathBuf::from("."), None, state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let (st, body) = http_req(
            addr,
            "POST",
            "/api/routes/snap",
            Some(
                r#"{
                    "anchors": [{"x": 0, "y": 0}, {"x": 200, "y": 0}],
                    "loop_route": false,
                    "routing": {
                        "surface_preference": "prefer_dirt",
                        "highway_penalty": 4.0,
                        "oneway_penalty": 0.2,
                        "alley_penalty": 3.0,
                        "backtrack_penalty": 2.5,
                        "uturn_penalty_m": 120.0
                    }
                }"#,
            ),
        )
        .await;
        assert_eq!(st, 200);
        let snapped: SnappedRouteResponse = serde_json::from_str(&body).unwrap();
        assert!(snapped.snapped_to_graph);
        assert!(snapped.surface.dirt_m > 200.0);
        assert_eq!(snapped.routing.surface_preference, SurfacePreference::PreferDirt);
        assert_eq!(snapped.routing.highway_penalty, 4.0);
        assert_eq!(snapped.routing.oneway_penalty, 1.0); // sanitized >= 1.0
        assert_eq!(snapped.routing.alley_penalty, 3.0);
        assert_eq!(snapped.routing.backtrack_penalty, 2.5);
        assert_eq!(snapped.routing.uturn_penalty_m, 120.0);

        // Save route with custom routing (and out-of-range value sanitized on save).
        let (st, body) = http_req(
            addr,
            "POST",
            "/api/routes",
            Some(
                r#"{
                    "name": "Dirt Loop",
                    "anchors": [{"x": 0, "y": 0}, {"x": 200, "y": 0}],
                    "loop_route": false,
                    "routing": {
                        "surface_preference": "prefer_dirt",
                        "highway_penalty": 4.0,
                        "oneway_penalty": 0.5,
                        "alley_penalty": 2.2,
                        "backtrack_penalty": 2.2,
                        "uturn_penalty_m": 900.0
                    }
                }"#,
            ),
        )
        .await;
        assert_eq!(st, 200);
        let saved: RouteDefinition = serde_json::from_str(&body).unwrap();
        assert_eq!(saved.id, "dirt-loop");
        assert!(saved.surface.dirt_m > 200.0);
        assert_eq!(saved.routing.surface_preference, SurfacePreference::PreferDirt);
        assert_eq!(saved.routing.oneway_penalty, 1.0);
        assert_eq!(saved.routing.uturn_penalty_m, 500.0);

        // GET returns persisted sanitized routing.
        let (st, body) = http_req(addr, "GET", "/api/routes/dirt-loop", None).await;
        assert_eq!(st, 200);
        let loaded: RouteDefinition = serde_json::from_str(&body).unwrap();
        assert_eq!(loaded.routing, saved.routing);

        // PUT updates route routing options and persists them.
        let (st, body) = http_req(
            addr,
            "PUT",
            "/api/routes/dirt-loop",
            Some(
                r#"{
                    "name": "Dirt Loop",
                    "anchors": [{"x": 0, "y": 0}, {"x": 200, "y": 0}],
                    "loop_route": false,
                    "routing": {
                        "surface_preference": "prefer_paved",
                        "highway_penalty": 1.0,
                        "oneway_penalty": 8.0
                    }
                }"#,
            ),
        )
        .await;
        assert_eq!(st, 200);
        let updated: RouteDefinition = serde_json::from_str(&body).unwrap();
        assert_eq!(updated.id, "dirt-loop");
        assert_eq!(updated.routing.surface_preference, SurfacePreference::PreferPaved);
        assert_eq!(updated.routing.oneway_penalty, 8.0);
        assert_eq!(updated.surface.dirt_m, 0.0);
        assert!(updated.surface.highway_m >= 199.0);

        let (st, body) = http_req(addr, "GET", "/api/routes/dirt-loop", None).await;
        assert_eq!(st, 200);
        let reloaded: RouteDefinition = serde_json::from_str(&body).unwrap();
        assert_eq!(reloaded.routing, updated.routing);

        server.abort();
    }

    #[tokio::test]
    async fn tunnel_auth_middleware_enforces_token_and_cookie_for_cf_requests() {
        let state = make_test_web_state(
            PathBuf::from("nonexistent-map-dir"),
            PathBuf::from("nonexistent-out-dir"),
        );
        let secret = "0123456789abcdef0123456789abcdef";
        state
            .tunnel_manager
            .set_token_for_test(Some(secret.to_string()));

        let app = build_router(PathBuf::from("."), None, state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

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
        assert_eq!(snap["bike_catalog"].as_array().unwrap().len(), 6);
        let gravel = &snap["bike_catalog"][5];
        assert_eq!(gravel["id"], "gravel");
        assert_eq!(gravel["brand"], "Endurex");
        assert_eq!(gravel["name"], "Gravel");
        assert!((gravel["weight_kg"].as_f64().unwrap() - 9.0).abs() < 1e-5);
        assert!((gravel["cda"].as_f64().unwrap() - 0.41).abs() < 1e-5);
        assert_eq!(snap["plugin_status"]["status"], "not_bundled");
        assert_eq!(snap["config_exists"], true);
        assert_eq!(snap["autostart_supported"], false);
        assert_eq!(snap["autostart_enabled"], false);
        assert_eq!(snap["game_state"], "WAIT");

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

        let (status, _, _) = http_req_with_extra_headers(
            addr,
            "GET",
            "/api/state",
            None,
            &[("CF-Ray", "deadbeef-SJC")],
        )
        .await;
        assert_eq!(status, 401);

        let (status, _, _) = http_req_with_extra_headers(
            addr,
            "GET",
            "/?token=wrongtoken",
            None,
            &[("Cf-Connecting-Ip", "203.0.113.10")],
        )
        .await;
        assert_eq!(status, 401);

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

        let (action_tx, mut action_rx) = mpsc::channel(8);
        state.persist_enabled = true;
        state.action_tx = action_tx;
        state.route_manager.write().await.graph_state = MapGraphState::Downloading;

        let app2 = build_router(PathBuf::from("."), None, state);
        let listener2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr2 = listener2.local_addr().unwrap();
        let server2 = tokio::spawn(async move {
            axum::serve(listener2, app2).await.unwrap();
        });

        let (status, body) =
            http_req(addr2, "POST", "/api/map/sync", Some(r#"{"force":true,"mode":"remote"}"#)).await;
        assert_eq!(status, 202);
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["status"], "syncing");

        let (status, _) =
            http_req(addr2, "POST", "/api/map/sync", Some(r#"{"mode":"bogus"}"#)).await;
        assert_eq!(status, 400);

        let (status, body) = http_req(addr2, "GET", "/api/map/config", None).await;
        assert_eq!(status, 200);
        let cfg: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(cfg["graph_loading"], true);
        assert_eq!(cfg["map_sync_status"], "syncing");

        let (status, _) = http_req(addr2, "POST", "/api/config/confirm", None).await;
        assert_eq!(status, 200);
        let act = action_rx.try_recv().expect("ConfirmProfile action sent");
        assert_eq!(act.kind, ActionKind::ConfirmProfile);

        server2.abort();
    }

    #[tokio::test]
    async fn desktop_autostart_endpoints_work_with_and_without_hook() {
        let mut state = make_test_web_state(
            PathBuf::from("nonexistent-map-dir"),
            PathBuf::from("nonexistent-out-dir"),
        );
        let app = build_router(PathBuf::from("."), None, state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let (st, body) = http_req(addr, "GET", "/api/desktop/autostart", None).await;
        assert_eq!(st, 200);
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["supported"], false);
        assert_eq!(v["enabled"], false);

        let (st, _) =
            http_req(addr, "POST", "/api/desktop/autostart", Some(r#"{"enabled":true}"#)).await;
        assert_eq!(st, 400);
        server.abort();

        state.autostart = Some(Arc::new(FakeAutostart(Mutex::new(false))));
        let enabled_rx = state.autostart_enabled_tx.subscribe();
        let app2 = build_router(PathBuf::from("."), None, state);
        let listener2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr2 = listener2.local_addr().unwrap();
        let server2 = tokio::spawn(async move {
            axum::serve(listener2, app2).await.unwrap();
        });

        let (st, body) = http_req(addr2, "GET", "/api/desktop/autostart", None).await;
        assert_eq!(st, 200);
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["supported"], true);
        assert_eq!(v["enabled"], false);

        let (st, body) =
            http_req(addr2, "POST", "/api/desktop/autostart", Some(r#"{"enabled":true}"#)).await;
        assert_eq!(st, 200);
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["supported"], true);
        assert_eq!(v["enabled"], true);
        assert!(*enabled_rx.borrow());

        server2.abort();
    }

    fn fake_embedded_lookup(path: &str) -> Option<(&'static [u8], &'static str)> {
        match path {
            "index.html" => Some((
                b"<!doctype html><title>Embedded</title>",
                "text/html; charset=utf-8",
            )),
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

        let app = build_router(absent_dir, Some(fake_embedded_lookup), state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let (status, headers, body) = http_req_with_headers(addr, "GET", "/", None).await;
        assert_eq!(status, 200);
        assert!(headers
            .to_ascii_lowercase()
            .contains("content-type: text/html"));
        assert!(headers
            .to_ascii_lowercase()
            .contains("cache-control: no-cache"));
        assert!(body.contains("Embedded"));

        let (status, headers, body) = http_req_with_headers(addr, "GET", "/styles.css", None).await;
        assert_eq!(status, 200);
        assert!(headers
            .to_ascii_lowercase()
            .contains("content-type: text/css"));
        assert!(headers
            .to_ascii_lowercase()
            .contains("cache-control: no-cache"));
        assert_eq!(body, "body{color:#fff}");
        assert_eq!(
            static_cache_control("/node_modules/lit/index.js"),
            "public, max-age=3600"
        );
        assert_eq!(
            static_cache_control("/assets/glyphs/Noto Sans Regular/0-255.pbf"),
            "public, max-age=3600"
        );
        assert_eq!(static_cache_control("/src/map-common.js"), "no-cache");

        let (status, _) = http_req(addr, "GET", "/missing.js", None).await;
        assert_eq!(status, 404);
        let (status, _) = http_req(addr, "GET", "/../secret.txt", None).await;
        assert_eq!(status, 404);
        server.abort();

        let disk_dir = tmp_root.join("disk-web");
        fs::create_dir_all(&disk_dir).unwrap();
        fs::write(
            disk_dir.join("index.html"),
            "<!doctype html><title>Disk</title>",
        )
        .unwrap();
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

        static FAKE_ASI: &[u8] = b"FAKE-GTBIKEVI-ASI-PAYLOAD";
        let mut bundled = make_test_web_state(tmp_mods.join("map"), tmp_mods.join("out"));
        let status_rx = bundled.plugin_status_tx.subscribe();
        let control_tx = bundled.control_tx.clone();
        bundled.embedded_asi = Some(FAKE_ASI);

        let app2 = build_router(PathBuf::from("nonexistent"), None, bundled);
        let listener2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr2 = listener2.local_addr().unwrap();
        let server2 = tokio::spawn(async move {
            axum::serve(listener2, app2).await.unwrap();
        });

        // Ephemeral mode (persist_enabled = false) installs without persisting plugin_mods_dir.
        let body_json = serde_json::json!({ "mods_dir": tmp_mods }).to_string();
        let (status, body) = http_req(addr2, "POST", "/api/plugin/install", Some(&body_json)).await;
        assert_eq!(status, 200);
        let ps: PluginDeployStatus = serde_json::from_str(&body).unwrap();
        assert!(ps.embedded_available);
        assert_eq!(ps.status, "up_to_date");
        assert_eq!(status_rx.borrow().status, "up_to_date");
        assert_eq!(fs::read(tmp_mods.join("GTBikeVI.asi")).unwrap(), FAKE_ASI);
        assert_eq!(control_tx.borrow().persisted.plugin_mods_dir, None);

        server2.abort();

        // Persistent mode saves explicit mods_dir into control state and uses it on GET /api/plugin/status.
        let mut persisted = make_test_web_state(tmp_mods.join("map"), tmp_mods.join("out"));
        let persisted_ctrl = persisted.control_tx.clone();
        persisted.persist_enabled = true;
        persisted.embedded_asi = Some(FAKE_ASI);
        let app3 = build_router(PathBuf::from("nonexistent"), None, persisted);
        let listener3 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr3 = listener3.local_addr().unwrap();
        let server3 = tokio::spawn(async move {
            axum::serve(listener3, app3).await.unwrap();
        });

        let (status, _) = http_req(addr3, "POST", "/api/plugin/install", Some(&body_json)).await;
        assert_eq!(status, 200);
        assert_eq!(
            persisted_ctrl.borrow().persisted.plugin_mods_dir.as_deref(),
            Some(tmp_mods.to_string_lossy().as_ref())
        );

        let (status, body) = http_req(addr3, "GET", "/api/plugin/status", None).await;
        assert_eq!(status, 200);
        let ps_saved: PluginDeployStatus = serde_json::from_str(&body).unwrap();
        assert_eq!(ps_saved.status, "up_to_date");
        assert_eq!(
            ps_saved.mods_dir.as_deref(),
            Some(tmp_mods.to_string_lossy().as_ref())
        );

        server3.abort();
        let _ = fs::remove_dir_all(&tmp_mods);
    }

    #[tokio::test]
    async fn activate_route_supports_start_mode_nearest_from_live_and_last_pos() {
        use gtbikevi_physics::RouteWaypoint;

        let mut state = make_test_web_state(
            PathBuf::from("nonexistent-map-dir"),
            PathBuf::from("nonexistent-out-dir"),
        );
        let mut snap = state.snapshot_rx.borrow().clone();
        snap.game_state = GameState::Bike;
        snap.pos_x = 115.0;
        snap.pos_y = 0.0;
        let (_snap_tx, snap_rx) = watch::channel(snap.clone());
        state.snapshot_rx = snap_rx;

        {
            let mut mgr = state.route_manager.write().await;
            mgr.save_route(&RouteDefinition {
                id: "mid-join".to_string(),
                name: "Mid Join".to_string(),
                description: String::new(),
                loop_route: false,
                reverse: false,
                anchors: vec![],
                waypoints: vec![
                    RouteWaypoint { x: 0.0, y: 0.0, z: 0.0, radius_m: 20.0 },
                    RouteWaypoint { x: 100.0, y: 0.0, z: 0.0, radius_m: 20.0 },
                    RouteWaypoint { x: 200.0, y: 0.0, z: 0.0, radius_m: 20.0 },
                    RouteWaypoint { x: 300.0, y: 0.0, z: 0.0, radius_m: 20.0 },
                ],
                geometry: vec![
                    RoutePoint { x: 0.0, y: 0.0, z: 0.0 },
                    RoutePoint { x: 300.0, y: 0.0, z: 0.0 },
                ],
                total_distance_m: 300.0,
                elev_gain_m: 0.0,
                profile_samples: vec![0, 0, 0, 0],
                surface: Default::default(),
                surface_spans: vec![],
                routing: Default::default(),
                created_at_unix_s: 1,
                updated_at_unix_s: 1,
            })
            .unwrap();
        }

        let app = build_router(PathBuf::from("nonexistent"), None, state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let (st, body) = http_req(
            addr,
            "POST",
            "/api/routes/activate",
            Some(r#"{"id":"mid-join","start_mode":"nearest"}"#),
        )
        .await;
        assert_eq!(st, 200);
        let active: ActiveRouteSummary = serde_json::from_str(&body).unwrap();
        assert_eq!(active.current_wp, 2);
        assert!((active.distance_to_next_m - 85.0).abs() < 1e-3);
        assert!((active.distance_done_m - 115.0).abs() < 1e-3);
        assert!((active.distance_remaining_m - 185.0).abs() < 1e-3);

        // Explicit start_mode: "start" begins at wp[0] even when live pos is past wp[1].
        let (st, body) = http_req(
            addr,
            "POST",
            "/api/routes/activate",
            Some(r#"{"id":"mid-join","start_mode":"start"}"#),
        )
        .await;
        assert_eq!(st, 200);
        let active_start: ActiveRouteSummary = serde_json::from_str(&body).unwrap();
        assert_eq!(active_start.current_wp, 0);
        assert_eq!(active_start.distance_done_m, 0.0);

        server.abort();

        // When game_state is Wait, fall back to last_ride_pos.
        snap.game_state = GameState::Wait;
        snap.pos_x = 0.0;
        snap.pos_y = 0.0;
        snap.last_ride_pos = Some([92.0, 0.0, 0.0]);
        let (_snap_tx2, snap_rx2) = watch::channel(snap);
        state.snapshot_rx = snap_rx2;
        let app2 = build_router(PathBuf::from("nonexistent"), None, state);
        let listener2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr2 = listener2.local_addr().unwrap();
        let server2 = tokio::spawn(async move {
            axum::serve(listener2, app2).await.unwrap();
        });

        let (st, body) = http_req(
            addr2,
            "POST",
            "/api/routes/activate",
            Some(r#"{"id":"mid-join","start_mode":"nearest"}"#),
        )
        .await;
        assert_eq!(st, 200);
        let active_last: ActiveRouteSummary = serde_json::from_str(&body).unwrap();
        assert_eq!(active_last.current_wp, 1);
        assert!((active_last.distance_to_next_m - 8.0).abs() < 1e-3);

        server2.abort();
    }
}
