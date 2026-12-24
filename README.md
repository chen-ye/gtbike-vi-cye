# GTBikeVI

Ride your Bluetooth smart trainer, heart rate monitor, and Elite Sterzo Smart steering plate across Leonida in **GTA VI** (`1.0.2.1` under VODKA + ViceHook `0.29.2`). GTBikeVI runs as a lightweight two-process setup — a standalone Windows bridge daemon handles Bluetooth, cycling physics, routes, GPX recording, and a companion Web UI, while a thin ViceHook plugin drives your bike and renders an in-game bike computer inside GTA VI.

![GTBikeVI live in GTA VI with the WAHUU in-game bike computer](docs/assets/gtbikevi-ingame.jpg)

---

## Highlights

- **Realistic Cycling Physics & Smart-Trainer Resistance:** Cardano cubic power-to-speed solver driven by road grade, live in-game headwind and tailwind, and surface rolling resistance ($C_{rr}$) across concrete, asphalt, rough pavement, dirt, grass, gravel, mud, and sand. Trainer difficulty scales uphill grade only, zero-effort coasting engages braking after 3 seconds, and real trainers automatically drop to `0%` grade whenever FTMS is mocked or game telemetry goes stale.
- **WAHUU In-Game Bike Computer HUD:** Aspect-locked bottom-right overlay for 16:9 and 21:9 displays with a 7-LED FTP zone bar, 5-minute Power/HR and Elevation/Grade sparklines, Course-Mode remaining distance and upcoming elevation profile, and four display densities (`Full`, `Compact`, `Minimal`, `Off`). Automatically hides when you dismount or during screen fades and cutscenes.
- **Companion Web UI for Desktop, Tablet, and Phone:**
  - **`#ride`** — Hardware-styled head unit with **Data**, **Egocentric Map**, and **Pause** screens, plus direct controls for HUD mode, autopilot, bicycle selection/respawn, and ride save/reset.
  - **`#routes`** — Full-bleed Leonida route builder with click-to-add pins, marker dragging, rubber-band leg shaping, A\* snap-to-road routing, a toggleable **Roads** vector surface overlay and legend, elevation and surface breakdown charts, and GPX import/export.
  - **`#settings`** — Native Windows BLE scanning and browser Web Bluetooth pairing, per-sensor mock sliders, rider/bike weights, FTP, trainer difficulty, slope scale, Sterzo calibration, and metric/imperial units.
- **Multi-Waypoint GPX Routes & Crash-Safe Ride Recording:** Active rides append incrementally to `~/.config/gtbikevi/active-session.jsonl` and resume automatically across restarts until you reset the ride. Export completed rides as Strava- and Garmin-compatible GPX 1.1 files with power, cadence, and heart-rate extensions.
- **Always-On Background Service & Mobile Access:** Install `gtbikevi-bridge.exe` as a native Windows per-user background task at logon, with optional one-command Tailscale Serve HTTPS publishing for Web Bluetooth on phones and tablets.

---

## Quick Start

### Prerequisites

- **GTA VI** (`1.0.2.1`) running under **AmericasLauncher / VODKA** with `LARP_NO_MODS=0`
- **ViceHook** (`0.29.2+`) installed in your VODKA `mods\` folder
- **Rust** toolchain (`cargo`) for building from source

### 1. Build & Deploy the Plugin

```powershell
# Build gtbikevi-bridge.exe + GTBikeVI.asi (release) and copy GTBikeVI.asi into VODKA's mods folder
.\scripts\deploy-vodka.ps1

# Or target a specific VODKA mods directory:
.\scripts\deploy-vodka.ps1 -ModsDir "D:\path\to\vodka\mods"
```

### 2. Start the Bridge (or Install as a Background Service)

```powershell
# Option A: Run directly in a terminal (auto-discovers BLE trainer, HRM, and Sterzo)
.\target\release\gtbikevi-bridge.exe

# Option B: Test without hardware using simulated sensors
.\target\release\gtbikevi-bridge.exe --mock --mock-watts 220 --mock-cadence 88

# Option C: Install as a per-user Windows background service (starts at logon)
.\target\release\gtbikevi-bridge.exe service install

