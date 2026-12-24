# GTBikeVI

Ride a Bluetooth smart trainer, heart rate monitor, and Elite Sterzo Smart steering plate across Leonida in GTA VI (under VODKA and ViceHook).

GTBikeVI ships as:
- **Desktop app (`GTBikeVI.exe`).** Native Windows app with a system tray and the bridge built in, so no separate browser window or terminal is needed. It hides Web Bluetooth controls and uses native Windows BLE directly.
- **Bridge daemon (`gtbikevi-bridge.exe`).** Optional headless CLI and Windows service for Bluetooth sensors, cycling physics, routes, GPX recording, and the companion web UI.
- **Game plugin (`GTBikeVI.asi`).** Drives the bicycle and draws the in-game bike computer inside GTA VI.

![GTBikeVI live in GTA VI](docs/assets/gtbikevi-ingame.jpg)

## What it does

- Converts trainer watts into in-game bicycle speed using road grade, live wind, and road surface rolling resistance (asphalt, dirt, gravel, grass, mud, sand).
- Sends real road gradients back to FTMS smart trainers and drops resistance to `0%` if game telemetry stops.
- Renders an in-game bike computer overlay (with four display densities, auto-hiding when you dismount) and serves a browser cockpit for PC, tablet, or phone.
- Plans and follows snap-to-road Leonida routes, persists in-progress rides across crashes, and exports GPX 1.1 files with power, cadence, and heart rate.

<table>
  <tr>
    <td width="77%"><img src="docs/assets/gtbikevi-ride-desktop.jpg" alt="GTBikeVI ride cockpit on desktop" /></td>
    <td width="23%"><img src="docs/assets/gtbikevi-ride-mobile.jpg" alt="GTBikeVI ride cockpit on mobile" /></td>
  </tr>
</table>

## Quick start

### Prerequisites

