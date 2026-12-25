#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::ffi::OsString;
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::image::Image;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::window::Color;
use tauri::{AppHandle, Manager, RunEvent, Url, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tokio::sync::oneshot;

#[cfg(has_embedded_asi)]
const EMBEDDED_ASI: Option<&'static [u8]> = Some(include_bytes!(env!("GTBIKEVI_EMBEDDED_ASI")));
#[cfg(not(has_embedded_asi))]
const EMBEDDED_ASI: Option<&'static [u8]> = None;

#[cfg(has_embedded_web)]
mod embedded_web {
    include!(concat!(env!("OUT_DIR"), "/embedded_web.rs"));
}

fn embedded_web_lookup() -> Option<gtbikevi_bridge::EmbeddedAssetLookup> {
    #[cfg(has_embedded_web)]
    {
        Some(embedded_web::lookup)
    }
    #[cfg(not(has_embedded_web))]
    {
        None
    }
}

fn embedded_web_count() -> usize {
    #[cfg(has_embedded_web)]
    {
        embedded_web::EMBEDDED_WEB_COUNT
    }
    #[cfg(not(has_embedded_web))]
    {
        0
    }
}

fn should_run_desktop_gui(args: &[OsString]) -> bool {
    args.is_empty() || (args.len() == 1 && args[0] == "--desktop")
}

#[cfg(windows)]
fn attach_parent_console() {
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(dw_process_id: u32) -> i32;
    }
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

const DEFAULT_WEB_PORT: u16 = 47612;
const BRIDGE_READY_TIMEOUT: Duration = Duration::from_secs(5);
const BRIDGE_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);
const MAIN_WINDOW_LABEL: &str = "main";
const TRAY_OPEN_ID: &str = "open";
const TRAY_QUIT_ID: &str = "quit";

struct BridgeHandle {
    shutdown_tx: Mutex<Option<oneshot::Sender<()>>>,
    done_rx: Mutex<Option<mpsc::Receiver<()>>>,
}

impl BridgeHandle {
    fn start(web_dir: PathBuf) -> anyhow::Result<Arc<Self>> {
        let mut args = gtbikevi_bridge::default_bridge_args();
        args.web_dir = Some(web_dir);

        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let (done_tx, done_rx) = mpsc::sync_channel(1);

        std::thread::Builder::new()
            .name("gtbikevi-bridge".to_string())
            .spawn(move || {
                match tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                {
                    Ok(rt) => {
                        if let Err(err) = rt.block_on(gtbikevi_bridge::run_bridge_with_embedded(
                            args,
                            shutdown_rx,
                            EMBEDDED_ASI,
                            embedded_web_lookup(),
                        )) {
                            eprintln!("[DESKTOP] Embedded bridge exited with error: {err:#}");
                        }
                    }
                    Err(err) => {
                        eprintln!("[DESKTOP] Failed to build Tokio runtime for bridge: {err:#}");
                    }
                }
                let _ = done_tx.send(());
            })?;

        Ok(Arc::new(Self {
            shutdown_tx: Mutex::new(Some(shutdown_tx)),
            done_rx: Mutex::new(Some(done_rx)),
        }))
    }

    fn shutdown(&self, timeout: Duration) {
        let tx = self.shutdown_tx.lock().ok().and_then(|mut g| g.take());
        let Some(tx) = tx else {
            return;
        };
        let _ = tx.send(());

        let rx = self.done_rx.lock().ok().and_then(|mut g| g.take());
        if let Some(rx) = rx {
            let _ = rx.recv_timeout(timeout);
        }
    }
}

fn desktop_url_for_port(port: u16) -> String {
    format!("http://127.0.0.1:{port}/?desktop=1")
}

fn parse_port_from_web_addr(addr: &str) -> Option<u16> {
    let trimmed = addr.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(sock) = trimmed.parse::<SocketAddr>() {
        return (sock.port() > 0).then_some(sock.port());
    }
    let (_, port_str) = trimmed.rsplit_once(':')?;
    let port = port_str.trim().parse::<u16>().ok()?;
    (port > 0).then_some(port)
}

fn extract_web_addr_from_toml(contents: &str) -> Option<String> {
    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // Only read top-level keys before any TOML table section.
        if line.starts_with('[') {
            break;
        }
        let Some((key, rest)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "web_addr" {
            continue;
        }
        let value = rest.trim();
        let quote = value.chars().next()?;
        if quote != '"' && quote != '\'' {
            return None;
        }
        let inner = &value[quote.len_utf8()..];
        let end = inner.find(quote)?;
        let addr = inner[..end].trim();
        return (!addr.is_empty()).then(|| addr.to_string());
    }
    None
}

