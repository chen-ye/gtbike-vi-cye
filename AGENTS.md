# AGENTS.md

Agent working guide for **GTBikeVI** (indoor cycling mod for GTA VI `1.0.2.1` under VODKA + ViceHook `0.29.2`).

## Documentation Index

- [README.md](README.md) — User-facing overview, quick start, riding guide, CLI/service reference, and architecture summary.
- [docs/PHYSICS.md](docs/PHYSICS.md) — Cycling physics & vehicle control specification: Cardano cubic power-to-speed solver, signed headwind vector, 8-tier `phMaterialMgr` surface $C_{rr}$, braking & auto-brake, FTMS `0x11` safety, and the 4-layer `native_ai` + `road_follower` controllers.
- [docs/STATUS.md](docs/STATUS.md) — Ground-truth verification matrix (live-verified, automated tests, untested live, backlog) and known `1.0.2.1` limitations.
- [docs/RESEARCH.md](docs/RESEARCH.md) — Distilled GTBikeV (`0.8.0.4`) & GTA VI (`1.0.2.1` + ViceHook `0.29.2`) findings: bicycle keys, native/export mappings, driving styles, live wind & `phMaterialMgr` surface $C_{rr}$, UDP v6 wire protocol, ViceHook 2D overlay quirks, and `road_nodes.rpf` schema.
- `docs/LOCAL_REFERENCES.md` *(gitignored, machine-local)* — Out-of-repo paths for game installs, VODKA deployment/logs, decompiled GTBikeV/BLE_Receiver sources, ViceHook clone, and `rea` outputs. Rely on the tracked docs above if absent.

## Repository Map

