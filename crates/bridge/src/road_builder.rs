//! Native Rust road network generator reading GTA VI `road_nodes.rpf` XML and stunt jumps.
//!
//! Produces unified JSON files (`road-graph.json`, `road-shapes.json`, `road-meta.json` v2)
//! strictly read-only against game install directories, using `quick-xml` and optional
//! `vicerpf` extraction.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context};
use gtbikevi_physics::{
    BikeKind, DownhillRoute, NodeFlags, EDGE_FLAG_BIT10, EDGE_FLAG_BIT6, EDGE_FLAG_SINGLE_TRACK,
    FLAG_ARTERIAL, FLAG_BIKE_PATH, FLAG_DERELICT_SPAN, FLAG_DRAWBRIDGE, FLAG_ELEVATED,
    FLAG_HAS_BIKE_LANE, FLAG_JUNCTION, FLAG_NAMED_STREET, FLAG_NO_GPS, FLAG_OFF_MAIN,
    FLAG_RACE_TRACK, FLAG_RAIL, FLAG_ROAD_STREET, FLAG_ROAD_TRAIL, FLAG_ROUGH_SURFACE,
    FLAG_SERVICE_OR_ALLEY, FLAG_TUNNEL, FLAG_UNPROMOTED, FLAG_WATER, ROAD_CLASS_DIRT,
    ROAD_CLASS_HIGHWAY, ROAD_CLASS_PAVED, ROAD_CLASS_RAIL, ROAD_CLASS_TUNNEL, ROAD_CLASS_WATER,
    ROAD_META_VERSION,
};
use quick_xml::events::Event;
use quick_xml::Reader;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::storage;

pub const ROAD_NODES_RPF_NAME: &str = "b7602f9ff0471984.rpf";
pub const STUNT_JUMPS_ENTRY_NAME: &str = "a45e03f9f92bed82.zmt";
pub const WAYPOINTREC_RPF_NAME: &str = "def54bf3d89232a1.rpf";
pub const DOWNHILL_ROUTES_SPEC: &[(&str, &str, &str)] = &[
    ("downhill_bike_route_1", "Mt. Kalaga DH 1", "6f1e4ad18f8ccdba.zmt"),
    ("downhill_bike_route_2", "Mt. Kalaga DH 2", "a808e30042cb88ca.zmt"),
    ("downhill_bike_route_3", "Mt. Kalaga DH 3", "0b674c9f650e9d07.zmt"),
    ("downhill_bike_route_4", "Kalaga Reservoir DH 4", "4a906ac703487eb7.zmt"),
    ("downhill_bike_route_5", "Kalaga Reservoir DH 5", "00f3f2dc54215a2c.zmt"),
];
pub const ROAD_META_SOURCE: &str =
    "levels.rpf/levels/americas/road_nodes.rpf (b7602f9ff0471984.rpf)";
pub const ROAD_GRAPH_FILE: &str = "road-graph.json";
pub const ROAD_SHAPES_FILE: &str = "road-shapes.json";
pub const ROAD_META_FILE: &str = "road-meta.json";
const VICERPF_RELEASES_URL: &str = "https://github.com/0x000NULL/vicerpf/releases";
const MPS_TO_MPH: f32 = 2.23694;
const STUNT_JUMP_DEDUP_M: f32 = 1.0;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LocalBuildSources {
    pub available: bool,
    pub game_dir: Option<String>,
    pub levels_rpf: Option<String>,
    pub game_exe: Option<String>,
    pub vicerpf_path: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct RoadBuildOptions {
    pub out_dir: PathBuf,
    pub game_dir: Option<PathBuf>,
    pub vicerpf: Option<PathBuf>,
    /// Optional pre-extracted `road_nodes.rpf` XML directory (skips `vicerpf` extraction).
    pub xml_dir: Option<PathBuf>,
    /// Optional pre-extracted `a45e03f9f92bed82.zmt.xml` file for stunt jump extraction.
    pub stunt_jumps_xml: Option<PathBuf>,
    /// Optional pre-extracted directory containing the 5 `waypointrec.rpf` `*.zmt.xml` files.
    pub downhill_xml_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct RoadBuildReport {
    pub out_dir: String,
    pub xml_files_total: usize,
    pub xml_files_regional: usize,
    pub xml_files_skipped: usize,
    pub raw_nodes: usize,
    pub water_nodes_dropped: usize,
    pub promoted_nodes: usize,
    pub unpromoted_cycling_or_derelict_raw: usize,
    pub unpromoted_drawbridge_raw: usize,
    pub output_nodes: usize,
    pub output_directed_edges: usize,
    pub output_undirected_edges: usize,
    pub output_oneway_edges: usize,
    pub output_shapes: usize,
    pub output_edge_flags: usize,
    pub bike_lane_nodes: usize,
    pub paved_path_nodes: usize,
    pub unpaved_trail_nodes: usize,
    pub derelict_span_nodes: usize,
    pub drawbridge_nodes: usize,
    pub stunt_jumps: usize,
    pub downhill_routes: usize,
    pub dropped_self_loops: usize,
    pub dropped_parallel_edges: usize,
    pub zero_dir_edges: usize,
    pub rhd_pairs_left: usize,
    pub rhd_pairs_right: usize,
    pub graph_bytes: u64,
    pub shapes_bytes: u64,
    pub meta_bytes: u64,
}

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn create(prefix: &str) -> anyhow::Result<Self> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir)
            .with_context(|| format!("failed to create temp directory {}", dir.display()))?;
        Ok(Self(dir))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn locate_levels_rpf(game_dir: &Path) -> Option<PathBuf> {
    if !game_dir.is_dir() {
        return None;
    }
    for candidate in [game_dir.join("game").join("levels.rpf"), game_dir.join("levels.rpf")] {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub fn locate_data_rpf(game_dir: &Path) -> Option<PathBuf> {
    if !game_dir.is_dir() {
        return None;
    }
    for candidate in [game_dir.join("game").join("data.rpf"), game_dir.join("data.rpf")] {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn locate_game_exe(levels_rpf: &Path) -> Option<PathBuf> {
    let levels_dir = levels_rpf.parent()?;
    let primary = levels_dir.join("game_scarlett_master.exe");
    if primary.is_file() {
        return Some(primary);
    }
    let mut exes = Vec::new();
    if let Ok(entries) = fs::read_dir(levels_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
            {
                exes.push(p);
            }
        }
    }
    exes.sort();
    if exes.len() == 1 {
        exes.pop()
    } else {
        None
    }
}

fn americas_launcher_game_candidates() -> Vec<(String, PathBuf)> {
    let Some(local_app_data) = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
    else {
        return Vec::new();
    };
    let config_path = local_app_data.join("AmericasLauncher").join("config.json");
    let Ok(text) = fs::read_to_string(&config_path) else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    let Some(obj) = val.as_object() else {
        return Vec::new();
    };

    let mut out = Vec::new();
    if let Some(folder) = obj
        .get("GameFolder")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        out.push((
            "AmericasLauncher GameFolder".to_string(),
            PathBuf::from(folder),
        ));
    }
    if let Some(exe) = obj
        .get("GameExe")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(parent) = Path::new(exe).parent() {
            out.push((
                "AmericasLauncher GameExe parent".to_string(),
                parent.to_path_buf(),
            ));
        }
    }
    out
}

fn find_on_path(bin: &str) -> Option<PathBuf> {
    let direct = Path::new(bin);
    if direct.is_file() {
        return Some(direct.to_path_buf());
    }
    let path_var = std::env::var_os("PATH")?;
    #[cfg(windows)]
    let exts: Vec<String> = {
        if direct.extension().is_some() {
            vec![String::new()]
        } else {
            let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT".to_string());
            let mut list: Vec<String> = pathext
                .split(';')
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.trim().to_ascii_lowercase())
                .collect();
            list.push(String::new());
            list
        }
    };
    #[cfg(not(windows))]
    let exts: Vec<String> = vec![String::new()];

    for dir in std::env::split_paths(&path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        for ext in &exts {
            let candidate = if ext.is_empty() {
                dir.join(bin)
            } else {
                dir.join(format!("{bin}{ext}"))
            };
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn resolve_game_dir(explicit: Option<&Path>) -> anyhow::Result<PathBuf> {
    if let Some(dir) = explicit {
        if locate_levels_rpf(dir).is_some() {
            return Ok(dir.to_path_buf());
        }
        bail!(
            "Could not find levels.rpf under {} (checked game/levels.rpf and levels.rpf).",
            dir.display()
        );
    }

    let mut candidates = Vec::new();
    for env_name in ["GTAVI_DIR", "GTA6_DIR"] {
        if let Some(raw) = std::env::var_os(env_name) {
            let trimmed = raw.to_string_lossy().trim().to_string();
            if !trimmed.is_empty() {
                candidates.push((env_name.to_string(), PathBuf::from(trimmed)));
            }
        }
    }
    candidates.extend(americas_launcher_game_candidates());

    for (_label, path) in &candidates {
        if locate_levels_rpf(path).is_some() {
            return Ok(path.clone());
        }
    }

    let checked = if candidates.is_empty() {
        "no GTAVI_DIR/GTA6_DIR set and no AmericasLauncher config.json found".to_string()
    } else {
        candidates
            .iter()
            .map(|(label, p)| format!("{label}={}", p.display()))
            .collect::<Vec<_>>()
            .join("; ")
    };
    bail!(
        "Could not auto-detect GTA VI game directory containing game/levels.rpf or levels.rpf (checked: {checked}). Pass --game-dir <path> or set GTAVI_DIR."
    );
}

pub fn resolve_vicerpf(explicit: Option<&Path>) -> anyhow::Result<PathBuf> {
    if let Some(arg) = explicit {
        if arg.is_file() {
            return Ok(arg.to_path_buf());
        }
        if let Some(found) = find_on_path(&arg.to_string_lossy()) {
            return Ok(found);
        }
        bail!(
            "vicerpf executable not found: {}. Install vicerpf from {VICERPF_RELEASES_URL} or pass --vicerpf <path>.",
            arg.display()
        );
    }

    if let Some(raw) = std::env::var_os("VICERPF") {
        let trimmed = raw.to_string_lossy().trim().to_string();
        if !trimmed.is_empty() {
            let env_path = Path::new(&trimmed);
            if env_path.is_file() {
                return Ok(env_path.to_path_buf());
            }
            if let Some(found) = find_on_path(&trimmed) {
                return Ok(found);
            }
        }
    }

    if let Some(found) = find_on_path("vicerpf") {
        return Ok(found);
    }

    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
    {
        let default_exe = local_app_data
            .join("ViceHook")
            .join("vicerpf")
            .join("vicerpf.exe");
        if default_exe.is_file() {
            return Ok(default_exe);
        }
    }

    bail!(
        "vicerpf executable not found (checked VICERPF, PATH, and %LOCALAPPDATA%\\ViceHook\\vicerpf\\vicerpf.exe). Install vicerpf from {VICERPF_RELEASES_URL} or pass --vicerpf <path>."
    );
}

/// Probe whether local GTA VI game files (`levels.rpf`) and `vicerpf` are available.
pub fn detect_local_build_sources(
    game_dir: Option<&Path>,
    vicerpf: Option<&Path>,
) -> LocalBuildSources {
    let resolved_game_dir = resolve_game_dir(game_dir).ok();
    let levels_rpf = resolved_game_dir.as_deref().and_then(locate_levels_rpf);
    let game_exe = levels_rpf.as_deref().and_then(locate_game_exe);
    let vicerpf_path = resolve_vicerpf(vicerpf).ok();
    let available = levels_rpf.is_some() && vicerpf_path.is_some();

    LocalBuildSources {
        available,
        game_dir: resolved_game_dir.map(|p| p.to_string_lossy().into_owned()),
        levels_rpf: levels_rpf.map(|p| p.to_string_lossy().into_owned()),
        game_exe: game_exe.map(|p| p.to_string_lossy().into_owned()),
        vicerpf_path: vicerpf_path.map(|p| p.to_string_lossy().into_owned()),
    }
}

fn find_file_recursive(root: &Path, target_name: &str) -> Option<PathBuf> {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        children.sort();
        for p in children {
            if p.is_dir() {
                stack.push(p);
            } else if p
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(target_name))
            {
                return Some(p);
            }
        }
    }
    None
}

fn collect_zmt_xml_files(root: &Path) -> anyhow::Result<Vec<PathBuf>> {
    if !root.is_dir() {
        bail!("XML directory does not exist: {}", root.display());
    }
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = fs::read_dir(&dir)
            .with_context(|| format!("failed to read directory {}", dir.display()))?;
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.to_ascii_lowercase().ends_with(".zmt.xml"))
            {
                files.push(p);
            }
        }
    }
    files.sort_by(|a, b| {
        a.file_name()
            .cmp(&b.file_name())
            .then_with(|| a.cmp(b))
    });
    if files.is_empty() {
        bail!("No *.zmt.xml files found under {}", root.display());
    }
    Ok(files)
}

