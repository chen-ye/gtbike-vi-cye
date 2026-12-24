//! Optional on-demand, token-gated Cloudflare Quick Tunnel manager.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

use serde::{Deserialize, Serialize};

pub const CLOUDFLARED_DOWNLOAD_URL: &str =
    "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-windows-amd64.exe";

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunnelStatus {
    /// `"off"` | `"installing"` | `"starting"` | `"running"` | `"error"`
    pub state: String,
    pub public_url: Option<String>,
    pub connect_url: Option<String>,
    pub error: Option<String>,
}

impl Default for TunnelStatus {
    fn default() -> Self {
        Self {
            state: "off".to_string(),
            public_url: None,
            connect_url: None,
            error: None,
        }
    }
}

struct TunnelInner {
    status: TunnelStatus,
    token: Option<String>,
    child: Option<Child>,
    generation: u64,
}

impl Default for TunnelInner {
    fn default() -> Self {
        Self {
            status: TunnelStatus::default(),
            token: None,
            child: None,
            generation: 0,
        }
    }
}

/// Manages an optional `cloudflared` quick tunnel process and its active session token.
#[derive(Default)]
pub struct TunnelManager {
    inner: Arc<Mutex<TunnelInner>>,
}

impl Drop for TunnelManager {
    fn drop(&mut self) {
        self.stop();
    }
}

impl TunnelManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn status(&self) -> TunnelStatus {
        self.inner
            .lock()
            .map(|g| g.status.clone())
            .unwrap_or_default()
    }

    pub fn active_token(&self) -> Option<String> {
        self.inner.lock().ok().and_then(|g| g.token.clone())
    }

    /// Start a Cloudflare Quick Tunnel forwarding to `http://127.0.0.1:<port>`.
    /// If already installing, starting, or running, returns the current status.
    pub fn start(&self, port: u16, bin_dir: Option<PathBuf>) -> Result<TunnelStatus, String> {
        let token = generate_session_token()?;
        let (generation, existing) = {
            let mut inner = self
                .inner
                .lock()
                .map_err(|_| "tunnel state poisoned".to_string())?;
            if matches!(
                inner.status.state.as_str(),
                "installing" | "starting" | "running"
            ) {
                return Ok(inner.status.clone());
            }
            inner.generation = inner.generation.wrapping_add(1);
            let generation = inner.generation;
            inner.token = Some(token.clone());
            inner.status = TunnelStatus {
                state: "starting".to_string(),
                public_url: None,
                connect_url: None,
                error: None,
            };
            (generation, inner.status.clone())
        };

        let inner_arc = self.inner.clone();
        thread::Builder::new()
            .name("gtbikevi-tunnel".to_string())
            .spawn(move || {
                run_tunnel_worker(inner_arc, generation, port, bin_dir, token);
            })
            .map_err(|err| {
                if let Ok(mut inner) = self.inner.lock() {
                    if inner.generation == generation {
                        inner.token = None;
                        inner.status = TunnelStatus {
                            state: "error".to_string(),
                            public_url: None,
                            connect_url: None,
                            error: Some(format!("failed to spawn tunnel worker: {err}")),
                        };
                    }
                }
                format!("failed to spawn tunnel worker: {err}")
            })?;

        Ok(existing)
    }

    /// Stop the running tunnel process (if any) and clear the active session token.
    pub fn stop(&self) {
        let child_to_kill = {
            let Ok(mut inner) = self.inner.lock() else {
                return;
            };
            inner.generation = inner.generation.wrapping_add(1);
            inner.token = None;
            inner.status = TunnelStatus::default();
            inner.child.take()
        };

        if let Some(mut child) = child_to_kill {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    #[cfg(test)]
    pub(crate) fn set_token_for_test(&self, token: Option<String>) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.token = token;
        }
    }
}

fn is_current_gen(inner: &Arc<Mutex<TunnelInner>>, generation: u64) -> bool {
    inner
        .lock()
        .map(|g| g.generation == generation)
        .unwrap_or(false)
}

fn set_error(inner: &Arc<Mutex<TunnelInner>>, generation: u64, message: String) {
    if let Ok(mut g) = inner.lock() {
        if g.generation == generation {
            g.token = None;
            g.child = None;
            g.status = TunnelStatus {
                state: "error".to_string(),
                public_url: None,
                connect_url: None,
                error: Some(message),
            };
        }
    }
}

fn set_state(inner: &Arc<Mutex<TunnelInner>>, generation: u64, state: &str) {
    if let Ok(mut g) = inner.lock() {
        if g.generation == generation {
            g.status.state = state.to_string();
            g.status.error = None;
        }
    }
}

