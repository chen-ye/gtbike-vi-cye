mod ble_ftms;
mod ble_manager;
mod ble_sterzo;
mod sensors;
mod vicehook_pipe;
mod web;

use std::io::Write;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{Local, Utc};
use clap::Parser;
use gtbikevi_physics::{GpxRecorder, SterzoCalibration, TrainerConfig, VirtualTrainer};
use gtbikevi_protocol::{
    cmd_flags, plugin_action, tel_flags, CommandPacket, TelemetryPacket, BIKE_MODELS,
    BRIDGE_UDP_ADDR, PLUGIN_UDP_ADDR,
};
use tokio::net::UdpSocket;
use tokio::sync::{broadcast, mpsc, watch};

use ble_ftms::{FtmsReading, HrReading, SimTarget};
use ble_manager::{BleScanCommand, SharedBle};
use ble_sterzo::SterzoReading;
use sensors::{
    physical_trainer_grade_pct, resolve_sensors, BleScanAction, BleScanSnapshot, DeviceStatus,
    NativeBleAction, NativeTargetConfig, SensorKind, ServerClientNotice, SimTargetSnapshot,
    WebBtRegistry, WebBtSensorEvent,
};
use vicehook_pipe::SteerPipeCommand;
use web::{ActionKind, BridgeAction, ControlState, UiSnapshot, WebState};

#[derive(Parser, Debug)]
#[command(
    name = "gtbikevi-bridge",
    about = "BLE FTMS + Sterzo Smart companion daemon and Web UI for GTBikeVI"
)]
struct Args {
    /// Start with mock inputs enabled for all devices (can be toggled per device in the Web UI)
    #[arg(long)]
    mock: bool,
    /// Start with FTMS trainer mocked
    #[arg(long)]
    mock_ftms: bool,
    /// Start with Heart Rate Monitor mocked
    #[arg(long)]
    mock_hrm: bool,
    /// Start with Elite Sterzo Smart mocked
    #[arg(long)]
    mock_sterzo: bool,
    /// Disable all native (btleplug) BLE tasks (Web Bluetooth & mock remain available)
    #[arg(long)]
    no_native_ble: bool,
    /// Simulated native BLE peripherals for deterministic UI/E2E testing
    #[arg(long, hide = true)]
    sim_native_ble: bool,
    #[arg(long, default_value_t = 200.0)]
    mock_watts: f32,
    #[arg(long, default_value_t = 85.0)]
    mock_cadence: f32,
    #[arg(long, default_value_t = 140.0)]
    mock_hr: f32,
    #[arg(long, default_value_t = 0.0)]
    mock_steer: f32,

    /// Optional substring filter for FTMS trainer Bluetooth name
    #[arg(long)]
    trainer: Option<String>,
    /// Optional substring filter for Elite Sterzo Smart Bluetooth name
    #[arg(long)]
    sterzo: Option<String>,
    /// Disable Elite Sterzo Smart BLE discovery
    #[arg(long)]
    no_sterzo: bool,
    /// Disable standalone BLE Heart Rate (0x180D) discovery
    #[arg(long)]
    no_hr: bool,
    /// Disable steering injection via \\.\pipe\ViceHook
    #[arg(long)]
    no_pipe_steer: bool,

    /// Rider weight in kg
    #[arg(long, default_value_t = 75.0)]
    weight: f32,
    /// Bike weight in kg
    #[arg(long, default_value_t = 7.5)]
    bike_weight: f32,
    /// Trainer difficulty percentage (0..100, scales uphill grade only)
    #[arg(long, default_value_t = 100.0)]
    difficulty: f32,
    /// Multiplier applied to GTA VI road grade (0.5 matches GTBikeV)
    #[arg(long, default_value_t = 0.5)]
    slope_scale: f32,

    /// Directory where GPX ride recordings are saved
    #[arg(long, default_value = "recordings")]
    out_dir: PathBuf,
    /// Minimum recorded distance (meters) required to auto-save GPX on exit
    #[arg(long, default_value_t = 50.0)]
    min_distance: f32,

    /// Local UDP bind address for incoming telemetry from GTBikeVI.asi
    #[arg(long, default_value = BRIDGE_UDP_ADDR)]
    bind: String,
    /// Destination UDP address for GTBikeVI.asi
    #[arg(long, default_value = PLUGIN_UDP_ADDR)]
    plugin_addr: String,

