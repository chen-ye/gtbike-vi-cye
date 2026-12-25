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

use crate::ble_manager::{run_ble_sensor_loop, BleSensorLoopSpec, SharedBle};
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

pub async fn run_sterzo_task(
    shared_ble: Arc<SharedBle>,
    name_filter: Option<String>,
    tx: watch::Sender<SterzoReading>,
    enabled_rx: watch::Receiver<bool>,
    target_rx: watch::Receiver<NativeTargetConfig>,
) {
    let spec = BleSensorLoopSpec {
        log_tag: "STERZO",
        label: "Sterzo Smart",
        service_uuid: STERZO_SERVICE_UUID,
        not_found_backoff: Duration::from_secs(3),
        reconnect_backoff: Duration::from_secs(2),
    };
    run_ble_sensor_loop(
        shared_ble,
        name_filter,
        tx,
        enabled_rx,
        target_rx,
        spec,
        |_id, name| SterzoReading {
            connected: true,
            device_name: Some(name.to_string()),
            angle_deg: 11.5,
        },
        |p, device_name, tx| async move { run_sterzo_session(&p, device_name, &tx).await },
        |_| async {},
    )
    .await;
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