fn default_config_path() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)?;
    Some(home.join(".config").join("gtbikevi").join("config.toml"))
}

fn resolve_configured_port() -> u16 {
    let Some(cfg_path) = default_config_path() else {
        return DEFAULT_WEB_PORT;
    };
    let Ok(contents) = std::fs::read_to_string(cfg_path) else {
        return DEFAULT_WEB_PORT;
    };
    extract_web_addr_from_toml(&contents)
        .and_then(|addr| parse_port_from_web_addr(&addr))
        .unwrap_or(DEFAULT_WEB_PORT)
}

fn is_web_dir(dir: &Path) -> bool {
    dir.join("index.html").is_file()
}

fn resolve_web_dir_from(exe_path: Option<&Path>, cwd: Option<&Path>) -> PathBuf {
    let exe_dir = exe_path.and_then(Path::parent);

    // 1. Packaged layout: <exe_dir>/web
    if let Some(dir) = exe_dir {
        let candidate = dir.join("web");
        if is_web_dir(&candidate) {
            return candidate;
        }
    }

    // 2. Working directory layout: <cwd>/web
    if let Some(dir) = cwd {
        let candidate = dir.join("web");
        if is_web_dir(&candidate) {
            return candidate;
        }
    }

    // 3. Cargo target layout fallback: <exe_dir>/../../web (target/{debug,release}/GTBikeVI.exe)
    if let Some(root) = exe_dir.and_then(Path::parent).and_then(Path::parent) {
        let candidate = root.join("web");
        if is_web_dir(&candidate) {
            return candidate;
        }
    }

    exe_dir
        .map(|d| d.join("web"))
        .or_else(|| cwd.map(|d| d.join("web")))
        .unwrap_or_else(|| PathBuf::from("web"))
}

fn resolve_web_dir() -> PathBuf {
    let exe = std::env::current_exe().ok();
    let cwd = std::env::current_dir().ok();
    resolve_web_dir_from(exe.as_deref(), cwd.as_deref())
}

fn wait_for_port(port: u16, timeout: Duration) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let deadline = Instant::now() + timeout;
    loop {
        if TcpStream::connect_timeout(&addr, Duration::from_millis(150)).is_ok() {
            return true;
        }
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        let remaining = deadline.saturating_duration_since(now);
        std::thread::sleep(remaining.min(Duration::from_millis(50)));
    }
}

