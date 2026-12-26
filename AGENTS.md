# AGENTS.md

Agent working guide for **GTBikeVI** (indoor cycling mod for GTA VI `1.0.2.1` under VODKA + ViceHook `0.29.2`).

## Documentation Index

- [README.md](README.md) — User-facing overview, quick start, riding guide, CLI reference, and architecture summary.
- [GLOSSARY.md](GLOSSARY.md) — Canonical domain vocabulary for telemetry, physics, controls, sensors, routes, and rides.
- [docs/PHYSICS.md](docs/PHYSICS.md) — Cycling physics & vehicle control specification: Cardano cubic power-to-speed solver, signed headwind vector, 8-tier `phMaterialMgr` surface $C_{rr}$, braking & auto-brake, FTMS `0x11` safety, and the 4-layer `native_ai` + `road_follower` controllers.
- [docs/STATUS.md](docs/STATUS.md) — Ground-truth verification matrix (live-verified, automated tests, untested live, backlog) and known `1.0.2.1` limitations.
- [docs/RESEARCH.md](docs/RESEARCH.md) — Distilled GTBikeV (`0.8.0.4`) & GTA VI (`1.0.2.1` + ViceHook `0.29.2`) findings: bicycle keys, native/export mappings, driving styles, live wind & `phMaterialMgr` surface $C_{rr}$, UDP v8 wire protocol, ViceHook 2D overlay quirks, and `road_nodes.rpf` schema.
- `docs/LOCAL_REFERENCES.md` *(gitignored, machine-local)* — Out-of-repo paths for game installs, VODKA deployment/logs, decompiled GTBikeV/BLE_Receiver sources, ViceHook clone, and `rea` outputs. Rely on the tracked docs above if absent.

## Repository Map

