//! Portable path helpers, atomic persistence, `config.toml`, and `active-session.jsonl`.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use gtbikevi_physics::{RecorderSnapshot, RouteDefinition, TrackPoint};
use serde::{Deserialize, Serialize};

use crate::web::ControlState;

pub const ACTIVE_SESSION_VERSION: u32 = 1;
pub const DEFAULT_CONFIG_REL: &str = ".config/gtbikevi/config.toml";
pub const DEFAULT_SESSION_REL: &str = ".config/gtbikevi/active-session.jsonl";
pub const DEFAULT_ROUTES_REL: &str = ".config/gtbikevi/routes";
pub const DEFAULT_MAP_REL: &str = ".config/gtbikevi/leonida-map";
pub const DEFAULT_WEB_ADDR: &str = "0.0.0.0:47612";

/// Return the current user's home directory (`USERPROFILE` on Windows, `HOME` elsewhere).
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("HOME").filter(|v| !v.is_empty()))
        .map(PathBuf::from)
}

/// Expand leading `~` or `$HOME` in a path string using the environment home directory.
pub fn expand_tilde(raw: &str) -> PathBuf {
    expand_tilde_with_home(raw, home_dir().as_deref())
}

/// Expand leading `~` or `$HOME` against an explicit home path (testable without mutating env).
pub fn expand_tilde_with_home(raw: &str, home: Option<&Path>) -> PathBuf {
    if let Some(h) = home {
        if raw == "~" || raw == "$HOME" {
            return h.to_path_buf();
        }
        if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
            return join_normalized(h, rest);
        }
        if let Some(rest) = raw
            .strip_prefix("$HOME/")
            .or_else(|| raw.strip_prefix("$HOME\\"))
        {
            return join_normalized(h, rest);
        }
    }
    PathBuf::from(raw)
}

fn join_normalized(base: &Path, rest: &str) -> PathBuf {
    let mut out = base.to_path_buf();
    for part in rest.split(['/', '\\']) {
        if !part.is_empty() {
            out.push(part);
        }
    }
    out
}

/// Contract a path under the environment home directory into portable `~/...` display form.
pub fn contract_tilde(path: &Path) -> String {
    contract_tilde_with_home(path, home_dir().as_deref())
}

/// Contract a path under an explicit home directory into `~/...` form with forward slashes.
pub fn contract_tilde_with_home(path: &Path, home: Option<&Path>) -> String {
    if let Some(h) = home {
        let path_str = path.to_string_lossy().replace('\\', "/");
        let home_str = h
            .to_string_lossy()
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_string();

        if !home_str.is_empty() {
            #[cfg(windows)]
            let matches = {
                let p_low = path_str.to_ascii_lowercase();
                let h_low = home_str.to_ascii_lowercase();
                p_low == h_low || p_low.starts_with(&format!("{h_low}/"))
            };
            #[cfg(not(windows))]
            let matches = path_str == home_str || path_str.starts_with(&format!("{home_str}/"));

            if matches {
                if path_str.len() == home_str.len() {
                    return "~".to_string();
                }
                let tail = path_str[home_str.len()..].trim_start_matches('/');
                return format!("~/{tail}");
            }
        }
    }
    path.to_string_lossy().replace('\\', "/")
}

pub fn default_config_path() -> Option<PathBuf> {
    home_dir().map(|h| join_normalized(&h, DEFAULT_CONFIG_REL))
}

pub fn default_session_path() -> Option<PathBuf> {
    home_dir().map(|h| join_normalized(&h, DEFAULT_SESSION_REL))
}

pub fn session_path_for_config(config_path: &Path) -> PathBuf {
    match config_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join("active-session.jsonl"),
        _ => PathBuf::from("active-session.jsonl"),
    }
}

pub fn default_routes_dir() -> Option<PathBuf> {
    home_dir().map(|h| join_normalized(&h, DEFAULT_ROUTES_REL))
}

pub fn default_map_dir() -> Option<PathBuf> {
    home_dir().map(|h| join_normalized(&h, DEFAULT_MAP_REL))
}

pub fn routes_dir_for_config(config_path: &Path) -> PathBuf {
    match config_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join("routes"),
        _ => PathBuf::from("routes"),
    }
}

pub fn map_dir_for_config(config_path: &Path) -> PathBuf {
    match config_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join("leonida-map"),
        _ => PathBuf::from("leonida-map"),
    }
}

/// Convert a display name into a safe lowercase ASCII route slug (`[a-z0-9-]`, max 48 chars).
pub fn slugify_route_id(name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 48 {
            break;
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "route".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Strictly validate a route identifier to prevent path traversal or invalid filenames.
pub fn validate_safe_route_id(id: &str) -> io::Result<()> {
    if id.is_empty()
        || id.len() > 64
        || id == "."
        || id == ".."
        || id.contains('/')
        || id.contains('\\')
        || id.contains("..")
        || id.contains('\0')
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid route id: {id:?}"),
        ));
    }
    Ok(())
}

/// Strictly validate a GPX recording filename (no path separators or traversal).
pub fn validate_safe_gpx_filename(filename: &str) -> io::Result<()> {
    if filename.is_empty()
        || filename.contains('/')
        || filename.contains('\\')
        || filename.contains("..")
        || filename.contains('\0')
        || !filename.to_ascii_lowercase().ends_with(".gpx")
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid gpx filename: {filename:?}"),
        ));
    }
    Ok(())
}

/// List all valid `*.json` routes in `dir`, sorted by `updated_at_unix_s` descending.
pub fn list_routes(dir: &Path) -> Vec<RouteDefinition> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut routes = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        if let Ok(route) = serde_json::from_str::<RouteDefinition>(&text) {
            routes.push(route);
        }
    }
    routes.sort_by(|a, b| {
        b.updated_at_unix_s
            .cmp(&a.updated_at_unix_s)
            .then_with(|| a.id.cmp(&b.id))
    });
    routes
}

