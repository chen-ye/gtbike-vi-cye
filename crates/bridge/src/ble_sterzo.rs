//! Elite Sterzo Smart BLE steering plate client.
//!
//! Service UUID: `347b0001-7635-408b-8918-8ff3949ce592`
//! Handshake ported directly from GTBikeV's decompiled `SterzoService.cs`.

use std::sync::Arc;
use std::time::Duration;

use btleplug::api::{CharPropFlags, Peripheral as _, WriteType};
use btleplug::platform::Peripheral;
use futures::StreamExt;
use gtbikevi_physics::sterzo_challenge_reply;
use tokio::sync::watch;
use tokio::time::timeout;
use uuid::Uuid;

use crate::ble_manager::{find_peripheral_for_target, SharedBle};
use crate::sensors::NativeTargetConfig;

pub const STERZO_SERVICE_UUID: Uuid = Uuid::from_u128(0x347b0001_7635_408b_8918_8ff3949ce592);
pub const STERZO_MEASUREMENT_UUID: Uuid = Uuid::from_u128(0x347b0030_7635_408b_8918_8ff3949ce592);
pub const STERZO_CP_WRITE_UUID: Uuid = Uuid::from_u128(0x347b0031_7635_408b_8918_8ff3949ce592);
pub const STERZO_CP_READ_UUID: Uuid = Uuid::from_u128(0x347b0032_7635_408b_8918_8ff3949ce592);

const WATCHDOG: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Default)]
pub struct SterzoReading {
    pub connected: bool,
    pub device_name: Option<String>,
    pub angle_deg: f32,
}

async fn wait_until_ready(
    enabled_rx: &mut watch::Receiver<bool>,
    target_rx: &mut watch::Receiver<NativeTargetConfig>,
) -> bool {
    loop {
        if *enabled_rx.borrow() && !target_rx.borrow().is_disconnected() {
            return true;
        }
        tokio::select! {
            res = enabled_rx.changed() => {
                if res.is_err() { return false; }
            }
            res = target_rx.changed() => {
                if res.is_err() { return false; }
            }
        }
    }
}

async fn wait_until_stop_or_retarget(
    enabled_rx: &mut watch::Receiver<bool>,
    target_rx: &mut watch::Receiver<NativeTargetConfig>,
    initial_target: &NativeTargetConfig,
) {
    loop {
        if !*enabled_rx.borrow() || *target_rx.borrow() != *initial_target {
            return;
        }
        tokio::select! {
            res = enabled_rx.changed() => {
                if res.is_err() { return; }
            }
            res = target_rx.changed() => {
                if res.is_err() { return; }
            }
        }
    }
}

pub async fn run_sterzo_task(
    shared_ble: Arc<SharedBle>,
    name_filter: Option<String>,
    tx: watch::Sender<SterzoReading>,
    mut enabled_rx: watch::Receiver<bool>,
    mut target_rx: watch::Receiver<NativeTargetConfig>,
) {
    loop {
        if !wait_until_ready(&mut enabled_rx, &mut target_rx).await {
            return;
        }

        let current_target = target_rx.borrow().clone();

        if shared_ble.is_sim_mode() {
            match &current_target {
                NativeTargetConfig::Pinned { name, .. } => {
                    let _ = tx.send(SterzoReading {
                        connected: true,
                        device_name: Some(name.clone()),
                        angle_deg: 11.5,
                    });
                    wait_until_stop_or_retarget(&mut enabled_rx, &mut target_rx, &current_target)
                        .await;
                    let _ = tx.send(SterzoReading::default());
                }
                _ => {
                    wait_until_stop_or_retarget(&mut enabled_rx, &mut target_rx, &current_target)
                        .await;
                }
            }
            continue;
        }

        let adapter = match shared_ble.get_adapter().await {
            Ok(a) => a,
            Err(err) => {
                eprintln!("[STERZO] Adapter error: {err}");
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                    _ = wait_until_stop_or_retarget(&mut enabled_rx, &mut target_rx, &current_target) => {}
                }
                continue;
            }
        };

        let found = tokio::select! {
            res = find_peripheral_for_target(
                &shared_ble,
                &adapter,
                STERZO_SERVICE_UUID,
                name_filter.as_deref(),
                &current_target,
                "Sterzo Smart",
            ) => res,
            _ = wait_until_stop_or_retarget(&mut enabled_rx, &mut target_rx, &current_target) => None,
        };

        if !*enabled_rx.borrow() || *target_rx.borrow() != current_target {
            let _ = tx.send(SterzoReading::default());
            continue;
        }

        let Some((p, device_name)) = found else {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(3)) => {}
                _ = wait_until_stop_or_retarget(&mut enabled_rx, &mut target_rx, &current_target) => {}
            }
            continue;
        };

        let session_result = tokio::select! {
            res = run_sterzo_session(&p, device_name, &tx) => Some(res),
            _ = wait_until_stop_or_retarget(&mut enabled_rx, &mut target_rx, &current_target) => None,
        };

        if let Some(Err(err)) = session_result {
            eprintln!("[STERZO] Session ended: {err}");
        }
        let _ = tx.send(SterzoReading::default());
        let _ = p.disconnect().await;

        if *enabled_rx.borrow() && *target_rx.borrow() == current_target {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(2)) => {}
                _ = wait_until_stop_or_retarget(&mut enabled_rx, &mut target_rx, &current_target) => {}
            }
        }
    }
}

