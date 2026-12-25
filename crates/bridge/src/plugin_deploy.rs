//! Embedded `GTBikeVI.asi` status inspection and atomic installation into VODKA's `mods\` folder.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{bail, Context};
use serde::{Deserialize, Serialize};

use crate::storage;

pub const PLUGIN_FILENAME: &str = "GTBikeVI.asi";
pub const VICEHOOK_FILENAME: &str = "ViceHook.dll";
pub const VICEHOOK_LOG_FILENAME: &str = "ViceHook.log";
const DISABLED_FILENAMES: &[&str] = &["GTBikeVI.asi.off", "GTBikeVI.asi.disabled"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginDeployStatus {
    pub embedded_available: bool,
    /// One of `"not_bundled"`, `"missing"`, `"disabled"`, `"outdated"`, or `"up_to_date"`.
    pub status: String,
    pub mods_dir: Option<String>,
    pub vicehook_present: bool,
    pub installed_path: Option<String>,
    #[serde(default)]
    pub candidates: Vec<String>,
}

impl PluginDeployStatus {
    pub fn not_bundled() -> Self {
        Self {
            embedded_available: false,
            status: "not_bundled".to_string(),
            mods_dir: None,
            vicehook_present: false,
            installed_path: None,
            candidates: Vec::new(),
        }
    }
}

/// Pure-Rust FIPS 180-4 SHA-256 digest (no extra crate dependencies).
pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a_2f98, 0x7137_4491, 0xb5c0_fbcf, 0xe9b5_dba5, 0x3956_c25b, 0x59f1_11f1, 0x923f_82a4,
        0xab1c_5ed5, 0xd807_aa98, 0x1283_5b01, 0x2431_85be, 0x550c_7dc3, 0x72be_5d74, 0x80de_b1fe,
        0x9bdc_06a7, 0xc19b_f174, 0xe49b_69c1, 0xefbe_4786, 0x0fc1_9dc6, 0x240c_a1cc, 0x2de9_2c6f,
        0x4a74_84aa, 0x5cb0_a9dc, 0x76f9_88da, 0x983e_5152, 0xa831_c66d, 0xb003_27c8, 0xbf59_7fc7,
        0xc6e0_0bf3, 0xd5a7_9147, 0x06ca_6351, 0x1429_2967, 0x27b7_0a85, 0x2e1b_2138, 0x4d2c_6dfc,
        0x5338_0d13, 0x650a_7354, 0x766a_0abb, 0x81c2_c92e, 0x9272_2c85, 0xa2bf_e8a1, 0xa81a_664b,
        0xc24b_8b70, 0xc76c_51a3, 0xd192_e819, 0xd699_0624, 0xf40e_3585, 0x106a_a070, 0x19a4_c116,
        0x1e37_6c08, 0x2748_774c, 0x34b0_bcb5, 0x391c_0cb3, 0x4ed8_aa4a, 0x5b9c_ca4f, 0x682e_6ff3,
        0x748f_82ee, 0x78a5_636f, 0x84c8_7814, 0x8cc7_0208, 0x90be_fffa, 0xa450_6ceb, 0xbef9_a3f7,
        0xc671_78f2,
    ];

    let mut h: [u32; 8] = [
        0x6a09_e667, 0xbb67_ae85, 0x3c6e_f372, 0xa54f_f53a, 0x510e_527f, 0x9b05_688c, 0x1f83_d9ab,
        0x5be0_cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity((data.len() + 9).div_ceil(64) * 64);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() + 8) % 64 != 0 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 64];
    for chunk in padded.chunks_exact(64) {
        for (i, slot) in w.iter_mut().take(16).enumerate() {
            let j = i * 4;
            *slot = u32::from_be_bytes([chunk[j], chunk[j + 1], chunk[j + 2], chunk[j + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn push_unique(out: &mut Vec<PathBuf>, path: PathBuf) {
    if path.as_os_str().is_empty() {
        return;
    }
    let key = |p: &Path| {
        let s = p.to_string_lossy().replace('/', "\\");
        let trimmed = s.trim_end_matches('\\');
        let trimmed = if trimmed.is_empty() { &s } else { trimmed };
        #[cfg(windows)]
        {
            trimmed.to_ascii_lowercase()
        }
        #[cfg(not(windows))]
        {
            trimmed.to_string()
        }
    };
    let target = key(&path);
    if !out.iter().any(|existing| key(existing) == target) {
        out.push(path);
    }
}

fn read_json_mods_dirs(
    out: &mut Vec<PathBuf>,
    app_data: Option<&str>,
    local_app_data: Option<&str>,
) {
    let str_val = |v: &serde_json::Value| {
        v.as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(storage::expand_tilde)
    };
    if let Some(dir) = app_data.map(str::trim).filter(|s| !s.is_empty()) {
        let path = Path::new(dir)
            .join("app.skuza.vodka")
            .join("launcher-config.json");
        if let Some(val) = fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        {
            if let Some(mods) = val.pointer("/paths/modsDir").and_then(str_val) {
                push_unique(out, mods);
            }
            if let Some(parent) = val
                .pointer("/paths/larpExe")
                .and_then(str_val)
                .and_then(|exe| exe.parent().map(Path::to_path_buf))
                .filter(|p| !p.as_os_str().is_empty())
            {
                push_unique(out, parent.join("mods"));
            }
        }
    }
    if let Some(dir) = local_app_data.map(str::trim).filter(|s| !s.is_empty()) {
        let path = Path::new(dir).join("AmericasLauncher").join("config.json");
        if let Some(val) = fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        {
            for key in ["VodkaInstallDir", "VodkaRoot"] {
                if let Some(root) = val.get(key).and_then(str_val) {
                    push_unique(out, root.join("mods"));
                }
            }
        }
    }
}

/// Candidate VODKA mods directories in modern-first priority order (deduped case-insensitively on Windows).
pub fn candidate_mods_dirs(
    override_dir: Option<&Path>,
    larp_mods_dir: Option<&str>,
    app_data: Option<&str>,
    local_app_data: Option<&str>,
) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(raw) = override_dir.filter(|p| !p.as_os_str().is_empty()) {
        let trimmed = raw.to_string_lossy();
        let trimmed = trimmed.trim();
        if !trimmed.is_empty() {
            push_unique(&mut out, storage::expand_tilde(trimmed));
        }
    }
    if let Some(raw) = larp_mods_dir.map(str::trim).filter(|s| !s.is_empty()) {
        push_unique(&mut out, storage::expand_tilde(raw));
    }
    read_json_mods_dirs(&mut out, app_data, local_app_data);
    if let Some(raw) = local_app_data.map(str::trim).filter(|s| !s.is_empty()) {
        let base = PathBuf::from(raw);
        for rel in [
            "vodka-continued\\mods",
            "vodka\\mods",
            "victory\\mods",
            "darner\\mods",
            "larp\\mods",
            // Legacy fallback, always LAST.
            "AmericasLauncher\\sources\\vodka\\target\\release\\mods",
        ] {
            let mut p = base.clone();
            for seg in rel.split('\\') {
                p.push(seg);
            }
            push_unique(&mut out, p);
        }
    }
    out
}

fn pick_mods_dir(override_dir: Option<&Path>, candidates: &[PathBuf]) -> Option<PathBuf> {
    if let Some(raw) = override_dir.filter(|p| !p.as_os_str().is_empty()) {
        let trimmed = raw.to_string_lossy();
        let trimmed = trimmed.trim();
        if !trimmed.is_empty() {
            return Some(storage::expand_tilde(trimmed));
        }
    }
    let existing: Vec<&PathBuf> = candidates.iter().filter(|d| d.is_dir()).collect();
    if existing.is_empty() {
        return None;
    }
    let with_vicehook: Vec<&PathBuf> = existing
        .iter()
        .copied()
        .filter(|d| d.join(VICEHOOK_FILENAME).is_file())
        .collect();
    if !with_vicehook.is_empty() {
        let mut best: Option<(&PathBuf, Option<SystemTime>)> = None;
        for dir in with_vicehook {
            let mtime = fs::metadata(dir.join(VICEHOOK_LOG_FILENAME))
                .and_then(|m| m.modified())
                .ok();
            let is_better = match best {
                None => true,
                Some((_, best_mtime)) => mtime > best_mtime,
            };
            if is_better {
                best = Some((dir, mtime));
            }
        }
        return best.map(|(dir, _)| dir.clone());
    }
    Some(existing[0].clone())
}

/// Auto-detect VODKA's `mods\` directory from explicit inputs and launcher configs.
pub fn detect_mods_dir_from(
    override_dir: Option<&Path>,
    larp_mods_dir: Option<&str>,
    app_data: Option<&str>,
    local_app_data: Option<&str>,
) -> Option<PathBuf> {
    let candidates = candidate_mods_dirs(override_dir, larp_mods_dir, app_data, local_app_data);
    pick_mods_dir(override_dir, &candidates)
}

fn inspect_status_with_env(
    embedded_asi: Option<&[u8]>,
    mods_dir_override: Option<&Path>,
    larp_mods_dir: Option<&str>,
    app_data: Option<&str>,
    local_app_data: Option<&str>,
) -> PluginDeployStatus {
    let all_candidates =
        candidate_mods_dirs(mods_dir_override, larp_mods_dir, app_data, local_app_data);
    let candidates: Vec<String> = all_candidates
        .iter()
        .filter(|d| d.is_dir())
        .map(|d| d.to_string_lossy().into_owned())
        .collect();
    let mods_dir = pick_mods_dir(mods_dir_override, &all_candidates);

    let vicehook_present = mods_dir
        .as_ref()
        .is_some_and(|d| d.join(VICEHOOK_FILENAME).is_file());
    let installed_file = mods_dir.as_ref().map(|d| d.join(PLUGIN_FILENAME));
    let installed_exists = installed_file.as_ref().is_some_and(|p| p.is_file());
    let disabled_file = if !installed_exists {
        mods_dir.as_ref().and_then(|d| {
            DISABLED_FILENAMES
                .iter()
                .map(|name| d.join(name))
                .find(|p| p.is_file())
        })
    } else {
        None
    };
    let installed_path = installed_file
        .as_ref()
        .filter(|p| p.is_file())
        .or(disabled_file.as_ref())
        .map(|p| p.to_string_lossy().into_owned());

    let (embedded_available, status) = match embedded_asi {
        None => (false, "not_bundled"),
        Some(embedded) => {
            if let Some(path) = installed_file.as_ref().filter(|p| p.is_file()) {
                match fs::read(path) {
                    Ok(disk_bytes) if sha256(&disk_bytes) == sha256(embedded) => {
                        (true, "up_to_date")
                    }
                    _ => (true, "outdated"),
                }
            } else if disabled_file.is_some() {
                (true, "disabled")
            } else {
                (true, "missing")
            }
        }
    };

    PluginDeployStatus {
        embedded_available,
        status: status.to_string(),
        mods_dir: mods_dir.map(|d| d.to_string_lossy().into_owned()),
        vicehook_present,
        installed_path,
        candidates,
    }
}

/// Inspect embedded vs. installed `GTBikeVI.asi` status without modifying disk.
pub fn inspect_status(
    embedded_asi: Option<&[u8]>,
    mods_dir_override: Option<&Path>,
) -> PluginDeployStatus {
    let larp = std::env::var("LARP_MODS_DIR").ok();
    let app_data = std::env::var("APPDATA").ok();
    let local_app_data = std::env::var("LOCALAPPDATA").ok();
    inspect_status_with_env(
        embedded_asi,
        mods_dir_override,
        larp.as_deref(),
        app_data.as_deref(),
        local_app_data.as_deref(),
    )
}

/// Atomically install `embedded_asi` as `GTBikeVI.asi` into `mods_dir_override` (or auto-detected VODKA dir).
pub fn install_plugin(
    embedded_asi: &[u8],
    mods_dir_override: Option<&Path>,
) -> anyhow::Result<PluginDeployStatus> {
    let larp = std::env::var("LARP_MODS_DIR").ok();
    let app_data = std::env::var("APPDATA").ok();
    let local_app_data = std::env::var("LOCALAPPDATA").ok();
    let Some(mods_dir) = detect_mods_dir_from(
        mods_dir_override,
        larp.as_deref(),
        app_data.as_deref(),
        local_app_data.as_deref(),
    ) else {
        bail!(
            "Could not auto-detect VODKA mods directory (set LARP_MODS_DIR or pass --mods-dir)."
        );
    };
    let dest = mods_dir.join(PLUGIN_FILENAME);
    storage::write_atomic(&dest, embedded_asi)
        .with_context(|| format!("failed to install {}", dest.display()))?;
    Ok(inspect_status_with_env(
        Some(embedded_asi),
        Some(&mods_dir),
        larp.as_deref(),
        app_data.as_deref(),
        local_app_data.as_deref(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "gtbikevi_plugin_deploy_test_{label}_{}_{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn hex(bytes: &[u8; 32]) -> String {
        let mut s = String::with_capacity(64);
        for b in bytes {
            s.push_str(&format!("{b:02x}"));
        }
        s
    }

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(
            hex(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // 448-bit two-block message
        assert_eq!(
            hex(&sha256(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn candidate_mods_dirs_orders_modern_first_reads_json_and_dedups() {
        let root = unique_temp_dir("candidates");
        let app_data = root.join("appdata");
        let local_app_data = root.join("localappdata");
        let override_dir = root.join("override-mods");
        let larp_env = root.join("env-mods");
        let skuza_mods = root.join("skuza-mods");
        let skuza_exe = root.join("skuza-bin").join("larp.exe");
        let americas_install = root.join("americas-install");
        let americas_root = root.join("americas-root");

        let skuza_cfg_dir = app_data.join("app.skuza.vodka");
        fs::create_dir_all(&skuza_cfg_dir).unwrap();
        fs::write(
            skuza_cfg_dir.join("launcher-config.json"),
            serde_json::json!({
                "paths": {
                    "modsDir": skuza_mods.to_string_lossy(),
                    "larpExe": skuza_exe.to_string_lossy(),
                }
            })
            .to_string(),
        )
        .unwrap();

        let americas_cfg_dir = local_app_data.join("AmericasLauncher");
        fs::create_dir_all(&americas_cfg_dir).unwrap();
        fs::write(
            americas_cfg_dir.join("config.json"),
            serde_json::json!({
                "VodkaInstallDir": americas_install.to_string_lossy(),
                "VodkaRoot": americas_root.to_string_lossy(),
            })
            .to_string(),
        )
        .unwrap();

        let list = candidate_mods_dirs(
            Some(&override_dir),
            Some(&larp_env.to_string_lossy()),
            Some(&app_data.to_string_lossy()),
            Some(&local_app_data.to_string_lossy()),
        );
        let expected = vec![
            override_dir.clone(),
            larp_env,
            skuza_mods,
            root.join("skuza-bin").join("mods"),
            americas_install.join("mods"),
            americas_root.join("mods"),
            local_app_data.join("vodka-continued").join("mods"),
            local_app_data.join("vodka").join("mods"),
            local_app_data.join("victory").join("mods"),
            local_app_data.join("darner").join("mods"),
            local_app_data.join("larp").join("mods"),
            local_app_data
                .join("AmericasLauncher")
                .join("sources")
                .join("vodka")
                .join("target")
                .join("release")
                .join("mods"),
        ];
        assert_eq!(list, expected);

        // Case-insensitive dedup on Windows + silent handling of malformed JSON.
        fs::write(skuza_cfg_dir.join("launcher-config.json"), "{not json").unwrap();
        let dup_override = local_app_data.join("VODKA").join("mods");
        let list2 = candidate_mods_dirs(
            Some(&dup_override),
            None,
            Some(&app_data.to_string_lossy()),
            Some(&local_app_data.to_string_lossy()),
        );
        assert_eq!(list2[0], dup_override);
        #[cfg(windows)]
        {
            let lower_vodka = local_app_data
                .join("vodka")
                .join("mods")
                .to_string_lossy()
                .to_ascii_lowercase();
            assert_eq!(
                list2
                    .iter()
                    .filter(|p| p.to_string_lossy().to_ascii_lowercase() == lower_vodka)
                    .count(),
                1
            );
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn detect_mods_dir_prefers_modern_and_newer_vicehook_log() {
        let root = unique_temp_dir("detect");
        let vodka_continued = root.join("vodka-continued").join("mods");
        let vodka_plain = root.join("vodka").join("mods");
        let legacy_src = root
            .join("AmericasLauncher")
            .join("sources")
            .join("vodka")
            .join("target")
            .join("release")
            .join("mods");
        for d in [&vodka_continued, &vodka_plain, &legacy_src] {
            fs::create_dir_all(d).unwrap();
        }

        let local = root.to_string_lossy();

        // Without ViceHook.dll anywhere, modern-first order picks vodka-continued\mods.
        assert_eq!(
            detect_mods_dir_from(None, None, None, Some(&local)),
            Some(vodka_continued.clone())
        );

        // Removing vodka-continued\mods picks vodka\mods ahead of legacy sources\vodka\target\release\mods.
        fs::remove_dir_all(vodka_continued.parent().unwrap()).unwrap();
        assert_eq!(
            detect_mods_dir_from(None, None, None, Some(&local)),
            Some(vodka_plain.clone())
        );

        // Both contain ViceHook.dll with no log: tie breaks by modern-first order (vodka\mods wins).
        fs::write(legacy_src.join(VICEHOOK_FILENAME), b"vh").unwrap();
        fs::write(vodka_plain.join(VICEHOOK_FILENAME), b"vh").unwrap();
        assert_eq!(
            detect_mods_dir_from(None, None, None, Some(&local)),
            Some(vodka_plain.clone())
        );

        // Newer ViceHook.log in vodka\mods beats older ViceHook.log in legacy.
        let t_old = UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let t_new = UNIX_EPOCH + std::time::Duration::from_secs(1_700_010_000);
        let old_log = fs::File::create(legacy_src.join(VICEHOOK_LOG_FILENAME)).unwrap();
        old_log.set_modified(t_old).unwrap();
        drop(old_log);
        let new_log = fs::File::create(vodka_plain.join(VICEHOOK_LOG_FILENAME)).unwrap();
        new_log.set_modified(t_new).unwrap();
        drop(new_log);
        assert_eq!(
            detect_mods_dir_from(None, None, None, Some(&local)),
            Some(vodka_plain.clone())
        );

        // Conversely, if legacy actually has the newer ViceHook.log, it wins.
        let newer_legacy = fs::File::create(legacy_src.join(VICEHOOK_LOG_FILENAME)).unwrap();
        newer_legacy
            .set_modified(UNIX_EPOCH + std::time::Duration::from_secs(1_700_020_000))
            .unwrap();
        drop(newer_legacy);
        assert_eq!(
            detect_mods_dir_from(None, None, None, Some(&local)),
            Some(legacy_src.clone())
        );

        // Explicit override always wins directly even if directory doesn't exist yet.
        let explicit = root.join("explicit-nonexistent");
        assert_eq!(
            detect_mods_dir_from(Some(&explicit), None, None, Some(&local)),
            Some(explicit)
        );

        // candidates lists all existing dirs in ranked order.
        let status = inspect_status_with_env(Some(b"asi"), None, None, None, Some(&local));
        assert_eq!(
            status.candidates,
            vec![
                vodka_plain.to_string_lossy().into_owned(),
                legacy_src.to_string_lossy().into_owned(),
            ]
        );

        assert_eq!(detect_mods_dir_from(None, None, None, None), None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn inspect_and_install_lifecycle_transitions_cleanly() {
        let dir = unique_temp_dir("lifecycle").join("nested-mods");
        let payload_v1 = b"MZ-gtbikevi-asi-v1";
        let payload_v2 = b"MZ-gtbikevi-asi-v2";

        // Not bundled.
        let nb = inspect_status_with_env(None, Some(&dir), None, None, None);
        assert!(!nb.embedded_available);
        assert_eq!(nb.status, "not_bundled");
        assert!(!nb.vicehook_present);
        assert_eq!(nb.installed_path, None);
        assert!(nb.candidates.is_empty());

        // Bundled but missing on disk.
        let missing = inspect_status_with_env(Some(payload_v1), Some(&dir), None, None, None);
        assert!(missing.embedded_available);
        assert_eq!(missing.status, "missing");
        assert_eq!(missing.installed_path, None);

        // Disabled via .off and .disabled when GTBikeVI.asi is absent (never overwritten silently).
        fs::create_dir_all(&dir).unwrap();
        let off_path = dir.join("GTBikeVI.asi.off");
        fs::write(&off_path, payload_v1).unwrap();
        let disabled_off = inspect_status_with_env(Some(payload_v2), Some(&dir), None, None, None);
        assert_eq!(disabled_off.status, "disabled");
        assert_eq!(
            disabled_off.installed_path,
            Some(off_path.to_string_lossy().into_owned())
        );
        assert!(!dir.join(PLUGIN_FILENAME).exists());
        fs::remove_file(&off_path).unwrap();

        let dis_path = dir.join("GTBikeVI.asi.disabled");
        fs::write(&dis_path, payload_v1).unwrap();
        let disabled_ext = inspect_status_with_env(Some(payload_v2), Some(&dir), None, None, None);
        assert_eq!(disabled_ext.status, "disabled");
        assert_eq!(
            disabled_ext.installed_path,
            Some(dis_path.to_string_lossy().into_owned())
        );
        assert!(!dir.join(PLUGIN_FILENAME).exists());
        fs::remove_file(&dis_path).unwrap();

        // Install v1 atomically (creates directory too).
        let installed = install_plugin(payload_v1, Some(&dir)).unwrap();
        assert!(installed.embedded_available);
        assert_eq!(installed.status, "up_to_date");
        assert!(!installed.vicehook_present);
        assert_eq!(
            fs::read(dir.join(PLUGIN_FILENAME)).unwrap(),
            payload_v1
        );

        // Outdated when embedded bytes change.
        let outdated = inspect_status_with_env(Some(payload_v2), Some(&dir), None, None, None);
        assert_eq!(outdated.status, "outdated");

        // Upgrade to v2 and detect ViceHook presence.
        fs::write(dir.join(VICEHOOK_FILENAME), b"vicehook").unwrap();
        let upgraded = install_plugin(payload_v2, Some(&dir)).unwrap();
        assert_eq!(upgraded.status, "up_to_date");
        assert!(upgraded.vicehook_present);
        assert_eq!(
            fs::read(dir.join(PLUGIN_FILENAME)).unwrap(),
            payload_v2
        );

        let _ = fs::remove_dir_all(dir.parent().unwrap());
    }
}
