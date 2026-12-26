//! Zero-dependency automatic Leonida map cache sync via system `curl`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context};
use clap::Subcommand;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::storage;

pub const GTAVIMAP_BASE_URL: &str = "https://jeanropke.github.io/GTAVIMap";
pub const OPEN_GTA6_ROUTES_URL: &str = "https://gta6.fbritoferreira.com/data/routes.json";
pub const ROAD_GRAPH_FILE: &str = "road-graph.json";
pub const ROAD_SHAPES_FILE: &str = "road-shapes.json";
pub const ROAD_META_FILE: &str = "road-meta.json";
pub const REGIONS_FILE: &str = "regions.json";
pub const TILE_VERSIONS_FILE: &str = "tile-versions.json";
pub const LANDMARKS_FILE: &str = "landmarks.json";
pub const HIGHWAY_SHIELDS_FILE: &str = "highway-shields.json";

pub const GTAVIMAP_LANDMARK_SOURCES: [&str; 7] = [
    "data/gtavi/native-scanning-collections.json",
    "data/gtavi/native-1010-murals.json",
    "data/gtavi/native-book-swaps.json",
    "data/gtavi/native-exploration-challenges.json",
    "data/gtavi/native-catalog-locations.json",
    "data/gtavi/native-golf-courses.json",
    "data/gtavi/native-minigolf-venues.json",
];

pub const CURATED_LANDMARK_GROUPS: [&str; 9] = [
    "native_waink_landmarks",
    "native_waink_curiosities",
    "native_waink_sculptures",
    "native_1010_murals",
    "native_book_swaps",
    "challenge_skyscrapers",
    "native_meditations",
    "native_golf_courses",
    "native_minigolf_venues",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompactLandmark {
    pub id: String,
    pub name: String,
    pub category: String,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screenshot: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HighwayShield {
    #[serde(rename = "ref")]
    pub route_ref: String,
    pub kind: String,
    pub x: f64,
    pub y: f64,
}

#[derive(Subcommand, Debug)]
pub enum MapAction {
    /// Build Leonida road graph locally from GTA VI files (when available) or download from GTAVIMap
    Sync {
        /// Target cache directory (defaults to ~/.config/gtbikevi/leonida-map)
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Rebuild/re-download all files even if already present
        #[arg(long)]
        force: bool,
        /// Skip local GTA VI extraction and always download road graph from GTAVIMap
        #[arg(long)]
        remote_only: bool,
    },
    /// Build road-graph.json, road-shapes.json, and road-meta.json v2 locally from GTA VI road_nodes.rpf
    Build {
        /// Target cache directory (defaults to ~/.config/gtbikevi/leonida-map)
        #[arg(long)]
        dir: Option<PathBuf>,
        /// GTA VI install directory (or its game/ subfolder) containing levels.rpf
        #[arg(long)]
        game_dir: Option<PathBuf>,
        /// Path to vicerpf executable
        #[arg(long)]
        vicerpf: Option<PathBuf>,
        /// Directory containing pre-extracted road_nodes.rpf *.zmt.xml files (skips vicerpf)
        #[arg(long)]
        xml_dir: Option<PathBuf>,
        /// Optional pre-extracted a45e03f9f92bed82.zmt.xml file for stunt jumps
        #[arg(long)]
        stunt_jumps_xml: Option<PathBuf>,
        /// Optional pre-extracted directory containing waypointrec.rpf downhill route *.zmt.xml files
        #[arg(long)]
        downhill_xml_dir: Option<PathBuf>,
    },
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SyncReport {
    pub downloaded: Vec<String>,
    pub skipped: Vec<String>,
}

fn curl_bin() -> &'static str {
    if cfg!(windows) {
        "curl.exe"
    } else {
        "curl"
    }
}

/// Extract `<prefix><hash><suffix>` where `<hash>` is non-empty `[A-Za-z0-9_-]+`.
fn extract_prefixed_token(text: &str, prefix: &str, suffix: &str) -> Option<String> {
    let mut search_from = 0usize;
    while let Some(rel_idx) = text[search_from..].find(prefix) {
        let start = search_from + rel_idx;
        let hash_start = start + prefix.len();
        let rest = &text[hash_start..];
        let hash_len = rest
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
            .count();
        if hash_len > 0 && rest[hash_len..].starts_with(suffix) {
            let end = hash_start + hash_len + suffix.len();
            return Some(text[start..end].to_string());
        }
        search_from = hash_start;
    }
    None
}

/// Extract `assets/index-<hash>.js` from GTAVIMap's `index.html`.
pub fn extract_index_bundle_path(html: &str) -> Option<String> {
    extract_prefixed_token(html, "assets/index-", ".js")
}

/// Extract `road-graph-<hash>.json` filename from the GTAVIMap JS bundle.
pub fn extract_road_graph_filename(js: &str) -> Option<String> {
    extract_prefixed_token(js, "road-graph-", ".json")
}

/// Extract `road-shapes-<hash>.json` filename from the GTAVIMap JS bundle.
pub fn extract_road_shapes_filename(js: &str) -> Option<String> {
    extract_prefixed_token(js, "road-shapes-", ".json")
}

fn curl_fetch_text(url: &str) -> anyhow::Result<String> {
    let output = Command::new(curl_bin())
        .args([
            "-fsSL",
            "--compressed",
            "--retry",
            "2",
            "--connect-timeout",
            "15",
            url,
        ])
        .output()
        .with_context(|| format!("failed to spawn {} for {url}", curl_bin()))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(
            "{} failed for {url} (exit {:?}): {}",
            curl_bin(),
            output.status.code(),
            stderr.trim()
        );
    }
    String::from_utf8(output.stdout)
        .with_context(|| format!("response from {url} was not valid UTF-8"))
}

fn non_empty_str<'a>(val: &'a Value, key: &str) -> Option<&'a str> {
    val.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn resolve_landmark_name(locales: &Value, marker_key: &str, group_key: &str) -> String {
    if let Some(name) = non_empty_str(locales, &format!("base.{marker_key}.name")) {
        return name.to_string();
    }
    if let Some(hint) = non_empty_str(locales, &format!("base.{marker_key}.hint")) {
        return hint.to_string();
    }
    if let Some(group_name) = non_empty_str(locales, &format!("base.{group_key}.name")) {
        return group_name.to_string();
    }
    group_key.to_string()
}