async fn run_sterzo_session(
    p: &Peripheral,
    device_name: String,
    tx: &watch::Sender<SterzoReading>,
) -> anyhow::Result<()> {
    p.connect().await?;
    p.discover_services().await?;

    let chars = p.characteristics();
    let meas = chars
        .iter()
        .find(|c| c.uuid == STERZO_MEASUREMENT_UUID)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("Missing Sterzo measurement char 347b0030"))?;
    let cp_write = chars
        .iter()
        .find(|c| c.uuid == STERZO_CP_WRITE_UUID)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("Missing Sterzo CP write char 347b0031"))?;
    let cp_read = chars
        .iter()
        .find(|c| c.uuid == STERZO_CP_READ_UUID)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("Missing Sterzo CP read char 347b0032"))?;

    if meas.properties.contains(CharPropFlags::NOTIFY)
        || meas.properties.contains(CharPropFlags::INDICATE)
    {
        p.subscribe(&meas).await?;
    }
    if cp_read.properties.contains(CharPropFlags::INDICATE)
        || cp_read.properties.contains(CharPropFlags::NOTIFY)
    {
        p.subscribe(&cp_read).await?;
    }

    let mut stream = p.notifications().await?;

    // Kick off challenge-response handshake.
    p.write(&cp_write, &[0x03, 0x10], WriteType::WithResponse)
        .await?;
    eprintln!("[STERZO] Handshake started...");

    loop {
        match timeout(WATCHDOG, stream.next()).await {
            Ok(Some(note)) => {
                if note.uuid == STERZO_CP_READ_UUID && note.value.len() >= 2 {
                    if note.value[0] == 0x03 && note.value[1] == 0x10 && note.value.len() >= 4 {
                        let challenge = u16::from_le_bytes([note.value[2], note.value[3]]);
                        let reply = sterzo_challenge_reply(challenge).to_le_bytes();
                        p.write(
                            &cp_write,
                            &[0x03, 0x11, reply[0], reply[1]],
                            WriteType::WithResponse,
                        )
                        .await?;
                    } else if note.value[0] == 0x03 && note.value[1] == 0x11 {
                        p.write(&cp_write, &[0x02, 0x02], WriteType::WithResponse)
                            .await?;
                        eprintln!("[STERZO] Connected and unlocked.");
                        let _ = tx.send(SterzoReading {
                            connected: true,
                            device_name: Some(device_name.clone()),
                            angle_deg: 0.0,
                        });
                    }
                } else if note.uuid == STERZO_MEASUREMENT_UUID && note.value.len() >= 4 {
                    let angle = f32::from_le_bytes([
                        note.value[0],
                        note.value[1],
                        note.value[2],
                        note.value[3],
                    ]);
                    if angle.is_finite() {
                        let _ = tx.send(SterzoReading {
                            connected: true,
                            device_name: Some(device_name.clone()),
                            angle_deg: angle,
                        });
                    }
                }
            }
            Ok(None) => anyhow::bail!("Sterzo stream closed"),
            Err(_) => {
                if !p.is_connected().await.unwrap_or(false) {
                    anyhow::bail!("Sterzo disconnected (watchdog)");
                }
            }
        }
    }
}