- `crates/protocol` — Shared versioned UDP v6 `serde` + `postcard` wire envelopes (`BridgeToPlugin::{Command, Route(RouteTarget), SpawnAt(SpawnAtTarget)}`, `PluginToBridge::Telemetry`, 6-byte `GTB6`+version header, `BikeProfile` / `BIKE_PROFILES` / `effective_crr` for all 5 bikes, `RouteTarget` with `upcoming_step_m` & `upcoming_elev_dm`, `cmd_flags`, `tel_flags` with `HUD_MODE_MASK` `0x3000` & 3-bit `surface` tier `0xC080`, `plugin_action`).
- `crates/physics` — `VirtualTrainer` cubic solver (`step_with_crr`, `sync_external_decel`, 3 s zero-effort auto-brake), `SterzoCalibration`, `GpxRecorder` (GPX 1.1 + `RecorderSnapshot` + `wgs84_to_world` + parser/exporter), and `RoadGraph` (59,186-node A\* snap-to-road router with true mid-edge polyline splitting, curved road shapes, `road-meta.json` `edge_class`, `10×` rail A\* penalty, `SurfaceBreakdown`/`SurfaceSpan`, and `RoadOverlayLines`).
- `crates/bridge` — Embeddable library (`src/lib.rs`) and optional standalone dev binary (`gtbikevi-bridge.exe`): native `btleplug` BLE manager/scanner (`trainer_filter`, `hrm_filter`, `sterzo_filter`), FTMS (`0x1826`, `cw = cda * air_density` with `|Δcw| >= 0.02` trigger), HRM (`0x180D`), Elite Sterzo Smart, Web Bluetooth relay with multi-client ownership, optional `\\.\pipe\ViceHook` steering, UDP v6 loop (including `SpawnAt` respawn-at-last-position and 2 km upcoming terrain), per-bike `BikeProfile` physics (`weight_kg`, `cda`, `effective_crr`) with optional `bike_weight_override_kg`, embedded `GTBikeVI.asi` status/install (`crates/bridge/src/plugin_deploy.rs`, `GET /api/plugin/status`, `POST /api/plugin/install`, `deploy-plugin` CLI), explicit Leonida map cache sync (`crates/bridge/src/map_sync.rs`, `POST /api/map/sync`, and `map sync` CLI; no silent first-boot download), token-gated Cloudflare Quick Tunnel (`crates/bridge/src/tunnel.rs`), durable `~/.config/gtbikevi/active-session.jsonl` ride journal, `~/.config/gtbikevi/config.toml`, `~/.config/gtbikevi/routes/` storage + non-blocking A\* route snapping & active route runner, cached `GET /api/map/roads` (5-class road overlay JSON), Windows user-service + Tailscale Serve CLI (`service install|uninstall|status`), and Axum HTTP/WS server (`0.0.0.0:47612`).
- `crates/desktop` — Self-contained Windows superset binary (`GTBikeVI.exe`, `19.8 MB` release) built with Tauri v2 / WebView2: embeds `gtbikevi-bridge`, `GTBikeVI.asi`, and 116 runtime `web/` assets (`crates/desktop/build.rs`), serves GUI mode (system tray, hide-to-tray on close, safe `0%`-grade quit, single-instance guard, `?desktop=1` WebBT hiding) or headless CLI/service mode (`--headless`, `deploy-plugin`, `service`, `map`).
- `crates/plugin` — ViceHook Rust plugin (`GTBikeVI.asi`): bike spawning (including `SpawnAt` coordinate teleport + mount), 4-layer `native_ai` speed controller (`0x023C`), `road_follower` fallback, multi-waypoint route target snapping + minimap pin, live signed headwind + `phMaterialMgr` surface $C_{rr}$ (`world_env.rs`), opt-in diagnostic probes (`probes.rs` + `CPathFind` `road_dump.rs`), and Concept B **WAHUU** physical bike-computer HUD (`hud.rs` + premultiplied BGRA 5-min plots in `charts.rs`, auto-hiding when dismounted/faded/cinematic).
- `web/` — Zero-bundler ESM + Lit companion Web UI (`#ride` / `#routes` / `#settings` via import map): `src/gtb-app.js` (first-run Rider Setup screen when `!config_exists`, `#ride` dual-pane cockpit & Ride Menu with `Respawn Bike` `role="radiogroup"` bike cards + `At Last Ride Pos`, `#settings` with `Install Plugin`, Remote Phone Access QR, and collapsed `Advanced` accordion, and desktop WebView WebBT hiding under `?desktop=1`), `src/qr.js` (zero-dependency QR encoder), `src/ride-minimap.js`, `src/routes-view.js` (MapLibre GL JS + PMTiles + SVG fallback + Warm Earth `Roads` vector surface overlay with high-contrast Day-map dirt `#8f4a2a` + inline map-download prompt + explicit view/edit Route mode), `src/route-interaction.js` (5-state map interaction FSM), `src/route-model.js` (pure reactive Route model + `view`/`edit` mode helpers + `localStorage` draft persistence), Biome, `tsc --noEmit` (`checkJs`), unit tests, and Playwright E2E specs.
- `.github/workflows/` — `ci.yml` (Windows Rust tests/release build, Web Biome/typecheck/unit/Playwright E2E, and `build-road-meta.py` CLI smoke check) and `release.yml` (Windows x64 GitHub Release publishing `GTBikeVI.exe`, `GTBikeVI.asi`, and `SHA256SUMS.txt` on `v*` tags or manual dispatch).
- `scripts/deploy-vodka.ps1` — Builds bridge + plugin in release mode and copies `GTBikeVI.asi` into VODKA's `mods\` directory.
- `scripts/build-road-meta.py` — Stdlib Python 3 tool (with `--game-dir` / `GTAVI_DIR` and `--vicerpf` / `VICERPF` auto-detection) to extract/parse `road_nodes.rpf` XML (read-only on game files), build `~/.config/gtbikevi/leonida-map/road-meta.json`, and validate all 59,186 nodes.
- `scripts/capture-readme-screenshots.mjs` — Zero-extra-dependency Playwright script to capture live `#ride`/`#routes` views and save desktop and mobile JPEGs in `docs/assets/` (read-only against the bridge).

## Build, Test, & Deploy

```powershell
# Rust tests (all crates)
cargo test --workspace

# Release builds
cargo build --release -p gtbikevi-bridge -p gtbikevi-plugin -p gtbikevi-desktop

# Deploy GTBikeVI.asi into VODKA's mods folder
.\scripts\deploy-vodka.ps1

# Validate local road-meta.json against road-graph.json
uv run python scripts/build-road-meta.py --validate-only

# Web UI checks (run inside web/; prefer bun on Windows where npm may not be installed)
bun run lint        # Biome (single quotes in JS, double quotes in HTML)
bun run typecheck   # tsc --noEmit (strict checkJs)
bun test tests/ble-parsers.test.js tests/route-model.test.js tests/route-interaction.test.js tests/qr.test.js
bun run test:e2e    # Playwright (spins up bridge on test ports 47620-47622; or npm run <script>)
```

## Key Invariants & Working Rules