/// Filter GTAVIMap POI source JSON arrays strictly to the 9 curated scenic groups and
/// resolve English display names (`base.<key>.name`, fallback `base.<key>.hint` / group name).
pub fn build_landmarks_from_sources(group_docs: &[Value], locales: &Value) -> Vec<CompactLandmark> {
    let mut out = Vec::new();
    for doc in group_docs {
        let Some(groups) = doc.as_array() else {
            continue;
        };
        for group in groups {
            let Some(group_key) = non_empty_str(group, "key") else {
                continue;
            };
            if !CURATED_LANDMARK_GROUPS.contains(&group_key) {
                continue;
            }
            let Some(markers) = group.get("markers").and_then(Value::as_array) else {
                continue;
            };
            for marker in markers {
                let Some(id) = non_empty_str(marker, "key") else {
                    continue;
                };
                let (Some(x), Some(y)) = (
                    marker.get("x").and_then(Value::as_f64),
                    marker.get("y").and_then(Value::as_f64),
                ) else {
                    continue;
                };
                if !x.is_finite() || !y.is_finite() {
                    continue;
                }
                let z = marker
                    .get("z")
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite())
                    .unwrap_or(0.0);
                let screenshot = non_empty_str(marker, "screenshot").map(|raw| {
                    if raw.starts_with("https://") || raw.starts_with("http://") {
                        raw.to_string()
                    } else {
                        format!("https://map-tiles.b-cdn.net/{}", raw.trim_start_matches('/'))
                    }
                });
                out.push(CompactLandmark {
                    id: id.to_string(),
                    name: resolve_landmark_name(locales, id, group_key),
                    category: group_key.to_string(),
                    x: round1(x),
                    y: round1(y),
                    z: round1(z),
                    screenshot,
                });
            }
        }
    }
    out
}

