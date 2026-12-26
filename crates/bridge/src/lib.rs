//! `gtbikevi-bridge` library entry point for both the standalone daemon and embedded hosts.

mod ble_ftms;
mod ble_manager;
mod ble_sterzo;
pub mod config;
mod map_sync;
mod plugin_deploy;
pub mod road_builder;
mod routes;
mod sensors;
pub mod storage;
pub mod tunnel;
mod vicehook_pipe;
mod web;

pub use config::{
    AutopilotMode, ControlPatch, ControlState, GameState, MockSensors, PersistedConfig, SteerMode,
    Units, DEFAULT_WEB_ADDR,
};
pub use plugin_deploy::PluginDeployStatus;
pub use web::EmbeddedAssetLookup;

/// Optional desktop autostart hook supplied by embedded GUI hosts (e.g. Tauri).
pub trait AutostartBridge: Send + Sync + 'static {
    fn is_enabled(&self) -> anyhow::Result<bool>;
    fn set_enabled(&self, enabled: bool) -> anyhow::Result<bool>;
}

use std::collections::VecDeque;
use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{Local, Utc};
use clap::{Parser, Subcommand};
use gtbikevi_physics::{
    gpx, wgs84_to_world, GpxRecorder, RoadGraph, RoutePoint, SterzoCalibration, TrainerConfig,
    VirtualTrainer,
};
use gtbikevi_protocol::{
    bike_profile, cmd_flags, hud_mode, plugin_action, surface, tel_flags, BridgeToPlugin,
    CommandPacket, PluginToBridge, SpawnAtTarget, TelemetryPacket, BIKE_MODELS, BRIDGE_UDP_ADDR,
    PLUGIN_UDP_ADDR,
};
use tokio::net::UdpSocket;
use tokio::sync::{broadcast, mpsc, oneshot, watch, Notify, RwLock};

use ble_ftms::{FtmsReading, HrReading, SimTarget};
use ble_manager::{BleScanCommand, SharedBle};
use ble_sterzo::SterzoReading;
use config::CliConfigOverrides;
use routes::{ActiveRouteRunner, MapGraphState, RouteManager};
use sensors::{
    physical_trainer_grade_pct, resolve_sensors, BleScanAction, BleScanSnapshot, DeviceStatus,
    NativeBleAction, NativeTargetConfig, SensorKind, ServerClientNotice, SimTargetSnapshot,
    WebBtRegistry, WebBtSensorEvent,
};
use storage::{PersistedActiveRoute, SessionJournal};
use tunnel::TunnelManager;
use vicehook_pipe::SteerPipeCommand;
use web::{ActionKind, BridgeAction, UiHistoryPoint, UiSnapshot, WebState};

const MAX_HISTORY_POINTS: usize = 150; // 2s cadence = 5-minute rolling window
const HISTORY_SAMPLE_INTERVAL: Duration = Duration::from_secs(2);
const SESSION_CHECKPOINT_INTERVAL: Duration = Duration::from_secs(5);
const CONFIG_SAVE_DEBOUNCE: Duration = Duration::from_millis(300);
const ROUTE_SEND_INTERVAL: Duration = Duration::from_millis(200); // ~5 Hz

#[derive(Subcommand, Debug)]
pub enum BridgeCommand {
    /// Download or refresh cached Leonida map files from GTAVIMap
    Map {
        #[command(subcommand)]
        action: map_sync::MapAction,
    },
    /// Install the bundled GTBikeVI.asi plugin into VODKA's mods directory
    DeployPlugin {
        /// Optional explicit VODKA mods directory (defaults to auto-detection)
        #[arg(long)]
        mods_dir: Option<PathBuf>,
    },
}

#[derive(Parser, Debug)]
#[command(
    name = "gtbikevi-bridge",
    about = "BLE FTMS + Sterzo Smart companion daemon and Web UI for GTBikeVI"
)]
pub struct Args {
    #[command(subcommand)]
    pub command: Option<BridgeCommand>,

    /// Run without the desktop GUI window (used by GTBikeVI.exe service/CLI mode)
    #[arg(long)]
    pub headless: bool,

    /// Path to persistent config.toml (defaults to ~/.config/gtbikevi/config.toml)
    #[arg(long)]
    pub config: Option<PathBuf>,
    /// Disable reading/writing config.toml and active-session.jsonl
    #[arg(long)]
    pub no_config: bool,
    /// Skip resuming active-session.jsonl on startup
    #[arg(long)]
    pub no_resume: bool,

    /// Start with mock inputs enabled for all devices (can be toggled per device in the Web UI)
    #[arg(long)]
    pub mock: bool,
    /// Start with FTMS trainer mocked
    #[arg(long)]
    pub mock_ftms: bool,
    /// Start with Heart Rate Monitor mocked
    #[arg(long)]
    pub mock_hrm: bool,
    /// Start with Elite Sterzo Smart mocked
    #[arg(long)]
    pub mock_sterzo: bool,
    /// Disable all native (btleplug) BLE tasks (Web Bluetooth & mock remain available)
    #[arg(long)]
    pub no_native_ble: bool,
    /// Simulated native BLE peripherals for deterministic UI/E2E testing
    #[arg(long, hide = true)]
    pub sim_native_ble: bool,
    #[arg(long, default_value_t = 200.0)]
    pub mock_watts: f32,
    #[arg(long, default_value_t = 85.0)]
    pub mock_cadence: f32,
    #[arg(long, default_value_t = 140.0)]
    pub mock_hr: f32,
    #[arg(long, default_value_t = 0.0)]
    pub mock_steer: f32,

    /// Optional substring filter for FTMS trainer Bluetooth name
    #[arg(long)]
    pub trainer: Option<String>,
    /// Optional substring filter for BLE Heart Rate monitor Bluetooth name
    #[arg(long)]
    pub hrm: Option<String>,
    /// Optional substring filter for Elite Sterzo Smart Bluetooth name
    #[arg(long)]
    pub sterzo: Option<String>,
    /// Disable Elite Sterzo Smart BLE discovery
    #[arg(long)]
    pub no_sterzo: bool,
    /// Disable standalone BLE Heart Rate (0x180D) discovery
    #[arg(long)]
    pub no_hr: bool,
    /// Disable steering injection via \\.\pipe\ViceHook
    #[arg(long)]
    pub no_pipe_steer: bool,

    /// Rider weight in kg (overrides config.toml)
    #[arg(long)]
    pub weight: Option<f32>,
    /// Functional Threshold Power in watts (50..1000, overrides config.toml)
    #[arg(long)]
    pub ftp: Option<f32>,
    /// Trainer difficulty percentage (0..100, scales uphill grade only, overrides config.toml)
    #[arg(long)]
    pub difficulty: Option<f32>,
    /// Multiplier applied to GTA VI road grade (0.5 matches GTBikeV, overrides config.toml)
    #[arg(long)]
    pub slope_scale: Option<f32>,

    /// Directory where GPX ride recordings are saved (overrides config.toml)
    #[arg(long)]
    pub out_dir: Option<PathBuf>,
    /// Minimum recorded distance (meters) required to auto-save GPX on exit (overrides config.toml)
    #[arg(long)]
    pub min_distance: Option<f32>,

