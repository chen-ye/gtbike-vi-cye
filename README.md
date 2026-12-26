# GTBikeVI

Ride a Bluetooth smart trainer, heart rate monitor, and Elite Sterzo Smart steering plate across Leonida in GTA VI (under VODKA and ViceHook).

![GTBikeVI live in GTA VI](docs/assets/gtbikevi-ingame.jpg)

## What it does

- Turns trainer watts into in-game bicycle speed using per-bike weight, aero drag (`CdA`), road vs. off-road rolling resistance, road grade, and live wind. See [docs/PHYSICS.md](docs/PHYSICS.md) for the model and bike profiles.
- Sends road grade, wind, and rolling resistance back to FTMS smart trainers, and drops resistance to `0%` if game telemetry stops.
- Draws an in-game bike computer overlay (auto-hiding on dismount) and serves a companion cockpit for PC, tablet, or phone.
- Builds and follows snap-to-road Leonida routes, resumes interrupted rides across crashes, and exports GPX 1.1 files with power, cadence, and heart rate.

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
- Either `GTBikeVI_*_x64-setup.exe` (per-user installer, recommended for `Start at Windows login`) or portable `GTBikeVI.exe` from [GitHub Releases](https://github.com/chen-ye/gtbike-vi-cye/releases/latest); both embed the web UI and `GTBikeVI.asi`

### 1. Launch and install the plugin

1. Run the installer (or double-click portable `GTBikeVI.exe`) to launch in desktop mode (closes to the system tray and zeros trainer grade on quit). You can enable `Start at Windows login` in `#settings` to launch minimized to the tray.
2. On a fresh install, set your units, weight, and FTP on the Rider Setup screen.
3. Open `#settings` and click `Install Plugin` to copy the embedded `GTBikeVI.asi` into VODKA's `mods\` folder (prefers `vodka-continued` and `vodka` installs over legacy paths).
4. Launch GTA VI, press `F11` (or open `Menu` -> `Respawn Bike` in `#ride`) to mount a bike, and pedal.

## Riding guide

### Sensors

Pair an FTMS smart trainer, heart rate monitor, and Elite Sterzo Smart from `#settings`:

- **Native Windows BLE.** Auto-connects or scans on the Windows host (default in `GTBikeVI.exe`).
- **Web Bluetooth.** Pairs from Chrome or Edge on a PC, tablet, or phone. Browsers require `localhost` or HTTPS for Web Bluetooth. For phones or tablets, use the built-in Cloudflare Quick Tunnel in `#settings` (one-click HTTPS URL and scannable QR code protected by a per-session token) or put port `47612` behind your own HTTPS reverse proxy (Caddy, nginx, Cloudflare Tunnel, or Tailscale Serve).
- **Mock sliders.** Built into `#settings` for testing without hardware.

Precedence per sensor: `Mock > Web Bluetooth > Native BLE > (HRM only: FTMS inline HR)`.

If a real smart trainer stays connected while FTMS mock mode is active, or if GTA VI stops sending telemetry for more than `1000 ms`, the bridge forces the trainer to `0%` grade so simulated climbs or stale data do not lock physical resistance.

### In-game hotkeys

| Key | Action |
|---|---|
| `F11` | Spawn selected bicycle and mount |
| `F12` | Toggle Bike Control (physics and steering override) on or off |
| `[` | Cycle bicycle model |
| `]` | Toggle autopilot on or off (requires override on) |
| `\` | Cycle in-game HUD mode (`Full`, `Compact`, `Minimal`, `Off`) |

GTBikeVI leaves `F1`–`F3` and `F5`–`F10` unbound for VODKA. `F4` opens ViceMenu, and `Insert` hot-reloads ViceHook plugins.

- **Autopilot.** `Native AI` (default) uses GTA VI's driving AI to steer around traffic and follow active routes; `Road Follower` applies local steering bias with live Sterzo override above `8%` input.
- **Steering.** Native steer bias works out of the box. Tune Deadband, Scale, Invert, and Zero Center in `#settings`.

### Routes

<table>
  <tr>
    <td width="77%"><img src="docs/assets/gtbikevi-routes-desktop.jpg" alt="GTBikeVI Leonida route builder and Roads surface overlay on desktop" /></td>
    <td width="23%"><img src="docs/assets/gtbikevi-routes-mobile.jpg" alt="GTBikeVI Leonida route builder and Roads surface overlay on mobile" /></td>
  </tr>
</table>

- Browse live rides and active routes in `View` mode; click `New Route` or `Edit` to drop anchors, drag pins, or drag legs along roads.
- Open the `Layers` popover (`Layers`, `Center`, `+`, `−` map toolbar) to switch `Day`/`Night`, toggle `Bike & Hazards` (simplified green overlay for bike lanes, paved paths, and unpaved trails, plus downhill bike routes and badges for broken bridges, drawbridges, and stunt jumps), `Roads` (highway, paved, dirt, tunnel, rail), and `Landmarks`, or click `Build/Rebuild Local Graph`.
- Route planning defaults to `Avoid stunt jumps / broken bridges` in `Routing` and shows clickable warning pills and elevation markers for hazards along a route (with a `Re-snap around gaps` prompt on older routes that cross broken spans).
- Import `.gpx` tracks, export saved routes as GPX 1.1, or convert your current ride trail into a route.

When road graph files are missing, `#routes` prompts you inline to download them into `~/.config/gtbikevi/leonida-map/` (no silent first-boot requests). To generate the full local Leonida road graph — including game-coded bike lanes, downhill bike routes, and stunt-jump/bridge metadata — directly from your read-only GTA VI install with [`vicerpf`](https://github.com/0x000NULL/vicerpf/releases):

```powershell
# Build local road graph, bike lanes, downhill routes, and hazard metadata
.\GTBikeVI.exe map build

# Or download the base road graph when game files / vicerpf are unavailable
.\GTBikeVI.exe map sync --remote-only
```

## Headless CLI and files

`GTBikeVI.exe` also runs headlessly from a terminal. Run `.\GTBikeVI.exe --help` to see all subcommands (`deploy-plugin`, `map`) and flags (such as `--headless` and `--minimized`).

Data layout:
- `~/.config/gtbikevi/config.toml`: Persistent `#settings` values (`defaults < config.toml < CLI flags`; mock toggles are never saved).
- `~/.config/gtbikevi/active-session.jsonl`: Append-only active ride journal resumed across crashes until `Reset Ride`.
- `~/.config/gtbikevi/routes/`: Saved editable route JSON files (GPX 1.1 is used for import/export interchange).
- `~/.config/gtbikevi/leonida-map/`: Cached Leonida road graph, shapes, regions, tile metadata, and `road-meta.json` (v2 bike-lane, downhill-route, and hazard metadata).
- `recordings/`: Exported GPX 1.1 rides.

## Building from source

Requires the [Rust toolchain](https://rustup.rs/) and [Bun](https://bun.sh/) (or Node.js):

```powershell
# Build GTBikeVI.asi and the self-contained GTBikeVI.exe (install web/ deps first so runtime UI embeds)
cd web && bun install && cd ..
cargo build --release -p gtbikevi-plugin -p gtbikevi-desktop

# Install GTBikeVI.asi into VODKA's mods folder (prefers vodka-continued / vodka)
.\target\release\GTBikeVI.exe deploy-plugin

# Tests and checks
cargo test --workspace
cd web && bun run lint && bun run typecheck && bun test && bun run test:e2e
```

## Further reading

- [docs/PHYSICS.md](docs/PHYSICS.md): Power-to-speed solver, per-bike profiles, wind, surface rolling resistance, FTMS safety, and autopilot control.
- [AGENTS.md](AGENTS.md): Repository layout, build/test commands, and engineering invariants.
- [docs/STATUS.md](docs/STATUS.md): Verification matrix, test counts, limitations, and backlog.
- [docs/RESEARCH.md](docs/RESEARCH.md): GTA VI + ViceHook technical reference, UDP v8 protocol, and `road_nodes.rpf` schema.
