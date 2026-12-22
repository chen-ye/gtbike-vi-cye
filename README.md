# GTBikeVI (MVP)

Indoor cycling mod for **GTA VI** (Xbox Series build `1.0.2.1`) running under **VODKA** + **ViceHook** (`0x000NULL/vicehook`).

## Architecture

Two-process split so BLE/WinRT I/O never runs inside `game_scarlett_master.exe`:

- **`gtbikevi-bridge`** (`crates/bridge`): Standalone Windows Rust daemon
  - **BLE FTMS (`0x1826`)** smart trainer client (reads power/cadence/speed/HR, sends simulation grade/wind/Crr/Cw at ≤ ~3 Hz)
  - **BLE Heart Rate (`0x180D`)** optional standalone strap support
  - **Elite Sterzo Smart** (`347b0001-7635-408b-8918-8ff3949ce592`) steering plate with challenge-response handshake, native `VEHICLE::SET_VEHICLE_STEER_BIAS` steering in-plugin (works immediately), and optional `\\.\pipe\ViceHook` left-stick injection (`pad LX=...` when `[pipe] on = 1` is set in `ViceHook.ini`)
  - **Physics** (`crates/physics`): Cardano cubic power-balance solver + inertia + auto-brake
  - **GPX 1.1 Recorder**: Saves Strava/Garmin-compatible `.gpx` files (with `<power>`, `<gpxtpx:cad>`, `<gpxtpx:hr>`) to `recordings/` on `Ctrl+C` or from the Web UI
  - **Web UI** (`web/`): Served directly at `http://127.0.0.1:47612` over HTTP + WebSocket (zero-bundler ESM + Lit + import map) for live mock inputs, physics tuning, Sterzo preview, and GPX save/reset
- **`GTBikeVI.asi`** (`crates/plugin`): Thin ViceHook Rust plugin
  - Receives `CommandPacket` on `127.0.0.1:47610`, sends `TelemetryPacket` to `127.0.0.1:47611`
  - Drives bicycle speed, pedaling gas input (`vehiclePedal`), invincibility, no-knockoff, autopilot, and the 2D HUD overlay

## Build & Deploy

```powershell
# Run Rust unit tests
cargo test --workspace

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

# Start with Mock Mode enabled (also toggleable live in the Web UI)
.\target\release\gtbikevi-bridge.exe --mock --mock-watts 220 --mock-cadence 88
```

Open **`http://127.0.0.1:47612`** on this PC — or **`http://<PC-IP>:47612`** from your phone on the same LAN (the Web UI binds to `0.0.0.0:47612` by default) — for live telemetry, mock power/cadence/HR/Sterzo/grade/brake sliders, physics tuning, and GPX save/reset controls. Use `--web-addr` to change the bind address/port or `--no-web` to disable it.

Press **`Ctrl+C`** in the bridge terminal to send `0%` grade to your trainer and save the ride to `recordings\GTBikeVI_YYYYMMDD_HHMMSS.gpx`.

## Web UI Checks

```powershell
cd web
npm run lint
npm run typecheck
npm run test:e2e
```

## In-Game Hotkeys

All actions are also available directly in the Web UI under **In-Game Controls**.

| Key | Action |
|---|---|
| `F11` | Spawn selected bicycle (`tribike`, `scorcher`, `erode`, `cruiser`, `bmx`) & mount |
| `F12` | Toggle GTBikeVI speed override ON/OFF |
| `[` | Cycle bicycle model |
| `]` | Toggle autopilot (waypoint if set, otherwise road wander `0x104087`) |
| `\` | Toggle HUD overlay |

*(Note: `F1`–`F3` and `F5`–`F10` are avoided because VODKA/larp use them; `F4` opens ViceMenu; `Insert` hot-reloads plugins.)*

## Steering Modes

The **Steering Preview** panel in the Web UI lets you choose how Sterzo / simulated steering is applied:

- **Native Steer Bias** *(default)*: Calls GTA VI's `VEHICLE::SET_VEHICLE_STEER_BIAS` directly inside `GTBikeVI.asi`. Works immediately after hot-reloading plugins (`Insert`), with no game restart.
- **ViceHook Pipe (`pad LX`)**: Sends duplex `pad CONNECT` and `pad LX=<val> 250` commands over `\\.\pipe\ViceHook`. Requires `[pipe]` / `on = 1` in `ViceHook.ini` beside `ViceHook.dll` and a game restart.
- **Both**: Sends both native steer bias and pipe `pad LX` simultaneously.

Toggle **Invert** in the Web UI if your steering direction is reversed.
