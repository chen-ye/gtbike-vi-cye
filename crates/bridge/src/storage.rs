//! Portable path helpers, atomic persistence, `config.toml`, and `active-session.jsonl`.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chrono::Utc;
use gtbikevi_physics::{RecorderSnapshot, RouteDefinition, TrackPoint};
use serde::{Deserialize, Serialize};

pub use crate::config::DEFAULT_WEB_ADDR;
use crate::config::PersistedConfig;

pub const ACTIVE_SESSION_VERSION: u32 = 1;
pub const DEFAULT_CONFIG_REL: &str = ".config/gtbikevi/config.toml";
pub const DEFAULT_SESSION_REL: &str = ".config/gtbikevi/active-session.jsonl";
pub const DEFAULT_ROUTES_REL: &str = ".config/gtbikevi/routes";
pub const DEFAULT_MAP_REL: &str = ".config/gtbikevi/leonida-map";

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

/// Rename a staged temp file onto `dest` atomically with Windows AV/indexer retry backoff.
///
/// Never removes `dest` or `tmp_path` on rename failure so synced bytes are never lost.
pub fn rename_atomic(tmp_path: &Path, dest: &Path) -> io::Result<()> {
    let backoffs_ms = [25u64, 50, 100];
    let mut last_err = None;
    for attempt in 0..=backoffs_ms.len() {
        match fs::rename(tmp_path, dest) {
            Ok(()) => {
                last_err = None;
                break;
            }
            Err(err) => {
                last_err = Some(err);
                if let Some(&delay_ms) = backoffs_ms.get(attempt) {
                    std::thread::sleep(Duration::from_millis(delay_ms));
                }
            }
        }
    }

    if let Some(err) = last_err {
        return Err(io::Error::new(
            err.kind(),
            format!(
                "failed to rename {} -> {} ({err}); temp file retained",
                tmp_path.display(),
                dest.display()
            ),
        ));
    }

    Ok(())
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

    rename_atomic(&tmp_path, path)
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
            origin_lat: gtbikevi_physics::gpx::DEFAULT_ORIGIN_LAT,
            origin_lon: gtbikevi_physics::gpx::DEFAULT_ORIGIN_LON,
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

/// Manages buffered append-only writes to `active-session.jsonl` with checkpoint intervals
/// and tombstone protection after `reset()`.
pub struct SessionJournal {
    path: Option<PathBuf>,
    pending: Vec<SessionRecord>,
    last_checkpoint: Instant,
    checkpoint_interval: Duration,
    has_active_file: bool,
}

impl SessionJournal {
    pub fn new(path: Option<PathBuf>, checkpoint_interval: Duration) -> Self {
        let has_active_file = path.as_deref().is_some_and(|p| p.is_file());
        Self {
            path,
            pending: Vec::new(),
            last_checkpoint: Instant::now(),
            checkpoint_interval,
            has_active_file,
        }
    }

    pub fn push(&mut self, record: SessionRecord) {
        if self.path.is_none() {
            return;
        }
        // Skip stop-route tombstones when no session file exists yet so ResetRide / idle
        // Stop Route calls never recreate an empty active-session.jsonl tombstone.
        if !self.has_active_file
            && self.pending.is_empty()
            && matches!(record, SessionRecord::Route { route_id: None, .. })
        {
            return;
        }
        self.pending.push(record);
    }

    pub fn extend(&mut self, records: impl IntoIterator<Item = SessionRecord>) {
        for rec in records {
            self.push(rec);
        }
    }

    pub fn push_meta(&mut self, sterzo_center_deg: f32, last_saved_gpx: &Option<String>) {
        self.push(SessionRecord::Meta {
            saved_at_unix_s: Utc::now().timestamp().max(0) as u64,
            sterzo_center_deg,
            last_saved_gpx: last_saved_gpx.clone(),
        });
    }

    pub fn flush_now(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        let Some(ref path) = self.path else {
            self.pending.clear();
            return;
        };
        if !self.has_active_file
            && self
                .pending
                .iter()
                .all(|r| matches!(r, SessionRecord::Route { route_id: None, .. }))
        {
            self.pending.clear();
            self.last_checkpoint = Instant::now();
            return;
        }
        match append_session_records(path, &self.pending) {
            Ok(()) => {
                self.pending.clear();
                self.has_active_file = true;
                self.last_checkpoint = Instant::now();
            }
            Err(err) => {
                eprintln!(
                    "\n[BRIDGE] Failed to append active session ({}): {err}",
                    contract_tilde(path)
                );
            }
        }
    }

    pub fn flush_if_due(&mut self, now: Instant) {
        if now.duration_since(self.last_checkpoint) >= self.checkpoint_interval {
            self.last_checkpoint = now;
            self.flush_now();
        }
    }

    /// Drop any buffered records, delete the session file on disk, and block stale tombstones.
    pub fn reset(&mut self) {
        self.pending.clear();
        self.has_active_file = false;
        self.last_checkpoint = Instant::now();
        if let Some(ref sess_path) = self.path {
            if let Err(err) = clear_active_session(sess_path) {
                eprintln!(
                    "\n[BRIDGE] Failed to clear active session ({}): {err}",
                    contract_tilde(sess_path)
                );
            }
        }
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
    use crate::config::{
        sanitize_bike_weight_override, AutopilotMode, CliConfigOverrides, SteerMode, Units,
    };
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
            units: Units::Imperial,
            equip_cycling_kit: true,
            steer_mode: SteerMode::Both,
            invert_steer: true,
            steer_deadband_deg: 2.5,
            steer_scale: 1.4,
            sterzo_center_deg: -3.25,
            autopilot_mode: AutopilotMode::RoadFollower,
            trainer_filter: Some("KICKR".to_string()),
            hrm_filter: Some("TICKR".to_string()),
            sterzo_filter: Some("STERZO".to_string()),
            plugin_mods_dir: Some(r"C:\Games\vodka\mods".to_string()),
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
        assert_eq!(partial.units, Units::Imperial);
        assert!(!partial.equip_cycling_kit);
        assert_eq!(partial.rider_weight_kg, 75.0);
        assert_eq!(partial.bike_weight_override_kg, None);
        assert_eq!(partial.sterzo_center_deg, 0.0);
        assert_eq!(partial.autopilot_mode, AutopilotMode::NativeAi);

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
        assert!(serialized.contains("plugin_mods_dir"));

        // Optional plugin_mods_dir is omitted when None in both TOML and JSON.
        let none_mods = PersistedConfig {
            plugin_mods_dir: None,
            ..Default::default()
        };
        assert!(!toml::to_string_pretty(&none_mods)
            .unwrap()
            .contains("plugin_mods_dir"));
        assert!(!serde_json::to_string(&none_mods)
            .unwrap()
            .contains("plugin_mods_dir"));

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
    fn session_journal_reset_prevents_tombstone_recreation() {
        let dir = unique_temp_dir("journal_tombstone");
        let sess_path = dir.join("active-session.jsonl");
        let mut journal = SessionJournal::new(Some(sess_path.clone()), Duration::from_secs(5));

        // Idle stop-route tombstone on a clean session must not create the file.
        journal.push(SessionRecord::Route {
            route_id: None,
            current_index: 0,
            visited_count: 0,
            loop_route: false,
            reverse: false,
        });
        journal.flush_now();
        assert!(!sess_path.exists());

        // Pushing a real point creates the file on flush.
        let mut rec = GpxRecorder::default();
        let t0 = Utc.with_ymd_and_hms(2026, 12, 24, 10, 0, 0).unwrap();
        rec.record_sample_with_grade(t0, [0.0, 0.0, 4.0], 9.0, 220.0, 88.0, 148.0, 1.0);
        journal.push(SessionRecord::Point {
            point: *rec.points().last().unwrap(),
            last_pos: Some((0.0, 0.0, 4.0)),
            total_distance_m: rec.total_distance_m,
            moving_time_s: rec.moving_time_s,
        });
        journal.flush_now();
        assert!(sess_path.exists());

        // Reset deletes the file and suppresses subsequent route_id: None tombstones.
        journal.reset();
        assert!(!sess_path.exists());
        journal.push(SessionRecord::Route {
            route_id: None,
            current_index: 0,
            visited_count: 0,
            loop_route: false,
            reverse: false,
        });
        journal.flush_now();
        assert!(!sess_path.exists());

        let _ = fs::remove_dir_all(&dir);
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
            routing: Default::default(),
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