pub fn load_route(dir: &Path, id: &str) -> io::Result<RouteDefinition> {
    validate_safe_route_id(id)?;
    let path = dir.join(format!("{id}.json"));
    let text = fs::read_to_string(&path)?;
    serde_json::from_str(&text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn save_route(dir: &Path, route: &RouteDefinition) -> io::Result<PathBuf> {
    validate_safe_route_id(&route.id)?;
    let path = dir.join(format!("{}.json", route.id));
    let json = serde_json::to_vec_pretty(route)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    write_atomic(&path, &json)?;
    Ok(path)
}

pub fn delete_route(dir: &Path, id: &str) -> io::Result<()> {
    validate_safe_route_id(id)?;
    let path = dir.join(format!("{id}.json"));
    fs::remove_file(path)
}

/// Atomically write `bytes` to `path` via a sibling temp file (`<name>.tmp.<pid>`).
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_else(|| "file".into());
    let tmp_path = path.with_file_name(format!("{file_name}.tmp.{}", std::process::id()));

    let write_res = (|| -> io::Result<()> {
        let mut f = File::create(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    let backoffs_ms = [25u64, 50, 100];
    let mut last_err = None;
    for attempt in 0..=backoffs_ms.len() {
        match fs::rename(&tmp_path, path) {
            Ok(()) => {
                last_err = None;
                break;
            }
            Err(err) => {
                last_err = Some(err);
                if let Some(&delay_ms) = backoffs_ms.get(attempt) {
                    std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                }
            }
        }
    }

    if let Some(err) = last_err {
        // Never remove the destination or the synced temp file on rename failure so no data is lost.
        return Err(io::Error::new(
            err.kind(),
            format!(
                "failed to rename {} -> {} ({err}); temp file retained",
                tmp_path.display(),
                path.display()
            ),
        ));
    }

    Ok(())
}

/// Tagged JSONL record appended to `~/.config/gtbikevi/active-session.jsonl`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum SessionRecord {
    Point {
        point: TrackPoint,
        last_pos: Option<(f32, f32, f32)>,
        total_distance_m: f32,
        moving_time_s: f64,
    },
    Meta {
        saved_at_unix_s: u64,
        sterzo_center_deg: f32,
        last_saved_gpx: Option<String>,
    },
    Route {
        route_id: Option<String>,
        current_index: usize,
        visited_count: usize,
        loop_route: bool,
        reverse: bool,
    },
}

/// Persisted active route progress reconstructed from `active-session.jsonl`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedActiveRoute {
    pub route_id: String,
    pub current_index: usize,
    pub visited_count: usize,
    pub loop_route: bool,
    pub reverse: bool,
}

/// Durable active-ride session reconstructed from `~/.config/gtbikevi/active-session.jsonl`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveSession {
    pub version: u32,
    pub saved_at_unix_s: u64,
    pub sterzo_center_deg: f32,
    pub last_saved_gpx: Option<String>,
    pub active_route: Option<PersistedActiveRoute>,
    pub recorder: RecorderSnapshot,
}

/// Append one or more JSONL records to the active-session journal in O(len(records)) time.
pub fn append_session_records(path: &Path, records: &[SessionRecord]) -> io::Result<()> {
    if records.is_empty() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let mut buf = Vec::with_capacity(records.len() * 192);
    for rec in records {
        serde_json::to_writer(&mut buf, rec)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        buf.push(b'\n');
    }

    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(&buf)?;
    file.flush()?;
    file.sync_data()?;
    Ok(())
}

/// Reconstruct an `ActiveSession` by reading the JSONL journal line-by-line.
///
/// Crash-safe: truncated or corrupted lines (e.g., a partial trailing write on power loss)
/// are logged and skipped instead of failing the entire restore. Returns `Ok(None)` if the
/// file does not exist or contains no valid records.
pub fn load_active_session(path: &Path) -> io::Result<Option<ActiveSession>> {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };

    let mut reader = BufReader::new(file);
    let mut line_buf = Vec::new();
    let mut line_no = 0usize;
    let mut saw_valid = false;

    let mut points = Vec::new();
    let mut last_pos = None;
    let mut total_distance_m = 0.0f32;
    let mut moving_time_s = 0.0f64;
    let mut sterzo_center_deg = 0.0f32;
    let mut last_saved_gpx = None;
    let mut active_route = None;
    let mut saved_at_unix_s = 0u64;

    loop {
        line_buf.clear();
        let n = reader.read_until(b'\n', &mut line_buf)?;
        if n == 0 {
            break;
        }
        line_no += 1;
        let trimmed = trim_ascii_whitespace(&line_buf);
        if trimmed.is_empty() {
            continue;
        }

        match serde_json::from_slice::<SessionRecord>(trimmed) {
            Ok(SessionRecord::Point {
                point,
                last_pos: pt_last_pos,
                total_distance_m: pt_distance_m,
                moving_time_s: pt_moving_time_s,
            }) => {
                saw_valid = true;
                saved_at_unix_s = point.time_utc.timestamp().max(0) as u64;
                points.push(point);
                last_pos = pt_last_pos;
                total_distance_m = pt_distance_m;
                moving_time_s = pt_moving_time_s;
            }
            Ok(SessionRecord::Meta {
                saved_at_unix_s: meta_saved_at,
                sterzo_center_deg: meta_center,
                last_saved_gpx: meta_gpx,
            }) => {
                saw_valid = true;
                saved_at_unix_s = meta_saved_at;
                sterzo_center_deg = meta_center;
                last_saved_gpx = meta_gpx;
            }
            Ok(SessionRecord::Route {
                route_id,
                current_index,
                visited_count,
                loop_route,
                reverse,
            }) => {
                saw_valid = true;
                active_route = route_id.map(|route_id| PersistedActiveRoute {
                    route_id,
                    current_index,
                    visited_count,
                    loop_route,
                    reverse,
                });
            }
            Err(err) => {
                eprintln!(
                    "[BRIDGE] Warning: skipping corrupt session record at line {line_no} in {}: {err}",
                    contract_tilde(path)
                );
            }
        }
    }

    if !saw_valid {
        return Ok(None);
    }

    Ok(Some(ActiveSession {
        version: ACTIVE_SESSION_VERSION,
        saved_at_unix_s,
        sterzo_center_deg,
        last_saved_gpx,
        active_route,
        recorder: RecorderSnapshot {
            points,
            last_pos,
            total_distance_m,
            moving_time_s,
        },
    }))
}

