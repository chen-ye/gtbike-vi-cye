#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::ffi::OsString;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use gtbikevi_bridge::{storage, AutostartBridge};
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::window::Color;
use tauri::{AppHandle, Manager, RunEvent, Url, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_autostart::ManagerExt as _;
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

/// Returns `Some(start_minimized)` for GUI launches, or `None` for CLI/headless mode.
fn parse_gui_launch(args: &[OsString]) -> Option<bool> {
    let mut start_minimized = false;
    for arg in args {
        if arg == "--desktop" {
            continue;
        } else if arg == "--minimized" {
            start_minimized = true;
        } else {
            return None;
        }
    }
    Some(start_minimized)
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

enum BridgeLifecycle {
    Idle,
    Running {
        shutdown_tx: oneshot::Sender<()>,
        done_rx: mpsc::Receiver<()>,
    },
    Stopped,
}

struct BridgeHandle(Mutex<BridgeLifecycle>);

impl BridgeHandle {
    fn new() -> Arc<Self> {
        Arc::new(Self(Mutex::new(BridgeLifecycle::Idle)))
    }

    fn start(
        &self,
        web_dir: PathBuf,
        autostart: Arc<dyn AutostartBridge>,
    ) -> anyhow::Result<mpsc::Receiver<SocketAddr>> {
        let mut args = gtbikevi_bridge::default_bridge_args();
        args.web_dir = Some(web_dir);

        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let (done_tx, done_rx) = mpsc::sync_channel(1);
        let (ready_tx, ready_rx) = oneshot::channel::<SocketAddr>();
        let (bound_tx, bound_rx) = mpsc::sync_channel::<SocketAddr>(1);

        std::thread::Builder::new()
            .name("gtbikevi-bridge".to_string())
            .spawn(move || {
                match tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                {
                    Ok(rt) => {
                        rt.spawn(async move {
                            if let Ok(addr) = ready_rx.await {
                                let _ = bound_tx.send(addr);
                            }
                        });
                        if let Err(err) = rt.block_on(gtbikevi_bridge::run_bridge_with_embedded(
                            args,
                            shutdown_rx,
                            EMBEDDED_ASI,
                            embedded_web_lookup(),
                            Some(autostart),
                            Some(ready_tx),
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

        if let Ok(mut guard) = self.0.lock() {
            *guard = BridgeLifecycle::Running {
                shutdown_tx,
                done_rx,
            };
        }
        Ok(bound_rx)
    }

    fn shutdown(&self, timeout: Duration) {
        let running = self.0.lock().ok().and_then(|mut guard| {
            match std::mem::replace(&mut *guard, BridgeLifecycle::Stopped) {
                BridgeLifecycle::Running {
                    shutdown_tx,
                    done_rx,
                } => Some((shutdown_tx, done_rx)),
                BridgeLifecycle::Idle | BridgeLifecycle::Stopped => None,
            }
        });
        if let Some((shutdown_tx, done_rx)) = running {
            let _ = shutdown_tx.send(());
            let _ = done_rx.recv_timeout(timeout);
        }
    }
}

struct TauriAutostartBridge(AppHandle);

impl AutostartBridge for TauriAutostartBridge {
    fn is_enabled(&self) -> anyhow::Result<bool> {
        self.0
            .autolaunch()
            .is_enabled()
            .map_err(|err| anyhow::anyhow!("failed to query autostart status: {err}"))
    }

    fn set_enabled(&self, enabled: bool) -> anyhow::Result<bool> {
        let mgr = self.0.autolaunch();
        if enabled {
            mgr.enable()
                .map_err(|err| anyhow::anyhow!("failed to enable autostart: {err}"))?;
        } else {
            mgr.disable()
                .map_err(|err| anyhow::anyhow!("failed to disable autostart: {err}"))?;
        }
        mgr.is_enabled()
            .map_err(|err| anyhow::anyhow!("failed to verify autostart status: {err}"))
    }
}

fn desktop_url_for_port(port: u16) -> String {
    format!("http://127.0.0.1:{port}/?desktop=1")
}

fn resolve_configured_port_fallback() -> u16 {
    storage::default_config_path()
        .and_then(|p| storage::load_config(&p).ok().flatten())
        .and_then(|cfg| cfg.web_addr.parse::<SocketAddr>().ok())
        .map(|sock| sock.port())
        .filter(|&port| port > 0)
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

fn restore_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn main() -> anyhow::Result<()> {
    let cli_args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let Some(start_minimized) = parse_gui_launch(&cli_args) else {
        #[cfg(windows)]
        attach_parent_console();
        return gtbikevi_bridge::run_cli_with_embedded(EMBEDDED_ASI, embedded_web_lookup());
    };

    let web_dir = resolve_web_dir();
    eprintln!(
        "[DESKTOP] Embedded assets: web={} files, asi={}, minimized={start_minimized}",
        embedded_web_count(),
        if EMBEDDED_ASI.is_some() { "yes" } else { "no" },
    );
    let bridge = BridgeHandle::new();
    let bridge_for_setup = Arc::clone(&bridge);
    let bridge_for_exit = Arc::clone(&bridge);

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--minimized"]),
        ))
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            restore_main_window(app);
        }))
        .setup(move |app| {
            let autostart: Arc<dyn AutostartBridge> =
                Arc::new(TauriAutostartBridge(app.handle().clone()));
            let bound_rx = bridge_for_setup.start(web_dir, autostart)?;
            let port = match bound_rx.recv_timeout(BRIDGE_READY_TIMEOUT) {
                Ok(addr) => addr.port(),
                Err(_) => {
                    let fallback = resolve_configured_port_fallback();
                    eprintln!(
                        "[DESKTOP] Timed out waiting for embedded bridge bind signal; falling back to 127.0.0.1:{fallback}"
                    );
                    fallback
                }
            };
            let target_url = Url::parse(&desktop_url_for_port(port))?;

            let open_item =
                MenuItem::with_id(app, TRAY_OPEN_ID, "Open GTBikeVI", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, TRAY_QUIT_ID, "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open_item, &quit_item])?;
            let tray_icon = Image::from_bytes(include_bytes!("../icons/icon.png"))?;

            let bridge_quit = Arc::clone(&bridge_for_setup);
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
                .visible(!start_minimized)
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
    fn resolves_web_dir_in_priority_order() {
        let root = make_temp_dir("web-priority");
        let exe_dir = root.join("target").join("release");
        let exe_path = exe_dir.join("GTBikeVI.exe");
        let cwd = root.join("workdir");
        let repo_web = root.join("web");
        let cwd_web = cwd.join("web");
        let exe_web = exe_dir.join("web");

        write_index(&repo_web);
        assert_eq!(
            resolve_web_dir_from(Some(&exe_path), Some(&cwd)),
            repo_web
        );

        write_index(&cwd_web);
        assert_eq!(
            resolve_web_dir_from(Some(&exe_path), Some(&cwd)),
            cwd_web
        );

        write_index(&exe_web);
        assert_eq!(
            resolve_web_dir_from(Some(&exe_path), Some(&cwd)),
            exe_web
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn dispatches_gui_and_minimized_flags_cleanly() {
        let os = |items: &[&str]| items.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(parse_gui_launch(&os(&[])), Some(false));
        assert_eq!(parse_gui_launch(&os(&["--desktop"])), Some(false));
        assert_eq!(parse_gui_launch(&os(&["--minimized"])), Some(true));
        assert_eq!(
            parse_gui_launch(&os(&["--desktop", "--minimized"])),
            Some(true)
        );

        assert_eq!(parse_gui_launch(&os(&["--headless"])), None);
        assert_eq!(parse_gui_launch(&os(&["--help"])), None);
        assert_eq!(parse_gui_launch(&os(&["map", "sync"])), None);
        assert_eq!(parse_gui_launch(&os(&["deploy-plugin"])), None);
        assert_eq!(parse_gui_launch(&os(&["--mock"])), None);
        assert_eq!(parse_gui_launch(&os(&["--desktop", "--headless"])), None);
    }
}