fn run_vicerpf(vicerpf: &Path, args: &[String]) -> anyhow::Result<()> {
    let status = Command::new(vicerpf)
        .args(args)
        .status()
        .with_context(|| format!("failed to execute vicerpf ({})", vicerpf.display()))?;
    if !status.success() {
        bail!(
            "vicerpf failed with exit {:?}: {} {}",
            status.code(),
            vicerpf.display(),
            args.join(" ")
        );
    }
    Ok(())
}

fn extract_road_nodes_xml(
    vicerpf: &Path,
    levels_rpf: &Path,
    game_exe: Option<&Path>,
    work_dir: &Path,
) -> anyhow::Result<PathBuf> {
    let rpf_out = work_dir.join("rpf");
    let xml_out = work_dir.join("xml");

    eprintln!(
        "[MAP] Extracting {ROAD_NODES_RPF_NAME} from {}...",
        levels_rpf.display()
    );
    let mut extract_args = vec![
        "extract".to_string(),
        levels_rpf.to_string_lossy().into_owned(),
    ];
    if let Some(exe) = game_exe {
        extract_args.push("--exe".to_string());
        extract_args.push(exe.to_string_lossy().into_owned());
    }
    extract_args.push("-p".to_string());
    extract_args.push(format!("*{ROAD_NODES_RPF_NAME}*"));
    extract_args.push("-o".to_string());
    extract_args.push(rpf_out.to_string_lossy().into_owned());
    run_vicerpf(vicerpf, &extract_args)?;

    let extracted_rpf = find_file_recursive(&rpf_out, ROAD_NODES_RPF_NAME).with_context(|| {
        format!(
            "vicerpf extract did not produce {ROAD_NODES_RPF_NAME} under {}",
            rpf_out.display()
        )
    })?;

    eprintln!("[MAP] Converting {ROAD_NODES_RPF_NAME} entries to XML...");
    let mut convert_args = vec![
        "convert".to_string(),
        extracted_rpf.to_string_lossy().into_owned(),
    ];
    if let Some(exe) = game_exe {
        convert_args.push("--exe".to_string());
        convert_args.push(exe.to_string_lossy().into_owned());
    }
    convert_args.push("-o".to_string());
    convert_args.push(xml_out.to_string_lossy().into_owned());
    run_vicerpf(vicerpf, &convert_args)?;
    Ok(xml_out)
}

fn extract_stunt_jumps_xml_best_effort(
    vicerpf: &Path,
    levels_rpf: &Path,
    game_exe: Option<&Path>,
    work_dir: &Path,
) -> Option<PathBuf> {
    let stunt_out = work_dir.join("stunt");
    let entry_spec = format!("{}/{STUNT_JUMPS_ENTRY_NAME}", levels_rpf.display());
    eprintln!("[MAP] Extracting stunt jumps ({STUNT_JUMPS_ENTRY_NAME})...");
    let mut args = vec!["convert".to_string(), entry_spec];
    if let Some(exe) = game_exe {
        args.push("--exe".to_string());
        args.push(exe.to_string_lossy().into_owned());
    }
    args.push("-o".to_string());
    args.push(stunt_out.to_string_lossy().into_owned());
    if let Err(err) = run_vicerpf(vicerpf, &args) {
        eprintln!("[MAP] Warning: stunt jump extraction failed (continuing with empty list): {err}");
        return None;
    }
    let found = find_file_recursive(&stunt_out, &format!("{STUNT_JUMPS_ENTRY_NAME}.xml"));
    if found.is_none() {
        eprintln!(
            "[MAP] Warning: vicerpf convert did not produce {STUNT_JUMPS_ENTRY_NAME}.xml; continuing with empty stunt_jumps."
        );
    }
    found
}

fn extract_downhill_routes_xml_best_effort(
    vicerpf: &Path,
    data_rpf: &Path,
    game_exe: Option<&Path>,
    work_dir: &Path,
) -> Option<PathBuf> {
    let out_dir = work_dir.join("downhill");
    let mut extracted_any = false;
    eprintln!("[MAP] Extracting {} downhill MTB routes ({WAYPOINTREC_RPF_NAME})...", DOWNHILL_ROUTES_SPEC.len());
    for &(id, _label, entry_name) in DOWNHILL_ROUTES_SPEC {
        let entry_spec = format!("{}/{WAYPOINTREC_RPF_NAME}/{entry_name}", data_rpf.display());
        let mut args = vec!["convert".to_string(), entry_spec];
        if let Some(exe) = game_exe {
            args.push("--exe".to_string());
            args.push(exe.to_string_lossy().into_owned());
        }
        args.push("-o".to_string());
        args.push(out_dir.to_string_lossy().into_owned());
        match run_vicerpf(vicerpf, &args) {
            Ok(()) => extracted_any = true,
            Err(err) => {
                eprintln!(
                    "[MAP] Warning: downhill route extraction failed for {id} ({entry_name}): {err}"
                );
            }
        }
    }
    extracted_any.then_some(out_dir)
}

fn classify_node(fl: u64, bda: u8, bd3: u8) -> u8 {
    if (fl & (1u64 << 3)) != 0 {
        ROAD_CLASS_WATER
    } else if bda == 11 {
        ROAD_CLASS_RAIL
    } else if (fl & (1u64 << 5)) != 0 {
        ROAD_CLASS_TUNNEL
    } else if bda == 0 || bda == 1 {
        ROAD_CLASS_HIGHWAY
    } else if bda == 5 || (bd3 >= 3 && !matches!(bda, 0..=3)) {
        ROAD_CLASS_DIRT
    } else {
        ROAD_CLASS_PAVED
    }
}

fn pack_flags_v2(fl: u64, bda: u8, bd3: u8, street: u32) -> u32 {
    let mut out = 0u32;
    if (fl & (1u64 << 0)) != 0 {
        out |= FLAG_NO_GPS;
    }
    if (fl & (1u64 << 4)) != 0 {
        out |= FLAG_JUNCTION;
    }
    if (fl & (1u64 << 5)) != 0 {
        out |= FLAG_TUNNEL;
    }
    if (fl & (1u64 << 41)) != 0 {
        out |= FLAG_ELEVATED;
    }
    if (fl & (1u64 << 3)) != 0 {
        out |= FLAG_WATER;
    }
    if (fl & (1u64 << 12)) != 0 {
        out |= FLAG_OFF_MAIN;
    }
    if bda == 1 {
        out |= FLAG_ARTERIAL;
    }
    if matches!(bda, 9 | 10) {
        out |= FLAG_SERVICE_OR_ALLEY;
    }
    if bda == 12 {
        out |= FLAG_BIKE_PATH;
    }
    if bd3 >= 3 {
        out |= FLAG_ROUGH_SURFACE;
    }
    if (fl & (1u64 << 24)) != 0 {
        out |= FLAG_RACE_TRACK;
    }
    if bda == 11 {
        out |= FLAG_RAIL;
    }
    if street != 0 {
        out |= FLAG_NAMED_STREET;
    }
    if (fl & (1u64 << 23)) != 0 {
        out |= FLAG_HAS_BIKE_LANE;
    }
    if (fl & ((1u64 << 37) | (1u64 << 47))) != 0 {
        out |= FLAG_DRAWBRIDGE;
    }
    if bda == 13 && (fl & (1u64 << 6)) != 0 {
        out |= FLAG_DERELICT_SPAN;
    }
    if (fl & (1u64 << 8)) == 0 {
        out |= FLAG_UNPROMOTED;
    }
    if matches!(bda, 1..=4) {
        out |= FLAG_ROAD_STREET;
    }
    if matches!(bda, 5 | 6) {
        out |= FLAG_ROAD_TRAIL;
    }
    out
}

fn pack_edge_flags(raw_fl: u32) -> u8 {
    let mut out = 0u8;
    if (raw_fl & (1u32 << 5)) != 0 {
        out |= EDGE_FLAG_SINGLE_TRACK;
    }
    if (raw_fl & (1u32 << 6)) != 0 {
        out |= EDGE_FLAG_BIT6;
    }
    if (raw_fl & (1u32 << 10)) != 0 {
        out |= EDGE_FLAG_BIT10;
    }
    out
}

#[inline]
fn addr_key(area: u32, id: u32) -> u64 {
    ((area as u64) << 32) | (id as u64)
}

#[inline]
fn dir_key(u: u32, v: u32) -> u64 {
    ((u as u64) << 32) | (v as u64)
}

#[inline]
fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn parse_hex_le<const N: usize>(raw: &str) -> [u8; N] {
    let mut out = [0u8; N];
    let bytes = raw.trim().as_bytes();
    let max_bytes = (bytes.len() / 2).min(N);
    for i in 0..max_bytes {
        if let (Some(hi), Some(lo)) = (hex_nibble(bytes[i * 2]), hex_nibble(bytes[i * 2 + 1])) {
            out[i] = (hi << 4) | lo;
        } else {
            break;
        }
    }
    out
}