fn trim_ascii_whitespace(mut bytes: &[u8]) -> &[u8] {
    while let Some(&first) = bytes.first() {
        if first.is_ascii_whitespace() {
            bytes = &bytes[1..];
        } else {
            break;
        }
    }
    while let Some(&last) = bytes.last() {
        if last.is_ascii_whitespace() {
            bytes = &bytes[..bytes.len() - 1];
        } else {
            break;
        }
    }
    bytes
}

pub fn clear_active_session(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Persistent user/device configuration stored in `~/.config/gtbikevi/config.toml`.
///
/// Ephemeral mock toggles (`mock_ftms`, `mock_hrm`, `mock_sterzo`, `mock_watts`,
/// `mock_grade_override`, etc.) are intentionally excluded so mock testing never
/// traps the next real ride in mock mode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedConfig {
    // Player & physics
    pub rider_weight_kg: f32,
    #[serde(default)]
    pub bike_weight_override_kg: Option<f32>,
    pub ftp_w: f32,
    pub trainer_difficulty_pct: f32,
    pub slope_scale: f32,
    pub units: String,
    // Controls & steering
    pub steer_mode: String,
    pub invert_steer: bool,
    pub steer_deadband_deg: f32,
    pub steer_scale: f32,
    pub sterzo_center_deg: f32,
    pub autopilot_mode: String,
    // Devices & paths
    pub trainer_filter: Option<String>,
    pub hrm_filter: Option<String>,
    pub sterzo_filter: Option<String>,
    pub out_dir: String,
    pub min_distance_m: f32,
    pub web_addr: String,
}

impl Default for PersistedConfig {
    fn default() -> Self {
        Self {
            rider_weight_kg: 75.0,
            bike_weight_override_kg: None,
            ftp_w: 250.0,
            trainer_difficulty_pct: 100.0,
            slope_scale: 0.5,
            units: "metric".to_string(),
            steer_mode: "native".to_string(),
            invert_steer: false,
            steer_deadband_deg: 1.5,
            steer_scale: 1.0,
            sterzo_center_deg: 0.0,
            autopilot_mode: "native_ai".to_string(),
            trainer_filter: None,
            hrm_filter: None,
            sterzo_filter: None,
            out_dir: "recordings".to_string(),
            min_distance_m: 50.0,
            web_addr: DEFAULT_WEB_ADDR.to_string(),
        }
    }
}

/// Explicit CLI overrides applied on top of `config.toml` (only `Some` / `true` fields win).
#[derive(Debug, Clone, Default)]
pub struct CliConfigOverrides {
    pub weight: Option<f32>,
    pub bike_weight_override: Option<f32>,
    pub ftp: Option<f32>,
    pub difficulty: Option<f32>,
    pub slope_scale: Option<f32>,
    pub imperial: bool,
    pub steer_deadband: Option<f32>,
    pub steer_scale: Option<f32>,
    pub trainer: Option<String>,
    pub hrm: Option<String>,
    pub sterzo: Option<String>,
    pub out_dir: Option<PathBuf>,
    pub min_distance: Option<f32>,
    pub web_addr: Option<String>,
}

impl PersistedConfig {
    /// Clamp numeric fields and validate enum strings after loading from disk or CLI.
    pub fn sanitize(&mut self) {
        self.rider_weight_kg = clamp_finite(self.rider_weight_kg, 30.0, 200.0, 75.0);
        self.bike_weight_override_kg = sanitize_bike_weight_override(self.bike_weight_override_kg);
        self.ftp_w = clamp_finite(self.ftp_w, 50.0, 1000.0, 250.0);
        self.trainer_difficulty_pct = clamp_finite(self.trainer_difficulty_pct, 0.0, 100.0, 100.0);
        self.slope_scale = clamp_finite(self.slope_scale, 0.0, 2.0, 0.5);
        self.steer_deadband_deg = clamp_finite(self.steer_deadband_deg, 0.0, 15.0, 1.5);
        self.steer_scale = clamp_finite(self.steer_scale, 0.1, 3.0, 1.0);
        self.sterzo_center_deg = clamp_finite(self.sterzo_center_deg, -45.0, 45.0, 0.0);
        self.min_distance_m = if self.min_distance_m.is_finite() {
            self.min_distance_m.max(0.0)
        } else {
            50.0
        };
        if !matches!(self.units.as_str(), "metric" | "imperial") {
            self.units = "metric".to_string();
        }
        if !matches!(self.steer_mode.as_str(), "native" | "pipe" | "both") {
            self.steer_mode = "native".to_string();
        }
        if !matches!(self.autopilot_mode.as_str(), "native_ai" | "road_follower") {
            self.autopilot_mode = "native_ai".to_string();
        }
        if self.out_dir.trim().is_empty() {
            self.out_dir = "recordings".to_string();
        }
        if self.web_addr.trim().is_empty() {
            self.web_addr = DEFAULT_WEB_ADDR.to_string();
        }
        sanitize_filter(&mut self.trainer_filter);
        sanitize_filter(&mut self.hrm_filter);
        sanitize_filter(&mut self.sterzo_filter);
    }