- GTA VI running under VODKA (if launching through AmericasLauncher, set `LARP_NO_MODS=0`)
- [ViceHook](https://github.com/0x000NULL/vicehook/releases) installed in VODKA's `mods\` folder
- [Rust toolchain](https://rustup.rs/) (`cargo`) and [Bun](https://bun.sh/) (or Node.js) for building from source, or download a prebuilt zip from [GitHub Releases](https://github.com/chen-ye/gtbike-vi-cye/releases/latest)

### 1. Build and deploy

Build both binaries in release mode and copy `GTBikeVI.asi` into VODKA's `mods\` folder:

```powershell
.\scripts\deploy-vodka.ps1

# If your VODKA mods folder is in a custom location:
.\scripts\deploy-vodka.ps1 -ModsDir "D:\path\to\vodka\mods"
```

Or build and copy manually:

```powershell
cargo build --release -p gtbikevi-plugin -p gtbikevi-bridge -p gtbikevi-desktop
cd web && bun install   # or: npm install
```

Then copy `target\release\gtbikevi_plugin.dll` to `<vodka>\mods\GTBikeVI.asi`.

### 2. Start the desktop app or bridge

For most setups, launch the native desktop app (`target\release\GTBikeVI.exe`, or from the release zip): it embeds the bridge in-process, stays in the system tray when closed, drops trainer grade to `0%` on quit, and uses native Windows BLE directly (hiding Web Bluetooth controls).

If you prefer a headless daemon or Windows logon service instead:

```powershell
# Install as a per-user Windows background service that starts at logon
.\target\release\gtbikevi-bridge.exe service install

# Or run in a foreground terminal (handy for development)
.\target\release\gtbikevi-bridge.exe
```

#### Remote phone access

Open `#settings` and start the built-in Cloudflare Quick Tunnel to get a scannable QR code protected by a per-session token (one click, no account needed).

Browsers restrict Web Bluetooth to `localhost` or HTTPS origins. If you prefer your own HTTPS reverse proxy or tunnel (such as Caddy, nginx, Cloudflare Tunnel, or Tailscale Serve), point it at port `47612`. If you already use Tailscale, `service install` also supports `--tailscale-port 8443` or `--tailscale-service svc:gtbikevi` (which requires tagging the host node and defining the service in your Tailscale admin console).

### 3. Ride

1. Launch `GTBikeVI.exe`, or open `http://127.0.0.1:47612` in a browser (or scan the QR code from `#settings` on a phone or tablet).
2. On a fresh install without `config.toml`, complete the Rider Setup screen (units, rider weight, and FTP).
3. Launch GTA VI.
4. Press `F11` in game (or open `Menu` -> `Respawn Bike` in `#ride`) to mount a bicycle, then pedal.

## Riding guide

### Connecting sensors

GTBikeVI supports FTMS smart trainers (`0x1826`), heart rate monitors (`0x180D`), and the Elite Sterzo Smart. Pair any sensor from `#settings` in three ways:

- **Native Windows BLE.** Auto-connects or lets you scan and pick devices on the Windows host.
- **Web Bluetooth.** Pairs directly from Chrome or Edge on your PC, tablet, or phone (requires `localhost` or HTTPS). When multiple tabs or devices connect, the bridge coordinates ownership cleanly.
- **Mock sliders.** Built into `#settings` for testing power, cadence, heart rate, steering, or grade without hardware.

Reading precedence per sensor:

```text
Mock > Web Bluetooth > Native BLE > (HRM only: FTMS inline HR)
```

If a physical trainer stays connected over Bluetooth while you switch FTMS to mock mode (or if GTA VI stops sending telemetry for more than `1000 ms`), the bridge forces the real trainer to `0%` grade so simulated hills or stale data do not clamp down on physical resistance.

### Controls and in-game hotkeys

| Key | Action |
|---|---|
| `F11` | Spawn selected bicycle (`tribike`, `scorcher`, `erode`, `cruiser`, `bmx`) and mount |
| `F12` | Toggle GTBikeVI physics and steering override on or off |
| `[` | Cycle bicycle model |
| `]` | Toggle autopilot on or off (requires override on) |
| `\` | Cycle in-game HUD mode (`Full`, `Compact`, `Minimal`, `Off`) |

GTBikeVI leaves `F1`–`F3` and `F5`–`F10` unbound because VODKA uses them. `F4` opens ViceMenu, and `Insert` hot-reloads ViceHook plugins.

#### Autopilot modes

Pick an autopilot mode in `#settings`, then toggle it with `]` or `Autosteer` in `#ride`:

- **Native AI (`native_ai`, default).** Uses GTA VI's driving AI (`TASK_VEHICLE_DRIVE_TO_COORD` on an active route or map waypoint, `TASK_VEHICLE_DRIVE_WANDER` otherwise) with driving style `0x023C` so the bike steers, leans, and routes around traffic while speed tracks your watts.
- **Road Follower (`road_follower`).** Probes nearby road nodes at 10 Hz for local steering bias, with corner speed capping and live Sterzo override above `8%` steering input.

#### Steering and calibration

Native steer bias (`VEHICLE::SET_VEHICLE_STEER_BIAS`) works out of the box after a plugin hot-reload. Tune steering feel in `#settings` with Deadband (`0–15°`, default `1.5°`), Scale (`0.1–3.0×`, default `1.0×`), Invert, and Zero Center.

### Building and riding routes

Open `#routes` to plan rides across Leonida:

<table>
  <tr>
    <td width="77%"><img src="docs/assets/gtbikevi-routes-desktop.jpg" alt="GTBikeVI Leonida route builder and Roads surface overlay on desktop" /></td>
    <td width="23%"><img src="docs/assets/gtbikevi-routes-mobile.jpg" alt="GTBikeVI Leonida route builder and Roads surface overlay on mobile" /></td>
  </tr>
</table>

- Click the map to drop anchors, drag pins to reposition them, or drag any route leg to pull a detour.
- Toggle `Roads` to overlay the Leonida road graph color-coded by surface class (highway, paved, dirt, tunnel, and rail).
- Toggle `Loop` or `Reverse`, inspect the elevation profile and surface mix, and click `Start` to stream turn-by-turn targets and a minimap pin into GTA VI.
- Import `.gpx` tracks, export saved routes as GPX 1.1, or turn your current ride trail into a saved route.

#### Leonida road graph and surface data

`gtbikevi-bridge.exe` stores Leonida road graph, curved shape, region, and tile metadata files in `~/.config/gtbikevi/leonida-map/` to power A\* road snapping. There are no silent first-boot network requests: when those files are missing, `#routes` prompts you inline to download them. Refresh them manually at any time with `gtbikevi-bridge.exe map sync --force`.

Only `road-meta.json` (for the `Roads` surface overlay and route surface mix) is an optional local build step using [`vicerpf`](https://github.com/0x000NULL/vicerpf/releases). Both `--game-dir` and `--vicerpf` auto-detect on Windows (pass `--game-dir` / `GTAVI_DIR` or `--vicerpf` / `VICERPF` if auto-detection misses):

```powershell
uv run python scripts/build-road-meta.py --validate
uv run python scripts/build-road-meta.py --validate-only
```

## Configuration, persistence, and CLI reference

### Persistence layout

- **`~/.config/gtbikevi/config.toml`.** Stores persistent settings edited in `#settings`. Precedence is `defaults < config.toml < explicit CLI flags`; mock toggles are never saved. Fresh installs without `config.toml` open on the Rider Setup screen (units, rider weight, and FTP). Bike weight automatically follows the active GTA VI bicycle (`tribike` 7.5 kg, `bmx` 11.0 kg, `erode` 11.5 kg, `scorcher` 13.5 kg, `cruiser` 16.0 kg) unless you set an explicit override with `--bike-weight` or `bike_weight_override_kg`.
- **`~/.config/gtbikevi/active-session.jsonl`.** Append-only active ride journal so rides resume across crashes or restarts until `Reset Ride`. Skip once with `--no-resume`.
- **`~/.config/gtbikevi/routes/`.** Internal route storage in JSON (control points, loop/reverse flags, surface breakdown, and pre-snapped world coordinates). Standard GPX 1.1 is used for import and export interchange.
- **`~/.config/gtbikevi/leonida-map/`.** Cached Leonida road graph, curved shapes, regions, and tile metadata, plus optional local `road-meta.json` and offline basemap files.
- **`recordings/`.** Exported GPX 1.1 rides (`GTBikeVI_YYYYMMDD_HHMMSS.gpx`).

Pass `--no-config` to run in memory without reading or writing `config.toml` or `active-session.jsonl`.

### Windows background service and map sync CLI

```powershell
gtbikevi-bridge.exe service install [--dry-run] [--config <path>] [--web-addr <addr>] [--web-dir <dir>] [--tailscale-port <port> | --tailscale-service <svc:name>]
gtbikevi-bridge.exe service status
gtbikevi-bridge.exe service uninstall [--dry-run] [--tailscale-port <port> | --tailscale-service <svc:name>]

gtbikevi-bridge.exe map sync [--dir <path>] [--force]
```

`service install` registers a per-user Windows Scheduled Task (`GTBikeVI-Bridge`) that runs headless in your interactive session at logon. Pass `--dry-run` to preview the PowerShell and `tailscale serve` commands before applying them. `map sync` downloads missing Leonida map cache files into `~/.config/gtbikevi/leonida-map/` (or `--dir`), and `--force` re-downloads all four files.

### Bridge CLI flags

| Flag | Default | Description |
|---|---|---|
| `--config <path>` | `~/.config/gtbikevi/config.toml` | Path to persistent `config.toml` |
| `--no-config` | off | Disable reading and writing `config.toml` and `active-session.jsonl` |
| `--no-resume` | off | Skip resuming `active-session.jsonl` on startup |
| `--mock` / `--mock-ftms` / `--mock-hrm` / `--mock-sterzo` | off | Start with mock mode enabled for all or individual sensors |
| `--mock-watts` / `--mock-cadence` / `--mock-hr` / `--mock-steer` | `200` / `85` / `140` / `0` | Initial mock sensor values |
| `--no-native-ble` | off | Disable native `btleplug` BLE tasks |
| `--trainer <substr>` / `--hrm <substr>` / `--sterzo <substr>` | none | Override `trainer_filter` / `hrm_filter` / `sterzo_filter` from `config.toml` |
| `--no-sterzo` / `--no-hr` | off | Disable Sterzo BLE or standalone HR BLE |
| `--weight <kg>` / `--bike-weight <kg>` | `75.0` / auto | Rider weight in kg and optional bike weight override (`bike_weight_override_kg`); without an override, bike weight follows the active bike (`tribike` 7.5, `bmx` 11.0, `erode` 11.5, `scorcher` 13.5, `cruiser` 16.0 kg) |
| `--ftp <watts>` | `250.0` | Functional Threshold Power (`50.0–1000.0 W`) |
| `--difficulty <pct>` | `100.0` | Trainer difficulty (`0–100`, scales uphill grade only) |
| `--slope-scale <mult>` | `0.5` | Multiplier applied to GTA VI road grade (`0.5` matches GTBikeV) |
| `--imperial` | off | Use imperial units (`mph`, `mi`, `lb`) |
| `--steer-deadband <deg>` / `--steer-scale <mult>` | `1.5` / `1.0` | Sterzo steering deadband (`0–15°`) and multiplier (`0.1–3.0×`) |
| `--out-dir <dir>` / `--min-distance <m>` | `recordings` / `50.0` | GPX output directory and minimum distance for auto-save |
| `--bind <addr>` / `--plugin-addr <addr>` | `127.0.0.1:47611` / `127.0.0.1:47610` | Local UDP sockets for plugin telemetry and commands |
| `--web-addr <addr>` / `--web-dir <dir>` / `--no-web` | `0.0.0.0:47612` / auto / off | Web UI bind address, static directory, or disable switch |

## Architecture and development

### Repository layout

- **`crates/protocol`.** Shared versioned UDP v6 `serde` and `postcard` envelopes (`BridgeToPlugin::{Command, Route, SpawnAt}`, `PluginToBridge::Telemetry`, 6-byte `GTB6` header, HUD mode, and 8-tier surface flags).
- **`crates/physics`.** `VirtualTrainer` cubic solver, `SterzoCalibration`, `GpxRecorder` (GPX 1.1 import/export and `wgs84_to_world`), and `RoadGraph` (59,186-node A\* router with `road-meta.json` surface classification).
- **`crates/bridge`.** Standalone Windows Rust daemon (`gtbikevi-bridge.exe`) and embeddable library: native BLE, Web Bluetooth relay, UDP v6 loop, per-bike automatic weight, explicit Leonida map cache sync (`POST /api/map/sync` and `map sync`), token-gated Cloudflare Quick Tunnel, route storage and active runner, JSONL ride journal, Task Scheduler and Tailscale service CLI, and Axum HTTP/WS server.
- **`crates/desktop`.** Native Windows desktop app (`GTBikeVI.exe`) built with Tauri and WebView2: embeds `gtbikevi-bridge` in-process with a system tray, hide-to-tray on close, safe `0%`-grade quit, single-instance guard, and native-BLE-only UI (`?desktop=1`).
- **`crates/plugin`.** ViceHook Rust plugin (`GTBikeVI.asi`): bicycle spawning (including respawn at last ride position), `native_ai` speed controller, `road_follower` fallback, live headwind and `phMaterialMgr` surface $C_{rr}$ reads, in-game bike-computer overlay, and opt-in diagnostic probes.
- **`web/`.** Zero-bundler ESM and Lit companion web UI with MapLibre GL JS, PMTiles, and a zero-dependency QR encoder (`src/qr.js`), checked with Biome, `tsc --noEmit` (`checkJs`), unit tests, and Playwright E2E specs.
- **`scripts/`.** `deploy-vodka.ps1` (build and deploy plugin), `build-road-meta.py` (read-only road metadata builder and validator), and `capture-readme-screenshots.mjs` (save desktop and mobile README JPEGs).
- **`.github/workflows/`.** GitHub Actions CI (`ci.yml` runs Rust tests/release builds, web lint/typecheck/unit/E2E checks, and script smoke checks) and Windows x64 release zip packaging (`release.yml` ships `GTBikeVI.exe`, `gtbikevi-bridge.exe`, `GTBikeVI.asi`, web assets, and `SHA256SUMS.txt`).

### Running tests and checks

```powershell
# Rust workspace tests and release build
cargo test --workspace
cargo build --release -p gtbikevi-bridge -p gtbikevi-plugin -p gtbikevi-desktop

# Web UI checks (run inside web/ using bun or npm)
cd web
bun run lint
bun run typecheck
bun test tests/ble-parsers.test.js tests/route-model.test.js tests/route-interaction.test.js tests/qr.test.js
bun run test:e2e
```

### Further reading

- [docs/PHYSICS.md](docs/PHYSICS.md): Cardano cubic power-to-speed solver, live wind vector, 8-tier surface $C_{rr}$, FTMS trainer safety, braking, and the 4-layer `native_ai` controller.
- [AGENTS.md](AGENTS.md): Contributor and agent index, build and test commands, and engineering invariants.
- [docs/STATUS.md](docs/STATUS.md): Verification matrix, test coverage, known limitations, and backlog.
- [docs/RESEARCH.md](docs/RESEARCH.md): GTA VI + ViceHook technical reference covering RAGE 9 ABI notes, bicycle keys, driving styles, live wind and `phMaterialMgr` surface $C_{rr}$, the UDP v6 wire protocol, and the `road_nodes.rpf` schema.
