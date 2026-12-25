//! BLE FTMS (`0x1826`) smart trainer client and optional BLE Heart Rate (`0x180D`) client.

use std::sync::Arc;
use std::time::{Duration, Instant};

use btleplug::api::{CharPropFlags, Characteristic, Peripheral as _, WriteType};
use btleplug::platform::Peripheral;
use futures::StreamExt;
use tokio::sync::watch;
use tokio::time::timeout;
use uuid::Uuid;

use crate::ble_manager::{find_peripheral_for_target, SharedBle};
use crate::sensors::NativeTargetConfig;

pub const FTMS_SERVICE_UUID: Uuid = Uuid::from_u128(0x00001826_0000_1000_8000_00805f9b34fb);
pub const FTMS_INDOOR_BIKE_DATA_UUID: Uuid =
    Uuid::from_u128(0x00002ad2_0000_1000_8000_00805f9b34fb);
pub const FTMS_CONTROL_POINT_UUID: Uuid = Uuid::from_u128(0x00002ad9_0000_1000_8000_00805f9b34fb);

pub const HRS_SERVICE_UUID: Uuid = Uuid::from_u128(0x0000180d_0000_1000_8000_00805f9b34fb);
pub const HRS_MEASUREMENT_UUID: Uuid = Uuid::from_u128(0x00002a37_0000_1000_8000_00805f9b34fb);

/// Minimum interval between FTMS Control Point simulation writes (fixes GTBikeV's 0.2 ms bug).
const MIN_SIM_WRITE_INTERVAL: Duration = Duration::from_millis(350);
const SIM_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(2);
const STREAM_WATCHDOG: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Default)]
pub struct FtmsReading {
    pub connected: bool,
    pub device_name: Option<String>,
    pub speed_mps: Option<f32>,
    pub cadence_rpm: Option<f32>,
    pub power_w: Option<f32>,
    pub heart_rate_bpm: Option<f32>,
}

