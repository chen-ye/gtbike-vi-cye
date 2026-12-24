# GTBikeVI (MVP)

Indoor cycling mod for **GTA VI** (Xbox Series build `1.0.2.1`) running under **VODKA** + **ViceHook** (`0x000NULL/vicehook`).

## Architecture

Two-process split so BLE/WinRT I/O never runs inside `game_scarlett_master.exe`:

- **`gtbikevi-protocol`** (`crates/protocol`): Fixed little-endian UDP wire format (`PROTOCOL_VERSION = 2`)
  - 56-byte `CommandPacket` (`127.0.0.1:47610`) and 40-byte `TelemetryPacket` (`127.0.0.1:47611`)
  - Flags for active/mock/sensor status, `NATIVE_STEER`, `AUTO_NATIVE_AI`, `IMPERIAL_UNITS`, and `AI_SLOWING`
- **`gtbikevi-physics`** (`crates/physics`):
  - **VirtualTrainer**: Cardano cubic power-balance solver, inertia smoothing, auto-brake after 10 s at zero effort, and `sync_external_decel` to bleed virtual speed downward when the native AI slows for corners or traffic
  - **SterzoCalibration**: Challenge-response handshake (`sterzo_challenge_reply`), speed-sensitive damping, and configurable deadband (`0–15°`) and scaling multiplier (`0.1–3.0×`)
  - **GpxRecorder**: 1 Hz GPX 1.1 writer with `<power>`, `<gpxtpx:cad>`, and `<gpxtpx:hr>` extensions
- **`gtbikevi-bridge`** (`crates/bridge`): Standalone Windows Rust daemon
  - **BLE FTMS (`0x1826`)** smart trainer client (reads power/cadence/speed/HR; writes SIM mode `0x11` grade/wind/Crr/Cw at ≤ ~3 Hz; forces `0%` grade to real trainers whenever FTMS is mocked)
  - **BLE Heart Rate (`0x180D`)** optional standalone strap support
  - **Elite Sterzo Smart** (`347b0001-7635-408b-8918-8ff3949ce592`) steering plate with challenge-response handshake, native `VEHICLE::SET_VEHICLE_STEER_BIAS` steering in-plugin (works immediately), and optional `\\.\pipe\ViceHook` left-stick injection (`pad LX=...` when `[pipe] on = 1` is set in `ViceHook.ini`)
  - **Interactive BLE Manager & Web Bluetooth Relay**: Supports per-device mock toggles, native Bridge BLE scan/pick, and browser-side Web Bluetooth pairing with multi-client ownership & takeover notifications
  - **GPX 1.1 Recorder**: Saves Strava/Garmin-compatible `.gpx` files to `recordings/` on `Ctrl+C` or from the Web UI
  - **Web UI** (`web/`): Served directly at `http://0.0.0.0:47612` over HTTP + WebSocket (zero-bundler ESM + Lit + import map) for live telemetry, BLE connection UX, mock inputs, autopilot/unit controls, Sterzo calibration, physics tuning, and GPX save/reset
- **`GTBikeVI.asi`** (`crates/plugin`): Thin ViceHook Rust plugin
  - Receives `CommandPacket` on `127.0.0.1:47610`, sends `TelemetryPacket` to `127.0.0.1:47611` at ~20 Hz
  - Spawns GTA VI bicycles (`tribike`, `scorcher`, `erode`, `cruiser`, `bmx`)
  - Drives forward speed, pedaling gas/brake input (`vehiclePedal`), invincibility, no-knockoff, autopilot (`native_ai` or `road_follower`), and the metric/imperial 2D HUD overlay

## Build & Deploy

```powershell
# Run Rust unit tests
cargo test --workspace

# Build bridge + plugin in release mode
cargo build --release -p gtbikevi-bridge -p gtbikevi-plugin

# Build & copy GTBikeVI.asi into VODKA's mods folder
.\scripts\deploy-vodka.ps1
# Or specify a custom mods folder:
.\scripts\deploy-vodka.ps1 -ModsDir "D:\path\to\vodka\mods"
```

## Running

Start GTA VI via **AmericasLauncher** (VODKA with `LARP_NO_MODS=0`), then start the bridge daemon:

```powershell
# Real hardware (auto-discovers FTMS trainer, Sterzo Smart, and BLE HR strap)
.\target\release\gtbikevi-bridge.exe

# Start with Mock Mode enabled for all devices (also toggleable per device in the Web UI)
.\target\release\gtbikevi-bridge.exe --mock --mock-watts 220 --mock-cadence 88

# Imperial display units + custom Sterzo calibration
.\target\release\gtbikevi-bridge.exe --imperial --steer-deadband 2.0 --steer-scale 1.2
```

