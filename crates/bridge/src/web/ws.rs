//! WebSocket handler for live telemetry snapshots, control patches, and Web Bluetooth relay.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::response::IntoResponse;
use serde::Deserialize;

use crate::config::ControlPatch;
use crate::sensors::{BleScanAction, NativeBleAction, SensorKind, ServerClientNotice, WebBtSensorEvent};

use super::{ActionWireKind, BridgeAction, WebState};

static NEXT_WS_CONN_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum WsInbound {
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

pub(super) async fn ws_handler(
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
                                    state.control_tx.send_modify(|cur| cur.apply_patch(patch));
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