#[derive(Debug, Clone, Default)]
pub struct HrReading {
    pub connected: bool,
    pub device_name: Option<String>,
    pub bpm: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SimTarget {
    pub wind_mps: f32,
    pub grade_pct: f32,
    pub crr: f32,
    pub cw: f32,
}

impl Default for SimTarget {
    fn default() -> Self {
        Self {
            wind_mps: 0.0,
            grade_pct: 0.0,
            crr: 0.004,
            cw: 0.49,
        }
    }
}

/// Parse FTMS Indoor Bike Data (`0x2AD2`) notification bytes per Bluetooth FTMS spec 4.9.
pub fn parse_indoor_bike_data(data: &[u8]) -> FtmsReading {
    let mut out = FtmsReading::default();
    if data.len() < 2 {
        return out;
    }
    let flags = u16::from_le_bytes([data[0], data[1]]);
    let mut off = 2usize;

    // Bit 0 == 0 ("More Data" == false) means Instantaneous Speed IS present (0.01 km/h).
    if (flags & 0x0001) == 0 {
        if let Some(raw) = read_u16(data, &mut off) {
            out.speed_mps = Some((raw as f32) * 0.01 / 3.6);
        } else {
            return out;
        }
    }
    if (flags & 0x0002) != 0 {
        off = off.saturating_add(2); // Average Speed
    }
    if (flags & 0x0004) != 0 {
        if let Some(raw) = read_u16(data, &mut off) {
            out.cadence_rpm = Some((raw as f32) * 0.5);
        } else {
            return out;
        }
    }
    if (flags & 0x0008) != 0 {
        off = off.saturating_add(2); // Average Cadence
    }
    if (flags & 0x0010) != 0 {
        off = off.saturating_add(3); // Total Distance (uint24)
    }
    if (flags & 0x0020) != 0 {
        off = off.saturating_add(2); // Resistance Level
    }
    if (flags & 0x0040) != 0 {
        if let Some(raw) = read_i16(data, &mut off) {
            out.power_w = Some((raw as f32).max(0.0));
        } else {
            return out;
        }
    }
    if (flags & 0x0080) != 0 {
        off = off.saturating_add(2); // Average Power
    }
    if (flags & 0x0100) != 0 {
        off = off.saturating_add(5); // Expended Energy (uint16 + uint16 + uint8)
    }
    if (flags & 0x0200) != 0 && off < data.len() {
        out.heart_rate_bpm = Some(data[off] as f32);
    }

    out
}

/// Encode FTMS Control Point opcode `0x11` (Set Indoor Bike Simulation Parameters).
pub fn encode_sim_params(wind_mps: f32, grade_pct: f32, crr: f32, cw: f32) -> [u8; 7] {
    let wind = (wind_mps * 1000.0).round().clamp(-32768.0, 32767.0) as i16;
    let grade = (grade_pct * 100.0).round().clamp(-1500.0, 2000.0) as i16;
    let crr_u8 = (crr * 10_000.0).round().clamp(0.0, 255.0) as u8;
    let cw_u8 = (cw * 100.0).round().clamp(0.0, 255.0) as u8;
    let w = wind.to_le_bytes();
    let g = grade.to_le_bytes();
    [0x11, w[0], w[1], g[0], g[1], crr_u8, cw_u8]
}

fn should_send_sim_update(target: SimTarget, last_sim: SimTarget) -> bool {
    (target.grade_pct - last_sim.grade_pct).abs() >= 0.1
        || (target.crr - last_sim.crr).abs() >= 0.001
        || (target.wind_mps - last_sim.wind_mps).abs() >= 0.5
        || (target.cw - last_sim.cw).abs() >= 0.02
}

/// Parse BLE Heart Rate Measurement (`0x2A37`).
pub fn parse_heart_rate(data: &[u8]) -> Option<f32> {
    if data.len() < 2 {
        return None;
    }
    let hr = if (data[0] & 0x01) == 0 {
        data[1] as f32
    } else if data.len() >= 3 {
        u16::from_le_bytes([data[1], data[2]]) as f32
    } else {
        return None;
    };
    (hr > 0.0).then_some(hr)
}

fn read_u16(data: &[u8], off: &mut usize) -> Option<u16> {
    if *off + 2 > data.len() {
        return None;
    }
    let v = u16::from_le_bytes([data[*off], data[*off + 1]]);
    *off += 2;
    Some(v)
}

fn read_i16(data: &[u8], off: &mut usize) -> Option<i16> {
    if *off + 2 > data.len() {
        return None;
    }
    let v = i16::from_le_bytes([data[*off], data[*off + 1]]);
    *off += 2;
    Some(v)
}

fn can_subscribe(c: &Characteristic) -> bool {
    c.properties.contains(CharPropFlags::NOTIFY) || c.properties.contains(CharPropFlags::INDICATE)
}

async fn wait_until_task_ready(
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

pub async fn run_ftms_task(
    shared_ble: Arc<SharedBle>,
    name_filter: Option<String>,
    reading_tx: watch::Sender<FtmsReading>,
    mut sim_rx: watch::Receiver<SimTarget>,
    mut enabled_rx: watch::Receiver<bool>,
    mut target_rx: watch::Receiver<NativeTargetConfig>,
) {
    loop {
        if !wait_until_task_ready(&mut enabled_rx, &mut target_rx).await {
            return;
        }

        let current_target = target_rx.borrow().clone();

        if shared_ble.is_sim_mode() {
            match &current_target {
                NativeTargetConfig::Pinned { id, name } => {
                    let (watts, cadence, speed_mps, hr) = if id == "sim-neo" {
                        (240.0, 86.0, 8.6, Some(136.0))
                    } else {
                        (275.0, 90.0, 9.2, None)
                    };
                    let _ = reading_tx.send(FtmsReading {
                        connected: true,
                        device_name: Some(name.clone()),
                        speed_mps: Some(speed_mps),
                        cadence_rpm: Some(cadence),
                        power_w: Some(watts),
                        heart_rate_bpm: hr,
                    });
                    wait_until_stop_or_retarget(&mut enabled_rx, &mut target_rx, &current_target)
                        .await;
                    let _ = reading_tx.send(FtmsReading::default());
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
                eprintln!("[FTMS] Adapter error: {err}");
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
                FTMS_SERVICE_UUID,
                name_filter.as_deref(),
                &current_target,
                "FTMS trainer",
            ) => res,
            _ = wait_until_stop_or_retarget(&mut enabled_rx, &mut target_rx, &current_target) => None,
        };

        if !*enabled_rx.borrow() || *target_rx.borrow() != current_target {
            let _ = reading_tx.send(FtmsReading::default());
            continue;
        }

        let Some((peripheral, device_name)) = found else {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(2)) => {}
                _ = wait_until_stop_or_retarget(&mut enabled_rx, &mut target_rx, &current_target) => {}
            }
            continue;
        };

        let session_result = tokio::select! {
            res = run_ftms_session(&peripheral, device_name, &reading_tx, &mut sim_rx) => Some(res),
            _ = wait_until_stop_or_retarget(&mut enabled_rx, &mut target_rx, &current_target) => None,
        };

        if let Some(Err(err)) = session_result {
            eprintln!("[FTMS] Session ended: {err}");
        }

        // Best-effort safety reset to 0% grade before disconnecting.
        if let Some(cp) = peripheral
            .characteristics()
            .into_iter()
            .find(|c| c.uuid == FTMS_CONTROL_POINT_UUID)
        {
            let zero = encode_sim_params(0.0, 0.0, 0.004, 0.49);
            let _ = peripheral.write(&cp, &zero, WriteType::WithResponse).await;
        }

        let _ = reading_tx.send(FtmsReading::default());
        let _ = peripheral.disconnect().await;

        if *enabled_rx.borrow() && *target_rx.borrow() == current_target {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(2)) => {}
                _ = wait_until_stop_or_retarget(&mut enabled_rx, &mut target_rx, &current_target) => {}
            }
        }
    }
}

