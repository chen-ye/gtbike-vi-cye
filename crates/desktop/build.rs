use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn strip_verbatim(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let s = path.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            if rest.as_bytes().get(1) == Some(&b':') {
                return PathBuf::from(rest);
            }
        }
    }
    path
}

fn find_embedded_asi(manifest_dir: &Path) -> Option<PathBuf> {
    println!("cargo:rerun-if-env-changed=GTBikeVI_ASI_PATH");
    if let Ok(explicit) = env::var("GTBikeVI_ASI_PATH") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.is_file() {
                return Some(strip_verbatim(fs::canonicalize(&p).unwrap_or(p)));
            }
        }
    }

    let release_dir = manifest_dir.join("..").join("..").join("target").join("release");
    let candidates = [
        release_dir.join("gtbikevi_plugin.dll"),
        release_dir.join("GTBikeVI.asi"),
    ];
    for c in &candidates {
        println!("cargo:rerun-if-changed={}", c.display());
    }
    for c in candidates {
        if c.is_file() {
            return Some(strip_verbatim(fs::canonicalize(&c).unwrap_or(c)));
        }
    }
    None
}

fn mime_for_path(rel: &str) -> &'static str {
    let lower = rel.to_ascii_lowercase();
    if lower.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if lower.ends_with(".js") || lower.ends_with(".mjs") {
        "text/javascript; charset=utf-8"
    } else if lower.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if lower.ends_with(".json") {
        "application/json"
    } else if lower.ends_with(".webmanifest") {
        "application/manifest+json; charset=utf-8"
    } else if lower.ends_with(".svg") {
        "image/svg+xml"
    } else if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else if lower.ends_with(".woff2") {
        "font/woff2"
    } else if lower.ends_with(".wasm") {
        "application/wasm"
    } else if lower.ends_with(".pbf") {
        "application/x-protobuf"
    } else {
        "application/octet-stream"
    }
}

fn should_skip_file(file_name: &str, is_maplibre: bool) -> bool {
    let lower = file_name.to_ascii_lowercase();
    if lower.ends_with(".d.ts")
        || lower.ends_with(".d.mts")
        || lower.ends_with(".map")
        || lower.starts_with("readme")
        || lower.starts_with("license")
        || lower.starts_with("test")
        || lower == "package.json"
        || lower == "logo.svg"
    {
        return true;
    }
    if is_maplibre && lower.ends_with("-dev.mjs") {
        return true;
    }
    false
}

fn collect_dir(
    web_root: &Path,
    dir: &Path,
    skip_dev_node_dirs: bool,
    is_maplibre: bool,
    out: &mut Vec<(String, PathBuf)>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();

    for path in paths {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if path.is_dir() {
            let lower = name.to_ascii_lowercase();
            if lower.starts_with("test")
                || (skip_dev_node_dirs && (lower == "development" || lower == "node"))
            {
                continue;
            }
            println!("cargo:rerun-if-changed={}", path.display());
            collect_dir(web_root, &path, skip_dev_node_dirs, is_maplibre, out);
        } else if path.is_file() {
            if should_skip_file(name, is_maplibre) {
                continue;
            }
            if let Ok(rel) = path.strip_prefix(web_root) {
                let rel_str = rel.to_string_lossy().replace('\\', "/");
                let abs = strip_verbatim(fs::canonicalize(&path).unwrap_or(path));
                out.push((rel_str, abs));
            }
        }
    }
}

fn embed_web_assets(manifest_dir: &Path) {
    let web_root = manifest_dir.join("..").join("..").join("web");
    let index_html = web_root.join("index.html");
    let lit_index = web_root.join("node_modules").join("lit").join("index.js");

    println!("cargo:rerun-if-changed={}", index_html.display());
    println!("cargo:rerun-if-changed={}", web_root.join("styles.css").display());
    println!(
        "cargo:rerun-if-changed={}",
        web_root.join("manifest.webmanifest").display()
    );
    println!("cargo:rerun-if-changed={}", web_root.join("sw.js").display());
    println!("cargo:rerun-if-changed={}", web_root.join("styles").display());
    println!("cargo:rerun-if-changed={}", web_root.join("assets").display());
    println!("cargo:rerun-if-changed={}", web_root.join("src").display());

    if !index_html.is_file() || !lit_index.is_file() {
        return;
    }

    let mut assets: Vec<(String, PathBuf)> = Vec::new();
    for top in ["index.html", "styles.css", "manifest.webmanifest", "sw.js"] {
        let p = web_root.join(top);
        if p.is_file() {
            let abs = strip_verbatim(fs::canonicalize(&p).unwrap_or(p));
            assets.push((top.to_string(), abs));
        }
    }

    collect_dir(&web_root, &web_root.join("src"), false, false, &mut assets);
    collect_dir(&web_root, &web_root.join("styles"), false, false, &mut assets);
    collect_dir(&web_root, &web_root.join("assets"), false, false, &mut assets);

    for pkg in [
        "node_modules/lit",
        "node_modules/lit-html",
        "node_modules/lit-element",
        "node_modules/@lit",
    ] {
        collect_dir(&web_root, &web_root.join(pkg), true, false, &mut assets);
    }
    collect_dir(
        &web_root,
        &web_root.join("node_modules/maplibre-gl/dist"),
        false,
        true,
        &mut assets,
    );
    collect_dir(
        &web_root,
        &web_root.join("node_modules/pmtiles/dist/esm"),
        false,
        false,
        &mut assets,
    );
    collect_dir(
        &web_root,
        &web_root.join("node_modules/fflate/esm"),
        false,
        false,
        &mut assets,
    );

    assets.sort_by(|a, b| a.0.cmp(&b.0));
    assets.dedup_by(|a, b| a.0 == b.0);

    for (_, abs) in &assets {
        println!("cargo:rerun-if-changed={}", abs.display());
    }

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR missing"));
    let mut code = String::with_capacity(assets.len() * 160 + 256);
    code.push_str(&format!(
        "pub const EMBEDDED_WEB_COUNT: usize = {};\n\n",
        assets.len()
    ));
    code.push_str("pub fn lookup(path: &str) -> Option<(&'static [u8], &'static str)> {\n");
    code.push_str("    match path {\n");
    for (rel, abs) in &assets {
        let mime = mime_for_path(rel);
        let abs_str = abs.to_string_lossy();
        code.push_str(&format!(
            "        {rel:?} => Some((include_bytes!({abs_str:?}), {mime:?})),\n"
        ));
    }
    code.push_str("        _ => None,\n");
    code.push_str("    }\n");
    code.push_str("}\n");

    fs::write(out_dir.join("embedded_web.rs"), code).expect("failed to write embedded_web.rs");
    println!("cargo:rustc-cfg=has_embedded_web");
    println!("cargo:rustc-env=GTBIKEVI_EMBEDDED_WEB_COUNT={}", assets.len());
}

fn main() {
    println!("cargo::rustc-check-cfg=cfg(has_embedded_asi)");
    println!("cargo::rustc-check-cfg=cfg(has_embedded_web)");

    let manifest_dir =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR missing"));

    if let Some(asi_path) = find_embedded_asi(&manifest_dir) {
        println!("cargo:rustc-cfg=has_embedded_asi");
        println!("cargo:rustc-env=GTBIKEVI_EMBEDDED_ASI={}", asi_path.display());
    }

    embed_web_assets(&manifest_dir);

    tauri_build::build();
}