- **Do not modify game install directories** (GTA V or GTA VI). Treat them as strictly read-only.
- **Never commit `docs/LOCAL_REFERENCES.md` or decompiled/cloned upstream sources** (`GTBikeV.dll`, `BLE_Receiver.dll`, ViceHook clone, `rea` dumps). Only commit distilled notes in `docs/`.
- **Windows binary lock:** Stop `gtbikevi-bridge.exe` (or `Stop-ScheduledTask -TaskName GTBikeVI-Bridge`) before rebuilding `-p gtbikevi-bridge`. Plugin-only changes (`-p gtbikevi-plugin`) do **not** require restarting the bridge; redeploy `GTBikeVI.asi` and hot-reload in game (`Insert` or `` ` `` → `reload`).
- **ViceHook `0.29.2` 2D overlay quirks:** `drawGradient` radii/strokes and `drawTextFont` sizes scale by window height `H`, while `x`/`w` scale by width `W` — always lock horizontal HUD dimensions via `GRAPHICS::_GET_ASPECT_RATIO()` so ultrawide (`21:9`) doesn't stretch. `setTexturePixels` does not trigger ViceHook's dirty tracker when `drawImage` keeps the same texture ID, so pre-allocate a 2-slot ping-pong pair once (never in a loop) and alternate IDs on 1 Hz uploads; always free layers/textures in `__gtbikevi_unload`.
- **Persistence & Playwright E2E isolation:** Persistent config lives in `~/.config/gtbikevi/config.toml` (`defaults < config.toml < explicit CLI args`; ephemeral mock toggles are never persisted, and Web UI diffs never save one-off CLI overrides). Active rides append O(1) JSONL lines to `~/.config/gtbikevi/active-session.jsonl` and resume on restart until **Reset Ride**. Both are disabled automatically under `--no-config` or `--sim-native-ble`.
- **RoadGraph & `road-meta.json`:** `RoadGraph` loads 59,186 nodes plus optional `road-meta.json` (`edge_class` classifies edges as `paved`/`highway`/`dirt`/`tunnel`/`rail`, applying a `10×` A\* penalty to rail edges while preserving admissibility, and computes `SurfaceBreakdown` + `SurfaceSpan`), and snaps anchors via true mid-edge polyline splitting (`slice_edge_polyline`). `GET /api/map/roads` lazily serializes the 5-class overlay once into an `Arc<OnceLock<String>>` cache (`Cache-Control: public, max-age=3600` when ready, `no-store` while loading).
- **Never call `SET_VEHICLE_FORWARD_SPEED` during `native_ai`:** It overrides GTA VI bicycle physics and disables native AI steering. Use `VH_HANDLING_SPEED_CAP` (`0x03F0_E258`) + synced `SET_DRIVE_TASK_CRUISE_SPEED` + yaw/brake-gated gentle CoM assist + `VH_PEDAL_BRAKE`.
- **Keep `native_ai` driving style aligned with `0x023C`** (no dead-stop flags `0x1`/`0x2`/`0x80` unless intentionally changing obstacle behavior).
- **Web UI architecture & invariants:**
  - Keep `web/` zero-bundler ESM + Lit via import map, verified with Biome, `tsc --noEmit`, unit tests, and Playwright E2E.
  - Keep map interactions inside the 5-state FSM (`src/route-interaction.js`: `idle`, `panning`, `dragging-anchor`, `shaping-leg`, `just-committed`) and route data inside the pure reactive model (`src/route-model.js`: immutable `RouteDraft` source of truth separated from `DerivedSnap` and `RouteView`, plus explicit `view`/`edit` `RouteViewMode` transitions).
  - Persist only user-authored route draft fields to `localStorage` (`gtbikevi.routeDraft.v1`); keep tab navigation in URL hash state (`#ride`, `#routes`, `#settings`).
  - **MapLibre marker drag invariant:** Never call `ev.stopPropagation()` on `mousedown` or `touchstart` for `.map-anchor-pin` (only on `click`), or MapLibre's draggable `Marker` pointer listeners will stop firing.
  - **Strict `checkJs` JSDoc union rule:** In `@typedef` unions, keep the first union member on the `@typedef` opening line (never place a leading `|` on the next line before the first member) so TypeScript parses the union cleanly.
- **Protocol compatibility:** Bump `PROTOCOL_VERSION` (currently `6`, 6-byte `GTB6`+version header + `postcard` payload) whenever changing `BridgeToPlugin` / `PluginToBridge` fields, and update both Rust crates and `docs/RESEARCH.md`.
- **Safety for real smart trainers:** Always force `0%` grade to physical FTMS hardware whenever FTMS is mocked or telemetry goes stale (`> 1000 ms`).