async fn run_ftms_session(
    p: &Peripheral,
    device_name: String,
    reading_tx: &watch::Sender<FtmsReading>,
    sim_rx: &mut watch::Receiver<SimTarget>,
) -> anyhow::Result<()> {
    p.connect().await?;
    p.discover_services().await?;

    let chars = p.characteristics();
    let bike_data = chars
        .iter()
        .find(|c| c.uuid == FTMS_INDOOR_BIKE_DATA_UUID)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("Missing FTMS Indoor Bike Data (0x2AD2)"))?;
    let control_pt = chars
        .iter()
        .find(|c| c.uuid == FTMS_CONTROL_POINT_UUID)
        .cloned();

    if can_subscribe(&bike_data) {
        p.subscribe(&bike_data).await?;
    } else {
        anyhow::bail!("0x2AD2 does not advertise NOTIFY or INDICATE");
    }

    if let Some(cp) = &control_pt {
        if can_subscribe(cp) {
            let _ = p.subscribe(cp).await;
        }
        // Standard FTMS initialization sequence matching GTBikeV's FTMService.
        for cmd in [[0x00u8], [0x01u8], [0x00u8], [0x07u8]] {
            if let Err(err) = p.write(cp, &cmd, WriteType::WithResponse).await {
                eprintln!("[FTMS] Init opcode 0x{:02X} warning: {err}", cmd[0]);
            }
        }
    }

    eprintln!("[FTMS] Connected and streaming.");
    let mut current = FtmsReading {
        connected: true,
        device_name: Some(device_name),
        ..Default::default()
    };
    let _ = reading_tx.send(current.clone());

    let mut stream = p.notifications().await?;
    let mut last_write = Instant::now() - MIN_SIM_WRITE_INTERVAL;
    let mut last_sim = *sim_rx.borrow();
    let mut write_failures = 0u32;

    let mut write_tick = tokio::time::interval(Duration::from_millis(100));

    loop {
        tokio::select! {
            maybe_note = timeout(STREAM_WATCHDOG, stream.next()) => {
                match maybe_note {
                    Ok(Some(note)) => {
                        if note.uuid == FTMS_INDOOR_BIKE_DATA_UUID {
                            let parsed = parse_indoor_bike_data(&note.value);
                            current.connected = true;
                            if parsed.speed_mps.is_some() { current.speed_mps = parsed.speed_mps; }
                            if parsed.cadence_rpm.is_some() { current.cadence_rpm = parsed.cadence_rpm; }
                            if parsed.power_w.is_some() { current.power_w = parsed.power_w; }
                            if parsed.heart_rate_bpm.is_some() { current.heart_rate_bpm = parsed.heart_rate_bpm; }
                            let _ = reading_tx.send(current.clone());
                        }
                    }
                    Ok(None) => anyhow::bail!("notification stream closed"),
                    Err(_) => {
                        if !p.is_connected().await.unwrap_or(false) {
                            anyhow::bail!("disconnected (watchdog)");
                        }
                    }
                }
            }
            _ = write_tick.tick() => {
                if let Some(cp) = &control_pt {
                    let target = *sim_rx.borrow();
                    let elapsed = last_write.elapsed();
                    if elapsed >= MIN_SIM_WRITE_INTERVAL
                        && (should_send_sim_update(target, last_sim)
                            || elapsed >= SIM_KEEPALIVE_INTERVAL)
                    {
                        let frame = encode_sim_params(
                            target.wind_mps,
                            target.grade_pct,
                            target.crr,
                            target.cw,
                        );
                        match p.write(cp, &frame, WriteType::WithResponse).await {
                            Ok(()) => {
                                last_write = Instant::now();
                                last_sim = target;
                                write_failures = 0;
                            }
                            Err(err) => {
                                write_failures += 1;
                                eprintln!("[FTMS] Write sim failed ({write_failures}/5): {err}");
                                if write_failures >= 5 {
                                    anyhow::bail!("too many control point write errors");
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

pub async fn run_hr_task(
    shared_ble: Arc<SharedBle>,
    name_filter: Option<String>,
    hr_tx: watch::Sender<HrReading>,
    mut enabled_rx: watch::Receiver<bool>,
    mut target_rx: watch::Receiver<NativeTargetConfig>,
) {
    loop {
        if !wait_until_task_ready(&mut enabled_rx, &mut target_rx).await {
            return;
        }

        let current_target = target_rx.borrow().clone();

        if shared_ble.is_sim_mode() {
            match &current_target {
                NativeTargetConfig::Pinned { id, name } => {
                    let bpm = if id == "sim-neo" { 136.0 } else { 154.0 };
                    let _ = hr_tx.send(HrReading {
                        connected: true,
                        device_name: Some(name.clone()),
                        bpm: Some(bpm),
                    });
                    wait_until_stop_or_retarget(&mut enabled_rx, &mut target_rx, &current_target)
                        .await;
                    let _ = hr_tx.send(HrReading::default());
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
                eprintln!("[HR] Adapter error: {err}");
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
                HRS_SERVICE_UUID,
                name_filter.as_deref(),
                &current_target,
                "BLE Heart Rate",
            ) => res,
            _ = wait_until_stop_or_retarget(&mut enabled_rx, &mut target_rx, &current_target) => None,
        };

        if !*enabled_rx.borrow() || *target_rx.borrow() != current_target {
            let _ = hr_tx.send(HrReading::default());
            continue;
        }

        let Some((p, device_name)) = found else {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                _ = wait_until_stop_or_retarget(&mut enabled_rx, &mut target_rx, &current_target) => {}
            }
            continue;
        };

        let session_result = tokio::select! {
            res = run_hr_session(&p, device_name, &hr_tx) => Some(res),
            _ = wait_until_stop_or_retarget(&mut enabled_rx, &mut target_rx, &current_target) => None,
        };

        if let Some(Err(err)) = session_result {
            eprintln!("[HR] Session ended: {err}");
        }
        let _ = hr_tx.send(HrReading::default());
        let _ = p.disconnect().await;

        if *enabled_rx.borrow() && *target_rx.borrow() == current_target {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(3)) => {}
                _ = wait_until_stop_or_retarget(&mut enabled_rx, &mut target_rx, &current_target) => {}
            }
        }
    }
}

async fn run_hr_session(
    p: &Peripheral,
    device_name: String,
    hr_tx: &watch::Sender<HrReading>,
) -> anyhow::Result<()> {
    p.connect().await?;
    p.discover_services().await?;
    let hr_char = p
        .characteristics()
        .into_iter()
        .find(|c| c.uuid == HRS_MEASUREMENT_UUID)
        .ok_or_else(|| anyhow::anyhow!("Missing 0x2A37"))?;
    p.subscribe(&hr_char).await?;
    let mut stream = p.notifications().await?;
    eprintln!("[HR] Connected and streaming.");

    let _ = hr_tx.send(HrReading {
        connected: true,
        device_name: Some(device_name.clone()),
        bpm: None,
    });

    while let Ok(Some(note)) = timeout(Duration::from_secs(10), stream.next()).await {
        if note.uuid == HRS_MEASUREMENT_UUID {
            if let Some(bpm) = parse_heart_rate(&note.value) {
                let _ = hr_tx.send(HrReading {
                    connected: true,
                    device_name: Some(device_name.clone()),
                    bpm: Some(bpm),
                });
            }
        }
    }
    anyhow::bail!("HR stream timed out or closed")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ftms_indoor_bike_data_with_speed_cadence_power_hr() {
        // flags: bit0=0 (speed present), bit2 (cadence), bit6 (power), bit9 (hr)
        let flags: u16 = 0x0004 | 0x0040 | 0x0200;
        let mut pkt = Vec::new();
        pkt.extend_from_slice(&flags.to_le_bytes());
        pkt.extend_from_slice(&3600u16.to_le_bytes()); // 36.00 km/h = 10.0 m/s
        pkt.extend_from_slice(&176u16.to_le_bytes()); // 88.0 rpm
        pkt.extend_from_slice(&245i16.to_le_bytes()); // 245 W
        pkt.push(151u8); // 151 bpm
        pkt.push(0u8); // padding (GTBikeV skips 2B)

        let r = parse_indoor_bike_data(&pkt);
        assert!((r.speed_mps.unwrap() - 10.0).abs() < 1e-4);
        assert!((r.cadence_rpm.unwrap() - 88.0).abs() < 1e-4);
        assert_eq!(r.power_w, Some(245.0));
        assert_eq!(r.heart_rate_bpm, Some(151.0));
    }

    #[test]
    fn parses_ftms_without_speed_with_energy_and_hr() {
        // flags: bit0=1 (no speed), bit6 (power), bit8 (energy 5B), bit9 (hr)
        let flags: u16 = 0x0001 | 0x0040 | 0x0100 | 0x0200;
        let mut pkt = Vec::new();
        pkt.extend_from_slice(&flags.to_le_bytes());
        pkt.extend_from_slice(&190i16.to_le_bytes());
        pkt.extend_from_slice(&[1, 0, 2, 0, 3]); // expended energy
        pkt.push(138);

        let r = parse_indoor_bike_data(&pkt);
        assert_eq!(r.speed_mps, None);
        assert_eq!(r.power_w, Some(190.0));
        assert_eq!(r.heart_rate_bpm, Some(138.0));
    }

    #[test]
    fn encodes_ftms_sim_params_exact_layout() {
        let frame = encode_sim_params(1.5, 5.25, 0.004, 0.49);
        assert_eq!(frame[0], 0x11);
        assert_eq!(i16::from_le_bytes([frame[1], frame[2]]), 1500);
        assert_eq!(i16::from_le_bytes([frame[3], frame[4]]), 525);
        assert_eq!(frame[5], 40);
        assert_eq!(frame[6], 49);
    }

    #[test]
    fn encodes_signed_wind_and_surface_crr_in_sim_params() {
        let headwind_sand = encode_sim_params(5.0, 0.0, 0.020, 0.49);
        assert_eq!(i16::from_le_bytes([headwind_sand[1], headwind_sand[2]]), 5000);
        assert_eq!(headwind_sand[5], 200);

        let tailwind_gravel = encode_sim_params(-5.0, -2.5, 0.012, 0.49);
        assert_eq!(
            i16::from_le_bytes([tailwind_gravel[1], tailwind_gravel[2]]),
            -5000
        );
        assert_eq!(
            i16::from_le_bytes([tailwind_gravel[3], tailwind_gravel[4]]),
            -250
        );
        assert_eq!(tailwind_gravel[5], 120);

        let concrete = encode_sim_params(0.0, 0.0, 0.003, 0.49);
        assert_eq!(concrete[5], 30);
    }

    #[test]
    fn sim_update_trigger_thresholds() {
        let base = SimTarget {
            wind_mps: 1.0,
            grade_pct: 2.0,
            crr: 0.004,
            cw: 0.49,
        };
        assert!(!should_send_sim_update(base, base));
        assert!(!should_send_sim_update(
            SimTarget {
                wind_mps: 1.4,
                grade_pct: 2.05,
                crr: 0.0045,
                cw: 0.49,
            },
            base,
        ));
        assert!(should_send_sim_update(
            SimTarget {
                grade_pct: 2.11,
                ..base
            },
            base,
        ));
        assert!(should_send_sim_update(
            SimTarget {
                crr: 0.006,
                ..base
            },
            base,
        ));
        assert!(should_send_sim_update(
            SimTarget {
                wind_mps: 1.5,
                ..base
            },
            base,
        ));
        assert!(!should_send_sim_update(
            SimTarget {
                cw: 0.505,
                ..base
            },
            base,
        ));
        assert!(should_send_sim_update(
            SimTarget {
                cw: 0.36 * 1.225, // switching from 0.40 to tribike (0.36 * 1.225 = 0.441)
                ..base
            },
            base,
        ));
        // Confirm FTMS cw byte encoding uses profile.cda * 1.225 directly.
        let tribike_cw = gtbikevi_protocol::bike_profile(0).cda * 1.225;
        let cruiser_cw = gtbikevi_protocol::bike_profile(3).cda * 1.225;
        assert_eq!(encode_sim_params(0.0, 0.0, 0.004, tribike_cw)[6], 44);
        assert_eq!(encode_sim_params(0.0, 0.0, 0.0058, cruiser_cw)[6], 74);
    }

    #[test]
    fn parses_ble_heart_rate_8bit_and_16bit() {
        assert_eq!(parse_heart_rate(&[0x00, 142]), Some(142.0));
        assert_eq!(parse_heart_rate(&[0x01, 0xA0, 0x00]), Some(160.0));
        assert_eq!(parse_heart_rate(&[0x00]), None);
    }
}