fn run_tunnel_worker(
    inner: Arc<Mutex<TunnelInner>>,
    generation: u64,
    port: u16,
    bin_dir: Option<PathBuf>,
    token: String,
) {
    let exe_path = match ensure_cloudflared(&inner, generation, bin_dir.as_deref()) {
        Ok(Some(path)) => path,
        Ok(None) => return, // stopped while installing
        Err(err) => {
            set_error(&inner, generation, err);
            return;
        }
    };

    if !is_current_gen(&inner, generation) {
        return;
    }
    set_state(&inner, generation, "starting");

    let mut cmd = Command::new(&exe_path);
    cmd.args([
        "tunnel",
        "--url",
        &format!("http://127.0.0.1:{port}"),
        "--no-autoupdate",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            set_error(
                &inner,
                generation,
                format!("failed to start {}: {err}", exe_path.display()),
            );
            return;
        }
    };

    let stderr = child.stderr.take();

    // Store child handle so stop() can kill it cleanly; abort immediately if cancelled.
    let cancelled_child = {
        let Ok(mut g) = inner.lock() else {
            let _ = child.kill();
            let _ = child.wait();
            return;
        };
        if g.generation == generation {
            g.child = Some(child);
            None
        } else {
            Some(child)
        }
    };
    if let Some(mut child) = cancelled_child {
        let _ = child.kill();
        let _ = child.wait();
        return;
    }

    let mut found_url = false;
    let mut last_line: Option<String> = None;

    if let Some(stderr) = stderr {
        let reader = BufReader::new(stderr);
        for line_res in reader.lines() {
            if !is_current_gen(&inner, generation) {
                return;
            }
            let Ok(line) = line_res else {
                break;
            };
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                last_line = Some(trimmed.chars().take(240).collect());
            }
            if !found_url {
                if let Some(public_url) = extract_trycloudflare_url(&line) {
                    found_url = true;
                    let connect_url = format!("{public_url}/?token={token}");
                    if let Ok(mut g) = inner.lock() {
                        if g.generation == generation {
                            g.status = TunnelStatus {
                                state: "running".to_string(),
                                public_url: Some(public_url.clone()),
                                connect_url: Some(connect_url),
                                error: None,
                            };
                            eprintln!("[TUNNEL] Cloudflare Quick Tunnel running at {public_url}");
                        }
                    }
                }
            }
        }
    }

    // Reap child if we still own it.
    let child_opt = inner
        .lock()
        .ok()
        .and_then(|mut g| {
            if g.generation == generation {
                g.child.take()
            } else {
                None
            }
        });
    let exit_desc = if let Some(mut c) = child_opt {
        match c.wait() {
            Ok(status) => format!("exit {status}"),
            Err(err) => format!("wait error: {err}"),
        }
    } else {
        return;
    };

    if is_current_gen(&inner, generation) {
        let detail = match last_line {
            Some(line) => format!("cloudflared exited ({exit_desc}): {line}"),
            None => format!("cloudflared exited ({exit_desc})"),
        };
        set_error(&inner, generation, detail);
    }
}

fn cloudflared_bin_name() -> &'static str {
    if cfg!(windows) {
        "cloudflared.exe"
    } else {
        "cloudflared"
    }
}

fn find_on_path(bin_name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(bin_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn ensure_cloudflared(
    inner: &Arc<Mutex<TunnelInner>>,
    generation: u64,
    bin_dir: Option<&Path>,
) -> Result<Option<PathBuf>, String> {
    let bin_name = cloudflared_bin_name();
    if let Some(found) = find_on_path(bin_name) {
        return Ok(Some(found));
    }

    let target_dir = bin_dir
        .map(Path::to_path_buf)
        .or_else(|| crate::storage::home_dir().map(|h| h.join(".config").join("gtbikevi").join("bin")))
        .ok_or_else(|| "cannot resolve ~/.config/gtbikevi/bin for cloudflared".to_string())?;
    let dest = target_dir.join(bin_name);
    if dest.is_file() {
        return Ok(Some(dest));
    }

    if !cfg!(windows) {
        return Err(
            "cloudflared not found on PATH (automatic download is Windows-only)".to_string(),
        );
    }

    if !is_current_gen(inner, generation) {
        return Ok(None);
    }
    set_state(inner, generation, "installing");
    eprintln!(
        "[TUNNEL] Downloading cloudflared to {}",
        crate::storage::contract_tilde(&dest)
    );

    fs::create_dir_all(&target_dir)
        .map_err(|err| format!("failed to create {}: {err}", target_dir.display()))?;
    let tmp_path = dest.with_file_name(format!("{bin_name}.tmp.{}", std::process::id()));

    let mut curl = Command::new("curl.exe");
    curl.args([
        "-fsSL",
        "--retry",
        "2",
        "--connect-timeout",
        "15",
        "-o",
    ])
    .arg(&tmp_path)
    .arg(CLOUDFLARED_DOWNLOAD_URL)
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        curl.creation_flags(CREATE_NO_WINDOW);
    }

    let output = curl
        .output()
        .map_err(|err| format!("failed to spawn curl.exe: {err}"))?;
    if !output.status.success() {
        let _ = fs::remove_file(&tmp_path);
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "cloudflared download failed (exit {:?}): {}",
            output.status.code(),
            stderr.trim()
        ));
    }

    if !is_current_gen(inner, generation) {
        let _ = fs::remove_file(&tmp_path);
        return Ok(None);
    }

    if let Err(err) = fs::rename(&tmp_path, &dest) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "failed to move {} -> {}: {err}",
            tmp_path.display(),
            dest.display()
        ));
    }

    Ok(Some(dest))
}