    /// Apply explicit CLI overrides (`default < config.toml < CLI`) and sanitize.
    pub fn merge_cli_overrides(&mut self, cli: CliConfigOverrides) {
        if let Some(v) = cli.weight {
            self.rider_weight_kg = v;
        }
        if let Some(v) = cli.bike_weight_override {
            self.bike_weight_override_kg = sanitize_bike_weight_override(Some(v));
        }
        if let Some(v) = cli.ftp {
            self.ftp_w = v;
        }
        if let Some(v) = cli.difficulty {
            self.trainer_difficulty_pct = v;
        }
        if let Some(v) = cli.slope_scale {
            self.slope_scale = v;
        }
        if cli.imperial {
            self.units = "imperial".to_string();
        }
        if let Some(v) = cli.steer_deadband {
            self.steer_deadband_deg = v;
        }
        if let Some(v) = cli.steer_scale {
            self.steer_scale = v;
        }
        if let Some(v) = cli.trainer {
            self.trainer_filter = Some(v);
        }
        if let Some(v) = cli.hrm {
            self.hrm_filter = Some(v);
        }
        if let Some(v) = cli.sterzo {
            self.sterzo_filter = Some(v);
        }
        if let Some(v) = cli.out_dir {
            self.out_dir = v.to_string_lossy().into_owned();
        }
        if let Some(v) = cli.min_distance {
            self.min_distance_m = v;
        }
        if let Some(v) = cli.web_addr {
            self.web_addr = v;
        }
        self.sanitize();
    }

    /// Apply only persistent fields that changed between `prev` and `next` `ControlState`.
    /// Returns `true` if any persisted field changed on `self`.
    ///
    /// Keeping this diff-based prevents one-off CLI overrides (e.g. `--ftp 300`) from leaking
    /// into `config.toml` when an unrelated setting is edited in the Web UI.
    pub fn apply_control_diff(&mut self, prev: &ControlState, next: &ControlState) -> bool {
        let before = self.clone();
        if next.rider_weight_kg != prev.rider_weight_kg {
            self.rider_weight_kg = next.rider_weight_kg;
        }
        if next.bike_weight_override_kg != prev.bike_weight_override_kg {
            self.bike_weight_override_kg = next.bike_weight_override_kg;
        }
        if next.ftp_w != prev.ftp_w {
            self.ftp_w = next.ftp_w;
        }
        if next.trainer_difficulty_pct != prev.trainer_difficulty_pct {
            self.trainer_difficulty_pct = next.trainer_difficulty_pct;
        }
        if next.slope_scale != prev.slope_scale {
            self.slope_scale = next.slope_scale;
        }
        if next.units != prev.units {
            self.units = next.units.clone();
        }
        if next.steer_mode != prev.steer_mode {
            self.steer_mode = next.steer_mode.clone();
        }
        if next.invert_steer != prev.invert_steer {
            self.invert_steer = next.invert_steer;
        }
        if next.steer_deadband_deg != prev.steer_deadband_deg {
            self.steer_deadband_deg = next.steer_deadband_deg;
        }
        if next.steer_scale != prev.steer_scale {
            self.steer_scale = next.steer_scale;
        }
        if next.autopilot_mode != prev.autopilot_mode {
            self.autopilot_mode = next.autopilot_mode.clone();
        }
        if next.trainer_filter != prev.trainer_filter {
            self.trainer_filter = next.trainer_filter.clone();
        }
        if next.hrm_filter != prev.hrm_filter {
            self.hrm_filter = next.hrm_filter.clone();
        }
        if next.sterzo_filter != prev.sterzo_filter {
            self.sterzo_filter = next.sterzo_filter.clone();
        }
        if next.out_dir != prev.out_dir {
            self.out_dir = next.out_dir.clone();
        }
        if next.min_distance_m != prev.min_distance_m {
            self.min_distance_m = next.min_distance_m;
        }
        if next.web_addr != prev.web_addr {
            self.web_addr = next.web_addr.clone();
        }
        self.sanitize();
        *self != before
    }
}

fn sanitize_filter(opt: &mut Option<String>) {
    *opt = opt
        .take()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
}

/// Sanitize an optional manual bike weight override: `None` or non-positive/non-finite becomes `None`,
/// positive finite values clamp to `3.0..=40.0` kg.
pub fn sanitize_bike_weight_override(v: Option<f32>) -> Option<f32> {
    v.filter(|w| w.is_finite() && *w > 0.0)
        .map(|w| w.clamp(3.0, 40.0))
}

fn clamp_finite(v: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(min, max)
    } else {
        fallback
    }
}