# Option C with Tailscale Serve HTTPS for phone/tablet Web Bluetooth:
.\target\release\gtbikevi-bridge.exe service install --tailscale-service svc:gtbikevi
```

### 3. Open the Companion Web UI & Ride

Open **`http://127.0.0.1:47612`** on your PC — or **`http://<PC-IP>:47612`** (or your Tailscale HTTPS URL) on a tablet or phone. Launch GTA VI, press **`F11`** (or use **Spawn Bike** in `#ride`) to mount a bicycle, and start pedaling.

Press **`Ctrl+C`** in a foreground bridge terminal to return your trainer to `0%` grade and auto-save the ride to `recordings\GTBikeVI_YYYYMMDD_HHMMSS.gpx`.

---

## Riding Guide

### Connecting Sensors

Each sensor — **FTMS Smart Trainer (`0x1826`)**, **Heart Rate Monitor (`0x180D`)**, and **Elite Sterzo Smart** — can be paired through **Native Windows BLE** (auto-connect or interactive scan/pick in `#settings`), paired directly from a browser via **Web Bluetooth**, or driven with **Mock Mode** sliders for testing.

Active reading precedence per sensor:

```text
Mock > Web Bluetooth > Native BLE > (HRM only: FTMS inline HR)
```

- **Web Bluetooth** requires a secure browser context (`http://127.0.0.1:47612` locally, or HTTPS such as Tailscale Serve from a phone or tablet). When multiple browser tabs or devices connect, the bridge coordinates Web Bluetooth ownership with remote release and stale-owner cleanup.
- **Safety:** Physical FTMS trainers always receive `0%` grade whenever FTMS mock mode is active or game telemetry is stale for more than `1000 ms`.

### Controls & In-Game Hotkeys

All riding actions are available both on the keyboard and in the `#ride` tab of the Web UI.

| Key | Action |
|---|---|
| `F11` | Spawn selected bicycle (`tribike`, `scorcher`, `erode`, `cruiser`, `bmx`) and mount |
| `F12` | Toggle GTBikeVI physics and steering override ON/OFF |
| `[` | Cycle bicycle model |
| `]` | Toggle autopilot ON/OFF (requires Override ON) |
| `\` | Cycle WAHUU HUD mode (`Full` → `Compact` → `Minimal` → `Off`) |

`F1`–`F3` and `F5`–`F10` are avoided because VODKA uses them; `F4` opens ViceMenu and `Insert` hot-reloads ViceHook plugins.

#### Autopilot Modes

Select your preferred autopilot mode in `#settings`, then toggle it with **`]`** or the **Autosteer** button:

- **Native AI (`native_ai`, default):** Uses GTA VI's native driving AI (`TASK_VEHICLE_DRIVE_TO_COORD` for an active route or map waypoint, `TASK_VEHICLE_DRIVE_WANDER` otherwise) with weave/avoid driving style `0x023C` so your bike steers, leans, and routes around traffic naturally. Speed stays true to your wattage via a 4-layer controller (`VH_HANDLING_SPEED_CAP`, synced cruise speed, yaw/brake-gated center-of-mass assist, and corner deceleration sync) without disabling AI steering.
- **Road Follower (`road_follower`):** Local steering-bias fallback probing nearby road nodes at 10 Hz with corner speed capping, off-road recovery, and live Sterzo override above `8%` steering input.

#### Steering & Calibration

Choose how Elite Sterzo Smart or simulated steering is applied in `#settings`:

- **Native Steer Bias (default):** Applies `VEHICLE::SET_VEHICLE_STEER_BIAS` directly inside `GTBikeVI.asi`. Works immediately after hot-reloading plugins.
- **ViceHook Pipe (`pad LX`):** Streams duplex left-stick commands over `\\.\pipe\ViceHook` (requires `[pipe] on = 1` in `ViceHook.ini` and a game restart).
- **Both:** Drives native steer bias and pipe input together.

Fine-tune steering feel with **Deadband** (`0–15°`, default `1.5°`), **Scale** (`0.1–3.0×`, default `1.0×`), **Invert**, and **Zero Sterzo**.

### Building & Riding Routes

Open **`#routes`** to plan rides across Leonida:

