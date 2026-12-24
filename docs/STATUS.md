# GTBikeVI Status & Roadmap

Current implementation status, verification matrix, known limitations, and backlog for **GTBikeVI** on **GTA VI** (Xbox Series build `1.0.2.1`, PE timestamp `1794606036`) under **VODKA** + **ViceHook `0.29.2`**.

Last updated: `2026-12-23` (matching commit `7b3be9a` on `main`).

---

## 1. Verification Matrix

### Live-Verified in GTA VI (`1.0.2.1` + VODKA + ViceHook `0.29.2`)

| Feature / Behavior | Evidence / Notes |
|---|---|
| `tribike` spawn & mount (`F11` / Web UI) | Confirmed in game and `ViceHook.log`. |
| `native_ai` waypoint → arrival braking → wander (`0x023C`) | Confirmed end-to-end over a ~9.5 km ride to `(-2982.9, 8101.0)`: braked on arrival (`dv=-8.39`, `assist=+0.00`, `slow=true`, virtual speed bled `10.8 → 7.1 m/s`), automatically switched to `wander (style=0x23c)`, and smoothly accelerated back up (`7.0/7.1 → 9.1/9.1`, then `assist=+1.12..+1.30`). |
| `VH_HANDLING_SPEED_CAP` (`0x03F0_E258`) | Returned `ok=true` on `tribike`; held speed tightly to target without disabling AI steering. |
| Native steering (`VEHICLE::SET_VEHICLE_STEER_BIAS`) | Live-verified with Elite `STERZO` Smart (`-17°..+33.7°`) and with `road_follower` autopilot. |
| `road_follower` autopilot + pedaling animations | Verified carving 50° left / 90° right turns at `±0.01 rad` error with active pedaling via `vehiclePedal(VH_PEDAL_GAS, 0.4, 60)`. |
| Metric / Imperial 2D HUD overlay | Synced via `cmd_flags::IMPERIAL_UNITS`; hotkey `\` toggles overlay. |
| Real BLE Heart Rate (`0x180D`) | Live-verified with Garmin `fenix 7` (`70–76 BPM`). |
| Real BLE Elite Sterzo Smart | Live-verified handshake, deadband/scale normalization, and steering response on `tribike`. |
| Localhost UDP & hot-reload fallback | Zero stalls inside VODKA process; if `47610` is briefly held on hot reload, plugin falls back to an ephemeral port and bridge replies to the active telemetry source address. |

### Automated Unit & E2E Tested

| Suite | Coverage |
|---|---|
| `cargo test --workspace` (**24 passed**) | `gtbikevi-protocol` (4): v2 `CommandPacket` / `TelemetryPacket` round-trip, `bike_idx` clamp, bad magic/version/truncation.<br>`gtbikevi-physics` (8): equilibrium speeds, inertia/auto-brake, `sync_external_decel`, trainer difficulty uphill-only scaling, Sterzo challenge formula, deadband/scale/damping, GPX 1.1 XML.<br>`gtbikevi-bridge` (12): FTMS `0x2AD2`/`0x11` & HR `0x2A37` parsing, `mock_ftms` forces physical trainer grade to `0%`, sensor precedence, WebBT ownership/takeover/stale cleanup, disconnected native target flag, patch validation/clamping. |
| Web UI checks | Biome lint (`13 files`), `tsc --noEmit` (`0 errors`), Playwright E2E (**6 passed**): mock controls, Web Bluetooth FTMS/HRM/Sterzo handshake, insecure-context notice, responsive viewports, Bridge BLE scan/pick sync, multi-client WebBT ownership & cleanup. |
| Release build | `cargo build --release -p gtbikevi-bridge -p gtbikevi-plugin` — **0 warnings**. |

### Untested Live in Game

- **Physical FTMS (`0x1826`) smart trainer ride:** Live power/cadence stream and SIM mode `0x11` grade/resistance feel against real Leonida climbs and descents.
- **Non-`tribike` bicycle models:** `scorcher`, `erode`, `cruiser`, `bmx` (spawning, handling, `VH_HANDLING_SPEED_CAP`, AI steering, and pedaling animation).
- **ViceHook pipe steering (`pad LX`) live ride:** Implemented and requires `[pipe] on = 1` in `ViceHook.ini` plus a game restart.
- **Sustained `native_ai` obstacle/traffic weaving (`0x023C`):** Confirmed waypoint routing, braking, and wander transition; crowded intersections and ped avoidance still merit longer live testing.
- **Zero-watt coast-to-stop & slope hold:** `VH_PEDAL_BRAKE` standstill behavior on steep grades.

### Backlog / Not Yet Built

- **Multi-waypoint GPX courses:** Load a `.gpx` route and step through intermediate waypoints (like GTBikeV Courses) for exact route-following instead of relying on GTA's pathfinder.
- **FIT file export:** Currently GPX 1.1 only (`recordings/`).
- **Surface-material $C_{rr}$:** Use `_GET_GROUND_Z_AND_MATERIAL_FOR_3D_COORD` (`0x004F7197441A49C1`) to vary rolling resistance (tarmac, concrete, gravel, sand).
- **Cadence-scaled pedaling animation:** Requires finding an equivalent to `SET_ENTITY_ANIM_SPEED` in GTA VI `1.0.2.1` (likely via `rea` + Ghidra).
- **ANT+ FE-C support:** Intentionally deferred for BLE-only MVP.
- **Wind direction:** `MISC::GET_WIND_DIRECTION` is missing in `1.0.2.1` natives (only scalar `GET_WIND_SPEED` is available).

---

## 2. Known Limitations & Missing `1.0.2.1` Natives

| Item | Impact / Workaround |
|---|---|
| `SET_VEHICLE_FORWARD_SPEED` disables AI steering | Never call it during `native_ai`; use the 4-layer controller (`VH_HANDLING_SPEED_CAP` + `SET_DRIVE_TASK_CRUISE_SPEED` + gated CoM assist + `VH_PEDAL_BRAKE`). |
| `TASK_VEHICLE_DRIVE_TO_DESTINATION` fails on `tribike` | Produced zero steering toward an 11 km waypoint; use `TASK_VEHICLE_DRIVE_TO_COORD` with raw `MAP::_GET_WAYPOINT_COORDS()`. |
| No red-light stopping (`0x80`) | Per ViceHook's `docs/DRIVING.md` live tests on `1.0.2.1`, no driving style stopped vehicles at red lights. |
| Pathfinder vs. pink GPS polyline | `TASK_VEHICLE_DRIVE_TO_COORD` computes its own road-node route rather than reading the minimap's GPS polyline (same as GTBikeV's `DriveTo`). |
| Missing `IS_THIS_MODEL_A_BICYCLE` | Workaround: check `PED::IS_PED_ON_ANY_BIKE` or match `last_spawned_bike` against `kM1` 64-bit model keys. |
| Missing `GET_WIND_DIRECTION` | Uses scalar `MISC::GET_WIND_SPEED()` only. |
| Missing `SET_ENTITY_ANIM_SPEED` | Pedaling animation cadence is driven by GTA's native gas pedal input rather than scaled to exact RPM. |
| Missing `GET_DISABLED_CONTROL_NORMAL` | Steering relies on `VEHICLE::SET_VEHICLE_STEER_BIAS` or optional ViceHook pipe `pad LX`. |
