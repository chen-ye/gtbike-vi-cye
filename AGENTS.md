# AGENTS.md

Index and working guide for **GTBikeVI** (indoor cycling mod for GTA VI `1.0.2.1` under VODKA + ViceHook `0.29.2`).

## Documentation Index

- [README.md](README.md) — Overview, architecture, CLI flags, BLE sensor precedence, autopilot modes, steering/calibration, imperial/metric units, and hotkeys.
- [docs/STATUS.md](docs/STATUS.md) — Verification matrix (live-verified vs. automated tests vs. untested live vs. backlog) and known `1.0.2.1` limitations / missing natives.
- [docs/RESEARCH.md](docs/RESEARCH.md) — Distilled GTBikeV (`0.8.0.4`) & GTA VI (`1.0.2.1` + ViceHook `0.29.2`) findings, bicycle model keys, native/export mappings, driving-style bits, UDP v2 wire protocol, and live-verified lessons.
- `docs/LOCAL_REFERENCES.md` *(gitignored, machine-local)* — Out-of-repo paths for game installs, VODKA deployment/log files, decompiled GTBikeV/BLE_Receiver sources, ViceHook clone, and `rea` outputs. If absent on a new machine, rely on the tracked docs above.

## Repository Map

- `crates/protocol` — Shared little-endian UDP v2 wire format (`CommandPacket` 56 B, `TelemetryPacket` 40 B, `cmd_flags`, `tel_flags`, `plugin_action`).
- `crates/physics` — `VirtualTrainer` cubic power-to-speed solver + `sync_external_decel`, `SterzoCalibration` (challenge handshake, deadband, scale, speed damping), and `GpxRecorder` (GPX 1.1).
- `crates/bridge` — Standalone Windows daemon (`gtbikevi-bridge.exe`): native `btleplug` BLE manager/scanner, FTMS (`0x1826`), HRM (`0x180D`), Elite Sterzo Smart, Web Bluetooth relay with multi-client ownership, optional `\\.\pipe\ViceHook` steering, UDP loop, and HTTP/WS server (`0.0.0.0:47612`).
- `crates/plugin` — ViceHook Rust plugin (`GTBikeVI.asi`): in-game bike spawning, 4-layer `native_ai` speed controller (`0x023C`), `road_follower` fallback, Sterzo steering bias, cycling protections, and 2D HUD.
- `web/` — Zero-bundler ESM + Lit Web UI (via import map), Biome, `tsc --noEmit`, and Playwright E2E specs.
- `scripts/deploy-vodka.ps1` — Builds and copies `GTBikeVI.asi` into VODKA's `mods\` directory.

## Build, Test, & Deploy

```powershell
# Rust tests (all crates)
cargo test --workspace

# Release builds
cargo build --release -p gtbikevi-bridge -p gtbikevi-plugin

# Deploy GTBikeVI.asi into VODKA's mods folder
.\scripts\deploy-vodka.ps1

# Web UI checks (run inside web/)
npm run lint        # Biome (single quotes in JS, double quotes in HTML)
npm run typecheck   # tsc --noEmit
npm run test:e2e    # Playwright (spins up bridge on test ports 47620-47622)
```

## Key Invariants & Working Rules

- **Do not modify game install directories** (GTA V or GTA VI). Treat them as strictly read-only.
- **Never commit `docs/LOCAL_REFERENCES.md` or decompiled/cloned upstream sources** (`GTBikeV.dll`, `BLE_Receiver.dll`, ViceHook clone, `rea` dumps). Only commit distilled notes in `docs/`.
- **Windows binary lock:** Stop `gtbikevi-bridge.exe` before rebuilding `-p gtbikevi-bridge`. Plugin-only changes (`-p gtbikevi-plugin`) do **not** require restarting the bridge; just redeploy `GTBikeVI.asi` and hot-reload plugins in game (`Insert` or `` ` `` → `reload`).
- **Never call `SET_VEHICLE_FORWARD_SPEED` during `native_ai`:** It overrides GTA VI bicycle physics and disables native AI steering. Use `VH_HANDLING_SPEED_CAP` (`0x03F0_E258`) + synced `SET_DRIVE_TASK_CRUISE_SPEED` + yaw/brake-gated gentle CoM assist + `VH_PEDAL_BRAKE`.
- **Keep `native_ai` driving style aligned with `0x023C`** (no dead-stop flags `0x1`/`0x2`/`0x80` unless intentionally changing obstacle behavior).
- **Web UI stack:** Keep `web/` zero-bundler ESM + Lit via import map, checked with Biome (`npm run lint`), `tsc --noEmit`, and Playwright (`npm run test:e2e`).
- **Protocol compatibility:** Preserve `CommandPacket::SIZE` (56 B) and `TelemetryPacket::SIZE` (40 B) or bump `PROTOCOL_VERSION` and update both Rust crates and `docs/RESEARCH.md`.
- **Safety for real smart trainers:** Always force `0%` grade to physical FTMS hardware whenever FTMS is mocked or telemetry goes stale (`> 1000 ms`).