- Click the map to drop anchors, drag pins to reposition them, or drag along any route leg to rubber-band a detour.
- Toggle **Loop** or **Reverse**, inspect the elevation profile and paved/highway/dirt/tunnel/rail surface breakdown, and save or activate the route to stream turn-by-turn targets and a minimap pin straight into GTA VI.
- Import existing `.gpx` tracks, export saved routes to GPX, or convert your current ride trail into a reusable route.

#### Optional Local Leonida Map Cache

By default, `#routes` streams map tiles from PMTiles and falls back to straight chord routing or an SVG canvas when local graph files are absent. Placing the local Leonida road cache in `~/.config/gtbikevi/leonida-map/` unlocks offline 59,186-node A\* snap-to-road routing and the vector **Roads** surface overlay:

- `road-graph.json` + `road-shapes.json` — Leonida road graph and curved edge geometry for A\* snapping
- `road-meta.json` — Road surface classes (`paved`, `highway`, `dirt`, `tunnel`, `rail`), flags, speed limits, lanes, and widths
- `leonida-basemap.json` *(optional)* — Offline SVG basemap polygons

You can build or validate `road-meta.json` directly from your read-only GTA VI install with `vicerpf`:

```powershell
# Extract from GTA VI levels.rpf (read-only) and build ~/.config/gtbikevi/leonida-map/road-meta.json
uv run python scripts/build-road-meta.py --game-dir "path/to/Grand Theft Auto VI" --vicerpf path/to/vicerpf.exe --validate

# Validate an existing road-meta.json
uv run python scripts/build-road-meta.py --validate-only
```

---

## Configuration, Persistence & CLI Reference

### Persistence Layout

| Path | Purpose |
|---|---|
| `~/.config/gtbikevi/config.toml` | Persistent settings edited in the Web UI (weights, FTP, difficulty, slope scale, units, autopilot mode, Sterzo calibration, BLE device preferences). Precedence is `defaults < config.toml < explicit CLI flags`; mock toggles are never persisted. |
| `~/.config/gtbikevi/active-session.jsonl` | Append-only active ride journal flushed periodically so rides survive crashes or restarts. Resumed automatically on launch until **Reset Ride**; skip once with `--no-resume`. |
| `~/.config/gtbikevi/routes/` | Saved multi-waypoint route JSON definitions. |
| `~/.config/gtbikevi/leonida-map/` | Optional local road graph, metadata, and offline basemap cache. |
| `recordings/` | Exported GPX 1.1 rides (`GTBikeVI_YYYYMMDD_HHMMSS.gpx`). |

Pass `--no-config` to run strictly in memory without reading or writing `config.toml` or `active-session.jsonl`.

### Windows Background Service CLI

```powershell
gtbikevi-bridge.exe service install [--dry-run] [--config <path>] [--web-addr <addr>] [--web-dir <dir>] [--tailscale-port <port> | --tailscale-service <svc:name>]
gtbikevi-bridge.exe service status
gtbikevi-bridge.exe service uninstall [--dry-run] [--tailscale-port <port> | --tailscale-service <svc:name>]
```

Registers a per-user Windows Scheduled Task (`GTBikeVI-Bridge`) that starts headless at logon in your interactive session. Pass `--dry-run` to preview the exact PowerShell and `tailscale serve` commands before applying them.

### Bridge CLI Flags