/// Extract the first `https://[a-z0-9-]+\.trycloudflare\.com` URL from a `cloudflared` log line.
pub fn extract_trycloudflare_url(line: &str) -> Option<String> {
    const PREFIX: &str = "https://";
    const SUFFIX: &str = ".trycloudflare.com";

    let mut search_from = 0usize;
    while let Some(rel) = line[search_from..].find(PREFIX) {
        let start = search_from + rel;
        let host_start = start + PREFIX.len();
        let rest = &line[host_start..];
        let sub_len = rest
            .bytes()
            .take_while(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
            .count();
        if sub_len > 0 && rest[sub_len..].starts_with(SUFFIX) {
            let sub = &rest[..sub_len];
            let end_rel = sub_len + SUFFIX.len();
            let trailing_ok = rest
                .as_bytes()
                .get(end_rel)
                .map(|b| !b.is_ascii_alphanumeric() && *b != b'-' && *b != b'.')
                .unwrap_or(true);
            if trailing_ok && !sub.starts_with('-') && !sub.ends_with('-') {
                let end = host_start + end_rel;
                return Some(line[start..end].to_string());
            }
        }
        search_from = host_start;
    }
    None
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Generate a 128-bit cryptographically random lowercase hex session token using the OS CSPRNG.
pub fn generate_session_token() -> Result<String, String> {
    let mut buf = [0u8; 16];
    fill_os_random(&mut buf)?;
    Ok(bytes_to_hex(&buf))
}

#[cfg(windows)]
fn fill_os_random(buf: &mut [u8]) -> Result<(), String> {
    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;
    #[link(name = "bcrypt")]
    extern "system" {
        fn BCryptGenRandom(
            h_algorithm: *mut std::ffi::c_void,
            pb_buffer: *mut u8,
            cb_buffer: u32,
            dw_flags: u32,
        ) -> i32;
    }
    let len = u32::try_from(buf.len()).map_err(|_| "random buffer too large".to_string())?;
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            buf.as_mut_ptr(),
            len,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status != 0 {
        return Err(format!("BCryptGenRandom failed with NTSTATUS 0x{status:08x}"));
    }
    Ok(())
}

#[cfg(not(windows))]
fn fill_os_random(buf: &mut [u8]) -> Result<(), String> {
    use std::io::Read;
    let mut f =
        fs::File::open("/dev/urandom").map_err(|err| format!("open /dev/urandom: {err}"))?;
    f.read_exact(buf)
        .map_err(|err| format!("read /dev/urandom: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_trycloudflare_url_from_cloudflared_stderr() {
        let box_line =
            "2026-12-24T12:00:00Z INF |  https://quiet-pine-42ab.trycloudflare.com                            |";
        assert_eq!(
            extract_trycloudflare_url(box_line).as_deref(),
            Some("https://quiet-pine-42ab.trycloudflare.com")
        );

        let with_path = "Your tunnel is ready at https://alpha-beta-gamma.trycloudflare.com/health";
        assert_eq!(
            extract_trycloudflare_url(with_path).as_deref(),
            Some("https://alpha-beta-gamma.trycloudflare.com")
        );

        // Rejects empty subdomain, leading/trailing dashes, uppercase, and lookalike hostnames.
        assert_eq!(
            extract_trycloudflare_url("https://.trycloudflare.com"),
            None
        );
        assert_eq!(
            extract_trycloudflare_url("https://-bad.trycloudflare.com"),
            None
        );
        assert_eq!(
            extract_trycloudflare_url("https://bad-.trycloudflare.com"),
            None
        );
        assert_eq!(
            extract_trycloudflare_url("https://ok-host.trycloudflare.com.evil.example"),
            None
        );
        assert_eq!(
            extract_trycloudflare_url("https://UPPER.trycloudflare.com"),
            None
        );
        assert_eq!(
            extract_trycloudflare_url("INF Requesting new quick Tunnel..."),
            None
        );
    }

    #[test]
    fn generates_unique_128_bit_hex_tokens() {
        let t1 = generate_session_token().expect("token 1");
        let t2 = generate_session_token().expect("token 2");
        assert_eq!(t1.len(), 32);
        assert_eq!(t2.len(), 32);
        assert!(t1.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
        assert_ne!(t1, t2);
    }

    #[test]
    fn tunnel_manager_defaults_off_and_stop_is_idempotent() {
        let mgr = TunnelManager::new();
        assert_eq!(mgr.status(), TunnelStatus::default());
        assert_eq!(mgr.status().state, "off");
        assert!(mgr.active_token().is_none());
        mgr.stop();
        assert_eq!(mgr.status().state, "off");
        assert!(mgr.active_token().is_none());
    }
}