/// Convert Open GTA 6 Map (`CC BY 4.0`) highway shield coordinates from map units `(x, y)`
/// into GTA VI metric world coordinates (`gx = x * 32 - 16384`, `gy = 16384 - y * 32`).
pub fn convert_open_gta6_shields(raw: &Value) -> Vec<HighwayShield> {
    let Some(items) = raw.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(route_ref) = non_empty_str(item, "ref") else {
            continue;
        };
        let Some(kind) = non_empty_str(item, "kind") else {
            continue;
        };
        let (Some(x), Some(y)) = (
            item.get("x").and_then(Value::as_f64),
            item.get("y").and_then(Value::as_f64),
        ) else {
            continue;
        };
        if !x.is_finite() || !y.is_finite() {
            continue;
        }
        out.push(HighwayShield {
            route_ref: route_ref.to_string(),
            kind: kind.to_string(),
            x: round1(x * 32.0 - 16384.0),
            y: round1(16384.0 - y * 32.0),
        });
    }
    out
}

fn curl_download_json(url: &str, dest: &Path) -> anyhow::Result<usize> {
    if let Some(parent) = dest.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let file_name = dest
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "asset.json".to_string());
    let tmp_path = dest.with_file_name(format!("{file_name}.tmp.{}", std::process::id()));

    let status = Command::new(curl_bin())
        .args([
            "-fsSL",
            "--compressed",
            "--retry",
            "2",
            "--connect-timeout",
            "15",
            "-o",
        ])
        .arg(&tmp_path)
        .arg(url)
        .status()
        .with_context(|| format!("failed to spawn {} for {url}", curl_bin()))?;
    if !status.success() {
        let _ = fs::remove_file(&tmp_path);
        bail!("{} failed for {url} (exit {:?})", curl_bin(), status.code());
    }

    let bytes = match fs::read(&tmp_path) {
        Ok(b) => b,
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            return Err(err).with_context(|| format!("failed to read {}", tmp_path.display()));
        }
    };
    if let Err(err) = serde_json::from_slice::<Value>(&bytes) {
        let _ = fs::remove_file(&tmp_path);
        bail!("downloaded JSON from {url} failed validation: {err}");
    }
    storage::rename_atomic(&tmp_path, dest)?;
    Ok(bytes.len())
}

fn sync_landmarks_best_effort(dir: &Path, report: &mut SyncReport) {
    let dest = dir.join(LANDMARKS_FILE);
    let locales_url = format!("{GTAVIMAP_BASE_URL}/locales/en.json");
    eprintln!("[MAP] Downloading landmark locales from {locales_url}");
    let locales: Value = match curl_fetch_text(&locales_url)
        .and_then(|t| serde_json::from_str(&t).context("invalid locales/en.json"))
    {
        Ok(v) => v,
        Err(err) => {
            eprintln!("[MAP] Warning: skipping {LANDMARKS_FILE} (locales fetch failed: {err})");
            return;
        }
    };

    let mut docs = Vec::with_capacity(GTAVIMAP_LANDMARK_SOURCES.len());
    for rel in GTAVIMAP_LANDMARK_SOURCES {
        let url = format!("{GTAVIMAP_BASE_URL}/{rel}");
        match curl_fetch_text(&url)
            .and_then(|t| serde_json::from_str::<Value>(&t).with_context(|| format!("invalid {rel}")))
        {
            Ok(doc) => docs.push(doc),
            Err(err) => {
                eprintln!("[MAP] Warning: failed to fetch landmark source {rel}: {err}");
            }
        }
    }

    let landmarks = build_landmarks_from_sources(&docs, &locales);
    if landmarks.is_empty() {
        eprintln!("[MAP] Warning: no curated landmarks collected; leaving {LANDMARKS_FILE} untouched");
        return;
    }
    match serde_json::to_vec(&landmarks)
        .map_err(anyhow::Error::from)
        .and_then(|bytes| {
            storage::write_atomic(&dest, &bytes)
                .map(|()| bytes.len())
                .map_err(anyhow::Error::from)
        })
    {
        Ok(size) => {
            eprintln!(
                "[MAP] Saved {LANDMARKS_FILE} ({} POIs, {size} B)",
                landmarks.len()
            );
            report.downloaded.push(LANDMARKS_FILE.to_string());
        }
        Err(err) => {
            eprintln!("[MAP] Warning: failed to write {LANDMARKS_FILE}: {err}");
        }
    }
}