    /// Local HTTP/WebSocket address for the companion Web UI
    #[arg(long, default_value = "0.0.0.0:47612")]
    web_addr: String,
    /// Optional path to the `web/` static UI directory
    #[arg(long)]
    web_dir: Option<PathBuf>,
    /// Disable the companion Web UI HTTP/WebSocket server
    #[arg(long)]
    no_web: bool,
    /// Display speed, distance, and weight in imperial units (mph, mi, lb)
    #[arg(long)]
    imperial: bool,
    /// Sterzo steering deadband in degrees (0..15)
    #[arg(long, default_value_t = 1.5)]
    steer_deadband: f32,
    /// Sterzo steering output scaling multiplier (0.1..3.0)
    #[arg(long, default_value_t = 1.0)]
    steer_scale: f32,
}

fn resolve_web_dir(explicit: Option<PathBuf>) -> PathBuf {
    if let Some(dir) = explicit {
        return dir;
    }
    let cwd_web = PathBuf::from("web");
    if cwd_web.join("index.html").is_file() {
        return cwd_web;
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(root) = exe
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.parent())
        {
            let candidate = root.join("web");
            if candidate.join("index.html").is_file() {
                return candidate;
            }
        }
    }
    cwd_web
}

fn save_gpx_now(
    recorder: &GpxRecorder,
    out_dir: &PathBuf,
    min_distance: f32,
) -> anyhow::Result<Option<String>> {
    if recorder.point_count() == 0 || recorder.total_distance_m < min_distance {
        return Ok(None);
    }
    let filename = format!("GTBikeVI_{}.gpx", Local::now().format("%Y%m%d_%H%M%S"));
    let path = out_dir.join(&filename);
    let pts = recorder.write_gpx(&path, "GTBikeVI Ride")?;
    eprintln!(
        "\n[GPX] Saved {} ({} pts, {:.2} km, {:.0}s)",
        path.display(),
        pts,
        recorder.total_distance_m / 1000.0,
        recorder.moving_time_s,
    );
    Ok(Some(filename))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();

    let mock_ftms = args.mock || args.mock_ftms;
    let mock_hrm = args.mock || args.mock_hrm;
    let mock_sterzo = args.mock || args.mock_sterzo;

    let initial_control = ControlState {
        mock_enabled: mock_ftms && mock_hrm && mock_sterzo,
        mock_ftms,
        mock_hrm,
        mock_sterzo,
        mock_watts: args.mock_watts,
        mock_cadence: args.mock_cadence,
        mock_hr: args.mock_hr,
        mock_steer_deg: args.mock_steer,
        mock_brake: 0.0,
        mock_grade_override: false,
        mock_grade_pct: 0.0,
        rider_weight_kg: args.weight,
        bike_weight_kg: args.bike_weight,
        trainer_difficulty_pct: args.difficulty.clamp(0.0, 100.0),
        slope_scale: args.slope_scale,
        steer_mode: "native".to_string(),
        invert_steer: false,
        steer_deadband_deg: args.steer_deadband.clamp(0.0, 15.0),
        steer_scale: args.steer_scale.clamp(0.1, 3.0),
        autopilot_mode: "native_ai".to_string(),
        units: if args.imperial {
            "imperial".to_string()
        } else {
            "metric".to_string()
        },
    };

    let trainer_cfg = TrainerConfig {
        rider_weight_kg: initial_control.rider_weight_kg,
        bike_weight_kg: initial_control.bike_weight_kg,
        trainer_difficulty: initial_control.trainer_difficulty_pct / 100.0,
        slope_scale: initial_control.slope_scale,
        ..Default::default()
    };
    let mut trainer = VirtualTrainer::new(trainer_cfg);
    let mut sterzo_cal = SterzoCalibration::default();
    let mut recorder = GpxRecorder::default();

    let socket = UdpSocket::bind(&args.bind).await?;
    let plugin_addr: SocketAddr = args.plugin_addr.parse()?;
    eprintln!(
        "[BRIDGE] Listening on {} -> plugin {} (mock ftms={} hrm={} sterzo={}, native_ble={})",
        args.bind,
        plugin_addr,
        mock_ftms,
        mock_hrm,
        mock_sterzo,
        !args.no_native_ble,
    );

    let (ftms_tx, ftms_rx) = watch::channel(FtmsReading::default());
    let (sim_tx, sim_rx) = watch::channel(SimTarget::default());
    let (hr_tx, hr_rx) = watch::channel(HrReading::default());
    let (sterzo_tx, sterzo_rx) = watch::channel(SterzoReading::default());
    let (pipe_tx, pipe_rx) = watch::channel(SteerPipeCommand::default());
    let (pipe_connected_tx, pipe_connected_rx) = watch::channel(false);

    let (want_ftms_tx, want_ftms_rx) = watch::channel(!args.no_native_ble && !mock_ftms);
    let (want_hrm_tx, want_hrm_rx) =
        watch::channel(!args.no_native_ble && !args.no_hr && !mock_hrm);
    let (want_sterzo_tx, want_sterzo_rx) =
        watch::channel(!args.no_native_ble && !args.no_sterzo && !mock_sterzo);

    let (target_ftms_tx, target_ftms_rx) = watch::channel(NativeTargetConfig::Auto);
    let (target_hrm_tx, target_hrm_rx) = watch::channel(NativeTargetConfig::Auto);
    let (target_sterzo_tx, target_sterzo_rx) = watch::channel(NativeTargetConfig::Auto);

    let shared_ble = Arc::new(SharedBle::new(args.sim_native_ble, !args.no_native_ble));
    let (scan_cmd_tx, scan_cmd_rx) = mpsc::channel::<BleScanCommand>(16);
    let initial_ble_scan = BleScanSnapshot {
        native_ble_available: !args.no_native_ble,
        ..Default::default()
    };
    let (ble_scan_tx, mut ble_scan_rx) = watch::channel(initial_ble_scan.clone());
    tokio::spawn(ble_manager::run_interactive_scan_task(
        shared_ble.clone(),
        scan_cmd_rx,
        ble_scan_tx,
    ));

    let (control_tx, mut control_rx) = watch::channel(initial_control.clone());
    let (action_tx, mut action_rx) = mpsc::channel::<BridgeAction>(16);
    let (webbt_tx, mut webbt_rx) = mpsc::channel::<WebBtSensorEvent>(64);
    let (ble_cmd_tx, mut ble_cmd_rx) = mpsc::channel::<NativeBleAction>(32);
    let (notice_tx, _) = broadcast::channel::<ServerClientNotice>(64);
    let ws_clients_count = Arc::new(AtomicUsize::new(0));
    let mut webbt_registry = WebBtRegistry::default();
    let initial_snapshot = UiSnapshot {
        game_state: "WAIT".to_string(),
        on_bike: false,
        in_air: false,
        override_enabled: true,
        autopilot: false,
        show_hud: true,
        bike_model: BIKE_MODELS[0].to_string(),
        bike_index: 0,
        pipe_connected: false,
        trainer_connected: false,
        sterzo_connected: false,
        hr_connected: false,
        ftms_status: DeviceStatus::default(),
        hrm_status: DeviceStatus::default(),
        sterzo_status: DeviceStatus::default(),
        sim_target: SimTargetSnapshot::default(),
        web_clients: 0,
        ble_scan: initial_ble_scan,
        recording: false,
        power_w: 0.0,
        cadence_rpm: 0.0,
        heart_rate_bpm: 0.0,
        target_speed_kmh: 0.0,
        actual_speed_kmh: 0.0,
        raw_grade_pct: 0.0,
        trainer_grade_pct: 0.0,
        steer_angle_deg: 0.0,
        steer_norm: 0.0,
        distance_m: 0.0,
        elapsed_s: 0,
        trackpoints: 0,
        last_saved_gpx: None,
        control: initial_control,
    };
    let (snapshot_tx, snapshot_rx) = watch::channel(initial_snapshot);

    if !args.no_native_ble {
        let trainer_filter = args.trainer.clone();
        tokio::spawn(ble_ftms::run_ftms_task(
            shared_ble.clone(),
            trainer_filter,
            ftms_tx,
            sim_rx,
            want_ftms_rx,
            target_ftms_rx,
        ));
        if !args.no_hr {
            tokio::spawn(ble_ftms::run_hr_task(
                shared_ble.clone(),
                hr_tx,
                want_hrm_rx,
                target_hrm_rx,
            ));
        }
        if !args.no_sterzo {
            let sterzo_filter = args.sterzo.clone();
            tokio::spawn(ble_sterzo::run_sterzo_task(
                shared_ble.clone(),
                sterzo_filter,
                sterzo_tx,
                want_sterzo_rx,
                target_sterzo_rx,
            ));
        }
    }

    if !args.no_pipe_steer {
        tokio::spawn(vicehook_pipe::run_steer_pipe_task(pipe_rx, pipe_connected_tx));
    }

    if !args.no_web {
        let web_addr: SocketAddr = args.web_addr.parse()?;
        let web_dir = resolve_web_dir(args.web_dir.clone());
        let web_state = WebState {
            control_tx: control_tx.clone(),
            snapshot_rx,
            action_tx,
            webbt_tx,
            ble_cmd_tx,
            notice_tx: notice_tx.clone(),
            ws_clients_count: ws_clients_count.clone(),
        };
        tokio::spawn(async move {
            if let Err(err) = web::run_web_server(web_addr, web_dir, web_state).await {
                eprintln!("[WEB] Server error: {err}");
            }
        });
    }

    let mut latest_tel: Option<(TelemetryPacket, Instant)> = None;
    let mut active_plugin_addr = plugin_addr;
    let mut last_saved_gpx: Option<String> = None;
    let mut seq = 0u32;
    let mut plugin_action_seq = 0u32;
    let mut plugin_action_code = plugin_action::NONE;
    let mut plugin_action_arg = 0u8;
    let mut recv_buf = [0u8; 128];
    let mut last_tick = Instant::now();
    let mut last_print = Instant::now();
    let mut last_ui_push = Instant::now() - Duration::from_millis(200);
    let mut ui_dirty = false;
    let mut loop_tick = tokio::time::interval(Duration::from_millis(33)); // ~30 Hz

    let ctrl_c = tokio::signal::ctrl_c();
    tokio::pin!(ctrl_c);

    loop {
        tokio::select! {
            _ = &mut ctrl_c => {
                eprintln!("\n[BRIDGE] Stopping...");
                break;
            }
            Ok(()) = control_rx.changed() => {
                ui_dirty = true;
            }
            Ok(()) = ble_scan_rx.changed() => {
                ui_dirty = true;
            }
            Some(ev) = webbt_rx.recv() => {
                if let Some(notice) = webbt_registry.apply_event(ev, Instant::now()) {
                    let _ = notice_tx.send(notice);
                }
                ui_dirty = true;
            }
            Some(cmd) = ble_cmd_rx.recv() => {
                match cmd {
                    NativeBleAction::Scan { action, filter } => {
                        let scan_cmd = match action {
                            BleScanAction::Start => BleScanCommand::Start { filter },
                            BleScanAction::Stop => BleScanCommand::Stop,
                            BleScanAction::Clear => BleScanCommand::Clear,
                        };
                        let _ = scan_cmd_tx.send(scan_cmd).await;
                    }
                    NativeBleAction::NativeConnect { sensor, device_id, device_name } => {
                        let _ = scan_cmd_tx.send(BleScanCommand::Stop).await;
                        if let Some(notice) = webbt_registry.force_release(sensor, "native_takeover") {
                            let _ = notice_tx.send(notice);
                        }
                        let mut updated = control_tx.borrow().clone();
                        match sensor {
                            SensorKind::Ftms => updated.mock_ftms = false,
                            SensorKind::Hrm => updated.mock_hrm = false,
                            SensorKind::Sterzo => updated.mock_sterzo = false,
                        }
                        updated.mock_enabled = updated.mock_ftms && updated.mock_hrm && updated.mock_sterzo;
                        let _ = control_tx.send(updated);
                        let target = NativeTargetConfig::Pinned { id: device_id, name: device_name };
                        match sensor {
                            SensorKind::Ftms => { let _ = target_ftms_tx.send(target); }
                            SensorKind::Hrm => { let _ = target_hrm_tx.send(target); }
                            SensorKind::Sterzo => { let _ = target_sterzo_tx.send(target); }
                        }
                    }
                    NativeBleAction::NativeDisconnect { sensor } => {
                        match sensor {
                            SensorKind::Ftms => { let _ = target_ftms_tx.send(NativeTargetConfig::Disconnected); }
                            SensorKind::Hrm => { let _ = target_hrm_tx.send(NativeTargetConfig::Disconnected); }
                            SensorKind::Sterzo => { let _ = target_sterzo_tx.send(NativeTargetConfig::Disconnected); }
                        }
                    }
                    NativeBleAction::NativeAuto { sensor } => {
                        if let Some(notice) = webbt_registry.force_release(sensor, "native_takeover") {
                            let _ = notice_tx.send(notice);
                        }
                        let mut updated = control_tx.borrow().clone();
                        match sensor {
                            SensorKind::Ftms => updated.mock_ftms = false,
                            SensorKind::Hrm => updated.mock_hrm = false,
                            SensorKind::Sterzo => updated.mock_sterzo = false,
                        }
                        updated.mock_enabled = updated.mock_ftms && updated.mock_hrm && updated.mock_sterzo;
                        let _ = control_tx.send(updated);
                        match sensor {
                            SensorKind::Ftms => { let _ = target_ftms_tx.send(NativeTargetConfig::Auto); }
                            SensorKind::Hrm => { let _ = target_hrm_tx.send(NativeTargetConfig::Auto); }
                            SensorKind::Sterzo => { let _ = target_sterzo_tx.send(NativeTargetConfig::Auto); }
                        }
                    }
                    NativeBleAction::ReleaseWebbt { sensor } => {
                        if let Some(notice) = webbt_registry.force_release(sensor, "released_by_client") {
                            let _ = notice_tx.send(notice);
                        }
                    }
                }
                ui_dirty = true;
            }
            Some(action) = action_rx.recv() => {
                ui_dirty = true;
                let mut enqueue_plugin = |code: u8, arg: u8| {
                    plugin_action_seq = plugin_action_seq.wrapping_add(1);
                    if plugin_action_seq == 0 {
                        plugin_action_seq = 1;
                    }
                    plugin_action_code = code;
                    plugin_action_arg = arg;
                };
                match action.kind {
                    ActionKind::SaveGpx => {
                        match save_gpx_now(&recorder, &args.out_dir, 0.0) {
                            Ok(name) => last_saved_gpx = name,
                            Err(err) => eprintln!("\n[GPX] Save failed: {err}"),
                        }
                    }
                    ActionKind::ResetRide => {
                        recorder = GpxRecorder::default();
                        trainer.reset();
                        eprintln!("\n[BRIDGE] Ride reset.");
                    }
                    ActionKind::ZeroSterzo => {
                        let ctrl = control_rx.borrow().clone();
                        if ctrl.mock_sterzo {
                            let mut updated = ctrl;
                            updated.mock_steer_deg = 0.0;
                            let _ = control_tx.send(updated);
                            eprintln!("\n[STERZO] Reset mock steering angle to 0.0°");
                        } else {
                            let now = Instant::now();
                            let angle = if let Some((wb, _, _)) = webbt_registry.active_sterzo(now) {
                                wb.angle_deg.unwrap_or(0.0)
                            } else {
                                let s = sterzo_rx.borrow().clone();
                                if s.connected { s.angle_deg } else { 0.0 }
                            };
                            sterzo_cal.center_deg = angle;
                            eprintln!("\n[STERZO] Zeroed center to {:.1}°", sterzo_cal.center_deg);
                        }
                    }
                    ActionKind::SpawnBike => {
                        enqueue_plugin(plugin_action::SPAWN_BIKE, action.arg);
                    }
                    ActionKind::CycleBike => {
                        enqueue_plugin(plugin_action::CYCLE_BIKE, 0);
                    }
                    ActionKind::SelectBike => {
                        enqueue_plugin(plugin_action::SELECT_BIKE, action.arg);
                    }
                    ActionKind::ToggleOverride => {
                        enqueue_plugin(plugin_action::TOGGLE_OVERRIDE, 0);
                    }
                    ActionKind::ToggleAutopilot => {
                        enqueue_plugin(plugin_action::TOGGLE_AUTOPILOT, 0);
                    }
                    ActionKind::ToggleHud => {
                        enqueue_plugin(plugin_action::TOGGLE_HUD, 0);
                    }
                }
            }
            _ = loop_tick.tick() => {
                // Drain all pending telemetry packets (keep newest).
                while let Ok((n, src)) = socket.try_recv_from(&mut recv_buf) {
                    if let Some(pkt) = TelemetryPacket::from_bytes(&recv_buf[..n]) {
                        if active_plugin_addr != src {
                            active_plugin_addr = src;
                            eprintln!("\n[BRIDGE] Plugin telemetry from {src}");
                        }
                        latest_tel = Some((pkt, Instant::now()));
                    }
                }

                let now = Instant::now();
                let dt_s = now.duration_since(last_tick).as_secs_f32().clamp(0.001, 0.25);
                last_tick = now;

                let ctrl = control_rx.borrow().clone();
                trainer.cfg.rider_weight_kg = ctrl.rider_weight_kg;
                trainer.cfg.bike_weight_kg = ctrl.bike_weight_kg;
                trainer.cfg.trainer_difficulty = (ctrl.trainer_difficulty_pct / 100.0).clamp(0.0, 1.0);
                trainer.cfg.slope_scale = ctrl.slope_scale;
                sterzo_cal.invert = ctrl.invert_steer;
                sterzo_cal.deadzone_deg = ctrl.steer_deadband_deg;
                sterzo_cal.scale = ctrl.steer_scale;

                let tel_fresh = latest_tel
                    .as_ref()
                    .filter(|(_, ts)| now.duration_since(*ts) <= Duration::from_millis(1000))
                    .map(|(pkt, _)| *pkt);

                let on_bike = tel_fresh
                    .map(|t| (t.flags & tel_flags::ON_BIKE) != 0)
                    .unwrap_or(false);
                let in_air = tel_fresh
                    .map(|t| (t.flags & tel_flags::IN_AIR) != 0)
                    .unwrap_or(false);
                let override_enabled = tel_fresh
                    .map(|t| (t.flags & tel_flags::OVERRIDE_ON) != 0)
                    .unwrap_or(true);
                let autopilot = tel_fresh
                    .map(|t| (t.flags & tel_flags::AUTOPILOT_ON) != 0)
                    .unwrap_or(false);
                let show_hud = tel_fresh
                    .map(|t| (t.flags & tel_flags::HUD_ON) != 0)
                    .unwrap_or(true);
                let ai_slowing = tel_fresh
                    .map(|t| (t.flags & tel_flags::AI_SLOWING) != 0)
                    .unwrap_or(false);
                let bike_index = tel_fresh
                    .map(|t| tel_flags::decode_bike_idx(t.flags))
                    .unwrap_or(0);
                let pipe_connected = *pipe_connected_rx.borrow();
                let game_grade_pct = tel_fresh.map(|t| t.grade_pct).unwrap_or(0.0);
                let grade_pct = if ctrl.mock_grade_override {
                    ctrl.mock_grade_pct
                } else {
                    game_grade_pct
                };
                let wind_mps = tel_fresh.map(|t| t.wind_speed_mps).unwrap_or(0.0);
                let actual_speed_mps = tel_fresh.map(|t| t.actual_speed_mps).unwrap_or(0.0);

                let ftms_target = target_ftms_tx.borrow().clone();
                let hrm_target = target_hrm_tx.borrow().clone();
                let sterzo_target = target_sterzo_tx.borrow().clone();

                let want_native_ftms = !args.no_native_ble
                    && !ctrl.mock_ftms
                    && !webbt_registry.is_claimed(SensorKind::Ftms)
                    && !ftms_target.is_disconnected();
                let want_native_hrm = !args.no_native_ble
                    && !args.no_hr
                    && !ctrl.mock_hrm
                    && !webbt_registry.is_claimed(SensorKind::Hrm)
                    && !hrm_target.is_disconnected();
                let want_native_sterzo = !args.no_native_ble
                    && !args.no_sterzo
                    && !ctrl.mock_sterzo
                    && !webbt_registry.is_claimed(SensorKind::Sterzo)
                    && !sterzo_target.is_disconnected();

                want_ftms_tx.send_if_modified(|cur| {
                    if *cur != want_native_ftms {
                        *cur = want_native_ftms;
                        true
                    } else {
                        false
                    }
                });
                want_hrm_tx.send_if_modified(|cur| {
                    if *cur != want_native_hrm {
                        *cur = want_native_hrm;
                        true
                    } else {
                        false
                    }
                });
                want_sterzo_tx.send_if_modified(|cur| {
                    if *cur != want_native_sterzo {
                        *cur = want_native_sterzo;
                        true
                    } else {
                        false
                    }
                });

                let ftms = ftms_rx.borrow().clone();
                let native_hr = hr_rx.borrow().clone();
                let sterzo_reading = sterzo_rx.borrow().clone();

                let resolved = resolve_sensors(
                    &ctrl,
                    &webbt_registry,
                    &ftms,
                    &native_hr,
                    &sterzo_reading,
                    (want_native_ftms, want_native_hrm, want_native_sterzo),
                    (&ftms_target, &hrm_target, &sterzo_target),
                    now,
                );
                let trainer_ok = resolved.trainer_ok;
                let power_w = resolved.power_w;
                let cadence_rpm = resolved.cadence_rpm;
                let brake = resolved.brake;
                let hr_bpm = resolved.hr_bpm;
                let sterzo_ok = resolved.sterzo_ok;
                let steer_angle_deg = resolved.steer_angle_deg;

                let effective_grade_for_physics = if on_bike || ctrl.mock_grade_override {
                    grade_pct
                } else {
                    0.0
                };

                let use_native_ai = ctrl.autopilot_mode == "native_ai";
                let mut target_speed_mps = trainer.step(
                    dt_s,
                    power_w,
                    cadence_rpm,
                    effective_grade_for_physics,
                    wind_mps,
                    brake,
                );
                let ai_decel_active = on_bike
                    && !in_air
                    && override_enabled
                    && autopilot
                    && use_native_ai
                    && (ai_slowing || (actual_speed_mps < 0.5 && target_speed_mps > 2.5));
                if ai_decel_active {
                    target_speed_mps = trainer.sync_external_decel(dt_s, actual_speed_mps, true);
                }

                let grade_active = on_bike || ctrl.mock_grade_override;
                let display_trainer_grade = if grade_active {
                    trainer.cfg.trainer_grade_pct(grade_pct)
                } else {
                    0.0
                };
                // Force 0% grade to real smart trainers whenever FTMS is mocked for safety.
                let phys_trainer_grade =
                    physical_trainer_grade_pct(ctrl.mock_ftms, grade_active, display_trainer_grade);
                let cw = (trainer.cfg.aero_coeff() as f32).clamp(0.1, 2.0);
                let _ = sim_tx.send(SimTarget {
                    wind_mps,
                    grade_pct: phys_trainer_grade,
                    crr: trainer.cfg.crr,
                    cw,
                });
                let sim_target_snapshot = SimTargetSnapshot {
                    wind_mps,
                    grade_pct: phys_trainer_grade,
                    crr: trainer.cfg.crr,
                    cw,
                };

                let steer_norm = if sterzo_ok {
                    if resolved.sterzo_use_zero_center {
                        let tmp = SterzoCalibration {
                            center_deg: 0.0,
                            ..sterzo_cal
                        };
                        tmp.normalize(steer_angle_deg, target_speed_mps)
                    } else {
                        sterzo_cal.normalize(steer_angle_deg, target_speed_mps)
                    }
                } else {
                    0.0
                };
                let use_native_steer =
                    ctrl.steer_mode == "native" || ctrl.steer_mode == "both";
                let use_pipe_steer =
                    ctrl.steer_mode == "pipe" || ctrl.steer_mode == "both";

                let _ = pipe_tx.send(SteerPipeCommand {
                    active: use_pipe_steer && sterzo_ok && on_bike && !args.no_pipe_steer,
                    steer_norm,
                });

                // Record 1 Hz GPX trackpoint when on bike and moving.
                let mut recording = false;
                if let Some(tel) = tel_fresh {
                    let move_speed = tel.actual_speed_mps.max(target_speed_mps);
                    if on_bike && move_speed > 0.1 {
                        recorder.record_sample(
                            Utc::now(),
                            [tel.pos_x, tel.pos_y, tel.pos_z],
                            move_speed,
                            power_w,
                            cadence_rpm,
                            hr_bpm,
                        );
                        recording = true;
                    }
                }

                let imperial_units = ctrl.units == "imperial";
                let mut flags = cmd_flags::ACTIVE;
                if trainer_ok {
                    flags |= cmd_flags::TRAINER_OK;
                }
                if sterzo_ok {
                    flags |= cmd_flags::STERZO_OK;
                }
                if recording {
                    flags |= cmd_flags::RECORDING;
                }
                if ctrl.mock_ftms {
                    flags |= cmd_flags::MOCK_MODE;
                }
                if use_native_steer {
                    flags |= cmd_flags::NATIVE_STEER;
                }
                if use_native_ai {
                    flags |= cmd_flags::AUTO_NATIVE_AI;
                }
                if imperial_units {
                    flags |= cmd_flags::IMPERIAL_UNITS;
                }

                seq = seq.wrapping_add(1);
                let cmd = CommandPacket {
                    seq,
                    flags,
                    target_speed_mps,
                    power_w,
                    cadence_rpm,
                    heart_rate_bpm: hr_bpm,
                    steer_norm,
                    steer_angle_deg,
                    brake,
                    distance_m: recorder.total_distance_m,
                    elapsed_s: recorder.moving_time_s as u32,
                    action_seq: plugin_action_seq,
                    action_code: plugin_action_code,
                    action_arg: plugin_action_arg,
                };
                let _ = socket.send_to(&cmd.to_bytes(), active_plugin_addr).await;

                let game_state = match tel_fresh {
                    Some(_) if on_bike => "BIKE",
                    Some(_) => "FOOT",
                    None => "WAIT",
                };

                if ui_dirty || now.duration_since(last_ui_push) >= Duration::from_millis(100) {
                    ui_dirty = false;
                    last_ui_push = now;
                    let ble_scan = ble_scan_rx.borrow().clone();
                    let web_clients = ws_clients_count.load(Ordering::Relaxed);
                    let _ = snapshot_tx.send(UiSnapshot {
                        game_state: game_state.to_string(),
                        on_bike,
                        in_air,
                        override_enabled,
                        autopilot,
                        show_hud,
                        bike_model: BIKE_MODELS[bike_index].to_string(),
                        bike_index,
                        pipe_connected,
                        trainer_connected: resolved.trainer_ok,
                        sterzo_connected: resolved.sterzo_ok,
                        hr_connected: resolved.hr_connected,
                        ftms_status: resolved.ftms_status,
                        hrm_status: resolved.hrm_status,
                        sterzo_status: resolved.sterzo_status,
                        sim_target: sim_target_snapshot,
                        web_clients,
                        ble_scan,
                        recording,
                        power_w,
                        cadence_rpm,
                        heart_rate_bpm: hr_bpm,
                        target_speed_kmh: target_speed_mps * 3.6,
                        actual_speed_kmh: actual_speed_mps * 3.6,
                        raw_grade_pct: grade_pct,
                        trainer_grade_pct: display_trainer_grade,
                        steer_angle_deg,
                        steer_norm,
                        distance_m: recorder.total_distance_m,
                        elapsed_s: recorder.moving_time_s as u32,
                        trackpoints: recorder.point_count(),
                        last_saved_gpx: last_saved_gpx.clone(),
                        control: ctrl,
                    });
                }

                if last_print.elapsed() >= Duration::from_millis(500) {
                    last_print = now;
                    let (spd_val, spd_unit, dist_val, dist_unit) = if imperial_units {
                        (
                            target_speed_mps * 2.236_936_3,
                            "mph",
                            recorder.total_distance_m / 1609.344,
                            "mi",
                        )
                    } else {
                        (
                            target_speed_mps * 3.6,
                            "km/h",
                            recorder.total_distance_m / 1000.0,
                            "km",
                        )
                    };
                    eprint!(
                        "\r[LIVE] {} | {:.0}W {:.0}RPM {:.0}BPM | {:.1}{} | G:{:+.1}% (T:{:+.1}%) | S:{:+.1}° | {:.2}{} ({}pts)   ",
                        game_state,
                        power_w,
                        cadence_rpm,
                        hr_bpm,
                        spd_val,
                        spd_unit,
                        grade_pct,
                        display_trainer_grade,
                        steer_angle_deg,
                        dist_val,
                        dist_unit,
                        recorder.point_count(),
                    );
                    let _ = std::io::stderr().flush();
                }
            }
        }
    }

    // Safety reset: command 0% grade to smart trainer on shutdown.
    let _ = sim_tx.send(SimTarget::default());
    tokio::time::sleep(Duration::from_millis(100)).await;

    if save_gpx_now(&recorder, &args.out_dir, args.min_distance)?.is_none() {
        eprintln!(
            "[GPX] Skipped save ({} pts, {:.1} m < min {:.1} m)",
            recorder.point_count(),
            recorder.total_distance_m,
            args.min_distance,
        );
    }

    Ok(())
}
