//! Native Windows per-user service management (Task Scheduler) and Tailscale Serve CLI.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context};
use clap::{Args as ClapArgs, Subcommand};

use crate::storage;

pub const TASK_NAME: &str = "GTBikeVI-Bridge";

#[derive(Subcommand, Debug)]
pub enum ServiceAction {
    /// Register GTBikeVI-Bridge as a per-user Windows Scheduled Task (AtLogon, hidden console)
    Install(InstallArgs),
    /// Stop and remove the GTBikeVI-Bridge Scheduled Task (and optional Tailscale Serve rule)
    Uninstall(UninstallArgs),
    /// Show Scheduled Task state, running PIDs, config/session paths, and Tailscale Serve status
    Status,
}

#[derive(ClapArgs, Debug, Clone)]
pub struct InstallArgs {
    /// Print planned commands and paths without modifying Windows Task Scheduler or Tailscale
    #[arg(long)]
    pub dry_run: bool,
    /// Optional explicit path to config.toml
    #[arg(long)]
    pub config: Option<PathBuf>,
    /// Web UI bind address (e.g. 0.0.0.0:47612)
    #[arg(long)]
    pub web_addr: Option<String>,
    /// Optional explicit path to the `web/` static UI directory
    #[arg(long)]
    pub web_dir: Option<PathBuf>,
    /// Expose the bridge Web UI via `tailscale serve --bg --https=<port>`
    #[arg(long, conflicts_with = "tailscale_service")]
    pub tailscale_port: Option<u16>,
    /// Expose the bridge Web UI via `tailscale serve --service=<svc:name> --https=443`
    #[arg(long, conflicts_with = "tailscale_port")]
    pub tailscale_service: Option<String>,
}