- `crates/protocol` — Shared versioned UDP v8 `serde` + `postcard` wire envelopes (`BridgeToPlugin::{Command, Route(RouteTarget), SpawnAt(SpawnAtTarget)}`, `PluginToBridge::Telemetry`, 6-byte `GTB8`+version header, `CommandPacket` incl. `trainer_grade_pct` & `grade_override_pct`, `BikeProfile` / `BIKE_PROFILES` / `effective_crr` for all 6 bikes, incl. `Endurex Gravel` spawning `tribike`, `RouteTarget` with `upcoming_step_m` (`25 m`), `upcoming_origin_m`, & `upcoming_elev_dm`, `cmd_flags` incl. `MOCK_HRM`/`MOCK_STERZO`/`HRM_SCANNING`/`STERZO_SCANNING`/`GRADE_OVERRIDE`/`FTMS_SCANNING`, `tel_flags` with `HUD_MODE_MASK` `0x3000` & 3-bit `surface` tier `0xC080`, `plugin_action`).
- `crates/physics` — `VirtualTrainer` cubic solver (`step_with_crr`, `sync_external_decel`, 3 s zero-effort auto-brake), `SterzoCalibration`, `GpxRecorder` (GPX 1.1 + `RecorderSnapshot` + `wgs84_to_world` + parser/exporter), and `src/routes/{mod,types,geometry,graph,snap,router,overlay}.rs` (`RoadGraph` 59,186-node A\* snap-to-road router with RHD one-way polarity auto-normalization, true mid-edge polyline splitting, curved road shapes, `road-meta.json` `edge_class`, `10×` rail A\* penalty, `SurfaceBreakdown`/`SurfaceSpan`, and `RoadOverlayLines`, plus `tests/leonida_graph.rs`).
- `crates/bridge` — Embeddable library (`src/lib.rs`) and optional standalone dev binary (`gtbikevi-bridge.exe`): `src/config.rs` (`~/.config/gtbikevi/config.toml` + CLI override layering + optional `plugin_mods_dir`), native `btleplug` BLE manager/scanner (`trainer_filter`, `hrm_filter`, `sterzo_filter`), FTMS (`0x1826`, `cw = cda * air_density` with `|Δcw| >= 0.02` trigger), HRM (`0x180D`), Elite Sterzo Smart, Web Bluetooth relay with multi-client ownership, optional `\\.\pipe\ViceHook` steering, UDP v8 loop (including `SpawnAt` respawn-at-last-position, `cmd_flags::EQUIP_CYCLING_KIT`, per-sensor mock/scan & grade-override flags, `trainer_grade_pct`/`grade_override_pct`, and world-anchored 2 km / `25 m` upcoming terrain), per-bike `BikeProfile` physics (`weight_kg`, `cda`, `effective_crr`) with optional `bike_weight_override_kg`, embedded `GTBikeVI.asi` status/install (`crates/bridge/src/plugin_deploy.rs`, modern-first `vodka-continued`/`vodka` priority with `ViceHook.log` recency tie-breaker, `.off`/`.disabled` detection, `candidates`, `GET /api/plugin/status`, `POST /api/plugin/install`, `deploy-plugin` CLI), explicit Leonida map cache sync (`crates/bridge/src/map_sync.rs`, `POST /api/map/sync`, and `map sync` CLI; no silent first-boot download), token-gated Cloudflare Quick Tunnel (`crates/bridge/src/tunnel.rs`), durable `~/.config/gtbikevi/active-session.jsonl` ride journal, `~/.config/gtbikevi/routes/` storage + non-blocking A\* route snapping & active route runner, and Axum HTTP/WS server in `src/web/{mod,auth,routes_api,ws}.rs` (`0.0.0.0:47612`, cached `GET /api/map/roads`, `GET /api/map/{regions,landmarks,shields}`, and `GET/POST /api/desktop/autostart`; legacy `service.rs` removed).
- `crates/desktop` — Self-contained Windows superset binary (`GTBikeVI.exe`, `20.6 MB` release) built with Tauri v2 / WebView2: embeds `gtbikevi-bridge`, `GTBikeVI.asi`, and 134 runtime `web/` assets (`crates/desktop/build.rs`), configures a per-user NSIS installer (`GTBikeVI_<ver>_x64-setup.exe`) in `tauri.conf.json`, and serves GUI mode (system tray, hide-to-tray on close, safe `0%`-grade quit, single-instance guard, `tauri-plugin-autostart` + `--minimized`, `?desktop=1` WebBT hiding) or headless CLI mode (`--headless`, `deploy-plugin`, `map`).
- `crates/plugin` — ViceHook Rust plugin (`GTBikeVI.asi`): bike spawning (including `SpawnAt` coordinate teleport + mount), 4-layer `native_ai` speed controller (`0x023C`) & `road_follower` fallback (`src/autopilot.rs`), multi-waypoint route target snapping + minimap pin, live signed headwind + `phMaterialMgr` surface $C_{rr}$ (`src/world_env.rs`), SEH-safe memory/signature helpers (`src/mem.rs`), opt-in cycling kit equipper (`src/kit.rs` via `cmd_flags::EQUIP_CYCLING_KIT`), opt-in diagnostic probes (`src/probes.rs` + `CPathFind` `src/road_dump.rs`), and Concept B **WAHUU** physical bike-computer HUD (`src/hud.rs`, `src/hud_gfx.rs` GPU resource registry, v5 design parity with tabular fixed-slot digits, `IN-GAME` hysteresis, `GRADE`/`ELEV` at `T_VAL`, quiet footer showing `BIKE CTRL OFF` only when off, and premultiplied BGRA `5 min` plots + `5 Hz` translating elevation & `ElevRangeTracker` in `src/charts.rs`, auto-hiding when dismounted/faded/cinematic).
- `web/` — Zero-bundler ESM + Lit companion Web UI (`#ride` / `#routes` / `#settings` via import map, sharing tokenized companion primitives in `styles/{tokens,primitives,shell,ride,routes,settings}.css` and Light DOM Lit components in `src/ui/{icons,gtb-segmented,gtb-slider-field,gtb-collapsible-section,gtb-floating-card}.js`, keeping `#ride` LCD v5 tokens isolated): `src/gtb-app.js` (shell + first-run Rider Setup screen when `!config_exists`), `src/{telemetry-format,ride-store,ride-charts,ride-view,ride-minimap}.js` (`#ride` dual-pane cockpit with zoomable minimap + shields/landmarks & Ride Menu with `Bike Control`, `Respawn Bike` `role="radiogroup"` bike cards + `At Last Ride Pos`), `src/{settings-view,sensor-tokens,qr}.js` (`#settings` with `Install Plugin`, `Equip Cycling Kit`, `Start at Windows login`, Remote Phone Access QR, collapsed `Advanced` accordion, and desktop `?desktop=1` WebBT hiding), `src/{routes-view,routes-maplibre,routes-elevation,route-interaction,route-model,map-common,map-icons,map-url-state}.js` (MapLibre GL JS-only WebGL + PMTiles with offline GeoJSON resilience, grade-colored edit draft & elevation profile, Warm Earth `Roads` vector surface overlay with Day-map dirt `#8f4a2a`, default-ON `Landmarks` + region labels + compact 5-family highway shields, inline map-download prompt, 5-state map interaction FSM, pure reactive Route model + `localStorage` draft persistence), self-hosted SDF glyphs in `assets/glyphs/`, Biome, `tsc --noEmit` (`checkJs`), unit tests, and real-GPU Playwright E2E specs (`SwiftShader` under `CI=true`).
- `.github/workflows/` — `ci.yml` (Windows Rust tests/release build, Web Biome/typecheck/unit/Playwright E2E, and `build-road-meta.py` CLI smoke check) and `release.yml` (Windows x64 GitHub Release building via `tauri build --bundles nsis` and publishing `GTBikeVI_*_x64-setup.exe`, `GTBikeVI.exe`, `GTBikeVI.asi`, and `SHA256SUMS.txt` on `v*` tags or manual dispatch).
- `scripts/build-road-meta.py` — Stdlib Python 3 tool (with `--game-dir` / `GTAVI_DIR` and `--vicerpf` / `VICERPF` auto-detection) to extract/parse `road_nodes.rpf` XML (read-only on game files), build `~/.config/gtbikevi/leonida-map/road-meta.json`, and validate all 59,186 nodes.
- `scripts/vicehook-dev.py` (+ `scripts/test_vicehook_dev.py`) — Zero-dependency Python 3 stdlib CLI automating ViceHook `0.33.0` control pipe (`\\.\pipe\ViceHook`) commands, `ViceConsole.run` fallback, SHA-256-verified `.asi` deploy + hot-reload, pure-stdlib RGBA8 alpha-cropped `overlayshot`, `frameshot` (with HDR `R16G16B16A16_FLOAT` diagnostics), GTBikeVI HTTP `capture-hud` mode sweeps, `ffmpeg` `gfxcapture`/`ddagrab` capture, and safe dry-run-by-default `ViceHook.ini` configuration.
- `scripts/capture-readme-screenshots.mjs` — Zero-extra-dependency Playwright script to capture live `#ride`/`#routes` views and save desktop and mobile JPEGs in `docs/assets/` (read-only against the bridge).