Open **`http://127.0.0.1:47612`** on this PC — or **`http://<PC-IP>:47612`** from your phone on the same LAN (the Web UI binds to `0.0.0.0:47612` by default) — for live telemetry, BLE device selection, mock sliders, physics tuning, autopilot mode, unit toggle, Sterzo calibration, and GPX save/reset controls.

Press **`Ctrl+C`** in the bridge terminal to send `0%` grade to your trainer and save the ride to `recordings\GTBikeVI_YYYYMMDD_HHMMSS.gpx`.

### Notable CLI Flags

| Flag | Default | Description |
|---|---|---|
| `--mock` | off | Enable mock mode for all sensors (FTMS, HRM, Sterzo) |
| `--mock-ftms` / `--mock-hrm` / `--mock-sterzo` | off | Enable mock mode for individual sensors |
| `--mock-watts` / `--mock-cadence` / `--mock-hr` / `--mock-steer` | `200` / `85` / `140` / `0` | Initial mock sensor values |
| `--no-native-ble` | off | Disable native `btleplug` BLE tasks (WebBT & mock stay available) |
| `--trainer` / `--sterzo` | none | Substring filter for FTMS trainer / Sterzo BLE device name |
| `--no-sterzo` / `--no-hr` / `--no-pipe-steer` | off | Disable Sterzo BLE / standalone HR BLE / ViceHook pipe steering |
| `--weight` / `--bike-weight` | `75.0` / `7.5` | Rider and bike weight in kg |
| `--difficulty` | `100.0` | Trainer difficulty % (`0–100`, scales uphill grade only) |
| `--slope-scale` | `0.5` | Multiplier applied to GTA VI road grade (`0.5` matches GTBikeV) |
| `--imperial` | off | Display speed, distance, and weights in imperial units (`mph`, `mi`, `lb`) |
| `--steer-deadband` | `1.5` | Sterzo steering deadband in degrees (`0.0–15.0`) |
| `--steer-scale` | `1.0` | Sterzo steering output multiplier (`0.1–3.0`) |
| `--out-dir` / `--min-distance` | `recordings` / `50.0` | GPX output directory and minimum distance (m) for auto-save |
| `--bind` / `--plugin-addr` | `127.0.0.1:47611` / `127.0.0.1:47610` | UDP sockets for plugin telemetry / commands |
| `--web-addr` / `--web-dir` / `--no-web` | `0.0.0.0:47612` / auto / off | Web UI bind address, static directory, or disable flag |

## Bluetooth & Sensor Precedence

Each sensor (**FTMS Trainer**, **Heart Rate Monitor**, **Elite Sterzo Smart**) can be independently mocked, paired via **Bridge BLE** (native Windows scan/pick), or paired via **Web Bluetooth** (requires a secure browser context such as `http://127.0.0.1:47612` or HTTPS).

Active reading precedence per sensor:

```text
Mock > Web Bluetooth > Native BLE > (HRM only: FTMS inline HR)
```

When multiple browser tabs/devices are connected, Web Bluetooth ownership is coordinated by the bridge with remote release and stale-owner cleanup.

## Autopilot Modes

Select **Autopilot Mode** in the Web UI under **In-Game Controls**, then toggle autopilot on/off with **`]`** (note: **Override (`F12`)** must be ON).

### Native AI (`native_ai`, default)

Uses GTA VI's native driving AI so steering, leaning, and obstacle avoidance stay authentic:

- **Routing:** Calls `TASK_VEHICLE_DRIVE_TO_COORD` directly to the active map waypoint, or `TASK_VEHICLE_DRIVE_WANDER` when no waypoint is set.
- **Driving Style (`0x023C`):** Matches GTBikeV's weave/avoid style (`0x4 | 0x8 | 0x10 | 0x20 | 0x200` — swerve/steer around moving vehicles, stationary vehicles, peds, and objects, allow oncoming-lane passing, and omit dead-stop flags for peds/traffic lights so rides do not stall).
- **4-Layer Power-True Speed Controller** (never calls `SET_VEHICLE_FORWARD_SPEED` in `native_ai`, because doing so overrides GTA VI bicycle steering physics and disables AI driving):
  1. **Speed ceiling & cruise sync:** Sets ViceHook's `VH_HANDLING_SPEED_CAP` (`0x03F0_E258`) to `target_speed_mps` and syncs `SET_DRIVE_TASK_CRUISE_SPEED` to `(target_speed_mps + 1.5)` (clamped `4.0–25.0 m/s`) after a 250 ms settle window.
  2. **Yaw/brake-gated CoM assist:** Applies a gentle forward center-of-mass assist (up to `2.2 m/s²`) only when grounded, pedaling (`> 5 W`) or descending (`grade < -1.5%`), not turning sharply (`|yaw| ≤ 0.22 rad/s`), not braking (`dv/dt ≥ -0.65 m/s²`), and trailing target speed by `> 0.6 m/s`.
  3. **Clean stop & standstill:** Clears the drive task with hysteresis when stopping and applies smooth `vehiclePedal(VH_PEDAL_BRAKE, 0.85, 60)` until stopped.
  4. **Corner deceleration sync:** Sets `tel_flags::AI_SLOWING` when the AI turns or brakes; the bridge blends `VirtualTrainer` speed smoothly downward (τ = `0.35 s`) toward `actual_speed_mps + 0.5` so you accelerate naturally back out of corners under your own wattage.