    /// Local UDP bind address for incoming telemetry from GTBikeVI.asi
    #[arg(long, default_value = BRIDGE_UDP_ADDR)]
    pub bind: String,
    /// Destination UDP address for GTBikeVI.asi
    #[arg(long, default_value = PLUGIN_UDP_ADDR)]
    pub plugin_addr: String,

    /// Local HTTP/WebSocket address for the companion Web UI (overrides config.toml)
    #[arg(long)]
    pub web_addr: Option<String>,
    /// Optional path to the `web/` static UI directory
    #[arg(long)]
    pub web_dir: Option<PathBuf>,
    /// Disable the companion Web UI HTTP/WebSocket server
    #[arg(long)]
    pub no_web: bool,
    /// Display speed, distance, and weight in imperial units (mph, mi, lb; overrides config.toml)
    #[arg(long)]
    pub imperial: bool,
    /// Sterzo steering deadband in degrees (0..15, overrides config.toml)
    #[arg(long)]
    pub steer_deadband: Option<f32>,
    /// Sterzo steering output scaling multiplier (0.1..3.0, overrides config.toml)
    #[arg(long)]
    pub steer_scale: Option<f32>,
}

/// Construct default bridge arguments matching CLI defaults (for embedded hosts such as Tauri).
pub fn default_bridge_args() -> Args {
    Args::parse_from(["gtbikevi-bridge"])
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
    out_dir: &Path,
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

fn make_history_point(
    power_w: f32,
    hr_bpm: f32,
    elev_m: f32,
    grade_pct: f32,
    distance_m: f32,
) -> UiHistoryPoint {
    UiHistoryPoint {
        power_w: power_w.max(0.0).round(),
        hr_bpm: hr_bpm.max(0.0).round(),
        elev_m: (elev_m * 10.0).round() / 10.0,
        grade_pct: (grade_pct * 10.0).round() / 10.0,
        distance_m: (finite_or(distance_m, 0.0).max(0.0) * 10.0).round() / 10.0,
    }
}

fn seed_history_from_recorder(recorder: &GpxRecorder) -> VecDeque<UiHistoryPoint> {
    let mut history = VecDeque::with_capacity(MAX_HISTORY_POINTS);
    let mut last_ts: Option<chrono::DateTime<Utc>> = None;
    let mut prev_pos: Option<[f32; 3]> = None;
    let mut cum_dist_m = 0.0f32;
    let mut bucketed = Vec::new();
    for pt in recorder.points() {
        let (x, y) =
            wgs84_to_world(gpx::DEFAULT_ORIGIN_LAT, gpx::DEFAULT_ORIGIN_LON, pt.lat, pt.lon);
        let pos = [x, y, pt.ele_m];
        if let Some(prev) = prev_pos {
            let dx = pos[0] - prev[0];
            let dy = pos[1] - prev[1];
            let dz = pos[2] - prev[2];
            let step = (dx * dx + dy * dy + dz * dz).sqrt();
            if step.is_finite() && step < 100.0 {
                cum_dist_m += step;
            }
        }
        prev_pos = Some(pos);

        let take = match last_ts {
            None => true,
            Some(prev) => (pt.time_utc - prev).num_milliseconds() >= 1900,
        };
        if take {
            bucketed.push((pt, cum_dist_m));
            last_ts = Some(pt.time_utc);
        }
    }
    let offset_m = (recorder.total_distance_m - cum_dist_m).max(0.0);
    let skip = bucketed.len().saturating_sub(MAX_HISTORY_POINTS);
    for (pt, d_m) in bucketed.into_iter().skip(skip) {
        history.push_back(make_history_point(
            pt.power_w,
            pt.heart_rate_bpm,
            pt.ele_m,
            pt.grade_pct,
            d_m + offset_m,
        ));
    }
    history
}

#[inline]
fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

fn load_graph_into_manager(rm: &Arc<RwLock<RouteManager>>, g_dir: &Path) {
    let t0 = Instant::now();
    match RoadGraph::load_from_dir(g_dir) {
        Ok(graph) => {
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            let nodes = graph.node_count();
            let edges = graph.edge_count();
            let shapes = graph.shape_count();
            let has_meta = graph.has_meta();
            let mut mgr = rm.blocking_write();
            mgr.set_graph_ready(Arc::new(graph));
            eprintln!(
                "[ROUTE] Loaded Leonida road graph in {ms:.0} ms ({nodes} nodes, {edges} edges, {shapes} shapes, meta={has_meta})"
            );
        }
        Err(err) => {
            let mut mgr = rm.blocking_write();
            mgr.graph_state = MapGraphState::Failed(format!("failed to load road graph: {err}"));
            eprintln!("[ROUTE] Failed to load Leonida road graph: {err}");
        }
    }
}

fn resolve_deploy_mods_dir(
    cli_mods_dir: Option<&Path>,
    config_override: Option<&Path>,
    no_config: bool,
) -> Option<PathBuf> {
    if let Some(dir) = cli_mods_dir.filter(|p| !p.as_os_str().is_empty()) {
        return Some(dir.to_path_buf());
    }
    if no_config {
        return None;
    }
    let cfg_path = config_override
        .map(|p| storage::expand_tilde(&p.to_string_lossy()))
        .or_else(storage::default_config_path)?;
    storage::load_config(&cfg_path)
        .ok()
        .flatten()
        .and_then(|cfg| cfg.plugin_mods_dir)
        .map(|s| storage::expand_tilde(&s))
}

fn run_subcommand(
    command: BridgeCommand,
    embedded_asi: Option<&'static [u8]>,
    config_override: Option<&Path>,
    no_config: bool,
) -> anyhow::Result<()> {
    match command {
        BridgeCommand::Map { action } => match action {
            map_sync::MapAction::Sync {
                dir,
                force,
                remote_only,
            } => {
                let target_dir = dir
                    .as_deref()
                    .map(|p| storage::expand_tilde(&p.to_string_lossy()))
                    .or_else(storage::default_map_dir)
                    .unwrap_or_else(|| PathBuf::from("leonida-map"));
                let report = map_sync::sync_map_cache_with_options(&target_dir, force, remote_only)?;
                eprintln!(
                    "[MAP] Sync complete at {} (downloaded/built: {}, skipped: {})",
                    storage::contract_tilde(&target_dir),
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
                Ok(())
            }
            map_sync::MapAction::Build {
                dir,
                game_dir,
                vicerpf,
                xml_dir,
                stunt_jumps_xml,
                downhill_xml_dir,
            } => {
                let target_dir = dir
                    .as_deref()
                    .map(|p| storage::expand_tilde(&p.to_string_lossy()))
                    .or_else(storage::default_map_dir)
                    .unwrap_or_else(|| PathBuf::from("leonida-map"));
                let opts = road_builder::RoadBuildOptions {
                    out_dir: target_dir.clone(),
                    game_dir: game_dir
                        .as_deref()
                        .map(|p| storage::expand_tilde(&p.to_string_lossy())),
                    vicerpf: vicerpf
                        .as_deref()
                        .map(|p| storage::expand_tilde(&p.to_string_lossy())),
                    xml_dir: xml_dir
                        .as_deref()
                        .map(|p| storage::expand_tilde(&p.to_string_lossy())),
                    stunt_jumps_xml: stunt_jumps_xml
                        .as_deref()
                        .map(|p| storage::expand_tilde(&p.to_string_lossy())),
                    downhill_xml_dir: downhill_xml_dir
                        .as_deref()
                        .map(|p| storage::expand_tilde(&p.to_string_lossy())),
                };
                let report = road_builder::build_road_network(&opts)?;
                println!("{}", serde_json::to_string_pretty(&report)?);
                eprintln!(
                    "[MAP] Built road network at {} ({} nodes, {} undirected edges, {} shapes, {} stunt jumps, {} downhill routes)",
                    storage::contract_tilde(&target_dir),
                    report.output_nodes,
                    report.output_undirected_edges,
                    report.output_shapes,
                    report.stunt_jumps,
                    report.downhill_routes,
                );
                Ok(())
            }
        },
        BridgeCommand::DeployPlugin { mods_dir } => {
            let Some(bytes) = embedded_asi else {
                anyhow::bail!(
                    "GTBikeVI.asi is not bundled in this binary. Use the GTBikeVI.exe release build or copy target/release/GTBikeVI.asi into VODKA's mods folder."
                );
            };
            let target_dir = resolve_deploy_mods_dir(mods_dir.as_deref(), config_override, no_config);
            let status = plugin_deploy::install_plugin(bytes, target_dir.as_deref())?;
            println!(
                "[PLUGIN] Installed GTBikeVI.asi -> {} (status={}, vicehook_present={})",
                status.installed_path.as_deref().unwrap_or("<unknown>"),
                status.status,
                status.vicehook_present,
            );
            if !status.vicehook_present {
                eprintln!(
                    "[PLUGIN] Warning: ViceHook.dll was not found in '{}'. Install ViceHook before launching GTA VI.",
                    status.mods_dir.as_deref().unwrap_or("<unknown>")
                );
            }
            Ok(())
        }
    }
}

/// CLI entrypoint for `gtbikevi-bridge.exe` (no embedded desktop assets).
pub fn run_cli() -> anyhow::Result<()> {
    run_cli_with_embedded(None, None)
}

/// CLI entrypoint accepting optional embedded `GTBikeVI.asi` and runtime `web/` lookup.
pub fn run_cli_with_embedded(
    embedded_asi: Option<&'static [u8]>,
    embedded_web: Option<EmbeddedAssetLookup>,
) -> anyhow::Result<()> {
    let args = Args::parse();
    if let Some(command) = args.command {
        return run_subcommand(command, embedded_asi, args.config.as_deref(), args.no_config);
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    rt.block_on(async move {
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        tokio::spawn(async move {
            let _ = tokio::signal::ctrl_c().await;
            let _ = shutdown_tx.send(());
        });
        run_bridge_with_embedded(
            args,
            shutdown_rx,
            embedded_asi,
            embedded_web,
            None,
            None,
        )
        .await
    })
}

/// Run the bridge daemon loop until `shutdown` resolves or is dropped.
pub async fn run_bridge_with_shutdown(
    args: Args,
    shutdown: oneshot::Receiver<()>,
) -> anyhow::Result<()> {
    run_bridge_with_embedded(args, shutdown, None, None, None, None).await
}

/// Run the bridge daemon loop with optional embedded assets, desktop autostart hook,
/// and web server bind readiness signal.
pub async fn run_bridge_with_embedded(
    args: Args,
    mut shutdown: oneshot::Receiver<()>,
    embedded_asi: Option<&'static [u8]>,
    embedded_web: Option<EmbeddedAssetLookup>,
    autostart: Option<Arc<dyn AutostartBridge>>,
    ready_tx: Option<oneshot::Sender<SocketAddr>>,
) -> anyhow::Result<()> {
    if let Some(command) = args.command {
        return run_subcommand(command, embedded_asi, args.config.as_deref(), args.no_config);
    }

    // E2E/simulated BLE runs stay strictly in-memory so they never read or mutate user files.
    let persist_enabled = !args.no_config && !args.sim_native_ble;
    let config_path = if persist_enabled {
        args.config
            .as_deref()
            .map(|p| storage::expand_tilde(&p.to_string_lossy()))
            .or_else(storage::default_config_path)
    } else {
        None
    };
    let session_path = if persist_enabled {
        config_path
            .as_deref()
            .map(storage::session_path_for_config)
            .or_else(storage::default_session_path)
    } else {
        None
    };
    let routes_dir = if persist_enabled {
        config_path
            .as_deref()
            .map(storage::routes_dir_for_config)
            .or_else(storage::default_routes_dir)
    } else {
        None
    };
    let map_dir = if persist_enabled {
        config_path
            .as_deref()
            .map(storage::map_dir_for_config)
            .or_else(storage::default_map_dir)
            .unwrap_or_else(|| PathBuf::from("leonida-map"))
    } else {
        PathBuf::from("leonida-map")
    };
    let tunnel_bin_dir = config_path
        .as_deref()
        .and_then(|p| p.parent())
        .map(|d| d.join("bin"))
        .or_else(|| storage::home_dir().map(|h| h.join(".config").join("gtbikevi").join("bin")));
    let display_config_path = config_path.as_deref().map(storage::contract_tilde);
    let mut config_exists = !persist_enabled
        || config_path
            .as_deref()
            .is_some_and(|p| p.is_file());

    let mut disk_cfg = if let Some(ref cfg_path) = config_path {
        match storage::load_config(cfg_path) {
            Ok(Some(loaded)) => {
                eprintln!(
                    "[BRIDGE] Loaded config from {}",
                    storage::contract_tilde(cfg_path)
                );
                loaded
            }
            Ok(None) => PersistedConfig::default(),
            Err(err) => {
                eprintln!(
                    "[BRIDGE] Warning: failed to parse config {} ({err}); using defaults",
                    storage::contract_tilde(cfg_path)
                );
                PersistedConfig::default()
            }
        }
    } else {
        PersistedConfig::default()
    };

    // Keep disk_cfg free of one-off CLI overrides so Web UI edits never persist transient flags.
    let mut effective_cfg = disk_cfg.clone();
    effective_cfg.merge_cli_overrides(CliConfigOverrides {
        weight: args.weight,
        ftp: args.ftp,
        difficulty: args.difficulty,
        slope_scale: args.slope_scale,
        imperial: args.imperial,
        steer_deadband: args.steer_deadband,
        steer_scale: args.steer_scale,
        trainer: args.trainer.clone(),
        hrm: args.hrm.clone(),
        sterzo: args.sterzo.clone(),
        out_dir: args.out_dir.clone(),
        min_distance: args.min_distance,
        web_addr: args.web_addr.clone(),
    });

    let mut out_dir = storage::expand_tilde(&effective_cfg.out_dir);
    let mut min_distance = effective_cfg.min_distance_m;
    let web_addr_str = effective_cfg.web_addr.clone();
    let trainer_filter_cfg = effective_cfg.trainer_filter.clone();
    let hrm_filter_cfg = effective_cfg.hrm_filter.clone();
    let sterzo_filter_cfg = effective_cfg.sterzo_filter.clone();

    let mock_ftms = args.mock || args.mock_ftms;
    let mock_hrm = args.mock || args.mock_hrm;
    let mock_sterzo = args.mock || args.mock_sterzo;

    let initial_control = ControlState {
        mock: MockSensors {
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
        },
        persisted: effective_cfg,
    };

    let initial_profile = bike_profile(0);
    let initial_bike_weight_kg = initial_control
        .persisted
        .bike_weight_override_kg
        .unwrap_or(initial_profile.weight_kg);
    let trainer_cfg = TrainerConfig {
        rider_weight_kg: initial_control.persisted.rider_weight_kg,
        bike_weight_kg: initial_bike_weight_kg,
        cda: initial_profile.cda,
        trainer_difficulty: initial_control.persisted.trainer_difficulty_pct / 100.0,
        slope_scale: initial_control.persisted.slope_scale,
        ..Default::default()
    };
    let mut trainer = VirtualTrainer::new(trainer_cfg);
    let mut sterzo_cal = SterzoCalibration {
        center_deg: initial_control.persisted.sterzo_center_deg,
        ..Default::default()
    };
    let mut recorder = GpxRecorder::default();
    let mut last_saved_gpx: Option<String> = None;
    let mut resumed_active_route: Option<PersistedActiveRoute> = None;
    let mut session_resumed = false;

    if !args.no_resume {
        if let Some(ref sess_path) = session_path {
            match storage::load_active_session(sess_path) {
                Ok(Some(session)) => {
                    last_saved_gpx = session.last_saved_gpx;
                    resumed_active_route = session.active_route;
                    recorder = GpxRecorder::from_snapshot(session.recorder);
                    let pts = recorder.point_count();
                    if pts > 0 || recorder.total_distance_m > 0.0 {
                        session_resumed = true;
                        let secs = recorder.moving_time_s as u64;
                        eprintln!(
                            "[BRIDGE] Resumed active session: {:.2} km, {:02}:{:02} ({} trackpoints)",
                            recorder.total_distance_m / 1000.0,
                            secs / 60,
                            secs % 60,
                            pts,
                        );
                    }
                }
                Ok(None) => {}
                Err(err) => {
                    eprintln!(
                        "[BRIDGE] Warning: failed to load active session {} ({err}); starting fresh",
                        storage::contract_tilde(sess_path)
                    );
                }
            }
        }
    }

    let mut initial_route_mgr = RouteManager::new(routes_dir, map_dir.clone(), out_dir.clone());
    if !recorder.points().is_empty() {
        initial_route_mgr.live_track = recorder
            .points()
            .iter()
            .map(|pt| {
                let (x, y) =
                    wgs84_to_world(gpx::DEFAULT_ORIGIN_LAT, gpx::DEFAULT_ORIGIN_LON, pt.lat, pt.lon);
                RoutePoint {
                    x,
                    y,
                    z: pt.ele_m,
                }
            })
            .collect();
    }
    if let Some(ar) = resumed_active_route {
        match initial_route_mgr.load_route(&ar.route_id) {
            Ok(route) => {
                let runner = ActiveRouteRunner::restore(
                    route,
                    ar.current_index,
                    ar.visited_count,
                    ar.loop_route,
                    ar.reverse,
                );
                eprintln!(
                    "[ROUTE] Resumed active route '{}' (wp {}/{}, loop={}, rev={})",
                    runner.route.name,
                    runner.current_index + 1,
                    runner.route.waypoints.len(),
                    runner.loop_route,
                    runner.reverse,
                );
                initial_route_mgr.active = Some(runner);
                initial_route_mgr.mark_udp_send_needed();
            }
            Err(err) => {
                eprintln!(
                    "[ROUTE] Warning: failed to resume route '{}' ({err})",
                    ar.route_id
                );
            }
        }
    }
    let initial_active_route = initial_route_mgr.active_summary();
    // Only load RoadGraph automatically if road-graph.json is already cached on disk.
    // Downloading GTAVIMap assets happens explicitly via `POST /api/map/sync` or `map sync`.
    let should_load_graph = persist_enabled && map_dir.join("road-graph.json").is_file();
    if should_load_graph {
        initial_route_mgr.graph_state = MapGraphState::LoadingGraph;
    }
    let route_manager = Arc::new(RwLock::new(initial_route_mgr));
    let route_notify = Arc::new(Notify::new());
    let tunnel_manager = Arc::new(TunnelManager::new());

    if should_load_graph {
        let rm = route_manager.clone();
        let g_dir = map_dir.clone();
        tokio::task::spawn_blocking(move || {
            load_graph_into_manager(&rm, &g_dir);
        });
    }

    let mut live_history = seed_history_from_recorder(&recorder);
    let mut last_elev_m = recorder.points().last().map(|p| p.ele_m).unwrap_or(0.0);
    let mut journal = SessionJournal::new(session_path, SESSION_CHECKPOINT_INTERVAL);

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

    let mut prev_ctrl = initial_control.clone();
    let (control_tx, mut control_rx) = watch::channel(initial_control.clone());
    let (action_tx, mut action_rx) = mpsc::channel::<BridgeAction>(16);
    let (webbt_tx, mut webbt_rx) = mpsc::channel::<WebBtSensorEvent>(64);
    let (ble_cmd_tx, mut ble_cmd_rx) = mpsc::channel::<NativeBleAction>(32);
    let (notice_tx, _) = broadcast::channel::<ServerClientNotice>(64);
    let ws_clients_count = Arc::new(AtomicUsize::new(0));
    let initial_mods_dir = initial_control
        .persisted
        .plugin_mods_dir
        .as_deref()
        .map(PathBuf::from);
    let initial_plugin_status = if persist_enabled || embedded_asi.is_some() {
        plugin_deploy::inspect_status(embedded_asi, initial_mods_dir.as_deref())
    } else {
        PluginDeployStatus::not_bundled()
    };
    let (plugin_status_tx, mut plugin_status_rx) = watch::channel(initial_plugin_status.clone());
    let autostart_supported = autostart.is_some();
    let initial_autostart_enabled = autostart
        .as_ref()
        .and_then(|b| b.is_enabled().ok())
        .unwrap_or(false);
    let (autostart_enabled_tx, mut autostart_enabled_rx) =
        watch::channel(initial_autostart_enabled);
    let catalog = web::bike_catalog();

    let mut webbt_registry = WebBtRegistry::default();
    let initial_snapshot = UiSnapshot {
        game_state: GameState::Wait,
        on_bike: false,
        in_air: false,
        override_enabled: true,
        autopilot: false,
        show_hud: true,
        hud_mode: "full".to_string(),
        bike_model: initial_profile.id.to_string(),
        active_bike_brand: initial_profile.brand.to_string(),
        active_bike_name: initial_profile.name.to_string(),
        active_bike_archetype: initial_profile.archetype.to_string(),
        bike_index: 0,
        effective_bike_weight_kg: initial_bike_weight_kg,
        effective_bike_cda: initial_profile.cda,
        bike_catalog: catalog.clone(),
        plugin_status: initial_plugin_status,
        autostart_supported,
        autostart_enabled: initial_autostart_enabled,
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
        surface_name: surface::as_str(surface::TARMAC).to_string(),
        steer_angle_deg: 0.0,
        steer_norm: 0.0,
        distance_m: recorder.total_distance_m,
        elapsed_s: recorder.moving_time_s as u32,
        trackpoints: recorder.point_count(),
        last_saved_gpx: last_saved_gpx.clone(),
        last_ride_pos: recorder.last_pos().map(|(x, y, z)| [x, y, z]),
        config_path: display_config_path.clone(),
        config_exists,
        remote_tunnel: tunnel_manager.status(),
        session_resumed,
        pos_x: 0.0,
        pos_y: 0.0,
        elev_m: last_elev_m,
        heading_rad: 0.0,
        active_route: initial_active_route,
        history: live_history.iter().copied().collect(),
        control: initial_control,
    };
    let (snapshot_tx, snapshot_rx) = watch::channel(initial_snapshot);

    if !args.no_native_ble {
        let trainer_filter = trainer_filter_cfg.clone();
        tokio::spawn(ble_ftms::run_ftms_task(
            shared_ble.clone(),
            trainer_filter,
            ftms_tx,
            sim_rx,
            want_ftms_rx,
            target_ftms_rx,
        ));
        if !args.no_hr {
            let hrm_filter = hrm_filter_cfg.clone();
            tokio::spawn(ble_ftms::run_hr_task(
                shared_ble.clone(),
                hrm_filter,
                hr_tx,
                want_hrm_rx,
                target_hrm_rx,
            ));
        }
        if !args.no_sterzo {
            let sterzo_filter = sterzo_filter_cfg.clone();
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
        let web_addr: SocketAddr = web_addr_str.parse()?;
        let web_dir = resolve_web_dir(args.web_dir.clone());
        let local_web_port = Arc::new(AtomicU16::new(web_addr.port()));
        let web_state = WebState {
            control_tx: control_tx.clone(),
            snapshot_rx,
            action_tx,
            webbt_tx,
            ble_cmd_tx,
            notice_tx: notice_tx.clone(),
            ws_clients_count: ws_clients_count.clone(),
            route_manager: route_manager.clone(),
            route_notify: route_notify.clone(),
            persist_enabled,
            tunnel_manager: tunnel_manager.clone(),
            tunnel_bin_dir,
            local_web_port,
            embedded_asi,
            plugin_status_tx: plugin_status_tx.clone(),
            autostart,
            autostart_enabled_tx: autostart_enabled_tx.clone(),
        };
        tokio::spawn(async move {
            if let Err(err) =
                web::run_web_server(web_addr, web_dir, embedded_web, web_state, ready_tx).await
            {
                eprintln!("[WEB] Server error: {err}");
            }
        });
    } else {
        drop(ready_tx);
    }

    let mut latest_tel: Option<(TelemetryPacket, Instant)> = None;
    let mut last_bike_index: usize = 0;
    let mut active_plugin_addr = plugin_addr;
    let mut seq = 0u32;
    let mut plugin_action_seq = 0u32;
    let mut plugin_action_code = plugin_action::NONE;
    let mut plugin_action_arg = 0u8;
    let mut recv_buf = [0u8; 512];
    let mut last_tick = Instant::now();
    let mut last_print = Instant::now();
    let mut last_ui_push = Instant::now() - Duration::from_millis(200);
    let mut last_route_send = Instant::now() - ROUTE_SEND_INTERVAL;
    let mut last_history_sample = Instant::now() - HISTORY_SAMPLE_INTERVAL;
    let mut config_save_due: Option<Instant> = None;
    let mut ui_dirty = false;
    let mut loop_tick = tokio::time::interval(Duration::from_millis(33)); // ~30 Hz

    loop {
        tokio::select! {
            _ = &mut shutdown => {
                eprintln!("\n[BRIDGE] Stopping...");
                break;
            }
            Ok(()) = control_rx.changed() => {
                let updated_ctrl = control_rx.borrow().clone();
                if updated_ctrl.persisted.out_dir != prev_ctrl.persisted.out_dir {
                    out_dir = storage::expand_tilde(&updated_ctrl.persisted.out_dir);
                    route_manager.write().await.out_dir = out_dir.clone();
                }
                if updated_ctrl.persisted.min_distance_m != prev_ctrl.persisted.min_distance_m {
                    min_distance = updated_ctrl.persisted.min_distance_m;
                }
                let mods_dir_changed =
                    updated_ctrl.persisted.plugin_mods_dir != prev_ctrl.persisted.plugin_mods_dir;
                if disk_cfg.apply_control_diff(&prev_ctrl, &updated_ctrl) {
                    if let Some(ref cfg_path) = config_path {
                        if mods_dir_changed {
                            config_save_due = None;
                            match storage::save_config(cfg_path, &disk_cfg) {
                                Ok(()) => config_exists = true,
                                Err(err) => {
                                    eprintln!(
                                        "\n[BRIDGE] Failed to save config ({}): {err}",
                                        storage::contract_tilde(cfg_path)
                                    );
                                }
                            }
                        } else {
                            config_save_due = Some(Instant::now() + CONFIG_SAVE_DEBOUNCE);
                        }
                    }
                }
                prev_ctrl = updated_ctrl;
                ui_dirty = true;
            }
            Ok(()) = ble_scan_rx.changed() => {
                ui_dirty = true;
            }
            Ok(()) = plugin_status_rx.changed() => {
                ui_dirty = true;
            }
            Ok(()) = autostart_enabled_rx.changed() => {
                ui_dirty = true;
            }
            _ = route_notify.notified() => {
                let (send_now, route_target, route_records) = {
                    let mut mgr = route_manager.write().await;
                    let send_now = mgr.take_udp_send_needed();
                    let target = mgr.active_protocol_target();
                    let records = mgr.take_pending_session_records();
                    (send_now, target, records)
                };
                if send_now {
                    let bytes = BridgeToPlugin::Route(route_target).to_bytes();
                    let _ = socket.send_to(&bytes, active_plugin_addr).await;
                    last_route_send = Instant::now();
                }
                if !route_records.is_empty() {
                    journal.extend(route_records);
                    journal.flush_now();
                }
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
                        control_tx.send_modify(|cur| match sensor {
                            SensorKind::Ftms => cur.mock.mock_ftms = false,
                            SensorKind::Hrm => cur.mock.mock_hrm = false,
                            SensorKind::Sterzo => cur.mock.mock_sterzo = false,
                        });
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
                        control_tx.send_modify(|cur| match sensor {
                            SensorKind::Ftms => cur.mock.mock_ftms = false,
                            SensorKind::Hrm => cur.mock.mock_hrm = false,
                            SensorKind::Sterzo => cur.mock.mock_sterzo = false,
                        });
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
                        match save_gpx_now(&recorder, &out_dir, 0.0) {
                            Ok(name) => {
                                last_saved_gpx = name;
                                journal.push_meta(sterzo_cal.center_deg, &last_saved_gpx);
                                journal.flush_now();
                            }
                            Err(err) => eprintln!("\n[GPX] Save failed: {err}"),
                        }
                    }
                    ActionKind::ResetRide => {
                        recorder = GpxRecorder::default();
                        trainer.reset();
                        last_saved_gpx = None;
                        session_resumed = false;
                        live_history.clear();
                        let reset_target = {
                            let mut mgr = route_manager.write().await;
                            mgr.live_track.clear();
                            mgr.stop_route();
                            let _ = mgr.take_udp_send_needed();
                            let _ = mgr.take_pending_session_records();
                            mgr.active_protocol_target()
                        };
                        let bytes = BridgeToPlugin::Route(reset_target).to_bytes();
                        let _ = socket.send_to(&bytes, active_plugin_addr).await;
                        last_route_send = Instant::now();
                        journal.reset();
                        eprintln!("\n[BRIDGE] Ride reset.");
                    }
                    ActionKind::ZeroSterzo => {
                        if control_rx.borrow().mock.mock_sterzo {
                            control_tx.send_modify(|cur| cur.mock.mock_steer_deg = 0.0);
                            eprintln!("\n[STERZO] Reset mock steering angle to 0.0°");
                        } else {
                            let now = Instant::now();
                            let angle = if let Some((wb, _, _)) = webbt_registry.active_sterzo(now) {
                                wb.angle_deg.unwrap_or(0.0)
                            } else {
                                let s = sterzo_rx.borrow().clone();
                                if s.connected { s.angle_deg } else { 0.0 }
                            };
                            sterzo_cal.center_deg = if angle.is_finite() {
                                angle.clamp(-45.0, 45.0)
                            } else {
                                0.0
                            };
                            disk_cfg.sterzo_center_deg = sterzo_cal.center_deg;
                            if let Some(ref cfg_path) = config_path {
                                config_save_due = None;
                                match storage::save_config(cfg_path, &disk_cfg) {
                                    Ok(()) => config_exists = true,
                                    Err(err) => {
                                        eprintln!(
                                            "\n[BRIDGE] Failed to save config ({}): {err}",
                                            storage::contract_tilde(cfg_path)
                                        );
                                    }
                                }
                            }
                            journal.push_meta(sterzo_cal.center_deg, &last_saved_gpx);
                            journal.flush_now();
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
                    ActionKind::SetHudMode => {
                        enqueue_plugin(plugin_action::SET_HUD_MODE, action.arg.min(hud_mode::OFF));
                    }
                    ActionKind::RespawnAtLastPos { bike_index } => {
                        if let Some((x, y, z)) = recorder.last_pos() {
                            let max_idx = BIKE_MODELS.len().saturating_sub(1);
                            let idx = bike_index
                                .map(|b| (b as usize).min(max_idx))
                                .unwrap_or_else(|| last_bike_index.min(max_idx)) as u8;
                            let bytes = BridgeToPlugin::SpawnAt(SpawnAtTarget {
                                bike_idx: idx,
                                pos: [x, y, z],
                            })
                            .to_bytes();
                            let _ = socket.send_to(&bytes, active_plugin_addr).await;
                            let p = bike_profile(idx);
                            let label = if p.id != p.spawn_model {
                                format!("{} ({})", p.id, p.spawn_model)
                            } else {
                                p.id.to_string()
                            };
                            eprintln!("\n[BRIDGE] Sent SpawnAt({label}, [{x:.1}, {y:.1}, {z:.1}])");
                        } else {
                            eprintln!(
                                "\n[BRIDGE] RespawnAtLastPos ignored: no recorded ride position yet."
                            );
                        }
                    }
                    ActionKind::ConfirmProfile => {
                        if let Some(ref cfg_path) = config_path {
                            config_save_due = None;
                            match storage::save_config(cfg_path, &disk_cfg) {
                                Ok(()) => {
                                    config_exists = true;
                                    eprintln!(
                                        "\n[BRIDGE] Saved profile config to {}",
                                        storage::contract_tilde(cfg_path)
                                    );
                                }
                                Err(err) => {
                                    eprintln!(
                                        "\n[BRIDGE] Failed to save config ({}): {err}",
                                        storage::contract_tilde(cfg_path)
                                    );
                                }
                            }
                        } else {
                            config_exists = true;
                        }
                    }
                }
            }
            _ = loop_tick.tick() => {
                // Drain all pending telemetry packets (keep newest).
                while let Ok((n, src)) = socket.try_recv_from(&mut recv_buf) {
                    if let Some(PluginToBridge::Telemetry(pkt)) =
                        PluginToBridge::from_bytes(&recv_buf[..n])
                    {
                        if active_plugin_addr != src {
                            active_plugin_addr = src;
                            eprintln!("\n[BRIDGE] Plugin telemetry from {src}");
                        }
                        last_bike_index = tel_flags::decode_bike_idx(pkt.flags);
                        latest_tel = Some((pkt, Instant::now()));
                    }
                }

                let now = Instant::now();
                let dt_s = now.duration_since(last_tick).as_secs_f32().clamp(0.001, 0.25);
                last_tick = now;

                let tel_fresh = latest_tel
                    .as_ref()
                    .filter(|(_, ts)| now.duration_since(*ts) <= Duration::from_millis(1000))
                    .map(|(pkt, _)| *pkt);

                let bike_index = tel_fresh
                    .map(|t| tel_flags::decode_bike_idx(t.flags))
                    .unwrap_or(last_bike_index);
                let active_profile = bike_profile(bike_index as u8);

                let ctrl = control_rx.borrow().clone();
                let effective_bike_weight_kg = ctrl
                    .persisted
                    .bike_weight_override_kg
                    .unwrap_or(active_profile.weight_kg);
                trainer.cfg.rider_weight_kg = ctrl.persisted.rider_weight_kg;
                trainer.cfg.bike_weight_kg = effective_bike_weight_kg;
                trainer.cfg.cda = active_profile.cda;
                trainer.cfg.trainer_difficulty =
                    (ctrl.persisted.trainer_difficulty_pct / 100.0).clamp(0.0, 1.0);
                trainer.cfg.slope_scale = ctrl.persisted.slope_scale;
                sterzo_cal.invert = ctrl.persisted.invert_steer;
                sterzo_cal.deadzone_deg = ctrl.persisted.steer_deadband_deg;
                sterzo_cal.scale = ctrl.persisted.steer_scale;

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
                let hud_mode_str = tel_fresh
                    .map(|t| hud_mode::as_str(tel_flags::decode_hud_mode(t.flags)))
                    .unwrap_or("full");
                let ai_slowing = tel_fresh
                    .map(|t| (t.flags & tel_flags::AI_SLOWING) != 0)
                    .unwrap_or(false);
                let pipe_connected = *pipe_connected_rx.borrow();
                let game_grade_pct = tel_fresh
                    .map(|t| finite_or(t.grade_pct, 0.0))
                    .unwrap_or(0.0);
                let grade_pct = if ctrl.mock.mock_grade_override {
                    ctrl.mock.mock_grade_pct
                } else {
                    game_grade_pct
                };
                let wind_mps = tel_fresh
                    .map(|t| finite_or(t.wind_speed_mps, 0.0))
                    .unwrap_or(0.0);
                let surface_tier = tel_fresh
                    .filter(|_| on_bike)
                    .map(|t| tel_flags::decode_surface_tier(t.flags))
                    .unwrap_or(surface::TARMAC);
                let effective_crr = active_profile.effective_crr(surface_tier);
                let surface_name = surface::as_str(surface_tier);
                let actual_speed_mps = tel_fresh
                    .map(|t| finite_or(t.actual_speed_mps, 0.0))
                    .unwrap_or(0.0);

                let ftms_target = target_ftms_tx.borrow().clone();
                let hrm_target = target_hrm_tx.borrow().clone();
                let sterzo_target = target_sterzo_tx.borrow().clone();

                let want_native_ftms = !args.no_native_ble
                    && !ctrl.mock.mock_ftms
                    && !webbt_registry.is_claimed(SensorKind::Ftms)
                    && !ftms_target.is_disconnected();
                let want_native_hrm = !args.no_native_ble
                    && !args.no_hr
                    && !ctrl.mock.mock_hrm
                    && !webbt_registry.is_claimed(SensorKind::Hrm)
                    && !hrm_target.is_disconnected();
                let want_native_sterzo = !args.no_native_ble
                    && !args.no_sterzo
                    && !ctrl.mock.mock_sterzo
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

                let effective_grade_for_physics = if on_bike || ctrl.mock.mock_grade_override {
                    grade_pct
                } else {
                    0.0
                };

                let use_native_ai = ctrl.persisted.autopilot_mode == AutopilotMode::NativeAi;
                let mut target_speed_mps = trainer.step_with_crr(
                    dt_s,
                    power_w,
                    cadence_rpm,
                    effective_grade_for_physics,
                    wind_mps,
                    effective_crr,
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

                let grade_active = on_bike || ctrl.mock.mock_grade_override;
                let display_trainer_grade = if grade_active {
                    trainer.cfg.trainer_grade_pct(grade_pct)
                } else {
                    0.0
                };
                // Force 0% grade to real smart trainers whenever FTMS is mocked for safety.
                let phys_trainer_grade = physical_trainer_grade_pct(
                    ctrl.mock.mock_ftms,
                    grade_active,
                    display_trainer_grade,
                );
                // FTMS 0x11 wind resistance coefficient Cw = CdA * rho (kg/m).
                let cw = (active_profile.cda * trainer.cfg.air_density).clamp(0.1, 2.0);
                let _ = sim_tx.send(SimTarget {
                    wind_mps,
                    grade_pct: phys_trainer_grade,
                    crr: effective_crr,
                    cw,
                });
                let sim_target_snapshot = SimTargetSnapshot {
                    wind_mps,
                    grade_pct: phys_trainer_grade,
                    crr: effective_crr,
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
                let use_native_steer = ctrl.persisted.steer_mode.uses_native();
                let use_pipe_steer = ctrl.persisted.steer_mode.uses_pipe();

                let _ = pipe_tx.send(SteerPipeCommand {
                    active: use_pipe_steer && sterzo_ok && on_bike && !args.no_pipe_steer,
                    steer_norm,
                });

                if let Some(tel) = tel_fresh {
                    last_elev_m = finite_or(tel.pos_z, last_elev_m);
                }

                // Record 1 Hz GPX trackpoint when on bike and moving.
                let mut recording = false;
                if let Some(tel) = tel_fresh {
                    let move_speed = actual_speed_mps.max(target_speed_mps);
                    if on_bike && move_speed > 0.1 {
                        let sample_pos = [
                            finite_or(tel.pos_x, 0.0),
                            finite_or(tel.pos_y, 0.0),
                            finite_or(tel.pos_z, last_elev_m),
                        ];
                        if recorder.record_sample_with_grade(
                            Utc::now(),
                            sample_pos,
                            move_speed,
                            power_w,
                            cadence_rpm,
                            hr_bpm,
                            grade_pct,
                        ) {
                            {
                                let mut mgr = route_manager.write().await;
                                mgr.live_track.push(RoutePoint {
                                    x: sample_pos[0],
                                    y: sample_pos[1],
                                    z: sample_pos[2],
                                });
                            }
                            if let Some(&point) = recorder.points().last() {
                                journal.push(storage::SessionRecord::Point {
                                    point,
                                    last_pos: Some((sample_pos[0], sample_pos[1], sample_pos[2])),
                                    total_distance_m: recorder.total_distance_m,
                                    moving_time_s: recorder.moving_time_s,
                                });
                            }
                        }
                        recording = true;
                    }
                }

                // Maintain rolling 2s-cadence history (150 pts = 5 min window) for Web UI graphs.
                if now.duration_since(last_history_sample) >= HISTORY_SAMPLE_INTERVAL {
                    last_history_sample = now;
                    if live_history.len() >= MAX_HISTORY_POINTS {
                        live_history.pop_front();
                    }
                    live_history.push_back(make_history_point(
                        power_w,
                        hr_bpm,
                        last_elev_m,
                        grade_pct,
                        recorder.total_distance_m,
                    ));
                }

                // Debounced persistence of config.toml after Web UI edits to persistent fields.
                if let Some(due) = config_save_due {
                    if now >= due {
                        config_save_due = None;
                        if let Some(ref cfg_path) = config_path {
                            match storage::save_config(cfg_path, &disk_cfg) {
                                Ok(()) => config_exists = true,
                                Err(err) => {
                                    eprintln!(
                                        "\n[BRIDGE] Failed to save config ({}): {err}",
                                        storage::contract_tilde(cfg_path)
                                    );
                                }
                            }
                        }
                    }
                }

                // Periodic O(1) append-only flush of newly recorded active-session.jsonl entries.
                journal.flush_if_due(now);

                let imperial_units = ctrl.persisted.units == Units::Imperial;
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
                if ctrl.mock.mock_ftms {
                    flags |= cmd_flags::MOCK_MODE;
                }
                if ctrl.mock.mock_hrm {
                    flags |= cmd_flags::MOCK_HRM;
                }
                if ctrl.mock.mock_sterzo {
                    flags |= cmd_flags::MOCK_STERZO;
                }
                if resolved.ftms_status.native_scanning {
                    flags |= cmd_flags::FTMS_SCANNING;
                }
                if resolved.hrm_status.native_scanning {
                    flags |= cmd_flags::HRM_SCANNING;
                }
                if resolved.sterzo_status.native_scanning {
                    flags |= cmd_flags::STERZO_SCANNING;
                }
                if ctrl.mock.mock_grade_override {
                    flags |= cmd_flags::GRADE_OVERRIDE;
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
                if ctrl.persisted.equip_cycling_kit {
                    flags |= cmd_flags::EQUIP_CYCLING_KIT;
                }

                let grade_override_pct = if ctrl.mock.mock_grade_override {
                    ctrl.mock.mock_grade_pct
                } else {
                    0.0
                };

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
                    rider_weight_kg: ctrl.persisted.rider_weight_kg,
                    ftp_w: ctrl.persisted.ftp_w,
                    trainer_grade_pct: display_trainer_grade,
                    grade_override_pct,
                };
                let cmd_bytes = BridgeToPlugin::Command(cmd).to_bytes();
                let _ = socket.send_to(&cmd_bytes, active_plugin_addr).await;

                // Update active route progression & send RouteTarget immediately on change or at ~5 Hz.
                let (route_changed, send_route_now, route_target, route_records, active_route_summary) = {
                    let mut mgr = route_manager.write().await;
                    let changed = if let Some(tel) = tel_fresh {
                        if on_bike {
                            mgr.update_active(
                                finite_or(tel.pos_x, 0.0),
                                finite_or(tel.pos_y, 0.0),
                                actual_speed_mps,
                            )
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                    let send_now = changed || mgr.take_udp_send_needed();
                    let records = mgr.take_pending_session_records();
                    let target = mgr.active_protocol_target();
                    let summary = mgr.active_summary();
                    (changed, send_now, target, records, summary)
                };
                if route_changed {
                    ui_dirty = true;
                }
                if !route_records.is_empty() {
                    journal.extend(route_records);
                }
                if send_route_now || now.duration_since(last_route_send) >= ROUTE_SEND_INTERVAL {
                    let route_bytes = BridgeToPlugin::Route(route_target).to_bytes();
                    let _ = socket.send_to(&route_bytes, active_plugin_addr).await;
                    last_route_send = now;
                }

                let game_state = match tel_fresh {
                    Some(_) if on_bike => GameState::Bike,
                    Some(_) => GameState::Foot,
                    None => GameState::Wait,
                };

                if ui_dirty || now.duration_since(last_ui_push) >= Duration::from_millis(100) {
                    ui_dirty = false;
                    last_ui_push = now;
                    let ble_scan = ble_scan_rx.borrow().clone();
                    let plugin_status = plugin_status_rx.borrow().clone();
                    let autostart_enabled = *autostart_enabled_rx.borrow();
                    let web_clients = ws_clients_count.load(Ordering::Relaxed);
                    let (pos_x, pos_y, heading_rad) = tel_fresh
                        .map(|t| {
                            (
                                finite_or(t.pos_x, 0.0),
                                finite_or(t.pos_y, 0.0),
                                finite_or(t.heading_rad, 0.0),
                            )
                        })
                        .unwrap_or((0.0, 0.0, 0.0));
                    let _ = snapshot_tx.send(UiSnapshot {
                        game_state,
                        on_bike,
                        in_air,
                        override_enabled,
                        autopilot,
                        show_hud,
                        hud_mode: hud_mode_str.to_string(),
                        bike_model: active_profile.id.to_string(),
                        active_bike_brand: active_profile.brand.to_string(),
                        active_bike_name: active_profile.name.to_string(),
                        active_bike_archetype: active_profile.archetype.to_string(),
                        bike_index,
                        effective_bike_weight_kg,
                        effective_bike_cda: active_profile.cda,
                        bike_catalog: catalog.clone(),
                        plugin_status,
                        autostart_supported,
                        autostart_enabled,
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
                        surface_name: surface_name.to_string(),
                        steer_angle_deg,
                        steer_norm,
                        distance_m: recorder.total_distance_m,
                        elapsed_s: recorder.moving_time_s as u32,
                        trackpoints: recorder.point_count(),
                        last_saved_gpx: last_saved_gpx.clone(),
                        last_ride_pos: recorder.last_pos().map(|(x, y, z)| [x, y, z]),
                        config_path: display_config_path.clone(),
                        config_exists,
                        remote_tunnel: tunnel_manager.status(),
                        session_resumed,
                        pos_x,
                        pos_y,
                        elev_m: last_elev_m,
                        heading_rad,
                        active_route: active_route_summary,
                        history: live_history.iter().copied().collect(),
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
                        game_state.as_str(),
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

    // Stop any active Cloudflare Quick Tunnel cleanly on shutdown.
    tunnel_manager.stop();

    // Safety reset: command 0% grade to smart trainer on shutdown.
    let _ = sim_tx.send(SimTarget::default());
    tokio::time::sleep(Duration::from_millis(100)).await;

    if config_save_due.is_some() {
        if let Some(ref cfg_path) = config_path {
            if let Err(err) = storage::save_config(cfg_path, &disk_cfg) {
                eprintln!(
                    "[BRIDGE] Failed to save config ({}): {err}",
                    storage::contract_tilde(cfg_path)
                );
            }
        }
    }

    match save_gpx_now(&recorder, &out_dir, min_distance) {
        Ok(Some(saved)) => {
            last_saved_gpx = Some(saved);
            journal.push_meta(sterzo_cal.center_deg, &last_saved_gpx);
        }
        Ok(None) => {
            eprintln!(
                "[GPX] Skipped save ({} pts, {:.1} m < min {:.1} m)",
                recorder.point_count(),
                recorder.total_distance_m,
                min_distance,
            );
        }
        Err(err) => {
            eprintln!("[GPX] Save failed on shutdown: {err}");
        }
    }

    journal.flush_now();

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_history_from_recorder_reconstructs_distance_without_teleport_spike() {
        // Normal continuous ride reconstructs exact cumulative distances.
        let mut normal = GpxRecorder::default();
        let t0 = Utc::now();
        assert!(normal.record_sample_with_grade(t0, [0.0, 0.0, 10.0], 10.0, 200.0, 85.0, 140.0, 1.0));
        assert!(normal.record_sample_with_grade(
            t0 + chrono::Duration::seconds(2),
            [20.0, 0.0, 10.0],
            10.0,
            210.0,
            86.0,
            142.0,
            2.0,
        ));
        assert!(normal.record_sample_with_grade(
            t0 + chrono::Duration::seconds(4),
            [50.0, 0.0, 10.0],
            15.0,
            220.0,
            87.0,
            144.0,
            0.0,
        ));
        let normal_seeded = seed_history_from_recorder(&normal);
        assert_eq!(normal_seeded.len(), 3);
        assert!((normal_seeded[0].distance_m - 0.0).abs() < 0.2);
        assert!((normal_seeded[1].distance_m - 20.0).abs() < 0.2);
        assert!((normal_seeded[2].distance_m - 50.0).abs() < 0.2);

        // Teleport (>= 100 m) does not inflate distance_m, and tail anchors to total_distance_m.
        let mut rec = GpxRecorder::default();
        assert!(rec.record_sample_with_grade(t0, [0.0, 0.0, 10.0], 10.0, 200.0, 85.0, 140.0, 1.0));
        assert!(rec.record_sample_with_grade(
            t0 + chrono::Duration::seconds(2),
            [20.0, 0.0, 10.0],
            10.0,
            210.0,
            86.0,
            142.0,
            2.0,
        ));
        let _ = rec.record_sample_with_grade(
            t0 + chrono::Duration::seconds(4),
            [500.0, 0.0, 20.0],
            10.0,
            210.0,
            86.0,
            142.0,
            2.0,
        );
        assert!(rec.record_sample_with_grade(
            t0 + chrono::Duration::seconds(6),
            [530.0, 0.0, 20.0],
            10.0,
            220.0,
            87.0,
            144.0,
            0.0,
        ));

        let seeded = seed_history_from_recorder(&rec);
        assert_eq!(seeded.len(), 3);
        assert!(((seeded[1].distance_m - seeded[0].distance_m) - 20.0).abs() < 0.2);
        assert!((seeded[2].distance_m - rec.total_distance_m).abs() < 0.2);
        assert!(seeded[2].distance_m < 100.0, "teleport spike leaked into distance_m: {seeded:?}");
    }
}