fn restore_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn main() -> anyhow::Result<()> {
    let cli_args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if !should_run_desktop_gui(&cli_args) {
        #[cfg(windows)]
        attach_parent_console();
        return gtbikevi_bridge::run_cli_with_embedded(EMBEDDED_ASI, embedded_web_lookup());
    }

    let port = resolve_configured_port();
    let web_dir = resolve_web_dir();
    eprintln!(
        "[DESKTOP] Embedded assets: web={} files, asi={}",
        embedded_web_count(),
        if EMBEDDED_ASI.is_some() { "yes" } else { "no" },
    );
    let target_url = Url::parse(&desktop_url_for_port(port))?;
    let bridge = BridgeHandle::start(web_dir)?;
    let bridge_for_tray = Arc::clone(&bridge);
    let bridge_for_exit = Arc::clone(&bridge);

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            restore_main_window(app);
        }))
        .setup(move |app| {
            if !wait_for_port(port, BRIDGE_READY_TIMEOUT) {
                eprintln!(
                    "[DESKTOP] Timed out waiting for embedded bridge on 127.0.0.1:{port}; opening window anyway"
                );
            }

            let open_item = MenuItem::with_id(app, TRAY_OPEN_ID, "Open GTBikeVI", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, TRAY_QUIT_ID, "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open_item, &quit_item])?;
            let tray_icon = Image::from_bytes(include_bytes!("../icons/icon.png"))?;

            let bridge_quit = Arc::clone(&bridge_for_tray);
            TrayIconBuilder::new()
                .icon(tray_icon)
                .tooltip("GTBikeVI")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(move |app, event| match event.id().as_ref() {
                    TRAY_OPEN_ID => restore_main_window(app),
                    TRAY_QUIT_ID => {
                        bridge_quit.shutdown(BRIDGE_SHUTDOWN_TIMEOUT);
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        restore_main_window(tray.app_handle());
                    }
                })
                .build(app)?;

            WebviewWindowBuilder::new(app, MAIN_WINDOW_LABEL, WebviewUrl::External(target_url))
                .title("GTBikeVI")
                .inner_size(1480.0, 920.0)
                .min_inner_size(390.0, 640.0)
                .background_color(Color(0x0e, 0x11, 0x16, 0xff))
                .build()?;

            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .build(tauri::generate_context!())?;

    app.run(move |_app_handle, event| {
        if matches!(event, RunEvent::Exit) {
            bridge_for_exit.shutdown(BRIDGE_SHUTDOWN_TIMEOUT);
        }
    });

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "gtbikevi-desktop-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn write_index(web_dir: &Path) {
        std::fs::create_dir_all(web_dir).expect("create web dir");
        std::fs::write(web_dir.join("index.html"), "<!doctype html>").expect("write index.html");
    }

    #[test]
    fn desktop_url_includes_desktop_flag() {
        assert_eq!(
            desktop_url_for_port(47612),
            "http://127.0.0.1:47612/?desktop=1"
        );
        assert_eq!(
            desktop_url_for_port(48000),
            "http://127.0.0.1:48000/?desktop=1"
        );
    }

    #[test]
    fn parses_ports_from_web_addrs() {
        assert_eq!(parse_port_from_web_addr("0.0.0.0:47612"), Some(47612));
        assert_eq!(parse_port_from_web_addr("127.0.0.1:47620"), Some(47620));
        assert_eq!(parse_port_from_web_addr("[::]:49001"), Some(49001));
        assert_eq!(parse_port_from_web_addr("localhost:50000"), Some(50000));
        assert_eq!(parse_port_from_web_addr("0.0.0.0:0"), None);
        assert_eq!(parse_port_from_web_addr("invalid"), None);
        assert_eq!(parse_port_from_web_addr(""), None);
    }

    #[test]
    fn extracts_top_level_web_addr_from_toml() {
        let cfg = r#"
# GTBikeVI config
rider_weight_kg = 75.0
web_addr = "127.0.0.1:47625" # inline comment

[section]
web_addr = "0.0.0.0:9999"
"#;
        assert_eq!(
            extract_web_addr_from_toml(cfg).as_deref(),
            Some("127.0.0.1:47625")
        );

        let single_quoted = "web_addr = '0.0.0.0:47700'\n";
        assert_eq!(
            extract_web_addr_from_toml(single_quoted).as_deref(),
            Some("0.0.0.0:47700")
        );

        let only_section = "[other]\nweb_addr = \"0.0.0.0:12345\"\n";
        assert_eq!(extract_web_addr_from_toml(only_section), None);
    }

    #[test]
    fn resolves_web_dir_in_priority_order() {
        let root = make_temp_dir("web-priority");
        let exe_dir = root.join("target").join("release");
        let exe_path = exe_dir.join("GTBikeVI.exe");
        let cwd = root.join("workdir");
        let repo_web = root.join("web");
        let cwd_web = cwd.join("web");
        let exe_web = exe_dir.join("web");

        write_index(&repo_web);
        // 3. Falls back to repo layout (<exe_dir>/../../web) when exe/web and cwd/web are absent.
        assert_eq!(
            resolve_web_dir_from(Some(&exe_path), Some(&cwd)),
            repo_web
        );

        // 2. Prefers <cwd>/web over repo fallback.
        write_index(&cwd_web);
        assert_eq!(
            resolve_web_dir_from(Some(&exe_path), Some(&cwd)),
            cwd_web
        );

        // 1. Prefers <exe_dir>/web over <cwd>/web and repo fallback.
        write_index(&exe_web);
        assert_eq!(
            resolve_web_dir_from(Some(&exe_path), Some(&cwd)),
            exe_web
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn dispatches_gui_only_for_empty_or_desktop_flag() {
        let os = |items: &[&str]| items.iter().map(OsString::from).collect::<Vec<_>>();
        assert!(should_run_desktop_gui(&os(&[])));
        assert!(should_run_desktop_gui(&os(&["--desktop"])));

        assert!(!should_run_desktop_gui(&os(&["--headless"])));
        assert!(!should_run_desktop_gui(&os(&["--help"])));
        assert!(!should_run_desktop_gui(&os(&["service", "status"])));
        assert!(!should_run_desktop_gui(&os(&["map", "sync"])));
        assert!(!should_run_desktop_gui(&os(&["deploy-plugin"])));
        assert!(!should_run_desktop_gui(&os(&["--mock"])));
        assert!(!should_run_desktop_gui(&os(&["--desktop", "--headless"])));
    }
}
