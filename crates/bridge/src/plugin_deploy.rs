//! Embedded `GTBikeVI.asi` status inspection and atomic installation into VODKA's `mods\` folder.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context};
use serde::{Deserialize, Serialize};

use crate::storage;

pub const PLUGIN_FILENAME: &str = "GTBikeVI.asi";
pub const VICEHOOK_FILENAME: &str = "ViceHook.dll";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginDeployStatus {
    pub embedded_available: bool,
    /// One of `"not_bundled"`, `"missing"`, `"outdated"`, or `"up_to_date"`.
    pub status: String,
    pub mods_dir: Option<String>,
    pub vicehook_present: bool,
    pub installed_path: Option<String>,
}

impl PluginDeployStatus {
    pub fn not_bundled() -> Self {
        Self {
            embedded_available: false,
            status: "not_bundled".to_string(),
            mods_dir: None,
            vicehook_present: false,
            installed_path: None,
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

/// Candidate VODKA mods directories in the exact priority order used by `scripts/deploy-vodka.ps1`.
pub fn candidate_mods_dirs(
    larp_mods_dir: Option<&str>,
    local_app_data: Option<&str>,
) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(raw) = larp_mods_dir.map(str::trim).filter(|s| !s.is_empty()) {
        out.push(storage::expand_tilde(raw));
    }
    if let Some(raw) = local_app_data.map(str::trim).filter(|s| !s.is_empty()) {
        let base = PathBuf::from(raw);
        out.push(
            base.join("AmericasLauncher")
                .join("sources")
                .join("vodka")
                .join("target")
                .join("release")
                .join("mods"),
        );
        out.push(base.join("VODKA").join("mods"));
        out.push(base.join("larp").join("mods"));
    }
    out
}

/// Auto-detect VODKA's `mods\` directory, preferring any candidate that contains `ViceHook.dll`.
pub fn detect_mods_dir_from(
    larp_mods_dir: Option<&str>,
    local_app_data: Option<&str>,
) -> Option<PathBuf> {
    let candidates = candidate_mods_dirs(larp_mods_dir, local_app_data);
    if let Some(found) = candidates
        .iter()
        .find(|dir| dir.join(VICEHOOK_FILENAME).is_file())
    {
        return Some(found.clone());
    }
    candidates.into_iter().next()
}

pub fn detect_mods_dir() -> Option<PathBuf> {
    let larp = std::env::var("LARP_MODS_DIR").ok();
    let local_app_data = std::env::var("LOCALAPPDATA").ok();
    detect_mods_dir_from(larp.as_deref(), local_app_data.as_deref())
}

fn resolve_mods_dir(override_dir: Option<&Path>) -> Option<PathBuf> {
    override_dir
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| storage::expand_tilde(&p.to_string_lossy()))
        .or_else(detect_mods_dir)
}

/// Inspect embedded vs. installed `GTBikeVI.asi` status without modifying disk.
pub fn inspect_status(
    embedded_asi: Option<&[u8]>,
    mods_dir_override: Option<&Path>,
) -> PluginDeployStatus {
    let mods_dir = resolve_mods_dir(mods_dir_override);
    let vicehook_present = mods_dir
        .as_ref()
        .is_some_and(|d| d.join(VICEHOOK_FILENAME).is_file());
    let installed_file = mods_dir.as_ref().map(|d| d.join(PLUGIN_FILENAME));
    let installed_exists = installed_file.as_ref().is_some_and(|p| p.is_file());
    let installed_path = installed_file
        .as_ref()
        .filter(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned());

    let (embedded_available, status) = match embedded_asi {
        None => (false, "not_bundled"),
        Some(embedded) => {
            if !installed_exists {
                (true, "missing")
            } else if let Some(ref path) = installed_file {
                match fs::read(path) {
                    Ok(disk_bytes) if sha256(&disk_bytes) == sha256(embedded) => {
                        (true, "up_to_date")
                    }
                    _ => (true, "outdated"),
                }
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
    }
}

/// Atomically install `embedded_asi` as `GTBikeVI.asi` into `mods_dir_override` (or auto-detected VODKA dir).
pub fn install_plugin(
    embedded_asi: &[u8],
    mods_dir_override: Option<&Path>,
) -> anyhow::Result<PluginDeployStatus> {
    let Some(mods_dir) = resolve_mods_dir(mods_dir_override) else {
        bail!(
            "Could not auto-detect VODKA mods directory (set LARP_MODS_DIR or pass --mods-dir)."
        );
    };
    let dest = mods_dir.join(PLUGIN_FILENAME);
    storage::write_atomic(&dest, embedded_asi)
        .with_context(|| format!("failed to install {}", dest.display()))?;
    Ok(inspect_status(Some(embedded_asi), Some(&mods_dir)))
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
    fn detect_mods_dir_prefers_vicehook_in_deploy_vodka_order() {
        let root = unique_temp_dir("detect");
        let larp_override = root.join("custom-mods");
        let vodka_src = root
            .join("AmericasLauncher")
            .join("sources")
            .join("vodka")
            .join("target")
            .join("release")
            .join("mods");
        let vodka_plain = root.join("VODKA").join("mods");
        let larp_plain = root.join("larp").join("mods");
        for d in [&larp_override, &vodka_src, &vodka_plain, &larp_plain] {
            fs::create_dir_all(d).unwrap();
        }

        // Without ViceHook anywhere, falls back to first candidate (LARP_MODS_DIR -> AmericasLauncher).
        assert_eq!(
            detect_mods_dir_from(
                Some(&larp_override.to_string_lossy()),
                Some(&root.to_string_lossy())
            ),
            Some(larp_override.clone())
        );
        assert_eq!(
            detect_mods_dir_from(None, Some(&root.to_string_lossy())),
            Some(vodka_src.clone())
        );

        // ViceHook in VODKA\mods wins over empty earlier candidates.
        fs::write(vodka_plain.join(VICEHOOK_FILENAME), b"vh").unwrap();
        assert_eq!(
            detect_mods_dir_from(
                Some(&larp_override.to_string_lossy()),
                Some(&root.to_string_lossy())
            ),
            Some(vodka_plain.clone())
        );

        // ViceHook in AmericasLauncher beats VODKA\mods.
        fs::write(vodka_src.join(VICEHOOK_FILENAME), b"vh").unwrap();
        assert_eq!(
            detect_mods_dir_from(
                Some(&larp_override.to_string_lossy()),
                Some(&root.to_string_lossy())
            ),
            Some(vodka_src.clone())
        );

        // ViceHook in LARP_MODS_DIR beats all defaults.
        fs::write(larp_override.join(VICEHOOK_FILENAME), b"vh").unwrap();
        assert_eq!(
            detect_mods_dir_from(
                Some(&larp_override.to_string_lossy()),
                Some(&root.to_string_lossy())
            ),
            Some(larp_override)
        );

        assert_eq!(detect_mods_dir_from(None, None), None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn inspect_and_install_lifecycle_transitions_cleanly() {
        let dir = unique_temp_dir("lifecycle").join("nested-mods");
        let payload_v1 = b"MZ-gtbikevi-asi-v1";
        let payload_v2 = b"MZ-gtbikevi-asi-v2";

        // Not bundled.
        let nb = inspect_status(None, Some(&dir));
        assert!(!nb.embedded_available);
        assert_eq!(nb.status, "not_bundled");
        assert!(!nb.vicehook_present);
        assert_eq!(nb.installed_path, None);

        // Bundled but missing on disk.
        let missing = inspect_status(Some(payload_v1), Some(&dir));
        assert!(missing.embedded_available);
        assert_eq!(missing.status, "missing");
        assert_eq!(missing.installed_path, None);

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
        let outdated = inspect_status(Some(payload_v2), Some(&dir));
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