## Build, Test, & Deploy

```powershell
# Rust tests (all crates)
cargo test --workspace

# Release builds
cargo build --release -p gtbikevi-bridge -p gtbikevi-plugin -p gtbikevi-desktop

# Deploy GTBikeVI.asi into VODKA's mods folder (prefers vodka-continued / vodka over legacy paths)
.\target\release\GTBikeVI.exe deploy-plugin

# Validate local road-meta.json against road-graph.json
uv run python scripts/build-road-meta.py --validate-only

# ViceHook 0.33.0 live console driving, hot-reload, and HUD capture (stdlib Python 3)
uv run python -m unittest scripts/test_vicehook_dev.py -v
uv run python scripts/vicehook-dev.py status
uv run python scripts/vicehook-dev.py reload --deploy
uv run python scripts/vicehook-dev.py overlayshot --crop
uv run python scripts/vicehook-dev.py capture-hud --modes full,comp,min --crop
uv run python scripts/vicehook-dev.py cmd perf

# Web UI checks (run inside web/; prefer bun on Windows where npm may not be installed)
bun run lint        # Biome (single quotes in JS, double quotes in HTML)
bun run typecheck   # tsc --noEmit (strict checkJs)
bun test tests/ble-parsers.test.js tests/route-model.test.js tests/route-interaction.test.js tests/qr.test.js
bun run test:e2e    # Playwright (spins up bridge on test ports 47620-47622; or npm run <script>)
```

## Key Invariants & Working Rules

- **Do not modify game install directories** (GTA V or GTA VI). Treat them as strictly read-only.
- **Never commit `docs/LOCAL_REFERENCES.md` or decompiled/cloned upstream sources** (`GTBikeV.dll`, `BLE_Receiver.dll`, ViceHook clone, `rea` dumps). Only commit distilled notes in `docs/`.
- **Windows binary lock:** Stop `GTBikeVI.exe` or `gtbikevi-bridge.exe` before rebuilding `-p gtbikevi-desktop` or `-p gtbikevi-bridge`. Plugin-only changes (`-p gtbikevi-plugin`) do **not** require restarting the bridge; copy `target\release\GTBikeVI.asi` into VODKA's `mods\` folder (or run `.\target\release\GTBikeVI.exe deploy-plugin` after rebuilding desktop) and hot-reload in game (`Insert` or `` ` `` → `reload`).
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
- **v5 HUD & Web UI parity (`GLOSSARY.md`):** Keep `GTBikeVI.asi` and `web/` aligned on canonical labels from [GLOSSARY.md](GLOSSARY.md), the `3`-size (`32/22/11`) `Bahnschrift` Condensed hierarchy, `#7c8ba1` muted ink, CSS `text-box-trim` vertical alignment on Web UI, `ELEV` everywhere (no live `Climb`), `Style 1` SI units, `POWER • MOCK` / `• SCAN HEART` inline status tokens, `5 min` chart tag, and a quiet footer showing `BIKE CTRL OFF` only when Bike Control is off.
- **Protocol compatibility:** Bump `PROTOCOL_VERSION` (currently `8`, 6-byte `GTB8`+version header + `postcard` payload) whenever changing `BridgeToPlugin` / `PluginToBridge` fields, and update both Rust crates and `docs/RESEARCH.md`.
- **Safety for real smart trainers:** Always force `0%` grade to physical FTMS hardware whenever FTMS is mocked or telemetry goes stale (`> 1000 ms`).