#[derive(ClapArgs, Debug, Clone)]
pub struct UninstallArgs {
    /// Print planned commands without modifying Windows Task Scheduler or Tailscale
    #[arg(long)]
    pub dry_run: bool,
    /// Optional Tailscale service name to clear (e.g. svc:gtbikevi)
    #[arg(long, conflicts_with = "tailscale_port")]
    pub tailscale_service: Option<String>,
    /// Optional Tailscale HTTPS serve port to turn off
    #[arg(long, conflicts_with = "tailscale_service")]
    pub tailscale_port: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServicePlan {
    pub exe_path: PathBuf,
    pub working_dir: PathBuf,
    pub web_dir: PathBuf,
    pub config_path: Option<PathBuf>,
    pub web_addr: String,
    pub web_port: u16,
    pub conhost_args: String,
    pub register_ps_script: String,
    pub start_ps_script: String,
    pub tailscale_args: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UninstallPlan {
    pub remove_ps_script: String,
    pub tailscale_args: Option<Vec<String>>,
}

pub fn parse_web_port(web_addr: &str) -> u16 {
    if let Ok(sock) = web_addr.parse::<SocketAddr>() {
        return sock.port();
    }
    web_addr
        .rsplit(':')
        .next()
        .and_then(|p| p.parse::<u16>().ok())
        .unwrap_or(47612)
}

pub fn resolve_working_dir(exe_path: &Path) -> PathBuf {
    if let Some(root) = exe_path
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
    {
        if root.join("web").join("index.html").is_file() {
            return root.to_path_buf();
        }
    }
    exe_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn normalize_cli_path(raw: &Path) -> PathBuf {
    let expanded = storage::expand_tilde(&raw.to_string_lossy());
    if expanded.is_absolute() {
        expanded
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(&expanded))
            .unwrap_or(expanded)
    }
}

pub fn resolve_service_web_dir(explicit: Option<&Path>, working_dir: &Path) -> PathBuf {
    if let Some(dir) = explicit {
        return normalize_cli_path(dir);
    }
    let candidate = working_dir.join("web");
    if candidate.join("index.html").is_file() {
        return candidate;
    }
    let cwd_web = PathBuf::from("web");
    if cwd_web.join("index.html").is_file() {
        return std::fs::canonicalize(&cwd_web).unwrap_or(cwd_web);
    }
    candidate
}

fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// Quote a single command-line argument according to Win32 `CommandLineToArgvW` rules.
fn cmd_quote(s: &str) -> String {
    if !s.is_empty() && !s.contains([' ', '\t', '"']) {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in s.chars() {
        if ch == '\\' {
            backslashes += 1;
        } else if ch == '"' {
            for _ in 0..(backslashes * 2 + 1) {
                out.push('\\');
            }
            out.push('"');
            backslashes = 0;
        } else {
            for _ in 0..backslashes {
                out.push('\\');
            }
            backslashes = 0;
            out.push(ch);
        }
    }
    // Double trailing backslashes so they do not escape the closing quote.
    for _ in 0..(backslashes * 2) {
        out.push('\\');
    }
    out.push('"');
    out
}

pub fn exe_requires_headless_flag(exe_path: &Path) -> bool {
    exe_path
        .file_stem()
        .and_then(|s| s.to_str())
        .is_some_and(|stem| stem.eq_ignore_ascii_case("gtbikevi"))
}

pub fn build_install_plan(
    args: &InstallArgs,
    exe_path: &Path,
    default_web_addr: &str,
    default_config: Option<&Path>,
) -> ServicePlan {
    let working_dir = resolve_working_dir(exe_path);
    let web_dir = resolve_service_web_dir(args.web_dir.as_deref(), &working_dir);
    let web_addr = args
        .web_addr
        .clone()
        .unwrap_or_else(|| default_web_addr.to_string());
    let web_port = parse_web_port(&web_addr);
    let config_path = args
        .config
        .as_deref()
        .map(normalize_cli_path)
        .or_else(|| default_config.map(Path::to_path_buf));

    let mut bridge_argv = vec![cmd_quote(&exe_path.to_string_lossy())];
    if exe_requires_headless_flag(exe_path) {
        bridge_argv.push("--headless".to_string());
    }
    bridge_argv.push("--web-dir".to_string());
    bridge_argv.push(cmd_quote(&web_dir.to_string_lossy()));
    if let Some(ref cfg) = config_path {
        bridge_argv.push("--config".to_string());
        bridge_argv.push(cmd_quote(&cfg.to_string_lossy()));
    }
    if let Some(ref addr) = args.web_addr {
        bridge_argv.push("--web-addr".to_string());
        bridge_argv.push(cmd_quote(addr));
    }

    let conhost_args = format!("--headless {}", bridge_argv.join(" "));
    let conhost_exe = r"C:\Windows\System32\conhost.exe";
    let work_dir_str = working_dir.to_string_lossy();

    let register_ps_script = format!(
        "$user = [System.Security.Principal.WindowsIdentity]::GetCurrent().Name; \
$action = New-ScheduledTaskAction -Execute {exec} -Argument {arg} -WorkingDirectory {cwd}; \
$trigger = New-ScheduledTaskTrigger -AtLogOn -User $user; \
$settings = New-ScheduledTaskSettingsSet -ExecutionTimeLimit ([TimeSpan]::Zero) -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -MultipleInstances IgnoreNew; \
$principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Limited; \
Register-ScheduledTask -TaskName {task} -Action $action -Trigger $trigger -Settings $settings -Principal $principal -Force | Out-Null",
        exec = ps_quote(conhost_exe),
        arg = ps_quote(&conhost_args),
        cwd = ps_quote(&work_dir_str),
        task = ps_quote(TASK_NAME),
    );

    let start_ps_script = format!(
        "Stop-ScheduledTask -TaskName {task} -ErrorAction SilentlyContinue; \
Start-Sleep -Milliseconds 300; \
Start-ScheduledTask -TaskName {task}",
        task = ps_quote(TASK_NAME),
    );

    let tailscale_args = if let Some(ref svc) = args.tailscale_service {
        Some(vec![
            "serve".to_string(),
            format!("--service={svc}"),
            "--https=443".to_string(),
            "--yes".to_string(),
            format!("http://127.0.0.1:{web_port}"),
        ])
    } else {
        args.tailscale_port.map(|ts_port| {
            vec![
                "serve".to_string(),
                "--bg".to_string(),
                format!("--https={ts_port}"),
                "--yes".to_string(),
                format!("http://127.0.0.1:{web_port}"),
            ]
        })
    };

    ServicePlan {
        exe_path: exe_path.to_path_buf(),
        working_dir,
        web_dir,
        config_path,
        web_addr,
        web_port,
        conhost_args,
        register_ps_script,
        start_ps_script,
        tailscale_args,
    }
}

pub fn build_uninstall_plan(args: &UninstallArgs) -> UninstallPlan {
    let remove_ps_script = format!(
        "$t = Get-ScheduledTask -TaskName {task} -ErrorAction SilentlyContinue; \
if ($t) {{ Stop-ScheduledTask -TaskName {task} -ErrorAction SilentlyContinue; Unregister-ScheduledTask -TaskName {task} -Confirm:$false }} else {{ Write-Output 'Task not registered' }}",
        task = ps_quote(TASK_NAME),
    );

    let tailscale_args = if let Some(ref svc) = args.tailscale_service {
        Some(vec![
            "serve".to_string(),
            "clear".to_string(),
            svc.clone(),
        ])
    } else {
        args.tailscale_port.map(|ts_port| {
            vec![
                "serve".to_string(),
                format!("--https={ts_port}"),
                "off".to_string(),
            ]
        })
    };

    UninstallPlan {
        remove_ps_script,
        tailscale_args,
    }
}

pub fn run_service_command(action: ServiceAction) -> anyhow::Result<()> {
    match action {
        ServiceAction::Install(args) => run_install(args),
        ServiceAction::Uninstall(args) => run_uninstall(args),
        ServiceAction::Status => run_status(),
    }
}

fn run_install(args: InstallArgs) -> anyhow::Result<()> {
    let exe_path = std::env::current_exe().context("failed to resolve current executable path")?;
    let default_cfg_path = storage::default_config_path();
    let effective_cfg_path = args
        .config
        .as_deref()
        .map(normalize_cli_path)
        .or_else(|| default_cfg_path.clone());
    let default_web_addr = effective_cfg_path
        .as_deref()
        .and_then(|p| storage::load_config(p).ok().flatten())
        .map(|c| c.web_addr)
        .unwrap_or_else(|| storage::DEFAULT_WEB_ADDR.to_string());

    let plan = build_install_plan(
        &args,
        &exe_path,
        &default_web_addr,
        effective_cfg_path.as_deref(),
    );

    if args.dry_run {
        println!("[DRY-RUN] Task name:    {TASK_NAME}");
        println!("[DRY-RUN] Executable:   {}", plan.exe_path.display());
        println!("[DRY-RUN] Working dir:  {}", plan.working_dir.display());
        println!("[DRY-RUN] Web dir:      {}", plan.web_dir.display());
        println!("[DRY-RUN] Web addr:     {}", plan.web_addr);
        if let Some(ref cfg) = plan.config_path {
            println!("[DRY-RUN] Config path:  {}", storage::contract_tilde(cfg));
        }
        println!("[DRY-RUN] Hidden launch: C:\\Windows\\System32\\conhost.exe {}", plan.conhost_args);
        println!(
            "[DRY-RUN] Register command:\n  powershell -NoProfile -NonInteractive -Command \"{}\"",
            plan.register_ps_script
        );
        println!(
            "[DRY-RUN] Start command:\n  powershell -NoProfile -NonInteractive -Command \"{}\"",
            plan.start_ps_script
        );
        if let Some(ref ts) = plan.tailscale_args {
            println!("[DRY-RUN] Tailscale command:\n  tailscale {}", ts.join(" "));
        }
        return Ok(());
    }

    #[cfg(not(windows))]
    {
        bail!("native service management is only supported on Windows");
    }

    #[cfg(windows)]
    {
        run_powershell(&plan.register_ps_script)
            .context("failed to register GTBikeVI-Bridge scheduled task")?;
        println!("[SERVICE] Registered scheduled task '{TASK_NAME}'.");

        run_powershell(&plan.start_ps_script)
            .context("failed to start GTBikeVI-Bridge scheduled task")?;
        println!("[SERVICE] Started scheduled task '{TASK_NAME}'.");

        if let Some(ref ts_args) = plan.tailscale_args {
            println!("[SERVICE] Running: tailscale {}", ts_args.join(" "));
            let output = Command::new("tailscale")
                .args(ts_args)
                .output()
                .context("failed to invoke tailscale CLI (is Tailscale installed and on PATH?)")?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                let stdout = String::from_utf8_lossy(&output.stdout);
                let combined = format!("{stdout}\n{stderr}");
                let hint = if args.tailscale_service.is_some()
                    || combined.to_ascii_lowercase().contains("tag")
                {
                    "\nHint: Tailscale Services (--service=svc:...) require defining the service in your tailnet admin console and tagging this node (e.g. tag:...). As a zero-tag alternative, try `--tailscale-port 8443`."
                } else {
                    ""
                };
                bail!(
                    "tailscale serve failed (exit {:?}): {}{hint}",
                    output.status.code(),
                    combined.trim()
                );
            }
            println!("[SERVICE] Tailscale Serve configured.");
            match Command::new("tailscale").args(["serve", "status"]).output() {
                Ok(status_out) => {
                    let status_text = format!(
                        "{}{}",
                        String::from_utf8_lossy(&status_out.stdout),
                        String::from_utf8_lossy(&status_out.stderr)
                    );
                    let trimmed = status_text.trim();
                    if !trimmed.is_empty() {
                        println!("[SERVICE] Active Tailscale Serve status:\n{trimmed}");
                    }
                }
                Err(err) => {
                    eprintln!("[SERVICE] Warning: could not query `tailscale serve status`: {err}");
                }
            }
            if let Some(ref svc) = args.tailscale_service {
                println!(
                    "[SERVICE] Note: if this machine is a new host for {svc}, approve it in the Tailscale admin console Services page (unless auto-approved by your tailnet ACLs)."
                );
            }
        }
        Ok(())
    }
}

fn run_uninstall(args: UninstallArgs) -> anyhow::Result<()> {
    let plan = build_uninstall_plan(&args);

    if args.dry_run {
        println!("[DRY-RUN] Task name: {TASK_NAME}");
        println!(
            "[DRY-RUN] Remove command:\n  powershell -NoProfile -NonInteractive -Command \"{}\"",
            plan.remove_ps_script
        );
        if let Some(ref ts) = plan.tailscale_args {
            println!("[DRY-RUN] Tailscale cleanup:\n  tailscale {}", ts.join(" "));
        }
        return Ok(());
    }

    #[cfg(not(windows))]
    {
        bail!("native service management is only supported on Windows");
    }

    #[cfg(windows)]
    {
        let out = run_powershell(&plan.remove_ps_script)
            .context("failed to remove GTBikeVI-Bridge scheduled task")?;
        if !out.trim().is_empty() {
            println!("[SERVICE] {}", out.trim());
        } else {
            println!("[SERVICE] Removed scheduled task '{TASK_NAME}'.");
        }

        if let Some(ref ts_args) = plan.tailscale_args {
            println!("[SERVICE] Running: tailscale {}", ts_args.join(" "));
            let output = Command::new("tailscale")
                .args(ts_args)
                .output()
                .context("failed to invoke tailscale CLI")?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                let stdout = String::from_utf8_lossy(&output.stdout);
                eprintln!(
                    "[SERVICE] Warning: tailscale cleanup exited {:?}: {}",
                    output.status.code(),
                    format!("{stdout} {stderr}").trim()
                );
            }
        }
        Ok(())
    }
}

fn run_status() -> anyhow::Result<()> {
    println!("=== GTBikeVI Bridge Service Status ===");

    #[cfg(windows)]
    {
        let task_script = format!(
            "$t = Get-ScheduledTask -TaskName {task} -ErrorAction SilentlyContinue; \
if ($t) {{ \
  $i = Get-ScheduledTaskInfo -TaskName {task} -ErrorAction SilentlyContinue; \
  Write-Output (\"registered (state=\" + $t.State + \", last_result=\" + $i.LastTaskResult + \", last_run=\" + $i.LastRunTime + \")\") \
}} else {{ \
  Write-Output 'not registered' \
}}",
            task = ps_quote(TASK_NAME),
        );
        match run_powershell(&task_script) {
            Ok(out) => println!("Task {TASK_NAME}: {}", out.trim()),
            Err(err) => println!("Task {TASK_NAME}: error ({err})"),
        }

        let proc_script = "$p = Get-Process -Name gtbikevi-bridge,GTBikeVI -ErrorAction SilentlyContinue; \
if ($p) { ($p | ForEach-Object { $_.Name + '(' + $_.Id + ')' }) -join ', ' } else { 'none' }";
        match run_powershell(proc_script) {
            Ok(out) => println!("Running PIDs: {}", out.trim()),
            Err(err) => println!("Running PIDs: error ({err})"),
        }
    }

    #[cfg(not(windows))]
    {
        println!("Task {TASK_NAME}: unsupported on this platform");
    }

    if let Some(cfg_path) = storage::default_config_path() {
        let meta = std::fs::metadata(&cfg_path)
            .map(|m| format!("exists ({} B)", m.len()))
            .unwrap_or_else(|_| "absent".to_string());
        println!("Config file:  {} [{meta}]", storage::contract_tilde(&cfg_path));
    } else {
        println!("Config file:  <no home directory>");
    }

    if let Some(sess_path) = storage::default_session_path() {
        let meta = std::fs::metadata(&sess_path)
            .map(|m| format!("exists ({} B)", m.len()))
            .unwrap_or_else(|_| "absent".to_string());
        println!(
            "Session file: {} [{meta}]",
            storage::contract_tilde(&sess_path)
        );
    } else {
        println!("Session file: <no home directory>");
    }

    match Command::new("tailscale").args(["serve", "status"]).output() {
        Ok(out) => {
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            let trimmed = text.trim();
            if trimmed.is_empty() {
                println!("Tailscale Serve: (no output, exit {:?})", out.status.code());
            } else {
                println!("Tailscale Serve:\n{trimmed}");
            }
        }
        Err(err) => println!("Tailscale Serve: unavailable ({err})"),
    }

    Ok(())
}

#[cfg(windows)]
fn run_powershell(script: &str) -> anyhow::Result<String> {
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .context("failed to spawn powershell.exe")?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(
            "PowerShell exited {:?}: {}",
            output.status.code(),
            stderr.trim()
        );
    }
    Ok(stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_web_port_handles_ipv4_ipv6_and_fallback() {
        assert_eq!(parse_web_port("0.0.0.0:47612"), 47612);
        assert_eq!(parse_web_port("127.0.0.1:48000"), 48000);
        assert_eq!(parse_web_port("[::1]:49123"), 49123);
        assert_eq!(parse_web_port("invalid"), 47612);
    }

    #[test]
    fn install_plan_with_tailscale_port_generates_expected_commands() {
        let args = InstallArgs {
            dry_run: true,
            config: Some(PathBuf::from("~/.config/gtbikevi/config.toml")),
            web_addr: Some("127.0.0.1:47615".to_string()),
            web_dir: Some(PathBuf::from(r"V:\Projects\GTBikeVI\web")),
            tailscale_port: Some(8443),
            tailscale_service: None,
        };
        let exe = Path::new(r"V:\Projects\GTBikeVI\target\release\gtbikevi-bridge.exe");
        let plan = build_install_plan(&args, exe, "0.0.0.0:47612", None);

        assert_eq!(plan.web_port, 47615);
        assert!(plan.conhost_args.starts_with("--headless "));
        assert!(plan.conhost_args.contains("--web-dir"));
        assert!(plan.conhost_args.contains("--config"));
        assert!(plan.conhost_args.contains("--web-addr 127.0.0.1:47615"));

        // Task Scheduler invariants: no 72h kill, restarts, battery-safe, Interactive AtLogOn scoped to current user.
        let ps = &plan.register_ps_script;
        assert!(ps.contains("$user = [System.Security.Principal.WindowsIdentity]::GetCurrent().Name;"));
        assert!(ps.contains("ExecutionTimeLimit ([TimeSpan]::Zero)"));
        assert!(ps.contains("-RestartCount 3"));
        assert!(ps.contains("-RestartInterval (New-TimeSpan -Minutes 1)"));
        assert!(ps.contains("-AllowStartIfOnBatteries"));
        assert!(ps.contains("-DontStopIfGoingOnBatteries"));
        assert!(ps.contains("-MultipleInstances IgnoreNew"));
        assert!(ps.contains("-LogonType Interactive"));
        assert!(ps.contains("-UserId $user"));
        assert!(ps.contains("-AtLogOn -User $user"));
        assert!(ps.contains("conhost.exe"));

        // Re-install restarts cleanly instead of leaving an old process alive under IgnoreNew.
        let stop_idx = plan.start_ps_script.find("Stop-ScheduledTask").unwrap();
        let start_idx = plan.start_ps_script.find("Start-ScheduledTask").unwrap();
        assert!(stop_idx < start_idx);

        assert_eq!(
            plan.tailscale_args,
            Some(vec![
                "serve".to_string(),
                "--bg".to_string(),
                "--https=8443".to_string(),
                "--yes".to_string(),
                "http://127.0.0.1:47615".to_string(),
            ])
        );
    }

    #[test]
    fn install_plan_with_tailscale_service_uses_service_flag() {
        let args = InstallArgs {
            dry_run: true,
            config: None,
            web_addr: None,
            web_dir: Some(PathBuf::from(r"V:\Projects\GTBikeVI\web")),
            tailscale_port: None,
            tailscale_service: Some("svc:gtbikevi".to_string()),
        };
        let exe = Path::new(r"V:\Projects\GTBikeVI\target\release\gtbikevi-bridge.exe");
        let default_cfg = Path::new(r"C:\Users\Rider\.config\gtbikevi\config.toml");
        let plan = build_install_plan(&args, exe, "0.0.0.0:47612", Some(default_cfg));

        assert_eq!(plan.web_port, 47612);
        assert_eq!(
            plan.tailscale_args,
            Some(vec![
                "serve".to_string(),
                "--service=svc:gtbikevi".to_string(),
                "--https=443".to_string(),
                "--yes".to_string(),
                "http://127.0.0.1:47612".to_string(),
            ])
        );
        assert!(plan.conhost_args.contains(r"C:\Users\Rider\.config\gtbikevi\config.toml"));
    }

    #[test]
    fn uninstall_plan_generates_task_removal_and_tailscale_cleanup() {
        let svc_plan = build_uninstall_plan(&UninstallArgs {
            dry_run: true,
            tailscale_service: Some("svc:gtbikevi".to_string()),
            tailscale_port: None,
        });
        assert!(svc_plan.remove_ps_script.contains("Stop-ScheduledTask"));
        assert!(svc_plan.remove_ps_script.contains("Unregister-ScheduledTask"));
        assert_eq!(
            svc_plan.tailscale_args,
            Some(vec![
                "serve".to_string(),
                "clear".to_string(),
                "svc:gtbikevi".to_string(),
            ])
        );

        let port_plan = build_uninstall_plan(&UninstallArgs {
            dry_run: true,
            tailscale_service: None,
            tailscale_port: Some(8443),
        });
        assert_eq!(
            port_plan.tailscale_args,
            Some(vec![
                "serve".to_string(),
                "--https=8443".to_string(),
                "off".to_string(),
            ])
        );
    }

    #[test]
    fn cmd_quote_doubles_trailing_backslashes_and_escapes_quotes() {
        assert_eq!(cmd_quote(r"V:\GTBikeVI\web"), r"V:\GTBikeVI\web");
        assert_eq!(
            cmd_quote(r"V:\My Projects\GTBikeVI\"),
            r#""V:\My Projects\GTBikeVI\\""#
        );
        assert_eq!(cmd_quote(r"V:\My Dir\\"), r#""V:\My Dir\\\\""#);
        assert_eq!(cmd_quote(r#"a\b\"c d\"#), r#""a\b\\\"c d\\""#);
        assert_eq!(cmd_quote(""), r#""""#);
    }

    #[test]
    fn resolve_service_web_dir_absolutizes_relative_explicit_path() {
        let cwd = std::env::current_dir().unwrap();
        let resolved = resolve_service_web_dir(Some(Path::new("web")), &cwd);
        assert!(resolved.is_absolute());
        assert_eq!(resolved, cwd.join("web"));
    }

    #[test]
    fn install_plan_adds_headless_only_for_unified_gtbikevi_exe() {
        let args = InstallArgs {
            dry_run: true,
            config: None,
            web_addr: Some("0.0.0.0:47612".to_string()),
            web_dir: Some(PathBuf::from(r"V:\Projects\GTBikeVI\web")),
            tailscale_port: None,
            tailscale_service: None,
        };

        let bridge_exe = Path::new(r"V:\Projects\GTBikeVI\target\release\gtbikevi-bridge.exe");
        assert!(!exe_requires_headless_flag(bridge_exe));
        let bridge_plan = build_install_plan(&args, bridge_exe, "0.0.0.0:47612", None);
        assert_eq!(
            bridge_plan.conhost_args,
            r"--headless V:\Projects\GTBikeVI\target\release\gtbikevi-bridge.exe --web-dir V:\Projects\GTBikeVI\web --web-addr 0.0.0.0:47612"
        );

        let unified_exe = Path::new(r"C:\Program Files\GTBikeVI\GTBikeVI.exe");
        assert!(exe_requires_headless_flag(unified_exe));
        let unified_plan = build_install_plan(&args, unified_exe, "0.0.0.0:47612", None);
        assert!(
            unified_plan
                .conhost_args
                .starts_with(r#"--headless "C:\Program Files\GTBikeVI\GTBikeVI.exe" --headless --web-dir "#),
            "unexpected conhost_args: {}",
            unified_plan.conhost_args
        );

        assert!(exe_requires_headless_flag(Path::new(r"C:\tmp\gtbikevi.exe")));
        assert!(exe_requires_headless_flag(Path::new("/usr/local/bin/GTBikeVI")));
        assert!(!exe_requires_headless_flag(Path::new(r"C:\tmp\gtbikevi-bridge.exe")));
    }
}