### Road Follower (`road_follower`)

Local steering-bias fallback using 10 Hz two-stage forward road-node probing (`PATHFIND::GET_CLOSEST_VEHICLE_NODE_WITH_HEADING`) and `VEHICLE::SET_VEHICLE_STEER_BIAS`, with:

- Lane-side and target-continuity hysteresis, corner speed cap, and off-road recovery
- Pedaling animation kept active (`vehiclePedal(VH_PEDAL_GAS, 0.4, 60)`) whenever cadence or power is positive
- Live Sterzo override whenever steering exceeds `8%`

Note: `road_follower` does not stop or dodge traffic and steers crow-flies toward road nodes rather than using GTA's pathfinder.

## Steering Modes & Calibration

The **Steering Preview** panel in the Web UI lets you choose how Sterzo / simulated steering is applied:

- **Native Steer Bias** *(default)*: Calls GTA VI's `VEHICLE::SET_VEHICLE_STEER_BIAS` directly inside `GTBikeVI.asi`. Works immediately after hot-reloading plugins (`Insert`), with no game restart.
- **ViceHook Pipe (`pad LX`)**: Sends duplex `pad CONNECT` and `pad LX=<val> 250` commands over `\\.\pipe\ViceHook`. Requires `[pipe]` / `on = 1` in `ViceHook.ini` beside `ViceHook.dll` and a game restart.
- **Both**: Sends both native steer bias and pipe `pad LX` simultaneously.

Additional Sterzo controls in the Web UI (applies to both real BLE and mock Sterzo):

- **Deadband** (`0–15°`, default `1.5°`): Centers small bar wobble to `0`.
- **Scale** (`0.1–3.0×`, default `1.0×`): Adjusts steering sensitivity before speed damping and clamping.
- **Invert**: Reverses steering direction.

## Display Units

Toggle **Metric / Imperial** in the Web UI top bar (or pass `--imperial` to `gtbikevi-bridge`). Units stay synchronized across:

- Bridge console `[LIVE]` output (`km/h`/`km` vs `mph`/`mi`)
- Web UI telemetry readouts and rider/bike weight inputs (`kg` vs `lb`)
- In-game 2D HUD overlay via `cmd_flags::IMPERIAL_UNITS`

## In-Game Hotkeys

All actions are also available directly in the Web UI under **In-Game Controls**.

| Key | Action |
|---|---|
| `F11` | Spawn selected bicycle (`tribike`, `scorcher`, `erode`, `cruiser`, `bmx`) & mount |
| `F12` | Toggle GTBikeVI override ON/OFF |
| `[` | Cycle bicycle model |
| `]` | Toggle autopilot (`native_ai` or `road_follower`) |
| `\` | Toggle HUD overlay |

*(Note: `F1`–`F3` and `F5`–`F10` are avoided because VODKA/larp use them; `F4` opens ViceMenu; `Insert` hot-reloads plugins.)*

## Web UI Checks

```powershell
cd web
npm run lint
npm run typecheck
npm run test:e2e
```

## Documentation

- [AGENTS.md](AGENTS.md) — Repository index, key invariants, and build/test workflows for contributors and agents.
- [docs/STATUS.md](docs/STATUS.md) — Verification matrix (live-verified vs. tested vs. untested vs. backlog) and known `1.0.2.1` limitations.
- [docs/RESEARCH.md](docs/RESEARCH.md) — GTA VI (`1.0.2.1` + ViceHook `0.29.2`) and GTBikeV (`0.8.0.4`) technical research, verified model keys, native/export mappings, driving-style flags, UDP v2 wire protocol, BLE protocols, and live-verified findings.
