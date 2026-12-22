//! Embedded HTTP + WebSocket server for the GTBikeVI companion Web UI.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc, watch};
use tower_http::services::ServeDir;

use crate::sensors::{
    BleScanAction, BleScanSnapshot, DeviceStatus, NativeBleAction, SensorKind, ServerClientNotice,
    SimTargetSnapshot, WebBtSensorEvent,
};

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
    pub bike_weight_kg: f32,
    pub trainer_difficulty_pct: f32,
    pub slope_scale: f32,
    pub steer_mode: String,
    pub invert_steer: bool,
    pub steer_deadband_deg: f32,
    pub steer_scale: f32,
    pub autopilot_mode: String,
    pub units: String,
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
    pub bike_weight_kg: Option<f32>,
    pub trainer_difficulty_pct: Option<f32>,
    pub slope_scale: Option<f32>,
    pub steer_mode: Option<String>,
    pub invert_steer: Option<bool>,
    pub steer_deadband_deg: Option<f32>,
    pub steer_scale: Option<f32>,
    pub autopilot_mode: Option<String>,
    pub units: Option<String>,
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
        if let Some(v) = patch.bike_weight_kg {
            if v.is_finite() {
                self.bike_weight_kg = v.clamp(3.0, 40.0);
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
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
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
}

#[derive(Debug, Clone, Copy)]
pub struct BridgeAction {
    pub kind: ActionKind,
    pub arg: u8,
}

#[derive(Debug, Clone, Serialize)]
pub struct UiSnapshot {
    pub game_state: String,
    pub on_bike: bool,
    pub in_air: bool,
    pub override_enabled: bool,
    pub autopilot: bool,
    pub show_hud: bool,
    pub bike_model: String,
    pub bike_index: usize,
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
    pub steer_angle_deg: f32,
    pub steer_norm: f32,
    pub distance_m: f32,
    pub elapsed_s: u32,
    pub trackpoints: usize,
    pub last_saved_gpx: Option<String>,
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
}

#[derive(Debug, Deserialize)]
struct ActionBody {
    action: ActionKind,
    #[serde(default)]
    arg: u8,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum WsInbound {
    Patch {
        patch: ControlPatch,
    },
    Action {
        action: ActionKind,
        #[serde(default)]
        arg: u8,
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

pub async fn run_web_server(
    addr: SocketAddr,
    web_dir: PathBuf,
    state: WebState,
) -> anyhow::Result<()> {
    let app = Router::new()
        .route("/api/state", get(get_state))
        .route("/api/control", post(post_control))
        .route("/api/action", post(post_action))
        .route("/ws", get(ws_handler))
        .fallback_service(ServeDir::new(&web_dir))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(addr).await?;
    eprintln!(
        "[WEB] UI available at http://{addr} (serving {})",
        web_dir.display()
    );
    axum::serve(listener, app).await?;
    Ok(())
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
            kind: body.action,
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
                                WsInbound::Action { action, arg } => {
                                    let _ = state
                                        .action_tx
                                        .send(BridgeAction { kind: action, arg })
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
            bike_weight_kg: 7.5,
            trainer_difficulty_pct: 100.0,
            slope_scale: 0.5,
            steer_mode: "native".to_string(),
            invert_steer: false,
            steer_deadband_deg: 1.5,
            steer_scale: 1.0,
            autopilot_mode: "road_follower".to_string(),
            units: "metric".to_string(),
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
}