fn sync_shields_best_effort(dir: &Path, report: &mut SyncReport) {
    let dest = dir.join(HIGHWAY_SHIELDS_FILE);
    eprintln!("[MAP] Downloading highway shields from {OPEN_GTA6_ROUTES_URL}");
    let raw: Value = match curl_fetch_text(OPEN_GTA6_ROUTES_URL)
        .and_then(|t| serde_json::from_str(&t).context("invalid routes.json"))
    {
        Ok(v) => v,
        Err(err) => {
            eprintln!("[MAP] Warning: skipping {HIGHWAY_SHIELDS_FILE} (fetch failed: {err})");
            return;
        }
    };

    let shields = convert_open_gta6_shields(&raw);
    if shields.is_empty() {
        eprintln!("[MAP] Warning: no highway shields parsed; leaving {HIGHWAY_SHIELDS_FILE} untouched");
        return;
    }
    match serde_json::to_vec(&shields)
        .map_err(anyhow::Error::from)
        .and_then(|bytes| {
            storage::write_atomic(&dest, &bytes)
                .map(|()| bytes.len())
                .map_err(anyhow::Error::from)
        })
    {
        Ok(size) => {
            eprintln!(
                "[MAP] Saved {HIGHWAY_SHIELDS_FILE} ({} shields, {size} B)",
                shields.len()
            );
            report.downloaded.push(HIGHWAY_SHIELDS_FILE.to_string());
        }
        Err(err) => {
            eprintln!("[MAP] Warning: failed to write {HIGHWAY_SHIELDS_FILE}: {err}");
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RoadMetaStatus {
    MissingOrLegacy,
    V2Other,
    V2LocalRpf,
}

fn inspect_road_meta(path: &Path) -> RoadMetaStatus {
    #[derive(Deserialize)]
    struct MetaHeader {
        version: u32,
        #[serde(default)]
        source_kind: Option<String>,
    }
    let Ok(file) = fs::File::open(path) else {
        return RoadMetaStatus::MissingOrLegacy;
    };
    match serde_json::from_reader::<_, MetaHeader>(std::io::BufReader::new(file)) {
        Ok(m) if m.version == gtbikevi_physics::ROAD_META_VERSION => {
            if matches!(m.source_kind.as_deref(), Some("local" | "local_rpf")) {
                RoadMetaStatus::V2LocalRpf
            } else {
                RoadMetaStatus::V2Other
            }
        }
        _ => RoadMetaStatus::MissingOrLegacy,
    }
}

fn check_remote_fallback_allowed(
    remote_only: bool,
    existing_local_rpf: bool,
    need_remote_road_files: bool,
    local_failure: Option<&str>,
) -> anyhow::Result<()> {
    if remote_only || !existing_local_rpf || !need_remote_road_files {
        return Ok(());
    }
    match local_failure {
        Some(err) => bail!(
            "local road network rebuild failed ({err}); refusing to overwrite existing local_rpf road graph with GTAVIMap (pass --remote-only to replace it)"
        ),
        None => bail!(
            "local GTA VI files or vicerpf are unavailable; refusing to overwrite existing local_rpf road graph with GTAVIMap (pass --remote-only to replace it)"
        ),
    }
}

fn download_asset_with<F>(
    dir: &Path,
    local_name: &str,
    url: &str,
    remote_only: bool,
    download: F,
) -> anyhow::Result<usize>
where
    F: FnOnce(&str, &Path) -> anyhow::Result<usize>,
{
    let dest = dir.join(local_name);
    let size = download(url, &dest)?;
    if remote_only && local_name == ROAD_GRAPH_FILE {
        let meta_path = dir.join(ROAD_META_FILE);
        match fs::remove_file(&meta_path) {
            Ok(()) => {
                eprintln!(
                    "[MAP] Removed stale {ROAD_META_FILE} after replacing {ROAD_GRAPH_FILE} from GTAVIMap"
                );
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(err).with_context(|| {
                    format!(
                        "failed to remove stale {} after remote sync",
                        meta_path.display()
                    )
                });
            }
        }
    }
    Ok(size)
}

/// Sync Leonida map assets into `dir`, optionally forcing remote GTAVIMap downloads only.
pub fn sync_map_cache_with_options(
    dir: &Path,
    force: bool,
    remote_only: bool,
) -> anyhow::Result<SyncReport> {
    fs::create_dir_all(dir)
        .with_context(|| format!("failed to create map directory {}", dir.display()))?;

    let mut report = SyncReport::default();
    let meta_status = inspect_road_meta(&dir.join(ROAD_META_FILE));
    let existing_local_rpf = meta_status == RoadMetaStatus::V2LocalRpf;
    let mut need_graph = force || !dir.join(ROAD_GRAPH_FILE).is_file();
    let mut need_shapes = force || !dir.join(ROAD_SHAPES_FILE).is_file();
    let need_meta_v2 = force || meta_status == RoadMetaStatus::MissingOrLegacy;
    let need_regions = force || !dir.join(REGIONS_FILE).is_file();
    let need_tile_versions = force || !dir.join(TILE_VERSIONS_FILE).is_file();

    let mut downloads: Vec<(&'static str, String)> = Vec::new();
    let mut local_failure: Option<String> = None;

    if !remote_only && (need_graph || need_shapes || need_meta_v2) {
        let sources = crate::road_builder::detect_local_build_sources(None, None);
        if sources.available {
            eprintln!("[MAP] Local GTA VI files and vicerpf detected; building road network...");
            let opts = crate::road_builder::RoadBuildOptions {
                out_dir: dir.to_path_buf(),
                ..Default::default()
            };
            match crate::road_builder::build_road_network(&opts) {
                Ok(build) => {
                    eprintln!(
                        "[MAP] Built local road network ({} nodes, {} undirected edges, {} shapes, {} stunt jumps)",
                        build.output_nodes,
                        build.output_undirected_edges,
                        build.output_shapes,
                        build.stunt_jumps
                    );
                    report.downloaded.push(ROAD_GRAPH_FILE.to_string());
                    report.downloaded.push(ROAD_SHAPES_FILE.to_string());
                    report.downloaded.push(ROAD_META_FILE.to_string());
                    need_graph = false;
                    need_shapes = false;
                }
                Err(err) => {
                    let msg = err.to_string();
                    if !existing_local_rpf {
                        eprintln!(
                            "[MAP] Warning: local road network build failed ({msg}); falling back to GTAVIMap where needed."
                        );
                    }
                    local_failure = Some(msg);
                }
            }
        }
    }

    check_remote_fallback_allowed(
        remote_only,
        existing_local_rpf,
        need_graph || need_shapes,
        local_failure.as_deref(),
    )?;

    if need_graph || need_shapes {
        let index_url = format!("{GTAVIMAP_BASE_URL}/");
        eprintln!("[MAP] Resolving GTAVIMap asset bundle from {index_url}");
        let html = curl_fetch_text(&index_url)?;
        let bundle_rel = extract_index_bundle_path(&html)
            .context("could not locate assets/index-*.js in GTAVIMap HTML")?;
        let bundle_url = format!("{GTAVIMAP_BASE_URL}/{bundle_rel}");
        let js = curl_fetch_text(&bundle_url)?;

        if need_graph {
            let file = extract_road_graph_filename(&js)
                .context("could not locate road-graph-*.json in GTAVIMap JS bundle")?;
            downloads.push((ROAD_GRAPH_FILE, format!("{GTAVIMAP_BASE_URL}/assets/{file}")));
        } else if !report.downloaded.iter().any(|s| s == ROAD_GRAPH_FILE) {
            report.skipped.push(ROAD_GRAPH_FILE.to_string());
        }
        if need_shapes {
            let file = extract_road_shapes_filename(&js)
                .context("could not locate road-shapes-*.json in GTAVIMap JS bundle")?;
            downloads.push((ROAD_SHAPES_FILE, format!("{GTAVIMAP_BASE_URL}/assets/{file}")));
        } else if !report.downloaded.iter().any(|s| s == ROAD_SHAPES_FILE) {
            report.skipped.push(ROAD_SHAPES_FILE.to_string());
        }
    } else {
        if !report.downloaded.iter().any(|s| s == ROAD_GRAPH_FILE) {
            report.skipped.push(ROAD_GRAPH_FILE.to_string());
        }
        if !report.downloaded.iter().any(|s| s == ROAD_SHAPES_FILE) {
            report.skipped.push(ROAD_SHAPES_FILE.to_string());
        }
    }

    if need_regions {
        downloads.push((
            REGIONS_FILE,
            format!("{GTAVIMAP_BASE_URL}/data/gtavi/regions.json"),
        ));
    } else {
        report.skipped.push(REGIONS_FILE.to_string());
    }

    if need_tile_versions {
        downloads.push((
            TILE_VERSIONS_FILE,
            format!("{GTAVIMAP_BASE_URL}/data/tile-versions.json"),
        ));
    } else {
        report.skipped.push(TILE_VERSIONS_FILE.to_string());
    }

    for (local_name, url) in downloads {
        eprintln!("[MAP] Downloading {local_name} from {url}");
        let size = download_asset_with(dir, local_name, &url, remote_only, curl_download_json)?;
        eprintln!("[MAP] Saved {local_name} ({size} B)");
        report.downloaded.push(local_name.to_string());
    }

    // Best-effort secondary enrichment: core road graph sync succeeds even if POIs/shields fail.
    if force || !dir.join(LANDMARKS_FILE).is_file() {
        sync_landmarks_best_effort(dir, &mut report);
    } else {
        report.skipped.push(LANDMARKS_FILE.to_string());
    }
    if force || !dir.join(HIGHWAY_SHIELDS_FILE).is_file() {
        sync_shields_best_effort(dir, &mut report);
    } else {
        report.skipped.push(HIGHWAY_SHIELDS_FILE.to_string());
    }

    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_index_bundle_path_from_html() {
        let html = r#"
            <!doctype html>
            <html>
              <head>
                <script type="module" crossorigin src="./assets/index-AbC_12-xyz.js"></script>
                <link rel="stylesheet" crossorigin href="./assets/index-Style123.css">
              </head>
            </html>
        "#;
        assert_eq!(
            extract_index_bundle_path(html).as_deref(),
            Some("assets/index-AbC_12-xyz.js")
        );

        let html_leading_slash = r#"<script src="/assets/index-987654.js"></script>"#;
        assert_eq!(
            extract_index_bundle_path(html_leading_slash).as_deref(),
            Some("assets/index-987654.js")
        );

        // Skips malformed matches and still finds a valid one later.
        let html_skip_invalid = r#"
            <!-- assets/index-.js assets/index-bad!.js -->
            <script src="./assets/index-Valid_01.js"></script>
        "#;
        assert_eq!(
            extract_index_bundle_path(html_skip_invalid).as_deref(),
            Some("assets/index-Valid_01.js")
        );

        assert_eq!(extract_index_bundle_path("<html>no bundle</html>"), None);
    }

    #[test]
    fn extracts_road_graph_and_shapes_filenames_from_js() {
        let js = r#"
            const a = "/assets/road-graph-invalid$.json";
            const graphUrl = new URL("../assets/road-graph-D4f_9a-Z.json", import.meta.url).href;
            const shapesUrl = "./assets/road-shapes-0123abcd_EF.json";
        "#;
        assert_eq!(
            extract_road_graph_filename(js).as_deref(),
            Some("road-graph-D4f_9a-Z.json")
        );
        assert_eq!(
            extract_road_shapes_filename(js).as_deref(),
            Some("road-shapes-0123abcd_EF.json")
        );
        assert_eq!(extract_road_graph_filename("const x = 1;"), None);
        assert_eq!(extract_road_shapes_filename("const x = 1;"), None);
    }

    #[test]
    fn filters_curated_landmarks_and_resolves_name_hint_group_fallbacks() {
        let locales = serde_json::json!({
            "base.waink_sahara_arena.name": "Sahara Arena",
            "base.waink_sahara_arena.hint": "Ignored hint when name exists",
            "base.native_1010_murals.name": "1010 Murals",
            "base.mural_1010_01.hint": "From the Parlor Apartments roof, photograph the colorful roof.",
            "base.native_book_swaps.name": "Book Swaps",
            "base.native_golf_courses.name": "Golf courses",
            "base.challenge_helipads.name": "Helipads"
        });
        let docs = vec![
            serde_json::json!([
                {
                    "key": "native_waink_landmarks",
                    "markers": [
                        {
                            "key": "waink_sahara_arena",
                            "x": -366.68,
                            "y": 476.72,
                            "z": 2.25,
                            "screenshot": "media/gtavi/native_scan_aaf324b9.webp"
                        },
                        {
                            "key": "bad_nan_marker",
                            "x": "not-a-number",
                            "y": 10.0
                        }
                    ]
                },
                {
                    "key": "challenge_helipads",
                    "markers": [
                        { "key": "helipad_01", "x": -1360.0, "y": -2170.0, "z": 95.0 }
                    ]
                }
            ]),
            serde_json::json!([
                {
                    "key": "native_1010_murals",
                    "markers": [
                        { "key": "mural_1010_01", "x": -1330.59, "y": 741.26, "z": 43.68 }
                    ]
                },
                {
                    "key": "native_book_swaps",
                    "markers": [
                        { "key": "book_swap_missing_hint", "x": 10.0, "y": 20.0 }
                    ]
                },
                {
                    "key": "native_golf_courses",
                    "markers": [
                        { "key": "unknown_course", "x": 763.9, "y": 2308.8, "z": 8.5 }
                    ]
                }
            ]),
        ];

        let out = build_landmarks_from_sources(&docs, &locales);
        assert_eq!(out.len(), 4);
        assert_eq!(out[0].id, "waink_sahara_arena");
        assert_eq!(out[0].name, "Sahara Arena");
        assert_eq!(out[0].category, "native_waink_landmarks");
        assert_eq!(out[0].x, -366.7);
        assert_eq!(out[0].y, 476.7);
        assert_eq!(out[0].z, 2.3);
        assert_eq!(
            out[0].screenshot.as_deref(),
            Some("https://map-tiles.b-cdn.net/media/gtavi/native_scan_aaf324b9.webp")
        );

        assert_eq!(out[1].id, "mural_1010_01");
        assert_eq!(
            out[1].name,
            "From the Parlor Apartments roof, photograph the colorful roof."
        );
        assert_eq!(out[1].screenshot, None);

        assert_eq!(out[2].id, "book_swap_missing_hint");
        assert_eq!(out[2].name, "Book Swaps");
        assert_eq!(out[2].z, 0.0);

        assert_eq!(out[3].id, "unknown_course");
        assert_eq!(out[3].name, "Golf courses");
    }

    #[test]
    fn converts_open_gta6_shield_coordinates_to_metric_world_space() {
        let raw = serde_json::json!([
            { "ref": "I-297", "kind": "interstate", "x": 360.3, "y": 337.9 },
            { "ref": "ORIGIN", "kind": "us", "x": 512.0, "y": 512.0 },
            { "ref": "", "kind": "state", "x": 100.0, "y": 100.0 },
            { "ref": "BAD", "kind": "toll", "x": null, "y": 100.0 }
        ]);
        let shields = convert_open_gta6_shields(&raw);
        assert_eq!(shields.len(), 2);
        assert_eq!(
            shields[0],
            HighwayShield {
                route_ref: "I-297".to_string(),
                kind: "interstate".to_string(),
                x: -4854.4,
                y: 5571.2,
            }
        );
        assert_eq!(
            shields[1],
            HighwayShield {
                route_ref: "ORIGIN".to_string(),
                kind: "us".to_string(),
                x: 0.0,
                y: 0.0,
            }
        );
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "gtbikevi-map-sync-{label}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .expect("clock")
                    .as_nanos()
            ));
            fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn inspect_road_meta_classifies_local_other_and_legacy() {
        let tmp = TempDir::new("inspect-meta");
        let meta = tmp.0.join(ROAD_META_FILE);

        assert_eq!(inspect_road_meta(&meta), RoadMetaStatus::MissingOrLegacy);

        fs::write(&meta, "{bad json").unwrap();
        assert_eq!(inspect_road_meta(&meta), RoadMetaStatus::MissingOrLegacy);

        fs::write(&meta, r#"{"version":1,"source_kind":"local"}"#).unwrap();
        assert_eq!(inspect_road_meta(&meta), RoadMetaStatus::MissingOrLegacy);

        fs::write(&meta, r#"{"version":2,"source_kind":"gtavimap"}"#).unwrap();
        assert_eq!(inspect_road_meta(&meta), RoadMetaStatus::V2Other);

        fs::write(&meta, r#"{"version":2}"#).unwrap();
        assert_eq!(inspect_road_meta(&meta), RoadMetaStatus::V2Other);

        fs::write(&meta, r#"{"version":2,"source_kind":null}"#).unwrap();
        assert_eq!(inspect_road_meta(&meta), RoadMetaStatus::V2Other);

        fs::write(&meta, r#"{"version":2,"source_kind":"local"}"#).unwrap();
        assert_eq!(inspect_road_meta(&meta), RoadMetaStatus::V2LocalRpf);

        fs::write(&meta, r#"{"version":2,"source_kind":"local_rpf"}"#).unwrap();
        assert_eq!(inspect_road_meta(&meta), RoadMetaStatus::V2LocalRpf);
    }

    #[test]
    fn check_remote_fallback_protects_existing_local_rpf() {
        let err_unavail = check_remote_fallback_allowed(false, true, true, None)
            .expect_err("auto must refuse GTAVIMap overwrite when local build unavailable");
        let msg_unavail = err_unavail.to_string();
        assert!(msg_unavail.contains("local_rpf"), "{msg_unavail}");
        assert!(msg_unavail.contains("--remote-only"), "{msg_unavail}");

        let err_failed = check_remote_fallback_allowed(false, true, true, Some("vicerpf exited 1"))
            .expect_err("auto must refuse GTAVIMap overwrite when local build fails");
        let msg_failed = err_failed.to_string();
        assert!(msg_failed.contains("vicerpf exited 1"), "{msg_failed}");
        assert!(msg_failed.contains("--remote-only"), "{msg_failed}");

        assert!(check_remote_fallback_allowed(false, true, false, None).is_ok());
        assert!(check_remote_fallback_allowed(false, true, false, Some("ignored")).is_ok());
        assert!(check_remote_fallback_allowed(false, false, true, None).is_ok());
        assert!(check_remote_fallback_allowed(false, false, true, Some("build failed")).is_ok());
        assert!(check_remote_fallback_allowed(true, true, true, None).is_ok());
    }

    #[test]
    fn download_asset_with_cleans_stale_road_meta_only_on_remote_graph_success() {
        let tmp = TempDir::new("download-cleanup");
        let meta = tmp.0.join(ROAD_META_FILE);
        let graph = tmp.0.join(ROAD_GRAPH_FILE);
        let orig_meta = r#"{"version":2,"source_kind":"local"}"#;
        fs::write(&meta, orig_meta).unwrap();
        fs::write(&graph, r#"{"regions":{"main":{}}}"#).unwrap();

        // Failed remote_only graph download must leave stale road-meta.json untouched.
        let err = download_asset_with(&tmp.0, ROAD_GRAPH_FILE, "http://example/g.json", true, |_, _| {
            bail!("simulated network failure")
        });
        assert!(err.is_err());
        assert_eq!(fs::read_to_string(&meta).unwrap(), orig_meta);

        // Successful shapes download under remote_only must not remove road-meta.json.
        let size = download_asset_with(&tmp.0, ROAD_SHAPES_FILE, "http://example/s.json", true, |_, dest| {
            fs::write(dest, "{}")?;
            Ok(2)
        })
        .unwrap();
        assert_eq!(size, 2);
        assert!(meta.is_file());

        // Non-remote_only graph download must not remove road-meta.json.
        download_asset_with(&tmp.0, ROAD_GRAPH_FILE, "http://example/g.json", false, |_, dest| {
            fs::write(dest, r#"{"regions":{}}"#)?;
            Ok(14)
        })
        .unwrap();
        assert!(meta.is_file());

        // Successful remote_only graph download removes stale road-meta.json after writing graph.
        download_asset_with(&tmp.0, ROAD_GRAPH_FILE, "http://example/g.json", true, |_, dest| {
            fs::write(dest, r#"{"regions":{"remote":{}}}"#)?;
            Ok(24)
        })
        .unwrap();
        assert!(!meta.exists());
        assert_eq!(
            fs::read_to_string(&graph).unwrap(),
            r#"{"regions":{"remote":{}}}"#
        );

        // Succeeds cleanly when road-meta.json is already absent.
        download_asset_with(&tmp.0, ROAD_GRAPH_FILE, "http://example/g.json", true, |_, dest| {
            fs::write(dest, "{}")?;
            Ok(2)
        })
        .unwrap();
    }
}