pub fn load_config(path: &Path) -> io::Result<Option<PersistedConfig>> {
    match fs::read_to_string(path) {
        Ok(text) => {
            let mut cfg: PersistedConfig = toml::from_str(&text)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            cfg.sanitize();
            Ok(Some(cfg))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn save_config(path: &Path, cfg: &PersistedConfig) -> io::Result<()> {
    let text = toml::to_string_pretty(cfg)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    write_atomic(path, text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};
    use gtbikevi_physics::GpxRecorder;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "gtbikevi_storage_test_{label}_{}_{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn tilde_expand_and_contract_roundtrip() {
        let home = Path::new(r"C:\Users\Rider");
        assert_eq!(
            expand_tilde_with_home("~/.config/gtbikevi/config.toml", Some(home)),
            PathBuf::from(r"C:\Users\Rider\.config\gtbikevi\config.toml")
        );
        assert_eq!(
            expand_tilde_with_home("$HOME/rides", Some(home)),
            PathBuf::from(r"C:\Users\Rider\rides")
        );
        assert_eq!(
            expand_tilde_with_home("~", Some(home)),
            PathBuf::from(r"C:\Users\Rider")
        );
        assert_eq!(
            expand_tilde_with_home("recordings", Some(home)),
            PathBuf::from("recordings")
        );
        assert_eq!(
            contract_tilde_with_home(
                Path::new(r"C:\Users\Rider\.config\gtbikevi\config.toml"),
                Some(home)
            ),
            "~/.config/gtbikevi/config.toml"
        );
        assert_eq!(
            contract_tilde_with_home(Path::new(r"D:\Data\rides"), Some(home)),
            "D:/Data/rides"
        );
        #[cfg(windows)]
        assert_eq!(
            contract_tilde_with_home(
                Path::new(r"c:\users\rider\.config\gtbikevi\active-session.jsonl"),
                Some(home)
            ),
            "~/.config/gtbikevi/active-session.jsonl"
        );
        assert_eq!(
            session_path_for_config(Path::new(r"C:\Users\Rider\.config\gtbikevi\config.toml")),
            PathBuf::from(r"C:\Users\Rider\.config\gtbikevi\active-session.jsonl")
        );
        assert_eq!(
            session_path_for_config(Path::new("config.toml")),
            PathBuf::from("active-session.jsonl")
        );
    }

    #[test]
    fn config_toml_roundtrip_and_cli_precedence() {
        let dir = unique_temp_dir("config");
        let cfg_path = dir.join("config.toml");

        let mut disk_cfg = PersistedConfig {
            rider_weight_kg: 82.0,
            bike_weight_override_kg: Some(8.5),
            ftp_w: 290.0,
            trainer_difficulty_pct: 65.0,
            slope_scale: 0.75,
            units: "imperial".to_string(),
            steer_mode: "both".to_string(),
            invert_steer: true,
            steer_deadband_deg: 2.5,
            steer_scale: 1.4,
            sterzo_center_deg: -3.25,
            autopilot_mode: "road_follower".to_string(),
            trainer_filter: Some("KICKR".to_string()),
            hrm_filter: Some("TICKR".to_string()),
            sterzo_filter: Some("STERZO".to_string()),
            out_dir: "~/rides".to_string(),
            min_distance_m: 120.0,
            web_addr: "127.0.0.1:48000".to_string(),
        };
        save_config(&cfg_path, &disk_cfg).unwrap();

        let mut loaded = load_config(&cfg_path).unwrap().expect("config exists");
        assert_eq!(loaded, disk_cfg);

        // Overwrite atomically with partial TOML: omitted fields fall back to defaults.
        write_atomic(&cfg_path, b"ftp_w = 310.0\nunits = \"imperial\"\n").unwrap();
        let partial = load_config(&cfg_path).unwrap().expect("partial exists");
        assert_eq!(partial.ftp_w, 310.0);
        assert_eq!(partial.units, "imperial");
        assert_eq!(partial.rider_weight_kg, 75.0);
        assert_eq!(partial.bike_weight_override_kg, None);
        assert_eq!(partial.sterzo_center_deg, 0.0);
        assert_eq!(partial.autopilot_mode, "native_ai");

        // Legacy config.toml containing bike_weight_kg parses cleanly and ignores the unknown key.
        write_atomic(&cfg_path, b"bike_weight_kg = 9.2\nftp_w = 270.0\n").unwrap();
        let legacy = load_config(&cfg_path).unwrap().expect("legacy exists");
        assert_eq!(legacy.bike_weight_override_kg, None);
        assert_eq!(legacy.ftp_w, 270.0);

        // bike_weight_override_kg sanitizes positive finite to 3..=40, non-positive/non-finite to None.
        assert_eq!(sanitize_bike_weight_override(None), None);
        assert_eq!(sanitize_bike_weight_override(Some(0.0)), None);
        assert_eq!(sanitize_bike_weight_override(Some(-4.0)), None);
        assert_eq!(sanitize_bike_weight_override(Some(f32::NAN)), None);
        assert_eq!(sanitize_bike_weight_override(Some(f32::INFINITY)), None);
        assert_eq!(sanitize_bike_weight_override(Some(1.5)), Some(3.0));
        assert_eq!(sanitize_bike_weight_override(Some(99.0)), Some(40.0));
        assert_eq!(sanitize_bike_weight_override(Some(8.25)), Some(8.25));

        // Verify sterzo_center_deg sanitizes finite and clamps to -45.0..=45.0.
        let mut clamp_cfg = PersistedConfig {
            sterzo_center_deg: 90.0,
            ..Default::default()
        };
        clamp_cfg.sanitize();
        assert_eq!(clamp_cfg.sterzo_center_deg, 45.0);
        clamp_cfg.sterzo_center_deg = -72.5;
        clamp_cfg.sanitize();
        assert_eq!(clamp_cfg.sterzo_center_deg, -45.0);
        clamp_cfg.sterzo_center_deg = f32::NAN;
        clamp_cfg.sanitize();
        assert_eq!(clamp_cfg.sterzo_center_deg, 0.0);
        clamp_cfg.sterzo_center_deg = f32::INFINITY;
        clamp_cfg.sanitize();
        assert_eq!(clamp_cfg.sterzo_center_deg, 0.0);

        // CLI overrides take precedence over config.toml values.
        loaded.merge_cli_overrides(CliConfigOverrides {
            ftp: Some(333.0),
            web_addr: Some("127.0.0.1:49000".to_string()),
            weight: None,
            ..Default::default()
        });
        assert_eq!(loaded.ftp_w, 333.0);
        assert_eq!(loaded.web_addr, "127.0.0.1:49000");
        assert_eq!(loaded.rider_weight_kg, 82.0);
        assert_eq!(loaded.trainer_filter.as_deref(), Some("KICKR"));
        assert_eq!(loaded.hrm_filter.as_deref(), Some("TICKR"));

        // Empty/whitespace-only filters normalize to None on sanitize.
        let mut filter_cfg = PersistedConfig {
            trainer_filter: Some("  ".to_string()),
            hrm_filter: Some("".to_string()),
            sterzo_filter: Some("  STERZO  ".to_string()),
            ..Default::default()
        };
        filter_cfg.sanitize();
        assert_eq!(filter_cfg.trainer_filter, None);
        assert_eq!(filter_cfg.hrm_filter, None);
        assert_eq!(filter_cfg.sterzo_filter.as_deref(), Some("STERZO"));

        // Verify mock toggles are NOT serialized into config.toml.
        disk_cfg.sanitize();
        let serialized = toml::to_string_pretty(&disk_cfg).unwrap();
        assert!(!serialized.contains("mock_"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn active_session_jsonl_append_load_meta_and_clear() {
        let dir = unique_temp_dir("session");
        let sess_path = dir.join("active-session.jsonl");

        assert!(load_active_session(&sess_path).unwrap().is_none());

        // Appending an empty slice should be a no-op and not create the file.
        append_session_records(&sess_path, &[]).unwrap();
        assert!(!sess_path.exists());

        let mut rec = GpxRecorder::default();
        let t0 = Utc.with_ymd_and_hms(2026, 12, 24, 10, 0, 0).unwrap();
        let pos0 = [0.0, 0.0, 4.0];
        let pos1 = [18.0, 0.0, 4.6];
        let pos2 = [36.0, 3.0, 5.1];

        let mut batch1 = Vec::new();
        assert!(rec.record_sample_with_grade(t0, pos0, 9.0, 220.0, 88.0, 148.0, 1.5));
        batch1.push(SessionRecord::Point {
            point: *rec.points().last().unwrap(),
            last_pos: Some((pos0[0], pos0[1], pos0[2])),
            total_distance_m: rec.total_distance_m,
            moving_time_s: rec.moving_time_s,
        });
        assert!(rec.record_sample_with_grade(
            t0 + chrono::Duration::seconds(2),
            pos1,
            9.0,
            235.0,
            90.0,
            152.0,
            3.3,
        ));
        batch1.push(SessionRecord::Point {
            point: *rec.points().last().unwrap(),
            last_pos: Some((pos1[0], pos1[1], pos1[2])),
            total_distance_m: rec.total_distance_m,
            moving_time_s: rec.moving_time_s,
        });
        append_session_records(&sess_path, &batch1).unwrap();

        let mid_loaded = load_active_session(&sess_path)
            .unwrap()
            .expect("session exists after batch 1");
        assert_eq!(mid_loaded.recorder.points.len(), 2);
        assert_eq!(mid_loaded.sterzo_center_deg, 0.0);
        assert!(mid_loaded.last_saved_gpx.is_none());
        assert_eq!(mid_loaded.recorder.last_pos, Some((pos1[0], pos1[1], pos1[2])));
        assert!((mid_loaded.recorder.total_distance_m - rec.total_distance_m).abs() < 1e-4);
        assert!((mid_loaded.recorder.moving_time_s - rec.moving_time_s).abs() < 1e-6);

        // Append a third point plus metadata incrementally.
        assert!(rec.record_sample_with_grade(
            t0 + chrono::Duration::seconds(4),
            pos2,
            9.1,
            245.0,
            91.0,
            156.0,
            2.8,
        ));
        let batch2 = vec![
            SessionRecord::Point {
                point: *rec.points().last().unwrap(),
                last_pos: Some((pos2[0], pos2[1], pos2[2])),
                total_distance_m: rec.total_distance_m,
                moving_time_s: rec.moving_time_s,
            },
            SessionRecord::Meta {
                saved_at_unix_s: 1_766_570_404,
                sterzo_center_deg: -2.25,
                last_saved_gpx: Some("GTBikeVI_test.gpx".to_string()),
            },
        ];
        let size_before = fs::metadata(&sess_path).unwrap().len();
        append_session_records(&sess_path, &batch2).unwrap();
        let size_after = fs::metadata(&sess_path).unwrap().len();
        assert!(size_after > size_before);

        let loaded = load_active_session(&sess_path)
            .unwrap()
            .expect("session exists");
        assert_eq!(loaded.version, ACTIVE_SESSION_VERSION);
        assert_eq!(loaded.saved_at_unix_s, 1_766_570_404);
        assert_eq!(loaded.sterzo_center_deg, -2.25);
        assert_eq!(loaded.last_saved_gpx.as_deref(), Some("GTBikeVI_test.gpx"));
        assert_eq!(loaded.recorder.points.len(), 3);
        assert_eq!(loaded.recorder.last_pos, Some((pos2[0], pos2[1], pos2[2])));
        assert!((loaded.recorder.points[1].grade_pct - 3.3).abs() < 1e-4);
        assert!((loaded.recorder.points[2].grade_pct - 2.8).abs() < 1e-4);
        assert!((loaded.recorder.total_distance_m - rec.total_distance_m).abs() < 1e-4);
        assert!((loaded.recorder.moving_time_s - rec.moving_time_s).abs() < 1e-6);

        // Append a metadata update (e.g., ZeroSterzo) without losing prior points.
        append_session_records(
            &sess_path,
            &[SessionRecord::Meta {
                saved_at_unix_s: 1_766_570_410,
                sterzo_center_deg: 1.5,
                last_saved_gpx: Some("GTBikeVI_test.gpx".to_string()),
            }],
        )
        .unwrap();
        let text = fs::read_to_string(&sess_path).unwrap();
        assert_eq!(text.lines().count(), 5);

        let loaded2 = load_active_session(&sess_path).unwrap().unwrap();
        assert_eq!(loaded2.sterzo_center_deg, 1.5);
        assert_eq!(loaded2.saved_at_unix_s, 1_766_570_410);
        assert_eq!(loaded2.last_saved_gpx.as_deref(), Some("GTBikeVI_test.gpx"));
        assert_eq!(loaded2.recorder.points.len(), 3);

        // Clear removes file and is idempotent.
        clear_active_session(&sess_path).unwrap();
        assert!(!sess_path.exists());
        assert!(load_active_session(&sess_path).unwrap().is_none());
        clear_active_session(&sess_path).unwrap();

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn active_session_jsonl_recovers_from_truncated_trailing_line() {
        let dir = unique_temp_dir("session_crash");
        let sess_path = dir.join("active-session.jsonl");

        let mut rec = GpxRecorder::default();
        let t0 = Utc.with_ymd_and_hms(2026, 12, 24, 10, 0, 0).unwrap();
        let pos0 = [0.0, 0.0, 4.0];
        let pos1 = [18.0, 0.0, 4.6];
        let mut records = Vec::new();

        rec.record_sample_with_grade(t0, pos0, 9.0, 220.0, 88.0, 148.0, 1.5);
        records.push(SessionRecord::Point {
            point: *rec.points().last().unwrap(),
            last_pos: Some((pos0[0], pos0[1], pos0[2])),
            total_distance_m: rec.total_distance_m,
            moving_time_s: rec.moving_time_s,
        });
        rec.record_sample_with_grade(
            t0 + chrono::Duration::seconds(2),
            pos1,
            9.0,
            235.0,
            90.0,
            152.0,
            3.3,
        );
        records.push(SessionRecord::Point {
            point: *rec.points().last().unwrap(),
            last_pos: Some((pos1[0], pos1[1], pos1[2])),
            total_distance_m: rec.total_distance_m,
            moving_time_s: rec.moving_time_s,
        });
        records.push(SessionRecord::Meta {
            saved_at_unix_s: 1_766_570_402,
            sterzo_center_deg: -1.25,
            last_saved_gpx: Some("GTBikeVI_crash.gpx".to_string()),
        });
        append_session_records(&sess_path, &records).unwrap();

        // Simulate a mid-write crash leaving truncated JSON and invalid UTF-8 at EOF.
        let mut f = OpenOptions::new().append(true).open(&sess_path).unwrap();
        f.write_all(b"{\"t\":\"point\",\"point\":{\"time_utc\":\"2026-12-24\xff")
            .unwrap();
        f.sync_all().unwrap();

        let loaded = load_active_session(&sess_path)
            .unwrap()
            .expect("valid prefix should still recover");
        assert_eq!(loaded.recorder.points.len(), 2);
        assert_eq!(loaded.sterzo_center_deg, -1.25);
        assert_eq!(loaded.last_saved_gpx.as_deref(), Some("GTBikeVI_crash.gpx"));
        assert_eq!(loaded.recorder.last_pos, Some((pos1[0], pos1[1], pos1[2])));
        assert!((loaded.recorder.total_distance_m - rec.total_distance_m).abs() < 1e-4);
        assert!((loaded.recorder.moving_time_s - rec.moving_time_s).abs() < 1e-6);

        // A file with only corrupt bytes yields Ok(None).
        let corrupt_only = dir.join("corrupt.jsonl");
        fs::write(&corrupt_only, b"{\"t\":\"point\",\"broken").unwrap();
        assert!(load_active_session(&corrupt_only).unwrap().is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_control_diff_ignores_mock_and_preserves_cli_overrides() {
        let mut disk_cfg = PersistedConfig {
            ftp_w: 250.0,
            web_addr: "0.0.0.0:47612".to_string(),
            units: "metric".to_string(),
            ..Default::default()
        };
        let mut effective = disk_cfg.clone();
        effective.merge_cli_overrides(CliConfigOverrides {
            ftp: Some(300.0),
            web_addr: Some("127.0.0.1:49000".to_string()),
            ..Default::default()
        });

        let prev = ControlState {
            mock_enabled: false,
            mock_ftms: false,
            mock_hrm: false,
            mock_sterzo: false,
            mock_watts: 200.0,
            mock_cadence: 85.0,
            mock_hr: 140.0,
            mock_steer_deg: 0.0,
            mock_brake: 0.0,
            mock_grade_override: false,
            mock_grade_pct: 0.0,
            rider_weight_kg: effective.rider_weight_kg,
            bike_weight_override_kg: effective.bike_weight_override_kg,
            ftp_w: effective.ftp_w,
            trainer_difficulty_pct: effective.trainer_difficulty_pct,
            slope_scale: effective.slope_scale,
            steer_mode: effective.steer_mode.clone(),
            invert_steer: effective.invert_steer,
            steer_deadband_deg: effective.steer_deadband_deg,
            steer_scale: effective.steer_scale,
            autopilot_mode: effective.autopilot_mode.clone(),
            units: effective.units.clone(),
            trainer_filter: effective.trainer_filter.clone(),
            hrm_filter: effective.hrm_filter.clone(),
            sterzo_filter: effective.sterzo_filter.clone(),
            out_dir: effective.out_dir.clone(),
            min_distance_m: effective.min_distance_m,
            web_addr: effective.web_addr.clone(),
        };

        // Changing mock fields must not dirty disk_cfg.
        let mut mock_next = prev.clone();
        mock_next.mock_ftms = true;
        mock_next.mock_watts = 350.0;
        mock_next.mock_grade_override = true;
        mock_next.mock_grade_pct = 8.0;
        assert!(!disk_cfg.apply_control_diff(&prev, &mock_next));
        assert_eq!(disk_cfg.ftp_w, 250.0);

        // Toggling units in Web UI must persist units WITHOUT leaking CLI ftp/web_addr.
        let mut units_next = mock_next.clone();
        units_next.units = "imperial".to_string();
        assert!(disk_cfg.apply_control_diff(&mock_next, &units_next));
        assert_eq!(disk_cfg.units, "imperial");
        assert_eq!(disk_cfg.ftp_w, 250.0);
        assert_eq!(disk_cfg.web_addr, "0.0.0.0:47612");
        assert!(!disk_cfg.apply_control_diff(&units_next, &units_next));

        // Explicitly changing FTP in Web UI updates disk_cfg.ftp_w.
        let mut ftp_next = units_next.clone();
        ftp_next.ftp_w = 275.0;
        assert!(disk_cfg.apply_control_diff(&units_next, &ftp_next));
        assert_eq!(disk_cfg.ftp_w, 275.0);
        assert_eq!(disk_cfg.web_addr, "0.0.0.0:47612");

        // Changing advanced device/path settings persists them cleanly without leaking CLI web_addr.
        let mut adv_next = ftp_next.clone();
        adv_next.hrm_filter = Some("  Polar H10  ".to_string());
        adv_next.trainer_filter = Some("".to_string());
        adv_next.out_dir = "~/custom-rides".to_string();
        adv_next.min_distance_m = 25.0;
        assert!(disk_cfg.apply_control_diff(&ftp_next, &adv_next));
        assert_eq!(disk_cfg.hrm_filter.as_deref(), Some("Polar H10"));
        assert_eq!(disk_cfg.trainer_filter, None);
        assert_eq!(disk_cfg.out_dir, "~/custom-rides");
        assert_eq!(disk_cfg.min_distance_m, 25.0);
        assert_eq!(disk_cfg.web_addr, "0.0.0.0:47612");
    }

    #[test]
    fn route_storage_crud_slugify_and_path_traversal_rejection() {
        assert_eq!(slugify_route_id("Vice City Beach Loop!"), "vice-city-beach-loop");
        assert_eq!(slugify_route_id("   !!!   "), "route");
        assert_eq!(
            slugify_route_id("a".repeat(80).as_str()).len(),
            48
        );
        assert_eq!(
            routes_dir_for_config(Path::new(r"C:\Users\Rider\.config\gtbikevi\config.toml")),
            PathBuf::from(r"C:\Users\Rider\.config\gtbikevi\routes")
        );
        assert_eq!(
            map_dir_for_config(Path::new(r"C:\Users\Rider\.config\gtbikevi\config.toml")),
            PathBuf::from(r"C:\Users\Rider\.config\gtbikevi\leonida-map")
        );

        let dir = unique_temp_dir("routes");
        assert!(list_routes(&dir).is_empty());

        let r1 = RouteDefinition {
            id: "alpha".to_string(),
            name: "Alpha".to_string(),
            description: String::new(),
            loop_route: false,
            reverse: false,
            anchors: vec![],
            waypoints: vec![],
            geometry: vec![],
            total_distance_m: 100.0,
            elev_gain_m: 5.0,
            profile_samples: vec![128; 4],
            surface: Default::default(),
            surface_spans: vec![],
            created_at_unix_s: 100,
            updated_at_unix_s: 100,
        };
        let r2 = RouteDefinition {
            id: "beta".to_string(),
            name: "Beta".to_string(),
            updated_at_unix_s: 200,
            ..r1.clone()
        };
        save_route(&dir, &r1).unwrap();
        save_route(&dir, &r2).unwrap();

        let listed = list_routes(&dir);
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].id, "beta"); // sorted by updated_at desc
        assert_eq!(listed[1].id, "alpha");

        assert_eq!(load_route(&dir, "alpha").unwrap().name, "Alpha");
        delete_route(&dir, "alpha").unwrap();
        assert_eq!(list_routes(&dir).len(), 1);
        assert!(load_route(&dir, "alpha").is_err());

        // Path traversal / invalid IDs rejected strictly.
        for bad in ["", ".", "..", "../evil", "a/b", r"a\b", "foo..bar", "bad name", "a\0b"] {
            assert!(validate_safe_route_id(bad).is_err(), "expected reject for {bad:?}");
            assert!(load_route(&dir, bad).is_err());
            assert!(delete_route(&dir, bad).is_err());
        }
        assert!(validate_safe_gpx_filename("ride.gpx").is_ok());
        for bad_gpx in ["", "../a.gpx", "sub/a.gpx", r"sub\a.gpx", "ride.json"] {
            assert!(validate_safe_gpx_filename(bad_gpx).is_err(), "expected reject for {bad_gpx:?}");
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn active_session_jsonl_persists_and_clears_route_progress() {
        let dir = unique_temp_dir("session_route");
        let sess_path = dir.join("active-session.jsonl");

        append_session_records(
            &sess_path,
            &[SessionRecord::Route {
                route_id: Some("bayfront-loop".to_string()),
                current_index: 3,
                visited_count: 7,
                loop_route: true,
                reverse: true,
            }],
        )
        .unwrap();

        let loaded = load_active_session(&sess_path).unwrap().expect("session exists");
        assert_eq!(
            loaded.active_route,
            Some(PersistedActiveRoute {
                route_id: "bayfront-loop".to_string(),
                current_index: 3,
                visited_count: 7,
                loop_route: true,
                reverse: true,
            })
        );

        // Appending route_id: None clears active_route.
        append_session_records(
            &sess_path,
            &[SessionRecord::Route {
                route_id: None,
                current_index: 0,
                visited_count: 0,
                loop_route: false,
                reverse: false,
            }],
        )
        .unwrap();
        let loaded2 = load_active_session(&sess_path).unwrap().expect("session exists");
        assert!(loaded2.active_route.is_none());

        let _ = fs::remove_dir_all(&dir);
    }
}
