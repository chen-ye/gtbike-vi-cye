//! Zero-dependency automatic Leonida map cache sync via system `curl`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context};
use clap::Subcommand;

pub const GTAVIMAP_BASE_URL: &str = "https://jeanropke.github.io/GTAVIMap";
pub const ROAD_GRAPH_FILE: &str = "road-graph.json";
pub const ROAD_SHAPES_FILE: &str = "road-shapes.json";
pub const REGIONS_FILE: &str = "regions.json";
pub const TILE_VERSIONS_FILE: &str = "tile-versions.json";

#[derive(Subcommand, Debug)]
pub enum MapAction {
    /// Download Leonida road graph and map metadata JSON files into the local cache directory
    Sync {
        /// Target cache directory (defaults to ~/.config/gtbikevi/leonida-map)
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Re-download all 4 files even if already present
        #[arg(long)]
        force: bool,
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
    let tmp_path = dest.with_file_name(format!("{file_name}.tmp"));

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
    if let Err(err) = serde_json::from_slice::<serde_json::Value>(&bytes) {
        let _ = fs::remove_file(&tmp_path);
        bail!("downloaded JSON from {url} failed validation: {err}");
    }
    if let Err(err) = fs::rename(&tmp_path, dest) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err).with_context(|| {
            format!(
                "failed to rename {} -> {}",
                tmp_path.display(),
                dest.display()
            )
        });
    }
    Ok(bytes.len())
}

/// Download missing (or all, if `force` is true) Leonida map JSON assets into `dir`.
pub fn sync_map_cache(dir: &Path, force: bool) -> anyhow::Result<SyncReport> {
    fs::create_dir_all(dir)
        .with_context(|| format!("failed to create map directory {}", dir.display()))?;

    let mut report = SyncReport::default();
    let need_graph = force || !dir.join(ROAD_GRAPH_FILE).is_file();
    let need_shapes = force || !dir.join(ROAD_SHAPES_FILE).is_file();
    let need_regions = force || !dir.join(REGIONS_FILE).is_file();
    let need_tile_versions = force || !dir.join(TILE_VERSIONS_FILE).is_file();

    let mut downloads: Vec<(&'static str, String)> = Vec::new();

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
        } else {
            report.skipped.push(ROAD_GRAPH_FILE.to_string());
        }
        if need_shapes {
            let file = extract_road_shapes_filename(&js)
                .context("could not locate road-shapes-*.json in GTAVIMap JS bundle")?;
            downloads.push((ROAD_SHAPES_FILE, format!("{GTAVIMAP_BASE_URL}/assets/{file}")));
        } else {
            report.skipped.push(ROAD_SHAPES_FILE.to_string());
        }
    } else {
        report.skipped.push(ROAD_GRAPH_FILE.to_string());
        report.skipped.push(ROAD_SHAPES_FILE.to_string());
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
        let dest = dir.join(local_name);
        eprintln!("[MAP] Downloading {local_name} from {url}");
        let size = curl_download_json(&url, &dest)?;
        eprintln!("[MAP] Saved {local_name} ({size} B)");
        report.downloaded.push(local_name.to_string());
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
}