| Flag | Default | Description |
|---|---|---|
| `--config <path>` | `~/.config/gtbikevi/config.toml` | Path to persistent `config.toml` |
| `--no-config` | off | Disable reading and writing `config.toml` and `active-session.jsonl` |
| `--no-resume` | off | Skip resuming `active-session.jsonl` on startup |
| `--mock` | off | Enable mock mode for all sensors (FTMS, HRM, Sterzo) |
| `--mock-ftms` / `--mock-hrm` / `--mock-sterzo` | off | Enable mock mode for individual sensors |
| `--mock-watts` / `--mock-cadence` / `--mock-hr` / `--mock-steer` | `200` / `85` / `140` / `0` | Initial mock sensor readings |
| `--no-native-ble` | off | Disable native `btleplug` BLE tasks (Web Bluetooth and mock remain available) |
| `--trainer <substr>` / `--sterzo <substr>` | none | Substring filter for FTMS trainer or Sterzo BLE device name |
| `--no-sterzo` / `--no-hr` / `--no-pipe-steer` | off | Disable Sterzo BLE, standalone HR BLE, or ViceHook pipe steering |
| `--weight <kg>` / `--bike-weight <kg>` | `75.0` / `7.5` | Rider and bike weight in kg |
| `--ftp <watts>` | `250.0` | Functional Threshold Power (`50.0–1000.0 W`) |
| `--difficulty <pct>` | `100.0` | Trainer difficulty percentage (`0–100`, scales uphill grade only) |
| `--slope-scale <mult>` | `0.5` | Multiplier applied to GTA VI road grade (`0.5` matches GTBikeV) |
| `--imperial` | off | Use imperial units (`mph`, `mi`, `lb`) across console, Web UI, and in-game HUD |
| `--steer-deadband <deg>` | `1.5` | Sterzo steering deadband (`0.0–15.0°`) |
| `--steer-scale <mult>` | `1.0` | Sterzo steering output multiplier (`0.1–3.0×`) |
| `--out-dir <dir>` / `--min-distance <m>` | `recordings` / `50.0` | GPX output directory and minimum distance for auto-save |
| `--bind <addr>` / `--plugin-addr <addr>` | `127.0.0.1:47611` / `127.0.0.1:47610` | Local UDP sockets for plugin telemetry and commands |
| `--web-addr <addr>` / `--web-dir <dir>` / `--no-web` | `0.0.0.0:47612` / auto / off | Companion Web UI bind address, static directory, or disable switch |

---

## Architecture & Development

### Repository Layout

- **`crates/protocol`** — Shared versioned UDP v4 `serde` + `postcard` envelopes (`BridgeToPlugin::{Command, Route}`, `PluginToBridge::Telemetry`, 6-byte `GTB6` header, HUD mode & 8-tier surface flags).
- **`crates/physics`** — `VirtualTrainer` cubic solver (`step_with_crr`, `sync_external_decel`, 3 s zero-effort auto-brake), `SterzoCalibration`, `GpxRecorder` (GPX 1.1 export/import + `wgs84_to_world`), and `RoadGraph` (59,186-node A\* snap-to-road router with `road-meta.json` surface classification).
- **`crates/bridge`** — Standalone Windows Rust daemon (`gtbikevi-bridge.exe`): native BLE manager, Web Bluetooth relay, UDP v4 loop, ViceHook pipe steering, route storage & active runner, durable JSONL ride journal, Task Scheduler + Tailscale service CLI, and Axum HTTP/WS server.
- **`crates/plugin`** — Thin ViceHook Rust plugin (`GTBikeVI.asi`): bicycle spawning, 4-layer `native_ai` speed controller, `road_follower` fallback, live headwind and `phMaterialMgr` surface $C_{rr}$ reader, WAHUU 2D bike-computer HUD, and opt-in diagnostic probes.
- **`web/`** — Zero-bundler ESM + Lit companion Web UI with MapLibre GL JS + PMTiles, Biome formatting/linting, strict `tsc --noEmit` (`checkJs`), unit tests, and Playwright E2E specs.
- **`scripts/`** — `deploy-vodka.ps1` (build & deploy plugin) and `build-road-meta.py` (read-only road metadata builder/validator).

### Running Tests & Checks

```powershell
# Rust workspace tests and release build
cargo test --workspace
cargo build --release -p gtbikevi-bridge -p gtbikevi-plugin

# Web UI checks (run inside web/ using bun or npm)
cd web
bun run lint
bun run typecheck
bun test tests/ble-parsers.test.js tests/route-model.test.js tests/route-interaction.test.js
bun run test:e2e
```

### Further Reading

- [AGENTS.md](AGENTS.md) — Contributor & agent index, build/test commands, and key engineering invariants.
- [docs/STATUS.md](docs/STATUS.md) — Ground-truth verification matrix, test coverage, known `1.0.2.1` limitations, and backlog.
- [docs/RESEARCH.md](docs/RESEARCH.md) — GTA VI `1.0.2.1` + ViceHook `0.29.2` technical reference: RAGE 9 ABI notes, bicycle keys, driving styles, live wind & `phMaterialMgr` surface $C_{rr}$, UDP v4 wire protocol, and `road_nodes.rpf` schema.