fn parse_hex_u32_be(raw: &str) -> u32 {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    u32::from_str_radix(stripped, 16).unwrap_or(0)
}

fn parse_vec3(raw: &str) -> Option<[f32; 3]> {
    let mut parts = raw.split(',');
    let x: f32 = parts.next()?.trim().parse().ok()?;
    let y: f32 = parts.next()?.trim().parse().ok()?;
    let z: f32 = parts.next()?.trim().parse().ok()?;
    if x.is_finite() && y.is_finite() && z.is_finite() {
        Some([x, y, z])
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy)]
struct ParsedNode {
    pos: [f32; 3],
    area: u32,
    id: u32,
    raw_flags: u64,
    speed_mph: u8,
    bda: u8,
    lanes: u8,
    width_dm: u16,
    node_class: u8,
    packed_flags: u32,
}

#[derive(Debug, Clone, Copy)]
struct ParsedLink {
    src_addr: u64,
    dst_addr: u64,
    width_dm: u16,
    l_from: u8,
    l_to: u8,
    edge_flags: u8,
}

#[derive(Debug, Clone, Copy)]
struct DirLinkInfo {
    forward: bool,
    edge_flags: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum XmlState {
    Top,
    InNodes,
    InNodeItem,
    InNodeAddr,
    InNodeOtherStruct,
    InLinks,
    InLinkItem,
    InLinkSrc,
    InLinkDst,
    InLinkOtherStruct,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldTarget {
    None,
    NodePos,
    NodeFlags,
    NodeStreet,
    NodeSpeed,
    NodeBd3,
    NodeBda,
    NodeAddrArea,
    NodeAddrId,
    LinkSrcArea,
    LinkSrcId,
    LinkDstArea,
    LinkDstId,
    LinkWidth,
    LinkFlags,
    LinkFrom,
    LinkTo,
}

/// Parse one `.zmt.xml` file if and only if its root element is `<_0x0FC36CB7>`.
/// Returns `Ok(false)` immediately on non-regional files without scanning the body.
fn parse_regional_xml(
    path: &Path,
    nodes_out: &mut Vec<ParsedNode>,
    links_out: &mut Vec<ParsedLink>,
) -> anyhow::Result<bool> {
    let file = File::open(path).with_context(|| format!("failed to open {}", path.display()))?;
    let mut reader = Reader::from_reader(BufReader::new(file));
    reader.config_mut().trim_text(true);

    let mut buf = Vec::with_capacity(4096);
    let mut saw_root = false;
    let mut state = XmlState::Top;
    let mut field = FieldTarget::None;
    let mut struct_depth = 0usize;
    let mut text_buf = String::new();

    // Node builder scratch
    let mut n_pos: Option<[f32; 3]> = None;
    let mut n_area: Option<u32> = None;
    let mut n_id: Option<u32> = None;
    let mut n_flags: u64 = 0;
    let mut n_street: u32 = 0;
    let mut n_speed: f32 = 0.0;
    let mut n_bd3: u8 = 0;
    let mut n_bda: u8 = 0;

    // Link builder scratch
    let mut l_src_area: Option<u32> = None;
    let mut l_src_id: Option<u32> = None;
    let mut l_dst_area: Option<u32> = None;
    let mut l_dst_id: Option<u32> = None;
    let mut l_width: f32 = 0.0;
    let mut l_flags: u32 = 0;
    let mut l_from: u8 = 0;
    let mut l_to: u8 = 0;

    loop {
        buf.clear();
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name_q = e.name();
                let name = name_q.as_ref();
                if !saw_root {
                    if name != b"_0x0FC36CB7" {
                        return Ok(false);
                    }
                    saw_root = true;
                    continue;
                }
                text_buf.clear();
                match state {
                    XmlState::Top => {
                        if name == b"_0x2FEEA5D2" {
                            state = XmlState::InNodes;
                        } else if name == b"_0xD6353998" {
                            state = XmlState::InLinks;
                        }
                    }
                    XmlState::InNodes => {
                        if name == b"Item" {
                            state = XmlState::InNodeItem;
                            n_pos = None;
                            n_area = None;
                            n_id = None;
                            n_flags = 0;
                            n_street = 0;
                            n_speed = 0.0;
                            n_bd3 = 0;
                            n_bda = 0;
                            field = FieldTarget::None;
                        }
                    }
                    XmlState::InNodeItem => match name {
                        b"_0x65F1B6A3" => state = XmlState::InNodeAddr,
                        b"_0x0C928991" => field = FieldTarget::NodePos,
                        b"_0x4B621302" => field = FieldTarget::NodeFlags,
                        b"_0xD2CFA3BC" => field = FieldTarget::NodeStreet,
                        b"_0x3B407343" => field = FieldTarget::NodeSpeed,
                        b"_0xBD3CA0C8" => field = FieldTarget::NodeBd3,
                        b"_0xBDA79497" => field = FieldTarget::NodeBda,
                        b"_0x3374D50E" | b"_0x2522B86A" => {
                            state = XmlState::InNodeOtherStruct;
                            struct_depth = 1;
                        }
                        _ => {}
                    },
                    XmlState::InNodeAddr => match name {
                        b"_0x9E70E58E" => field = FieldTarget::NodeAddrArea,
                        b"_0x3DBCF2F4" => field = FieldTarget::NodeAddrId,
                        _ => {}
                    },
                    XmlState::InNodeOtherStruct => {
                        struct_depth += 1;
                    }
                    XmlState::InLinks => {
                        if name == b"Item" {
                            state = XmlState::InLinkItem;
                            l_src_area = None;
                            l_src_id = None;
                            l_dst_area = None;
                            l_dst_id = None;
                            l_width = 0.0;
                            l_flags = 0;
                            l_from = 0;
                            l_to = 0;
                            field = FieldTarget::None;
                        }
                    }
                    XmlState::InLinkItem => match name {
                        b"_0xA0227AD4" => state = XmlState::InLinkSrc,
                        b"_0x888306FE" => state = XmlState::InLinkDst,
                        b"_0x028EA656" => field = FieldTarget::LinkWidth,
                        b"_0x4B621302" => field = FieldTarget::LinkFlags,
                        b"_0x5E323133" => field = FieldTarget::LinkFrom,
                        b"_0xD85153A7" => field = FieldTarget::LinkTo,
                        _ => {
                            state = XmlState::InLinkOtherStruct;
                            struct_depth = 1;
                        }
                    },
                    XmlState::InLinkSrc => match name {
                        b"_0x9E70E58E" => field = FieldTarget::LinkSrcArea,
                        b"_0x3DBCF2F4" => field = FieldTarget::LinkSrcId,
                        _ => {}
                    },
                    XmlState::InLinkDst => match name {
                        b"_0x9E70E58E" => field = FieldTarget::LinkDstArea,
                        b"_0x3DBCF2F4" => field = FieldTarget::LinkDstId,
                        _ => {}
                    },
                    XmlState::InLinkOtherStruct => {
                        struct_depth += 1;
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                if !saw_root {
                    return Ok(false);
                }
                let _ = e;
            }
            Ok(Event::Text(e)) => {
                if field != FieldTarget::None {
                    if let Ok(t) = e.unescape() {
                        text_buf.push_str(&t);
                    }
                }
            }
            Ok(Event::End(e)) => {
                if !saw_root {
                    continue;
                }
                let name_q = e.name();
                let name = name_q.as_ref();
                if field != FieldTarget::None {
                    let s = text_buf.trim();
                    match field {
                        FieldTarget::NodePos => n_pos = parse_vec3(s),
                        FieldTarget::NodeFlags => n_flags = u64::from_le_bytes(parse_hex_le::<8>(s)),
                        FieldTarget::NodeStreet => n_street = parse_hex_u32_be(s),
                        FieldTarget::NodeSpeed => n_speed = s.parse::<f32>().unwrap_or(0.0),
                        FieldTarget::NodeBd3 => n_bd3 = s.parse::<u8>().unwrap_or(0),
                        FieldTarget::NodeBda => n_bda = s.parse::<u8>().unwrap_or(0),
                        FieldTarget::NodeAddrArea => n_area = s.parse::<u32>().ok(),
                        FieldTarget::NodeAddrId => n_id = s.parse::<u32>().ok(),
                        FieldTarget::LinkSrcArea => l_src_area = s.parse::<u32>().ok(),
                        FieldTarget::LinkSrcId => l_src_id = s.parse::<u32>().ok(),
                        FieldTarget::LinkDstArea => l_dst_area = s.parse::<u32>().ok(),
                        FieldTarget::LinkDstId => l_dst_id = s.parse::<u32>().ok(),
                        FieldTarget::LinkWidth => l_width = s.parse::<f32>().unwrap_or(0.0),
                        FieldTarget::LinkFlags => l_flags = u32::from_le_bytes(parse_hex_le::<4>(s)),
                        FieldTarget::LinkFrom => l_from = s.parse::<u8>().unwrap_or(0),
                        FieldTarget::LinkTo => l_to = s.parse::<u8>().unwrap_or(0),
                        FieldTarget::None => {}
                    }
                    field = FieldTarget::None;
                    text_buf.clear();
                    continue;
                }
                match state {
                    XmlState::InNodeOtherStruct => {
                        struct_depth = struct_depth.saturating_sub(1);
                        if struct_depth == 0 {
                            state = XmlState::InNodeItem;
                        }
                    }
                    XmlState::InLinkOtherStruct => {
                        struct_depth = struct_depth.saturating_sub(1);
                        if struct_depth == 0 {
                            state = XmlState::InLinkItem;
                        }
                    }
                    XmlState::InNodeAddr if name == b"_0x65F1B6A3" => state = XmlState::InNodeItem,
                    XmlState::InNodeItem if name == b"Item" => {
                        if let (Some(pos), Some(area), Some(id)) = (n_pos, n_area, n_id) {
                            let speed_mph = if n_speed.is_finite() && n_speed > 0.0 {
                                (n_speed * MPS_TO_MPH).round().clamp(0.0, 255.0) as u8
                            } else {
                                0
                            };
                            let node_class = classify_node(n_flags, n_bda, n_bd3);
                            let packed_flags = pack_flags_v2(n_flags, n_bda, n_bd3, n_street);
                            nodes_out.push(ParsedNode {
                                pos,
                                area,
                                id,
                                raw_flags: n_flags,
                                speed_mph,
                                bda: n_bda,
                                lanes: 0,
                                width_dm: 0,
                                node_class,
                                packed_flags,
                            });
                        }
                        state = XmlState::InNodes;
                    }
                    XmlState::InNodes if name == b"_0x2FEEA5D2" => state = XmlState::Top,
                    XmlState::InLinkSrc if name == b"_0xA0227AD4" => state = XmlState::InLinkItem,
                    XmlState::InLinkDst if name == b"_0x888306FE" => state = XmlState::InLinkItem,
                    XmlState::InLinkItem if name == b"Item" => {
                        if let (Some(sa), Some(si), Some(da), Some(di)) =
                            (l_src_area, l_src_id, l_dst_area, l_dst_id)
                        {
                            let width_dm = if l_width.is_finite() && l_width > 0.0 {
                                (l_width * 10.0).round().clamp(0.0, u16::MAX as f32) as u16
                            } else {
                                0
                            };
                            links_out.push(ParsedLink {
                                src_addr: addr_key(sa, si),
                                dst_addr: addr_key(da, di),
                                width_dm,
                                l_from,
                                l_to,
                                edge_flags: pack_edge_flags(l_flags),
                            });
                        }
                        state = XmlState::InLinks;
                    }
                    XmlState::InLinks if name == b"_0xD6353998" => state = XmlState::Top,
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                bail!("XML parse error in {}: {err}", path.display());
            }
            _ => {}
        }
    }

    Ok(saw_root)
}

fn attr_value_ascii(e: &quick_xml::events::BytesStart<'_>, key: &[u8]) -> Option<String> {
    for attr in e.attributes().flatten() {
        if attr.key.as_ref() == key {
            return String::from_utf8(attr.value.into_owned()).ok();
        }
    }
    None
}

/// Parse stunt jump coordinates from `levels.rpf/a45e03f9f92bed82.zmt.xml`, deduping within `1.0 m`.
pub fn parse_stunt_jumps_xml(path: &Path) -> anyhow::Result<Vec<[f32; 3]>> {
    let file = File::open(path).with_context(|| format!("failed to open {}", path.display()))?;
    let mut reader = Reader::from_reader(BufReader::new(file));
    reader.config_mut().trim_text(true);

    // Nested path:
    // _0x950FC840 -> Item[key="0x84ED18E1"] -> value -> _0x950FC840 -> Item[key="0x07B59C95"]
    // -> value -> _0xD566F590 -> Item[type="_0xA1D21AAB"] -> _0xCE559722
    // -> Item[type="_0xE1D1E45B"] -> _0xF6852AB6
    let mut buf = Vec::with_capacity(4096);
    let mut stack: Vec<(Vec<u8>, bool, bool, bool, bool)> = Vec::new();
    // tuple: (tag, is_outer_84ed, is_inner_07b5, is_jump_a1d2, is_point_e1d1)
    let mut outer_depth = 0usize;
    let mut inner_depth = 0usize;
    let mut jump_arr_depth = 0usize;
    let mut jump_depth = 0usize;
    let mut point_arr_depth = 0usize;
    let mut point_depth = 0usize;
    let mut in_coord = false;
    let mut text_buf = String::new();

    let mut raw_points: Vec<[f32; 3]> = Vec::new();

    loop {
        buf.clear();
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = e.name().as_ref().to_vec();
                let mut mark_outer = false;
                let mut mark_inner = false;
                let mut mark_jump = false;
                let mut mark_point = false;

                if tag == b"Item" {
                    if let Some(key) = attr_value_ascii(&e, b"key") {
                        if key.eq_ignore_ascii_case("0x84ED18E1") {
                            mark_outer = true;
                            outer_depth += 1;
                        } else if outer_depth > 0 && key.eq_ignore_ascii_case("0x07B59C95") {
                            mark_inner = true;
                            inner_depth += 1;
                        }
                    } else if let Some(ty) = attr_value_ascii(&e, b"type") {
                        if inner_depth > 0 && jump_arr_depth > 0 && ty == "_0xA1D21AAB" {
                            mark_jump = true;
                            jump_depth += 1;
                        } else if jump_depth > 0 && point_arr_depth > 0 && ty == "_0xE1D1E45B" {
                            mark_point = true;
                            point_depth += 1;
                        }
                    }
                } else if tag == b"_0xD566F590" && inner_depth > 0 {
                    jump_arr_depth += 1;
                } else if tag == b"_0xCE559722" && jump_depth > 0 {
                    point_arr_depth += 1;
                } else if tag == b"_0xF6852AB6" && point_depth > 0 {
                    in_coord = true;
                    text_buf.clear();
                }

                stack.push((tag, mark_outer, mark_inner, mark_jump, mark_point));
            }
            Ok(Event::Empty(_)) => {}
            Ok(Event::Text(e)) => {
                if in_coord {
                    if let Ok(t) = e.unescape() {
                        text_buf.push_str(&t);
                    }
                }
            }
            Ok(Event::End(_)) => {
                if let Some((tag, mark_outer, mark_inner, mark_jump, mark_point)) = stack.pop() {
                    if in_coord && tag == b"_0xF6852AB6" {
                        if let Some(pt) = parse_vec3(&text_buf) {
                            raw_points.push(pt);
                        }
                        in_coord = false;
                        text_buf.clear();
                    } else if tag == b"_0xCE559722" && jump_depth > 0 {
                        point_arr_depth = point_arr_depth.saturating_sub(1);
                    } else if tag == b"_0xD566F590" && inner_depth > 0 {
                        jump_arr_depth = jump_arr_depth.saturating_sub(1);
                    }
                    if mark_point {
                        point_depth = point_depth.saturating_sub(1);
                    }
                    if mark_jump {
                        jump_depth = jump_depth.saturating_sub(1);
                    }
                    if mark_inner {
                        inner_depth = inner_depth.saturating_sub(1);
                    }
                    if mark_outer {
                        outer_depth = outer_depth.saturating_sub(1);
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => bail!("stunt jump XML parse error in {}: {err}", path.display()),
            _ => {}
        }
    }

    Ok(dedupe_points_3d(raw_points, STUNT_JUMP_DEDUP_M))
}

/// Parse one `waypointrec.rpf` downhill MTB `.zmt.xml` file along:
/// `<_0xC90D1C34>` -> `<_0xF0609B59>` -> `<Item type="_0xFC3DBC38">` -> `<_0x32302F9A>`.
pub fn parse_downhill_route_xml(path: &Path, id: &str, label: &str) -> anyhow::Result<DownhillRoute> {
    let file = File::open(path).with_context(|| format!("failed to open {}", path.display()))?;
    let mut reader = Reader::from_reader(BufReader::new(file));
    reader.config_mut().trim_text(true);

    let mut buf = Vec::with_capacity(4096);
    let mut in_root = false;
    let mut in_array = false;
    let mut in_item = false;
    let mut in_pos = false;
    let mut text_buf = String::new();
    let mut points: Vec<[f32; 3]> = Vec::new();

    loop {
        buf.clear();
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = e.name();
                let name = tag.as_ref();
                if !in_root {
                    if name == b"_0xC90D1C34" {
                        in_root = true;
                    }
                } else if !in_array {
                    if name == b"_0xF0609B59" {
                        in_array = true;
                    }
                } else if !in_item {
                    if name == b"Item"
                        && attr_value_ascii(&e, b"type").as_deref() == Some("_0xFC3DBC38")
                    {
                        in_item = true;
                    }
                } else if name == b"_0x32302F9A" {
                    in_pos = true;
                    text_buf.clear();
                }
            }
            Ok(Event::Text(e)) => {
                if in_pos {
                    if let Ok(t) = e.unescape() {
                        text_buf.push_str(&t);
                    }
                }
            }
            Ok(Event::End(e)) => {
                let tag = e.name();
                let name = tag.as_ref();
                if in_pos && name == b"_0x32302F9A" {
                    if let Some(pt) = parse_vec3(&text_buf) {
                        points.push(pt);
                    }
                    in_pos = false;
                    text_buf.clear();
                } else if in_item && name == b"Item" {
                    in_item = false;
                } else if in_array && name == b"_0xF0609B59" {
                    in_array = false;
                } else if in_root && name == b"_0xC90D1C34" {
                    in_root = false;
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => bail!("downhill route XML parse error in {}: {err}", path.display()),
            _ => {}
        }
    }

    if points.len() < 2 {
        bail!(
            "downhill route {id} ({}) yielded only {} valid points (expected >= 2)",
            path.display(),
            points.len()
        );
    }

    let mut length_m = 0.0f64;
    for pair in points.windows(2) {
        let dx = (pair[1][0] - pair[0][0]) as f64;
        let dy = (pair[1][1] - pair[0][1]) as f64;
        let dz = (pair[1][2] - pair[0][2]) as f64;
        let seg = (dx * dx + dy * dy + dz * dz).sqrt();
        if seg.is_finite() {
            length_m += seg;
        }
    }
    let drop_m = points[points.len() - 1][2] - points[0][2];
    let avg_grade_pct = if length_m > 1e-3 {
        (drop_m as f64 / length_m * 100.0) as f32
    } else {
        0.0
    };

    Ok(DownhillRoute {
        id: id.to_string(),
        label: label.to_string(),
        drop_m,
        length_m: length_m as f32,
        avg_grade_pct,
        points,
    })
}

fn load_downhill_routes_from_dir(dir: &Path) -> Vec<DownhillRoute> {
    let mut routes = Vec::new();
    for &(id, label, entry_name) in DOWNHILL_ROUTES_SPEC {
        let xml_name = format!("{entry_name}.xml");
        let Some(xml_path) = find_file_recursive(dir, &xml_name) else {
            eprintln!(
                "[MAP] Warning: downhill route XML {xml_name} not found under {}; skipping {id}.",
                dir.display()
            );
            continue;
        };
        match parse_downhill_route_xml(&xml_path, id, label) {
            Ok(route) => routes.push(route),
            Err(err) => {
                eprintln!("[MAP] Warning: failed to parse downhill route {id}: {err}");
            }
        }
    }
    routes
}

fn dedupe_points_3d(points: Vec<[f32; 3]>, min_dist_m: f32) -> Vec<[f32; 3]> {
    let min_d2 = min_dist_m * min_dist_m;
    let mut kept: Vec<[f32; 3]> = Vec::with_capacity(points.len());
    for pt in points {
        let is_dup = kept.iter().any(|k| {
            let dx = pt[0] - k[0];
            let dy = pt[1] - k[1];
            let dz = pt[2] - k[2];
            dx * dx + dy * dy + dz * dz < min_d2
        });
        if !is_dup {
            kept.push(pt);
        }
    }
    kept
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CollapseAttrKey {
    no_gps: bool,
    node_class: u8,
    is_service_or_alley: bool,
    is_rail: bool,
    bike_kind: Option<BikeKind>,
    is_derelict_span: bool,
    is_drawbridge: bool,
}

fn collapse_attr_key(node: &ParsedNode) -> CollapseAttrKey {
    let nf = NodeFlags(node.packed_flags);
    CollapseAttrKey {
        no_gps: nf.is_no_gps(),
        node_class: node.node_class,
        is_service_or_alley: nf.is_service_or_alley(),
        is_rail: nf.is_rail(),
        bike_kind: nf.bike_kind(),
        is_derelict_span: nf.is_derelict_span(),
        is_drawbridge: nf.is_drawbridge(),
    }
}

struct CollapsedChain {
    lo: usize,
    hi: usize,
    forward_lo_hi: bool,
    forward_hi_lo: bool,
    via: Vec<[f32; 3]>,
    edge_flags: u8,
}

#[derive(Serialize)]
struct RawRoadGraphOut {
    regions: HashMap<&'static str, RawRegionOut>,
}

#[derive(Serialize)]
struct RawRegionOut {
    nodes: Vec<(f32, f32, f32, Vec<u32>)>,
}

#[derive(Serialize)]
struct RawRoadShapesOut {
    shapes: Vec<(u32, u32, Vec<[f32; 3]>)>,
}

#[derive(Serialize)]
struct RawRoadMetaV2Out {
    version: u32,
    source_kind: &'static str,
    source: &'static str,
    node_count: usize,
    node_class: Vec<u8>,
    node_flags: Vec<u32>,
    node_speed_mph: Vec<u8>,
    node_lanes: Vec<u8>,
    node_width_dm: Vec<u16>,
    edge_flags: Vec<[u32; 3]>,
    stunt_jumps: Vec<[f32; 3]>,
    downhill_routes: Vec<DownhillRoute>,
}

fn measure_rhd_polarity(nodes: &[ParsedNode], chains: &[CollapsedChain]) -> (usize, usize) {
    const CELL_M: f32 = 60.0;
    const MIN_LEN_M: f32 = 15.0;
    const MAX_DOT: f32 = -0.95;
    const MIN_LAT_M: f32 = 5.0;
    const MAX_LAT_M: f32 = 45.0;
    const MAX_ALONG_M: f32 = 30.0;
    const MAX_DZ_M: f32 = 5.0;

    struct Seg {
        mx: f32,
        my: f32,
        mz: f32,
        dx: f32,
        dy: f32,
    }
    let mut segs = Vec::new();
    let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();

    for c in chains {
        if c.forward_lo_hi == c.forward_hi_lo {
            continue;
        }
        let na = &nodes[c.lo];
        let nb = &nodes[c.hi];
        if na.node_class == ROAD_CLASS_RAIL || nb.node_class == ROAD_CLASS_RAIL {
            continue;
        }
        let (ax, ay, az, bx, by, bz) = if c.forward_lo_hi {
            (na.pos[0], na.pos[1], na.pos[2], nb.pos[0], nb.pos[1], nb.pos[2])
        } else {
            (nb.pos[0], nb.pos[1], nb.pos[2], na.pos[0], na.pos[1], na.pos[2])
        };
        let vx = bx - ax;
        let vy = by - ay;
        let len = vx.hypot(vy);
        if !len.is_finite() || len < MIN_LEN_M {
            continue;
        }
        let mx = (ax + bx) * 0.5;
        let my = (ay + by) * 0.5;
        let mz = (az + bz) * 0.5;
        let cell = ((mx / CELL_M).floor() as i32, (my / CELL_M).floor() as i32);
        let idx = segs.len();
        segs.push(Seg {
            mx,
            my,
            mz,
            dx: vx / len,
            dy: vy / len,
        });
        grid.entry(cell).or_default().push(idx);
    }

    let mut left_count = 0usize;
    let mut right_count = 0usize;
    for (i, seg) in segs.iter().enumerate() {
        let cx = (seg.mx / CELL_M).floor() as i32;
        let cy = (seg.my / CELL_M).floor() as i32;
        for oy in -1..=1 {
            for ox in -1..=1 {
                let Some(bucket) = grid.get(&(cx + ox, cy + oy)) else {
                    continue;
                };
                for &j in bucket {
                    if j <= i {
                        continue;
                    }
                    let other = &segs[j];
                    if (other.mz - seg.mz).abs() > MAX_DZ_M {
                        continue;
                    }
                    if seg.dx * other.dx + seg.dy * other.dy >= MAX_DOT {
                        continue;
                    }
                    let rx = other.mx - seg.mx;
                    let ry = other.my - seg.my;
                    let along = rx * seg.dx + ry * seg.dy;
                    if along.abs() >= MAX_ALONG_M {
                        continue;
                    }
                    let cross = seg.dx * ry - seg.dy * rx;
                    let lat = cross.abs();
                    if !(MIN_LAT_M..=MAX_LAT_M).contains(&lat) {
                        continue;
                    }
                    if cross > 0.0 {
                        left_count += 1;
                    } else {
                        right_count += 1;
                    }
                }
            }
        }
    }
    (left_count, right_count)
}

/// Build `road-graph.json`, `road-shapes.json`, and `road-meta.json` v2 from GTA VI XMLs.
pub fn build_road_network(opts: &RoadBuildOptions) -> anyhow::Result<RoadBuildReport> {
    let temp_guard = TempDirGuard::create("gtbikevi-road-build")?;

    let (xml_dir, stunt_jumps_xml_path, downhill_xml_dir) = if let Some(ref xml_dir) = opts.xml_dir {
        let mut stunt_xml = opts.stunt_jumps_xml.clone();
        let mut downhill_dir = opts.downhill_xml_dir.clone();
        if let Some(ref explicit_game_dir) = opts.game_dir {
            if stunt_xml.is_none() || downhill_dir.is_none() {
                if let Ok(vicerpf) = resolve_vicerpf(opts.vicerpf.as_deref()) {
                    let game_exe = locate_levels_rpf(explicit_game_dir)
                        .as_deref()
                        .and_then(locate_game_exe);
                    if stunt_xml.is_none() {
                        if let Some(levels_rpf) = locate_levels_rpf(explicit_game_dir) {
                            stunt_xml = extract_stunt_jumps_xml_best_effort(
                                &vicerpf,
                                &levels_rpf,
                                game_exe.as_deref(),
                                temp_guard.path(),
                            );
                        }
                    }
                    if downhill_dir.is_none() {
                        if let Some(data_rpf) = locate_data_rpf(explicit_game_dir) {
                            downhill_dir = extract_downhill_routes_xml_best_effort(
                                &vicerpf,
                                &data_rpf,
                                game_exe.as_deref(),
                                temp_guard.path(),
                            );
                        } else {
                            eprintln!(
                                "[MAP] Warning: data.rpf not found under {}; continuing with empty downhill_routes.",
                                explicit_game_dir.display()
                            );
                        }
                    }
                } else {
                    eprintln!(
                        "[MAP] Warning: vicerpf unavailable while --game-dir was passed; skipping missing stunt_jumps/downhill_routes extraction."
                    );
                }
            }
        }
        (xml_dir.clone(), stunt_xml, downhill_dir)
    } else {
        let game_dir = resolve_game_dir(opts.game_dir.as_deref())?;
        let levels_rpf = locate_levels_rpf(&game_dir).with_context(|| {
            format!(
                "Could not find levels.rpf under {} (checked game/levels.rpf and levels.rpf).",
                game_dir.display()
            )
        })?;
        let game_exe = locate_game_exe(&levels_rpf);
        let vicerpf = resolve_vicerpf(opts.vicerpf.as_deref())?;

        let extracted_xml_dir =
            extract_road_nodes_xml(&vicerpf, &levels_rpf, game_exe.as_deref(), temp_guard.path())?;
        let stunt_xml = if opts.stunt_jumps_xml.is_some() {
            opts.stunt_jumps_xml.clone()
        } else {
            extract_stunt_jumps_xml_best_effort(
                &vicerpf,
                &levels_rpf,
                game_exe.as_deref(),
                temp_guard.path(),
            )
        };
        let downhill_dir = if opts.downhill_xml_dir.is_some() {
            opts.downhill_xml_dir.clone()
        } else if let Some(data_rpf) = locate_data_rpf(&game_dir) {
            extract_downhill_routes_xml_best_effort(
                &vicerpf,
                &data_rpf,
                game_exe.as_deref(),
                temp_guard.path(),
            )
        } else {
            eprintln!(
                "[MAP] Warning: data.rpf not found under {}; continuing with empty downhill_routes.",
                game_dir.display()
            );
            None
        };
        (extracted_xml_dir, stunt_xml, downhill_dir)
    };

    let xml_files = collect_zmt_xml_files(&xml_dir)?;
    let xml_files_total = xml_files.len();
    let mut xml_files_regional = 0usize;
    let mut xml_files_skipped = 0usize;

    let mut raw_nodes_all = Vec::with_capacity(220_000);
    let mut raw_links_all = Vec::with_capacity(460_000);
    for path in &xml_files {
        if parse_regional_xml(path, &mut raw_nodes_all, &mut raw_links_all)? {
            xml_files_regional += 1;
        } else {
            xml_files_skipped += 1;
        }
    }
    if xml_files_regional == 0 {
        bail!(
            "No regional <_0x0FC36CB7> road node XML files found under {}",
            xml_dir.display()
        );
    }

    let raw_nodes_total = raw_nodes_all.len();
    let mut water_nodes_dropped = 0usize;
    let mut nodes: Vec<ParsedNode> = Vec::with_capacity(raw_nodes_total);
    let mut addr_to_idx: HashMap<u64, u32> = HashMap::with_capacity(raw_nodes_total);

    for node in raw_nodes_all {
        if (node.raw_flags & (1u64 << 3)) != 0 {
            water_nodes_dropped += 1;
            continue;
        }
        let key = addr_key(node.area, node.id);
        if addr_to_idx.contains_key(&key) {
            continue;
        }
        let idx = nodes.len() as u32;
        addr_to_idx.insert(key, idx);
        nodes.push(node);
    }

    let n_count = nodes.len();
    if n_count == 0 {
        bail!("No non-water road nodes parsed from {}", xml_dir.display());
    }

    // Build directed link table using `LanesToOtherNode` (`l_to > 0`) for RHD polarity at source.
    let mut dir_links: HashMap<u64, DirLinkInfo> = HashMap::with_capacity(raw_links_all.len());
    let mut undir_adj: Vec<Vec<u32>> = vec![Vec::new(); n_count];
    for link in raw_links_all {
        let (Some(&u), Some(&v)) = (
            addr_to_idx.get(&link.src_addr),
            addr_to_idx.get(&link.dst_addr),
        ) else {
            continue;
        };
        if u == v {
            continue;
        }
        let tot_lanes = link.l_from.saturating_add(link.l_to);
        let src_node = &mut nodes[u as usize];
        if tot_lanes > src_node.lanes {
            src_node.lanes = tot_lanes;
        }
        if link.width_dm > src_node.width_dm {
            src_node.width_dm = link.width_dm;
        }
        dir_links.insert(
            dir_key(u, v),
            DirLinkInfo {
                forward: link.l_to > 0,
                edge_flags: link.edge_flags,
            },
        );
        undir_adj[u as usize].push(v);
        undir_adj[v as usize].push(u);
    }
    drop(addr_to_idx);

    for adj in &mut undir_adj {
        adj.sort_unstable();
        adj.dedup();
    }

    // Raw retention statistics for verification reporting.
    let mut promoted_nodes = 0usize;
    let mut unpromoted_cycling_or_derelict_raw = 0usize;
    let mut unpromoted_drawbridge_raw = 0usize;
    for node in &nodes {
        let is_promoted = (node.raw_flags & (1u64 << 8)) != 0;
        let is_cyc_or_derelict =
            node.bda == 12 || node.bda == 13 || (node.raw_flags & (1u64 << 23)) != 0;
        let is_db = (node.raw_flags & ((1u64 << 37) | (1u64 << 47))) != 0;
        if is_promoted {
            promoted_nodes += 1;
        } else {
            if is_cyc_or_derelict {
                unpromoted_cycling_or_derelict_raw += 1;
            }
            if is_db {
                unpromoted_drawbridge_raw += 1;
            }
        }
    }

    // Attribute-preserving degree-2 chain collapse:
    // Keep all promoted `bit 8` nodes, any degree != 2 node, and any `!bit 8` node whose
    // incident link directionality, `no_gps`, `node_class`, or cycling/hazard flags change.
    let mut keep = vec![false; n_count];
    for u in 0..n_count {
        let node = &nodes[u];
        if (node.raw_flags & (1u64 << 8)) != 0 {
            keep[u] = true;
            continue;
        }
        let adj = &undir_adj[u];
        if adj.len() != 2 {
            keep[u] = true;
            continue;
        }
        let a = adj[0];
        let b = adj[1];
        let u_u32 = u as u32;
        let ka = collapse_attr_key(&nodes[a as usize]);
        let ku = collapse_attr_key(node);
        let kb = collapse_attr_key(&nodes[b as usize]);
        if ka != ku || ku != kb {
            keep[u] = true;
            continue;
        }
        let (Some(au), Some(ub), Some(ua), Some(bu)) = (
            dir_links.get(&dir_key(a, u_u32)),
            dir_links.get(&dir_key(u_u32, b)),
            dir_links.get(&dir_key(u_u32, a)),
            dir_links.get(&dir_key(b, u_u32)),
        ) else {
            keep[u] = true;
            continue;
        };
        if au.forward != ub.forward || ua.forward != bu.forward {
            keep[u] = true;
        }
    }

    // Break pure unpromoted cycles so no degree-2 rings disappear.
    let mut ring_visited = vec![false; n_count];
    for start in 0..n_count {
        if keep[start] || ring_visited[start] {
            continue;
        }
        let mut comp = Vec::new();
        let mut stack = vec![start as u32];
        let mut touches_kept = false;
        ring_visited[start] = true;
        while let Some(curr) = stack.pop() {
            comp.push(curr as usize);
            for &nxt in &undir_adj[curr as usize] {
                if keep[nxt as usize] {
                    touches_kept = true;
                } else if !ring_visited[nxt as usize] {
                    ring_visited[nxt as usize] = true;
                    stack.push(nxt);
                }
            }
        }
        if !touches_kept && !comp.is_empty() {
            comp.sort_unstable();
            keep[comp[0]] = true;
            if comp.len() >= 3 {
                keep[comp[comp.len() / 3]] = true;
                keep[comp[(comp.len() * 2) / 3]] = true;
            } else if comp.len() == 2 {
                keep[comp[1]] = true;
            }
        }
    }

    // Collapse chains iteratively, promoting interior split points if any self-loop or parallel
    // multi-edge is encountered so the final graph stays strictly simple with zero lost roads.
    let mut chains: Vec<CollapsedChain> = Vec::new();
    let mut dropped_self_loops = 0usize;
    let mut dropped_parallel_edges = 0usize;
    let mut visited_half: HashSet<(u32, u32)> = HashSet::new();
    let mut seen_pairs: HashSet<(usize, usize)> = HashSet::new();
    let mut to_promote: Vec<usize> = Vec::new();

    for _pass in 0..32 {
        chains.clear();
        visited_half.clear();
        seen_pairs.clear();
        to_promote.clear();
        dropped_self_loops = 0;
        dropped_parallel_edges = 0;

        for u in 0..n_count {
            if !keep[u] {
                continue;
            }
            let u_u32 = u as u32;
            for &first in &undir_adj[u] {
                if visited_half.contains(&(u_u32, first)) {
                    continue;
                }
                let mut prev = u_u32;
                let mut curr = first;
                let mut interior: Vec<usize> = Vec::new();
                let mut agg_flags = 0u8;
                if let Some(d) = dir_links.get(&dir_key(prev, curr)) {
                    agg_flags |= d.edge_flags;
                }
                if let Some(d) = dir_links.get(&dir_key(curr, prev)) {
                    agg_flags |= d.edge_flags;
                }

                let mut guard = 0usize;
                while !keep[curr as usize] {
                    guard += 1;
                    if guard > n_count {
                        break;
                    }
                    interior.push(curr as usize);
                    let next_opt = undir_adj[curr as usize].iter().copied().find(|&n| n != prev);
                    let Some(nxt) = next_opt else {
                        break;
                    };
                    if let Some(d) = dir_links.get(&dir_key(curr, nxt)) {
                        agg_flags |= d.edge_flags;
                    }
                    if let Some(d) = dir_links.get(&dir_key(nxt, curr)) {
                        agg_flags |= d.edge_flags;
                    }
                    prev = curr;
                    curr = nxt;
                }

                if !keep[curr as usize] {
                    continue;
                }

                let end = curr as usize;
                let last_hop = prev;
                visited_half.insert((u_u32, first));
                visited_half.insert((curr, last_hop));

                if u == end {
                    if interior.len() >= 2 {
                        to_promote.push(interior[interior.len() / 3]);
                        to_promote.push(interior[(interior.len() * 2) / 3]);
                    } else {
                        dropped_self_loops += 1;
                    }
                    continue;
                }

                let (lo, hi) = if u < end { (u, end) } else { (end, u) };
                if !seen_pairs.insert((lo, hi)) {
                    if !interior.is_empty() {
                        to_promote.push(interior[interior.len() / 2]);
                    } else {
                        dropped_parallel_edges += 1;
                    }
                    continue;
                }

                let forward_uv = dir_links
                    .get(&dir_key(u_u32, first))
                    .is_some_and(|d| d.forward);
                let forward_vu = dir_links
                    .get(&dir_key(curr, last_hop))
                    .is_some_and(|d| d.forward);
                let (forward_lo_hi, forward_hi_lo, via) = if u == lo {
                    (
                        forward_uv,
                        forward_vu,
                        interior.iter().map(|&idx| nodes[idx].pos).collect(),
                    )
                } else {
                    (
                        forward_vu,
                        forward_uv,
                        interior.iter().rev().map(|&idx| nodes[idx].pos).collect(),
                    )
                };

                chains.push(CollapsedChain {
                    lo,
                    hi,
                    forward_lo_hi,
                    forward_hi_lo,
                    via,
                    edge_flags: agg_flags,
                });
            }
        }

        if to_promote.is_empty() {
            break;
        }
        let mut promoted_any = false;
        for idx in to_promote.drain(..) {
            if !keep[idx] {
                keep[idx] = true;
                promoted_any = true;
            }
        }
        if !promoted_any {
            break;
        }
    }

    // Remap kept nodes to dense output indices in deterministic order.
    let mut raw_to_out = vec![u32::MAX; n_count];
    let mut out_raw_indices = Vec::new();
    for (raw_idx, &is_kept) in keep.iter().enumerate() {
        if is_kept {
            raw_to_out[raw_idx] = out_raw_indices.len() as u32;
            out_raw_indices.push(raw_idx);
        }
    }
    let out_count = out_raw_indices.len();

    let mut out_adj: Vec<Vec<u32>> = vec![Vec::new(); out_count];
    let mut out_shapes: Vec<(u32, u32, Vec<[f32; 3]>)> = Vec::new();
    let mut out_edge_flags: Vec<[u32; 3]> = Vec::new();
    let mut output_directed_edges = 0usize;
    let mut output_oneway_edges = 0usize;
    let mut zero_dir_edges = 0usize;

    for chain in &chains {
        let u = raw_to_out[chain.lo];
        let v = raw_to_out[chain.hi];
        let no_gps = (nodes[chain.lo].raw_flags & 1) != 0 || (nodes[chain.hi].raw_flags & 1) != 0;
        let ng_bit = u32::from(no_gps);

        if chain.forward_lo_hi {
            out_adj[u as usize].push((v << 1) | ng_bit);
            output_directed_edges += 1;
        }
        if chain.forward_hi_lo {
            out_adj[v as usize].push((u << 1) | ng_bit);
            output_directed_edges += 1;
        }
        match (chain.forward_lo_hi, chain.forward_hi_lo) {
            (true, false) | (false, true) => output_oneway_edges += 1,
            (false, false) => zero_dir_edges += 1,
            (true, true) => {}
        }
        if !chain.via.is_empty() {
            out_shapes.push((u, v, chain.via.clone()));
        }
        if chain.edge_flags != 0 {
            out_edge_flags.push([u, v, u32::from(chain.edge_flags)]);
        }
    }

    let (rhd_pairs_left, rhd_pairs_right) = measure_rhd_polarity(&nodes, &chains);

    let mut graph_nodes = Vec::with_capacity(out_count);
    let mut node_class = Vec::with_capacity(out_count);
    let mut node_flags = Vec::with_capacity(out_count);
    let mut node_speed_mph = Vec::with_capacity(out_count);
    let mut node_lanes = Vec::with_capacity(out_count);
    let mut node_width_dm = Vec::with_capacity(out_count);

    let mut bike_lane_nodes = 0usize;
    let mut paved_path_nodes = 0usize;
    let mut unpaved_trail_nodes = 0usize;
    let mut derelict_span_nodes = 0usize;
    let mut drawbridge_nodes = 0usize;

    for (out_idx, &raw_idx) in out_raw_indices.iter().enumerate() {
        let node = &nodes[raw_idx];
        graph_nodes.push((
            node.pos[0],
            node.pos[1],
            node.pos[2],
            std::mem::take(&mut out_adj[out_idx]),
        ));
        node_class.push(node.node_class);
        node_flags.push(node.packed_flags);
        node_speed_mph.push(node.speed_mph);
        node_lanes.push(node.lanes);
        node_width_dm.push(node.width_dm);

        let nf = NodeFlags(node.packed_flags);
        match nf.bike_kind() {
            Some(BikeKind::BikeLane) => bike_lane_nodes += 1,
            Some(BikeKind::PavedPath) => paved_path_nodes += 1,
            Some(BikeKind::UnpavedTrail) => unpaved_trail_nodes += 1,
            None => {}
        }
        if nf.is_derelict_span() {
            derelict_span_nodes += 1;
        }
        if nf.is_drawbridge() {
            drawbridge_nodes += 1;
        }
    }

    let stunt_jumps = if let Some(ref sj_path) = stunt_jumps_xml_path {
        match parse_stunt_jumps_xml(sj_path) {
            Ok(pts) => pts,
            Err(err) => {
                eprintln!(
                    "[MAP] Warning: failed to parse stunt jumps from {} (continuing with empty list): {err}",
                    sj_path.display()
                );
                Vec::new()
            }
        }
    } else {
        Vec::new()
    };
    let stunt_jumps_count = stunt_jumps.len();
    let downhill_routes = downhill_xml_dir
        .as_deref()
        .map(load_downhill_routes_from_dir)
        .unwrap_or_default();
    let downhill_routes_count = downhill_routes.len();

    let output_shapes = out_shapes.len();
    let output_edge_flags = out_edge_flags.len();
    let output_undirected_edges = chains.len();

    let mut regions = HashMap::with_capacity(1);
    regions.insert("main", RawRegionOut { nodes: graph_nodes });
    let graph_payload = RawRoadGraphOut { regions };
    let shapes_payload = RawRoadShapesOut { shapes: out_shapes };
    let meta_payload = RawRoadMetaV2Out {
        version: ROAD_META_VERSION,
        source_kind: "local",
        source: ROAD_META_SOURCE,
        node_count: out_count,
        node_class,
        node_flags,
        node_speed_mph,
        node_lanes,
        node_width_dm,
        edge_flags: out_edge_flags,
        stunt_jumps,
        downhill_routes,
    };

    fs::create_dir_all(&opts.out_dir)
        .with_context(|| format!("failed to create output directory {}", opts.out_dir.display()))?;

    let graph_bytes = serde_json::to_vec(&graph_payload)?;
    let shapes_bytes = serde_json::to_vec(&shapes_payload)?;
    let meta_bytes = serde_json::to_vec(&meta_payload)?;

    storage::write_atomic(&opts.out_dir.join(ROAD_GRAPH_FILE), &graph_bytes)?;
    storage::write_atomic(&opts.out_dir.join(ROAD_SHAPES_FILE), &shapes_bytes)?;
    storage::write_atomic(&opts.out_dir.join(ROAD_META_FILE), &meta_bytes)?;

    Ok(RoadBuildReport {
        out_dir: opts.out_dir.to_string_lossy().into_owned(),
        xml_files_total,
        xml_files_regional,
        xml_files_skipped,
        raw_nodes: raw_nodes_total,
        water_nodes_dropped,
        promoted_nodes,
        unpromoted_cycling_or_derelict_raw,
        unpromoted_drawbridge_raw,
        output_nodes: out_count,
        output_directed_edges,
        output_undirected_edges,
        output_oneway_edges,
        output_shapes,
        output_edge_flags,
        bike_lane_nodes,
        paved_path_nodes,
        unpaved_trail_nodes,
        derelict_span_nodes,
        drawbridge_nodes,
        stunt_jumps: stunt_jumps_count,
        downhill_routes: downhill_routes_count,
        dropped_self_loops,
        dropped_parallel_edges,
        zero_dir_edges,
        rhd_pairs_left,
        rhd_pairs_right,
        graph_bytes: graph_bytes.len() as u64,
        shapes_bytes: shapes_bytes.len() as u64,
        meta_bytes: meta_bytes.len() as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtbikevi_physics::{RoadGraph, FLAG_RAIL};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "gtbikevi_road_builder_test_{label}_{}_{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn u64_le_hex(val: u64) -> String {
        let mut s = String::with_capacity(16);
        for b in val.to_le_bytes() {
            s.push_str(&format!("{b:02x}"));
        }
        s
    }

    fn u32_le_hex(val: u32) -> String {
        let mut s = String::with_capacity(8);
        for b in val.to_le_bytes() {
            s.push_str(&format!("{b:02x}"));
        }
        s
    }

    fn xml_node(
        x: f32,
        y: f32,
        z: f32,
        area: u32,
        id: u32,
        raw_flags: u64,
        speed_mps: f32,
        street_hex: &str,
        bd3: u8,
        bda: u8,
    ) -> String {
        format!(
            r#"    <Item type="_0xA2A107F9">
      <_0x0C928991>{x}, {y}, {z}</_0x0C928991>
      <_0x4B621302 hex="1">{}</_0x4B621302>
      <_0x65F1B6A3 type="_0x06267D2F">
        <_0x9E70E58E>{area}</_0x9E70E58E>
        <_0x3DBCF2F4>{id}</_0x3DBCF2F4>
      </_0x65F1B6A3>
      <_0x3374D50E type="_0x06267D2F">
        <_0x9E70E58E>9999</_0x9E70E58E>
        <_0x3DBCF2F4>9999</_0x3DBCF2F4>
      </_0x3374D50E>
      <_0xD2CFA3BC>{street_hex}</_0xD2CFA3BC>
      <_0x3B407343>{speed_mps}</_0x3B407343>
      <_0xBD3CA0C8>{bd3}</_0xBD3CA0C8>
      <_0xBDA79497>{bda}</_0xBDA79497>
    </Item>"#,
            u64_le_hex(raw_flags)
        )
    }

    fn xml_link(
        sa: u32,
        si: u32,
        da: u32,
        di: u32,
        width: f32,
        raw_flags: u32,
        l_from: u8,
        l_to: u8,
    ) -> String {
        format!(
            r#"    <Item type="_0x7177E247">
      <_0xA0227AD4 type="_0x06267D2F">
        <_0x9E70E58E>{sa}</_0x9E70E58E>
        <_0x3DBCF2F4>{si}</_0x3DBCF2F4>
      </_0xA0227AD4>
      <_0x888306FE type="_0x06267D2F">
        <_0x9E70E58E>{da}</_0x9E70E58E>
        <_0x3DBCF2F4>{di}</_0x3DBCF2F4>
      </_0x888306FE>
      <_0x028EA656>{width}</_0x028EA656>
      <_0x4B621302 hex="1">{}</_0x4B621302>
      <_0x5E323133>{l_from}</_0x5E323133>
      <_0xD85153A7>{l_to}</_0xD85153A7>
    </Item>"#,
            u32_le_hex(raw_flags)
        )
    }

    #[test]
    fn builds_v2_graph_shapes_meta_stunt_jumps_and_preserves_attributes() {
        let dir = unique_temp_dir("synth");
        let xml_dir = dir.join("xml");
        let out_dir = dir.join("out");
        fs::create_dir_all(&xml_dir).unwrap();

        let b8 = 1u64 << 8;
        let b3_water = 1u64 << 3;
        let b6 = 1u64 << 6;
        let b23_lane = 1u64 << 23;
        let b24_race = 1u64 << 24;
        let b37_db = 1u64 << 37;
        let b47_db = 1u64 << 47;

        // Nodes:
        // 0: promoted street (bda=2) with bike lane
        // 1: unpromoted street curve node (bda=2) with bike lane -> collapses into shape (0, 2)
        // 2: promoted street (bda=2) with bike lane
        // 3: unpromoted paved bike path (bda=12, bd3=1) -> KEPT (attribute differs from 2 & 4)
        // 4: unpromoted rough bike path (bda=12, bd3=3) -> KEPT (attribute differs from 3 & 5)
        // 5: promoted rough bike lane on trail road (bda=6, bd3=1, bit 23) -> KEPT (promoted)
        // 6: unpromoted drawbridge (bda=2, bit 37) -> KEPT (attribute differs from 5 & 7)
        // 7: promoted derelict span (bda=13, bit 6, bit 24 race) -> KEPT
        // 8: unpromoted water node (bit 3) -> DROPPED
        // 9: promoted rail node (bda=11) -> KEPT
        // 10, 11: one-way pair (10 -> 11 via l_to=1, l_from=0 on 10->11 and l_to=0, l_from=1 on 11->10)
        // 12: unpromoted drawbridge deck (bda=2, bit 47) paired with 6 -> interior stays if different
        let nodes_xml = [
            xml_node(0.0, 0.0, 1.0, 1, 0, b8 | b23_lane, 11.176, "0x12345678", 1, 2),
            xml_node(50.0, 5.0, 2.0, 1, 1, b23_lane, 11.176, "0x12345678", 1, 2),
            xml_node(100.0, 0.0, 1.0, 1, 2, b8 | b23_lane, 11.176, "0x12345678", 1, 2),
            xml_node(150.0, 0.0, 1.0, 1, 3, 0, 6.7, "0x00000000", 1, 12),
            xml_node(200.0, 0.0, 1.0, 1, 4, 0, 4.47, "0x00000000", 3, 12),
            xml_node(250.0, 0.0, 1.0, 1, 5, b8 | b23_lane, 6.7, "0x00000000", 1, 6),
            xml_node(300.0, 0.0, 1.0, 1, 6, b37_db, 11.176, "0x00000000", 1, 2),
            xml_node(350.0, 0.0, 1.0, 1, 12, b47_db, 11.176, "0x00000000", 1, 2),
            xml_node(400.0, 0.0, 1.0, 1, 7, b8 | b6 | b24_race, 22.35, "0x00000000", 1, 13),
            xml_node(450.0, 0.0, 0.0, 1, 8, b3_water, 10.0, "0x00000000", 1, 2),
            xml_node(500.0, 0.0, 1.0, 1, 9, b8, 15.0, "0x00000000", 0, 11),
            xml_node(0.0, 100.0, 0.0, 1, 10, b8, 13.4, "0x00000000", 1, 2),
            xml_node(40.0, 100.0, 0.0, 1, 11, b8, 13.4, "0x00000000", 1, 2),
        ]
        .join("\n");

        let link_flags = (1u32 << 5) | (1u32 << 10);
        let links_xml = [
            // 0 <-> 1 <-> 2 (1 collapses)
            xml_link(1, 0, 1, 1, 8.0, link_flags, 1, 1),
            xml_link(1, 1, 1, 0, 8.0, link_flags, 1, 1),
            xml_link(1, 1, 1, 2, 8.0, 1u32 << 6, 1, 1),
            xml_link(1, 2, 1, 1, 8.0, 1u32 << 6, 1, 1),
            // 2 <-> 3 <-> 4 <-> 5 <-> 6 <-> 12 <-> 7 <-> 9
            xml_link(1, 2, 1, 3, 2.0, 0, 1, 1),
            xml_link(1, 3, 1, 2, 2.0, 0, 1, 1),
            xml_link(1, 3, 1, 4, 2.0, 0, 1, 1),
            xml_link(1, 4, 1, 3, 2.0, 0, 1, 1),
            xml_link(1, 4, 1, 5, 2.0, 0, 1, 1),
            xml_link(1, 5, 1, 4, 2.0, 0, 1, 1),
            xml_link(1, 5, 1, 6, 7.0, 0, 1, 1),
            xml_link(1, 6, 1, 5, 7.0, 0, 1, 1),
            xml_link(1, 6, 1, 12, 7.0, 0, 1, 1),
            xml_link(1, 12, 1, 6, 7.0, 0, 1, 1),
            xml_link(1, 12, 1, 7, 7.0, 0, 1, 1),
            xml_link(1, 7, 1, 12, 7.0, 0, 1, 1),
            xml_link(1, 7, 1, 9, 1.5, 0, 1, 1),
            xml_link(1, 9, 1, 7, 1.5, 0, 1, 1),
            // Link to water node 8 (must be ignored)
            xml_link(1, 7, 1, 8, 5.0, 0, 1, 1),
            xml_link(1, 8, 1, 7, 5.0, 0, 1, 1),
            // One-way 10 -> 11 strictly via l_to > 0 (must NOT emit 11 -> 10!)
            xml_link(1, 10, 1, 11, 7.5, 0, 0, 2),
            xml_link(1, 11, 1, 10, 7.5, 0, 2, 0),
        ]
        .join("\n");

        let regional = format!(
            r#"<?xml version="1.0"?>
<_0x0FC36CB7 type="_0x0FC36CB7" block="1">
  <_0x2FEEA5D2>
{nodes_xml}
  </_0x2FEEA5D2>
  <_0xD6353998>
{links_xml}
  </_0xD6353998>
</_0x0FC36CB7>"#
        );
        fs::write(xml_dir.join("0001_regional.zmt.xml"), regional).unwrap();

        // Non-regional file must be skipped immediately.
        fs::write(
            xml_dir.join("9999_nonregional.zmt.xml"),
            r#"<?xml version="1.0"?><_0x8F858F02 block="1"><bad/></_0x8F858F02>"#,
        )
        .unwrap();

        // Synthetic stunt jumps XML with 1 duplicate within 1.0m.
        let stunt_xml = r#"<?xml version="1.0"?>
<Root>
  <_0x950FC840>
    <Item key="0x84ED18E1">
      <value>
        <_0x950FC840>
          <Item key="0x07B59C95">
            <value>
              <_0xD566F590 n="3">
                <Item type="_0xA1D21AAB">
                  <_0xCE559722 n="1">
                    <Item type="_0xE1D1E45B">
                      <_0xF6852AB6>10.0, 20.0, 3.0, 10.0</_0xF6852AB6>
                    </Item>
                  </_0xCE559722>
                </Item>
                <Item type="_0xA1D21AAB">
                  <_0xCE559722 n="1">
                    <Item type="_0xE1D1E45B">
                      <_0xF6852AB6>10.4, 20.4, 3.0, 10.4</_0xF6852AB6>
                    </Item>
                  </_0xCE559722>
                </Item>
                <Item type="_0xA1D21AAB">
                  <_0xCE559722 n="1">
                    <Item type="_0xE1D1E45B">
                      <_0xF6852AB6>-100.0, 200.0, 12.5, -100.0</_0xF6852AB6>
                    </Item>
                  </_0xCE559722>
                </Item>
              </_0xD566F590>
            </value>
          </Item>
          <Item key="0xDEADBEEF">
            <value>
              <_0xD566F590 n="1">
                <Item type="_0xA1D21AAB">
                  <_0xCE559722 n="1">
                    <Item type="_0xE1D1E45B">
                      <_0xF6852AB6>999.0, 999.0, 999.0, 999.0</_0xF6852AB6>
                    </Item>
                  </_0xCE559722>
                </Item>
              </_0xD566F590>
            </value>
          </Item>
        </_0x950FC840>
      </value>
    </Item>
  </_0x950FC840>
</Root>"#;
        let stunt_path = dir.join("discovery.zmt.xml");
        fs::write(&stunt_path, stunt_xml).unwrap();

        let downhill_dir = dir.join("downhill");
        fs::create_dir_all(&downhill_dir).unwrap();
        let dh_xml = r#"<?xml version="1.0"?>
<_0xC90D1C34 type="_0xC90D1C34" block="1">
  <_0xF0609B59 n="3">
    <Item type="_0xFC3DBC38">
      <_0x32302F9A>0.0, 0.0, 100.0, 0.0</_0x32302F9A>
    </Item>
    <Item type="_0xFC3DBC38">
      <_0x32302F9A>100.0, 0.0, 90.0, 100.0</_0x32302F9A>
    </Item>
    <Item type="_0xFC3DBC38">
      <_0x32302F9A>200.0, 0.0, 80.0, 200.0</_0x32302F9A>
    </Item>
  </_0xF0609B59>
</_0xC90D1C34>"#;
        fs::write(downhill_dir.join("6f1e4ad18f8ccdba.zmt.xml"), dh_xml).unwrap();

        let report = build_road_network(&RoadBuildOptions {
            out_dir: out_dir.clone(),
            xml_dir: Some(xml_dir),
            stunt_jumps_xml: Some(stunt_path),
            downhill_xml_dir: Some(downhill_dir),
            ..Default::default()
        })
        .unwrap();

        assert_eq!(report.xml_files_total, 2);
        assert_eq!(report.xml_files_regional, 1);
        assert_eq!(report.xml_files_skipped, 1);
        assert_eq!(report.water_nodes_dropped, 1);
        assert_eq!(report.output_nodes, 11); // 13 total - 1 water - 1 collapsed curve node (id=1)
        assert_eq!(report.output_shapes, 1); // edge (0, 2) via [50, 5, 2]
        assert_eq!(report.output_oneway_edges, 1);
        assert_eq!(report.stunt_jumps, 2);
        assert_eq!(report.downhill_routes, 1);
        assert_eq!(report.bike_lane_nodes, 2);
        assert_eq!(report.paved_path_nodes, 1);
        assert_eq!(report.unpaved_trail_nodes, 2); // bda=12 rough + bda=6 bit23
        assert_eq!(report.derelict_span_nodes, 1);
        assert_eq!(report.drawbridge_nodes, 2); // bit 37 + bit 47

        let g = RoadGraph::load_from_dir(&out_dir).unwrap();
        assert!(g.has_meta());
        assert!(g.has_bike_meta());
        assert_eq!(g.source_kind(), Some("local"));
        assert_eq!(g.node_count(), 11);
        assert_eq!(g.shape_count(), 1);
        assert_eq!(g.stunt_jumps(), &[[10.0, 20.0, 3.0], [-100.0, 200.0, 12.5]]);
        assert_eq!(g.downhill_routes().len(), 1);
        let dh = &g.downhill_routes()[0];
        assert_eq!(dh.id, "downhill_bike_route_1");
        assert_eq!(dh.label, "Mt. Kalaga DH 1");
        assert_eq!(dh.points.len(), 3);
        assert!((dh.drop_m - (-20.0)).abs() < 1e-3);
        assert!((dh.length_m - 200.9975).abs() < 0.1);
        assert!((dh.avg_grade_pct - (-9.95)).abs() < 0.1);

        // Check collapsed edge (0, 1) carries combined edge_flags (bit5 | bit6 | bit10 = 7).
        assert_eq!(
            g.edge_flags(0, 1),
            EDGE_FLAG_SINGLE_TRACK | EDGE_FLAG_BIT6 | EDGE_FLAG_BIT10
        );
        assert_eq!(g.edge_bike_kind(0, 1), Some(BikeKind::BikeLane));
        assert_eq!(g.node_speed_mph(0), Some(25));
        assert_eq!(g.node_lanes(0), Some(2));
        assert_eq!(g.node_width_dm(0), Some(80));
        assert!(g.node_flags_typed(0).is_named_street());
        assert!(g.node_flags_typed(7).is_derelict_span());
        assert!(g.node_flags_typed(7).is_race_track());
        assert!(g.node_flags_typed(8).contains(FLAG_RAIL));
        assert!(g.is_drawbridge(5, 6));
        assert!(g.is_derelict_span(6, 7));

        // Verify one-way polarity comes strictly from l_to > 0: 10 (out 9) -> 11 (out 10).
        assert_eq!(g.oneway_edges(), vec![(9, 10)]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn americas_launcher_and_parallel_chain_split_work() {
        let dir = unique_temp_dir("parallel");
        let xml_dir = dir.join("xml");
        let out_dir = dir.join("out");
        fs::create_dir_all(&xml_dir).unwrap();

        let b8 = 1u64 << 8;
        // Two parallel chains between promoted nodes 0 and 1, plus a pure unpromoted ring (10-11-12).
        let nodes_xml = [
            xml_node(0.0, 0.0, 0.0, 1, 0, b8, 10.0, "0x0", 1, 2),
            xml_node(100.0, 0.0, 0.0, 1, 1, b8, 10.0, "0x0", 1, 2),
            xml_node(50.0, 20.0, 0.0, 1, 2, 0, 10.0, "0x0", 1, 2),
            xml_node(50.0, -20.0, 0.0, 1, 3, 0, 10.0, "0x0", 1, 2),
            xml_node(200.0, 0.0, 0.0, 1, 10, 0, 10.0, "0x0", 1, 2),
            xml_node(220.0, 0.0, 0.0, 1, 11, 0, 10.0, "0x0", 1, 2),
            xml_node(210.0, 20.0, 0.0, 1, 12, 0, 10.0, "0x0", 1, 2),
        ]
        .join("\n");
        let links_xml = [
            xml_link(1, 0, 1, 2, 6.0, 0, 1, 1),
            xml_link(1, 2, 1, 0, 6.0, 0, 1, 1),
            xml_link(1, 2, 1, 1, 6.0, 0, 1, 1),
            xml_link(1, 1, 1, 2, 6.0, 0, 1, 1),
            xml_link(1, 0, 1, 3, 6.0, 0, 1, 1),
            xml_link(1, 3, 1, 0, 6.0, 0, 1, 1),
            xml_link(1, 3, 1, 1, 6.0, 0, 1, 1),
            xml_link(1, 1, 1, 3, 6.0, 0, 1, 1),
            // Ring 10-11-12
            xml_link(1, 10, 1, 11, 6.0, 0, 1, 1),
            xml_link(1, 11, 1, 10, 6.0, 0, 1, 1),
            xml_link(1, 11, 1, 12, 6.0, 0, 1, 1),
            xml_link(1, 12, 1, 11, 6.0, 0, 1, 1),
            xml_link(1, 12, 1, 10, 6.0, 0, 1, 1),
            xml_link(1, 10, 1, 12, 6.0, 0, 1, 1),
        ]
        .join("\n");
        fs::write(
            xml_dir.join("p.zmt.xml"),
            format!(
                r#"<_0x0FC36CB7><_0x2FEEA5D2>{nodes_xml}</_0x2FEEA5D2><_0xD6353998>{links_xml}</_0xD6353998></_0x0FC36CB7>"#
            ),
        )
        .unwrap();

        let report = build_road_network(&RoadBuildOptions {
            out_dir: out_dir.clone(),
            xml_dir: Some(xml_dir),
            ..Default::default()
        })
        .unwrap();
        // Parallel chain promotes id=3 (total 3 nodes for the diamond) + ring promotes all 3 nodes = 6 nodes, 6 undirected edges.
        assert_eq!(report.output_nodes, 6);
        assert_eq!(report.output_undirected_edges, 6);
        assert_eq!(report.dropped_parallel_edges, 0);
        assert_eq!(report.dropped_self_loops, 0);
        assert_eq!(report.output_shapes, 1);

        let _ = fs::remove_dir_all(&dir);
    }
}
