# GTBikeVI Status & Roadmap

Current implementation status, verification matrix, known limitations, and backlog for **GTBikeVI** on **GTA VI** (Xbox Series build `1.0.2.1`, PE timestamp `1794606036`) under **VODKA** + **ViceHook `0.29.2`**.

Last updated: `2026-12-24` (`main`).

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
| Concept B **WAHUU** 2D bike-computer HUD | Live-verified in GTA VI (`docs/assets/gtbikevi-ingame.jpg`): aspect-locked bezel, 7-LED FTP zone bar, 5-minute Power/HR and Elevation/Grade BGRA plots, metric/imperial sync (`cmd_flags::IMPERIAL_UNITS`), `Full / Compact / Minimal / Off` modes (`\` and `SET_HUD_MODE`), and dismount/fade/cinematic auto-hide. |
| Real BLE Heart Rate (`0x180D`) | Live-verified with Garmin `fenix 7` (`70–76 BPM`). |
| Real BLE Elite Sterzo Smart | Live-verified handshake, deadband/scale normalization, and steering response on `tribike`. |
| Localhost UDP v6 & hot-reload fallback | Zero stalls inside VODKA process; if `47610` is briefly held on hot reload, plugin falls back to an ephemeral port and bridge replies to the active telemetry source address. |

### Automated Unit & E2E Tested

| Suite | Coverage |
|---|---|
| `cargo test --workspace` | **120 passed** (`0 failed`):<br>• `gtbikevi-bridge` (**48**): FTMS `0x2AD2`/`0x11` & HR `0x2A37` parsing, signed wind + surface $C_{rr}$ SIM encoding & immediate write triggers, `mock_ftms` 0% trainer fail-safe, sensor precedence & multi-client WebBT ownership, patch validation (`ftp_w`, `set_hud_mode`, `hrm_filter`, `bike_weight_override_kg`), per-bike automatic weight resolution, `SpawnAt` last-ride-position respawn, explicit Leonida map cache sync (`map_sync.rs` asset hash extraction, `POST /api/map/sync`, no silent first-boot download), token-gated Cloudflare Quick Tunnel (`tunnel.rs`), durable `active-session.jsonl` (`SessionRecord::Route` & truncated-line recovery), `config.toml` atomic persistence (`config_exists`, `sterzo_center_deg`, `hrm_filter`, `bike_weight_override_kg`, CLI override isolation), `service` CLI plan generation + active URL & Tailscale approval output, `ActiveRouteRunner` lookahead/loop/reverse + 2 km upcoming terrain window (`UPCOMING_WINDOW_M`, `UPCOMING_STEP_M`), route storage CRUD, cached `GET /api/map/roads` 5-class overlay JSON, surface breakdown persistence, and end-to-end `/api/routes/*`, `/api/map/*`, & `/api/ride/trail` HTTP tests.<br>• `gtbikevi-physics` (**31**): equilibrium speeds, dynamic `step_with_crr` + signed headwind/tailwind, inertia & 3 s zero-effort auto-brake, `sync_external_decel`, Sterzo challenge/deadband/scale, GPX 1.1 export/import + `wgs84_to_world` round-trip, `RecorderSnapshot` hydrate, synthetic + live 59,186-node Leonida `RoadGraph` A\* snapping & curved shape expansion, true mid-edge polyline splitting (`slice_edge_polyline`, adjacent midpoints, one-way turnaround, live Leonida long-edge snap), `sample_upcoming_elevation`, `road-meta.json` `edge_class`, `10×` rail A\* penalty, `SurfaceBreakdown`/`SurfaceSpan`, and `RoadOverlayLines`.<br>• `gtbikevi-plugin` (**27**): 7-zone Coggan FTP classification, premultiplied BGRA packing, single-pass zero-striping charts, `RideHistory` wraparound/reset/off-bike-climb guards, aspect-locked 16:9 & 21:9 WAHUU layout + Route Mode `DIST` sparkline cell + Band 3 2 km upcoming terrain plot, `world_env` signed headwind + `phMaterialMgr` hysteresis, opt-in probes, and `CPathFind` road dumper binary round-trip.<br>• `gtbikevi-protocol` (**10**): v6 `serde`+`postcard` `BridgeToPlugin::{Command, Route, SpawnAt}` (`RouteTarget` with `upcoming_step_m` & `upcoming_elev_dm`, `SpawnAtTarget`) & `PluginToBridge::Telemetry` envelopes, `BIKE_WEIGHTS_KG` per-bike weight mapping (`tribike` 7.5, `scorcher` 13.5, `erode` 11.5, `cruiser` 16.0, `bmx` 11.0 kg), `HUD_MODE_MASK` (`0x3000`), 3-bit `surface` tier (`0xC080` exhaustive 20,480-combo zero-collision check), `surface::classify_material_name`, bad magic/version/truncation/trailing-byte rejection.<br>• `gtbikevi-desktop` (**4**): Tauri v2 / WebView2 desktop shell (`GTBikeVI.exe`) embedding `gtbikevi-bridge` in-process via `lib.rs` with system tray, hide-to-tray on close, safe `0%`-grade quit, single-instance guard, and `?desktop=1` WebBT hiding. |
| Web UI unit, lint, & typecheck | Consolidated 3-tab **GTBikeVI** Web UI (`#ride` / `#routes` / `#settings`) with Stage 1 + Stage 2 flows and `$impeccable` F1–F18 fixes: Biome lint (`22 files`, 0 errors), strict `tsc --noEmit` (`checkJs`, 0 errors), and **34 Web unit tests** across 4 files: `tests/ble-parsers.test.js`, `tests/route-model.test.js` (pure reactive `RouteDraft` / `RouteView`, explicit `view`/`edit` mode transitions, `localStorage` draft persistence, Warm Earth surface summaries, Highway `#e0635a`), `tests/route-interaction.test.js` (5-state map interaction FSM), and `tests/qr.test.js` (zero-dependency QR encoder for Remote Phone Access). |
| Playwright E2E (`web/tests/ui.spec.js`) | **15 E2E specs** covering first-run Rider Setup (`!config_exists`), `#ride` dual-pane cockpit (Band 3 2 km upcoming terrain split) & Ride Menu (direct HUD mode, two-step Respawn popover with `At Last Ride Pos`, 0-CLS Reset Ride), desktop `?desktop=1` WebBT hiding, Web Bluetooth FTMS/HRM/Sterzo handshake & `0x11` writeback, insecure-context guard, responsive zero-overflow layouts across `1280×800`, `820×900`, and `390×844` (`body` `100dvh`), Bridge BLE scan/pick sync, multi-client WebBT ownership/takeover, `#routes` explicit `view`/`edit` FSM + inline map-download prompt + Route Mode distance cell + egocentric minimap + whole-ride magenta breadcrumbs + live Elevation Profile progress cursor, anchor drag + click sequencing, Warm Earth **Roads** vector surface overlay caching/legend/surface breakdown (`Highway #e0635a`), `#settings` Remote Phone Access Cloudflare Quick Tunnel QR + collapsed `Advanced` accordion WS field patching + `At Last Ride Pos` respawn flow, and `$impeccable` F1–F18 polish fixes. |
| Windows user service, explicit map sync, `road-meta.json`, docs, & CI/Release | Verified `gtbikevi-bridge service install` (with active URL & Tailscale approval output, `GTBikeVI-Bridge` per-user `AtLogOn` Scheduled Task via `conhost --headless`), explicit Leonida map cache sync (`POST /api/map/sync`, `#routes` inline download prompt, and `gtbikevi-bridge map sync [--dir <path>] [--force]`; silent first-boot download removed in Stage 1), `build-road-meta.py` auto-detection (`--game-dir` / `GTAVI_DIR` & `--vicerpf` / `VICERPF`) + `--validate-only` passing all 59,186 nodes (`820.3 KiB`, 0 unmatched, max match distance `< 0.01 m`), complete `docs/PHYSICS.md` technical specification, and GitHub Actions workflows (`.github/workflows/ci.yml` + `.github/workflows/release.yml` Windows x64 zip with `GTBikeVI.exe`, `gtbikevi-bridge.exe`, `GTBikeVI.asi`, & `SHA256SUMS.txt`). |
| Release build | `cargo build --release -p gtbikevi-bridge -p gtbikevi-plugin` — **0 warnings**. Stage 2 desktop shell `target\release\GTBikeVI.exe` (**15.0 MB**) compiled cleanly. |

### Recent Milestones (Stage 1 + Stage 2 + `$impeccable` F1–F18)

- **Stage 1 (UX, safety, & remote access):** Per-bike automatic weight (`BIKE_WEIGHTS_KG` for `tribike` 7.5, `bmx` 11.0, `erode` 11.5, `scorcher` 13.5, `cruiser` 16.0 kg) with optional `--bike-weight` / `bike_weight_override_kg`; granular inline setup replacing silent first-boot map downloads (first-run Rider Setup screen when `!config_exists`, explicit `POST /api/map/sync` and `#routes` inline map-download prompt); and token-gated Cloudflare Quick Tunnel (`crates/bridge/src/tunnel.rs`) with zero-dependency scannable QR code (`web/src/qr.js`) in `#settings`.
- **Stage 2 (Desktop app):** `crates/desktop` Tauri v2 / WebView2 `GTBikeVI.exe` embedding `gtbikevi-bridge` in-process via `crates/bridge/src/lib.rs`, with system tray, hide-to-tray on close, safe `0%`-grade quit, single-instance guard, and `?desktop=1` WebBT hiding.
- **`$impeccable` F1–F18 polish:** Completed F1–F18 review and fixes across the Web UI cockpit, routes, and settings flows.

### Untested Live in Game

- **Newest multi-waypoint Route, Protocol v6 upcoming terrain, `SpawnAt`, & vector overlay tweaks in game:** Road-snapped route targeting with true mid-edge polyline splitting (`BridgeToPlugin::Route` v6 with `upcoming_step_m` & `upcoming_elev_dm`), 2 km upcoming terrain rendering in in-game WAHUU Band 3 and Web `#ride` Band 3, `SpawnAt` respawn-at-last-position (`Menu -> Respawn Bike -> At Last Ride Pos`), ViceHook `mapMarkerAdd`/`Move`/`Remove` minimap pin, Route Mode WAHUU `DIST` sparkline, full Route standardization, and rail-penalized routes generated with `road-meta.json` are automated-tested and deployed; pending a full live ride-through check in GTA VI.
- **Surface-material $C_{rr}$ & live signed headwind (`world_env.rs`):** End-to-end live `phMaterialMgr` material classification (8 tiers in `tel_flags` `0xC080`), 3D wind vector dot-product headwind/tailwind, `VirtualTrainer::step_with_crr`, and immediate FTMS `0x11` resistance writes are deployed and unit-tested; pending live ride-feel verification across asphalt, dirt, grass, gravel, mud, and sand.
- **3 s zero-effort coast-to-brake & slope hold:** `auto_brake_timeout_s = 3.0` and `VH_PEDAL_BRAKE` standstill hold on steep Leonida grades.
- **Desktop app (`GTBikeVI.exe`) & Cloudflare Quick Tunnel live check:** Tauri v2 / WebView2 shell (system tray, hide-to-tray, safe `0%`-grade quit, single-instance guard, `?desktop=1` WebBT hiding) and token-gated Cloudflare Quick Tunnel QR pairing are automated-tested / compiled; pending an end-to-end live session with real BLE hardware and GTA VI.
- **Phone/tablet Web Bluetooth over Tailscale HTTPS:** Live Web Bluetooth pairing from a remote phone or tablet over tailnet HTTPS still needs an in-hand test.
- **Physical FTMS (`0x1826`) smart trainer ride:** Live power/cadence stream and SIM mode `0x11` grade, wind, and $C_{rr}$ resistance feel against Leonida climbs and descents.
- **Non-`tribike` bicycle models:** `scorcher`, `erode`, `cruiser`, `bmx` (spawning, handling, `VH_HANDLING_SPEED_CAP`, AI steering, and pedaling animation).
- **ViceHook pipe steering (`pad LX`) live ride:** Implemented and requires `[pipe] on = 1` in `ViceHook.ini` plus a game restart.
- **Sustained `native_ai` obstacle/traffic weaving (`0x023C`):** Waypoint routing, arrival braking, and wander transition are live-verified; crowded intersections and ped avoidance merit longer live testing.

### Backlog / Not Yet Built

- **Binary road-graph cache (`leonida-roads.bin`):** Optional auto-cached `postcard` binary compiled on first load from `road-graph.json` + `road-shapes.json` to shrink disk size (`8.1 MB` → `~2.2 MB`) and drop bridge load time to `< 10 ms`.
- **FIT file export:** Currently GPX 1.1 only (`recordings/`).
- **Cadence-scaled pedaling animation:** `SET_ENTITY_ANIM_SPEED`, `SET_PED_MOVE_RATE_OVERRIDE`, and `SET_TRANSFORM_RATE_FOR_ANIMATION` ruled out; follow-up MoVE `AnimRate` (`0x77F5D0B5`) hook planned.
- **Auto-equip cycling kit:** Path 1 `pedWornEquip` verified on 14/19 cyclist donor pieces on Jason (`50–250 ms` each); needs filtering out the 5 slow-streaming slots or using protagonist-native catalog items before shipping as an opt-in toggle.
- **ANT+ FE-C support:** Intentionally deferred for BLE-only scope.

---

## 2. Known Limitations & Missing `1.0.2.1` Natives

| Item | Impact / Workaround |
|---|---|
| `SET_VEHICLE_FORWARD_SPEED` disables AI steering | Never call it during `native_ai`; use the 4-layer controller (`VH_HANDLING_SPEED_CAP` + `SET_DRIVE_TASK_CRUISE_SPEED` + gated CoM assist + `VH_PEDAL_BRAKE`). |
| `TASK_VEHICLE_DRIVE_TO_DESTINATION` fails on `tribike` | Produced zero steering toward an 11 km waypoint; use `TASK_VEHICLE_DRIVE_TO_COORD` with raw `MAP::_GET_WAYPOINT_COORDS()` or road-snapped route target coordinates. |
| No red-light stopping (`0x80`) | Per ViceHook's `docs/DRIVING.md` live tests on `1.0.2.1`, no driving style stopped vehicles at red lights. |
| Pathfinder vs. pink GPS polyline | `TASK_VEHICLE_DRIVE_TO_COORD` computes its own road-node route rather than reading the minimap's GPS polyline (same as GTBikeV's `DriveTo`). |
| Missing `IS_THIS_MODEL_A_BICYCLE` | Workaround: check `PED::IS_PED_ON_ANY_BIKE` or match `last_spawned_bike` against `kM1` 64-bit model keys. |
| Missing `GET_WIND_DIRECTION` | Workaround: `world_env.rs` reads GTA VI's live 3D wind vector via signature-guarded SEH-safe `sys::memRead` and falls back to scalar `MISC::GET_WIND_SPEED()` if the signature mismatches. |
| Missing `SET_ENTITY_ANIM_SPEED` | Pedaling animation cadence is driven by GTA's native gas pedal input rather than scaled to exact RPM. |
| Missing `GET_DISABLED_CONTROL_NORMAL` | Steering relies on `VEHICLE::SET_VEHICLE_STEER_BIAS` or optional ViceHook pipe `pad LX`. |
| Missing `IS_PAUSE_MENU_ACTIVE` | HUD hides automatically on dismount, screen fade-out, non-gameplay cam, and cinematic cam (`CAM::IS_GAMEPLAY_CAM_RENDERING`, `CAM::IS_SCREEN_FADED_IN`, `CAM::IS_CINEMATIC_CAM_RENDERING`); pause/map halts script ticks so ViceHook retains the last published overlay frame while paused. |
