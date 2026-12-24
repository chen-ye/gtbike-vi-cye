# GTA VI & GTBikeV Research Notes

Reference findings gathered while building **GTBikeVI** against **GTA VI** (Xbox Series build `1.0.2.1`, PE timestamp `1794606036`) under **VODKA** + **ViceHook `0.29.2`** (`0x000NULL/vicehook`), and by inspecting **GTBikeV** (`0.8.0.4` `GTBikeV.dll`, `1.3.0.7` `BLE_Receiver.dll`).

---

## 1. GTBikeV Mechanics (What We Ported vs. Fixed)

### 1.1 Power-to-Speed Physics (`VirtualTrainer.cs`)

GTBikeV solves longitudinal cycling equilibrium with Cardano's cubic formula:

$$K_a (v + v_w)^2 v + m g (\sin\theta + C_{rr} \cos\theta) v - P = 0$$

- $\sin\theta = s / \sqrt{s^2 + 1}$, $\cos\theta = 1 / \sqrt{s^2 + 1}$ for fractional slope $s = \text{slopePct} / 100$
- $g = 9.806\ \text{m/s}^2$, $m = m_{\text{rider}} + m_{\text{bike}}$ (default `75 + 7.5 kg` in GTBikeVI)
- $v_w$ = headwind (`m/s`), positive opposing forward motion
- $K_a = 0.5 \cdot C_d A \cdot \rho$ (default `0.5 * 0.40 * 1.225 = 0.245` sea level ISA)
- $C_{rr}$ = rolling resistance (`0.004` tarmac, `0.002` concrete, `0.010` gravel/dirt, `0.020` sand/mud, `0.5` auto-brake after 10 s at zero power and zero cadence)
- Speed clamp: `< 0.05 m/s → 0`, max `25.0 m/s` (`90 km/h`)
- **Trainer difficulty:** scales **positive (uphill)** grade only; downhill stays unscaled (clamped `-15%..+20%` sent to FTMS trainers).
- **Slope scaling:** GTA V hills are unrealistically steep, so GTBikeV multiplies in-game slope by `0.5` (preserved as configurable `--slope-scale`).

### 1.2 Bugs in GTBikeV Intentionally Not Copied

1. **Aero constant init bug:** `VirtualTrainer.cs` initializes `_aeroCoefficient = 0.0006885f` (`DEFAULT_K_CONST * 0.0027`) until `AtmosphericCalculation` overwrites it. GTBikeVI always initializes $K_a = 0.5 \cdot C_d A \cdot \rho$.
2. **FTMS Control Point write throttling bug:** `FTMService.cs` throttles writes with `DateTime.Now.Ticks - LastCommandTime > 2000` (`0.2 ms`, not `2000 ms` = `20_000_000` ticks). GTBikeVI explicitly rate-limits FTMS Control Point writes to ≤ ~3 Hz.

### 1.3 GTBikeV Autopilot & Driving Style (`GTBikeVScript.cs`, `Utils.cs`)

- **Waypoint & wander:** For a manual map waypoint, GTBikeV calls `DriveTo(veh, WaypointPosition, speed, drivingStyle, 10f)` and continuously updates `DrivingSpeed` / `MaxDrivingSpeed`. It does **not** read the minimap's pink GPS polyline either — GTA's pathfinder selects the route. With no waypoint, it uses `CruiseWithVehicle` (`TASK_VEHICLE_DRIVE_WANDER`) with the same `drivingStyle`. At `0` speed, it clears ped tasks.
- **Driving flags (`Utils.CustomDrivingStyle`):**
  ```csharp
  SwerveAroundAllVehicles         // 0x4
  | SteerAroundStationaryVehicles // 0x8
  | SteerAroundObjects            // 0x20
  | AllowGoingWrongWay            // 0x200
  | UseShortCutLinks              // 0x40000 (not used in GTA VI scripts)
  ```
  GTBikeV deliberately **omits** `StopForCars` (`0x1`), `StopForPeds` (`0x2`), and `StopAtTrafficLights` (`0x80`) so riders weave around obstacles instead of stalling behind parked cars or at lights.
- **Speed actuation difference:** GTBikeV sets `ForwardSpeed = visualSpeed` every frame while keeping AI steering alive in GTA V. In **GTA VI `1.0.2.1`**, calling `SET_VEHICLE_FORWARD_SPEED` every frame **disables** native bicycle AI steering (see §3.1 below).

### 1.4 Reference GTBikeV Bicycle Presets (`Config.cs`)

| Preset | GTA V Model | Mass (kg) | Frontal Area (m²) | $C_d$ | Wheelbase (m) | $Z_{\text{CoM}}$ |
|---|---|---|---|---|---|---|
| Road | `TRIBIKE` | 6.9 | 0.40 | 0.89 | 0.95 | -0.35 |
| MTB | `SCORCHER` | 12.5 | 0.51 | 1.20 | 1.40 | -1.00 |
| Cruiser | `CRUISER` | 15.0 | 0.55 | 1.15 | 1.30 | -0.40 |
| BMX | `BMX` | 5.0 | 0.60 | 1.20 | 1.00 | -1.00 |

---

## 2. Hardware Protocols

### 2.1 BLE FTMS (`0x1826`)

| Characteristic | UUID | Direction | Notes |
|---|---|---|---|
| Feature | `00002ACC-...` | Read | `uint32` features + `uint32` target settings |
| Indoor Bike Data | `00002AD2-...` | Notify | `uint16` flags (bit 0 = `0` means *speed present*), speed (`0.01 km/h`), cadence (`0.5 rpm`), power (`sint16 W`), HR (`uint8 bpm`) |
| Control Point | `00002AD9-...` | Write + Indicate | Init: `0x00` (Request Control) → `0x01` (Reset) → `0x00` → `0x07` (Start). SIM mode `0x11`: `[0x11, wind_i16 (0.001 m/s), grade_i16 (0.01%), crr_u8 (0.0001), cw_u8 (0.01 kg/m)]`. ERG `0x05`: `[0x05, watts_i16]`. Responses start with `0x80`. |
| Status | `00002ADA-...` | Notify | Machine status updates |

### 2.2 BLE Heart Rate (`0x180D`)

Standard Heart Rate Measurement (`0x2A37`), supporting both 8-bit and 16-bit BPM payloads.

### 2.3 Elite Sterzo Smart

- Service UUID: `347b0001-7635-408b-8918-8ff3949ce592`
- Uses a challenge-response handshake (`gtbikevi_physics::sterzo_challenge_reply`):
  ```text
  shift = challenge % 11
  reply = ((challenge + 38550) ^ ((challenge << shift) | (challenge >> (16 - shift)))) % 65336
  ```
- Raw steering angles are normalized with configurable `deadzone_deg` (default `1.5°`), `scale` (default `1.0×`), and speed-sensitive damping (`center_deg` auto-zeroed when needed).

---

## 3. GTA VI (`1.0.2.1` + ViceHook `0.29.2`) Research & Live Findings

### 3.1 Critical RAGE 9 ABI Differences

From `0x000NULL/vicehook` (`sdk/inc/types.h`, `docs/SPAWNING.md`, `docs/DRIVING.md`):

- `Entity` / `Ped` / `Vehicle` is a **16-byte opaque struct** (`{uint64_t a, b}`), not a 32-bit int.
- `Vector3` is **16 bytes** (`{float x, y, z, _w}`), packing 2 VM cells.
- **Headings are in radians**, not degrees.
- **Model keys are 64-bit MurmurHash3 x64_128 (seed 0)**, not 32-bit joaat hashes.
- There is **no synchronous `CREATE_VEHICLE` native** — use ViceHook's `spawnVehicle(...)` C export.
- ViceHook hot-reloads plugins (`Insert` or `` ` `` → `reload`) from a copy in `%TEMP%\ViceHook`, so sockets should be released in `unloadHandlerRegister` / `DLL_PROCESS_DETACH`.

### 3.2 Verified Bicycle Model Keys (`menu/spawnlist.h` → `kM1`)

| Name | 64-bit Model Key (`1.0.2.1`) | Role |
|---|---|---|
| `tribike` | `0xC6886898E7AAE4AF` | Default road bike |
| `scorcher` | `0xB8A9409BD69C586C` | Mountain bike |
| `erode` | `0x80E3E11FE143AFD4` | Modern MTB |
| `bmx` | `0x70D54E4D43616BCB` | BMX |
| `cruiser` | `0xC90B5928E300DA7F` | Beach cruiser |
| `crusher` | `0x475005FA83394E3E` | Compact retro bike |
| `lombike` | `0x51FE21298AB08763` | Rental / electric bike |

### 3.3 Key Native & Export Mapping

| Purpose | GTBikeV (GTA V) | GTA VI / ViceHook Equivalent | Status |
|---|---|---|---|
| Current vehicle | `Ped.CurrentVehicle` | `PED::GET_VEHICLE_PED_IS_USING(ped, false)` (`0xE5D157829F6B52FE`) | Verified |
| On bike check | `IsOnBike` | `PED::IS_PED_ON_ANY_BIKE(ped)` (`0x94C74948338D2A83`) | Verified |
| Spawn bicycle | `World.CreateVehicle` | `spawnVehicle(modelKey, pos, heading, &out)` | Verified |
| Seat player | `Ped.SetIntoVehicle` | `PED::SET_PED_INTO_VEHICLE(ped, veh, -1)` (`0x61E3F9C208A4F29D`) | Verified |
| Direct speed (Road Follower / manual) | `ForwardSpeed = v` | `VEHICLE::SET_VEHICLE_FORWARD_SPEED(veh, v, false)` (`0x60ED09180606D50B`) | Verified (disables AI steering!) |
| Physics speed cap (`native_ai`) | `HandlingData` | `vehicleHandlingSet(veh, VH_HANDLING_SPEED_CAP, v)` (`0x03F0E258`) | Live-verified `ok=true` on `tribike` |
| Throttle / brake | `Vehicle.Throttle` | `vehiclePedal(veh, VH_PEDAL_GAS/BRAKE, value, ms)` | ViceHook `0.29.2+` (replaces driver pedal input for `ms`) |
| Native steering bias | `SteeringAngle` / control | `VEHICLE::SET_VEHICLE_STEER_BIAS(veh, bias)` | Live-verified on `tribike` |
| Waypoint | `World.WaypointPosition` | `HUD::IS_WAYPOINT_ACTIVE()` + `MAP::_GET_WAYPOINT_COORDS()` | Live-verified |
| Road-node lookup | `GetClosestVehicleNode` | `PATHFIND::GET_CLOSEST_VEHICLE_NODE_WITH_HEADING` | Live-verified (heading in radians) |
| Autopilot (waypoint) | `Task.DriveTo` | `TASK::TASK_VEHICLE_DRIVE_TO_COORD` (`0x9A6288581D5D55D0`) | Live-verified on `tribike` |
| Autopilot (wander) | `Task.CruiseWithVehicle` | `TASK::TASK_VEHICLE_DRIVE_WANDER` (`0x62CC82FFB7FEBD6A`) | Live-verified |
| Cruise speed update | `Ped.DrivingSpeed` | `TASK::SET_DRIVE_TASK_CRUISE_SPEED` | Verified |
| Prevent knock-off | `KnockOffVehicleType` | `PED::SET_PED_CAN_BE_KNOCKED_OFF_VEHICLE(ped, 1)` (`0xE4B883B7859ACA96`) | Verified |
| Invincible / wanted | `IsInvincible`, `WantedLevel` | `ENTITY::SET_ENTITY_INVINCIBLE`, `PLAYER::CLEAR_PLAYER_WANTED_LEVEL` | Verified |
| Wind speed | `GET_WIND_SPEED` | `MISC::GET_WIND_SPEED()` (`0xFBEEAF5B004818B1`) | Verified (`GET_WIND_DIRECTION` missing) |
| Ground Z & material | `World.GetGroundHeight` | `PATHFIND::_GET_GROUND_Z_AND_MATERIAL_FOR_3D_COORD` (`0x004F7197441A49C1`) | Deferred (for surface $C_{rr}$) |
| Bicycle model check | `Model.IsBicycle` | `IS_THIS_MODEL_A_BICYCLE` | Missing in `1.0.2.1` (use `IS_PED_ON_ANY_BIKE` / `kM1` keys) |
| Wind direction | `GET_WIND_DIRECTION` | — | Missing in `1.0.2.1` |
| Pedaling anim speed | `SET_ENTITY_ANIM_SPEED` | — | Missing in `1.0.2.1` |
| Disabled control read | `GET_DISABLED_CONTROL_NORMAL` | — | Missing in `1.0.2.1` |
| 2D HUD overlay | `LemonUI` / sprites | `drawRect`, `drawTextFont`, `showNotification` | Built into ViceHook |

### 3.4 Driving Style Flags (`docs/DRIVING.md`, GTA VI `1.0.2.1`)

Verified by ViceHook's `drive` tests (on a `banshee`) and script analysis (1,796 calls):

| Bit | Value | Script Calls | Behavior in GTA VI `1.0.2.1` |
|---|---|---|---|
| 0 | `0x1` | 264 | Waits behind a car, then goes around it |
| 1 | `0x2` | 236 | Stops for a ped (stalls indefinitely and never passes) |
| 2 | `0x4` | 222 | Waits behind a car, then goes around it |
| 4 | `0x10` | 90 | Common script flag (used in GTBikeVI `0x023C`) |
| 5 | `0x20` | 19 | Steer around objects (GTBikeV flag; used in GTBikeVI `0x023C`) |
| 7 | `0x80` | 185 | Common traffic flag (no red-light stop observed in ViceHook tests) |
| 9 | `0x200` | 22 | Allow going wrong way to pass (used in GTBikeVI `0x023C`) |
| 10 | `0x400` | 1 | Drives in reverse to target |
| 14 | `0x4000` | 266 | Slightly lower top speed in wander |
| 20 | `0x100000` | 280 | Common GTA VI traffic flag (not in GTA V) |
| 26 | `0x4000000` | 0 | Without a GPS route set, drive-to-point does not move at all |

- **Common GTA VI traffic style:** `0x104087` (wander/traffic default in `docs/DRIVING.md`).
- **ViceMenu's `autoDrive` / `driveToWaypoint`:** Uses `TASK_VEHICLE_DRIVE_WANDER(me, v, 20.0, 786603, false)` for wander and `TASK_VEHICLE_DRIVE_TO_COORD(me, v, MAP::_GET_WAYPOINT_COORDS(), 25.0, 0, 0, 0, 10.0, -1.0)` for waypoint (`drivingMode = 0` disables stopping/avoidance).
- **GTBikeVI's choice (`0x023C`):** `0x4 | 0x8 | 0x10 | 0x20 | 0x200` — closest match to GTBikeV's `Utils.CustomDrivingStyle` (weaves around traffic/objects without dead-stopping on peds or lights).

### 3.5 Live-Verified Lessons from `GTBikeVI.asi` Testing

1. **`SET_VEHICLE_FORWARD_SPEED` kills native bicycle AI steering:** Calling `SET_VEHICLE_FORWARD_SPEED` every frame overrides GTA VI's bicycle physics and disables AI steering entirely.
2. **`VH_HANDLING_SPEED_CAP` (`0x03F0_E258`) works on `tribike`:** `sys::vehicleHandlingSet(veh, VH_HANDLING_SPEED_CAP, target_mps)` returned `ok=true` and held speed tightly to target without disabling AI steering.
3. **`TASK_VEHICLE_DRIVE_TO_DESTINATION` failed on `tribike`:** Produced zero steering toward an 11 km waypoint. `TASK_VEHICLE_DRIVE_TO_COORD` with raw `MAP::_GET_WAYPOINT_COORDS()` steered cleanly along roads toward the waypoint.
4. **Why not pure `vehiclePedal(VH_PEDAL_GAS)` in `native_ai`:** ViceHook's `vehiclePedal` **replaces** the driver's pedal input for `ms`, so injecting gas fights the AI's own corner/obstacle braking. Meanwhile, GTA's bicycle drivetrain caps out low on steep climbs and high-watt efforts. Hence the 4-layer hybrid (`VH_HANDLING_SPEED_CAP` + synced `SET_DRIVE_TASK_CRUISE_SPEED` + yaw/brake-gated gentle CoM assist + `AI_SLOWING` / `sync_external_decel`).
5. **ViceHook overlay/input notes:** Avoid `F1`–`F3` and `F5`–`F10` (used by VODKA/larp) and `F4` (ViceMenu). `F11`, `F12`, `[`, `]`, `\` are conflict-free and non-numpad friendly.
6. **In-process UDP:** Localhost UDP (`127.0.0.1:47610` ↔ `47611`) works inside the VODKA runner process with zero stalls. On hot-reload, if `47610` is still briefly held, `GTBikeVI.asi` falls back to an ephemeral port and the bridge replies to the active telemetry source address.
7. **End-to-end `native_ai` (`0x023C`) + 4-layer controller proof:** Confirmed live in `ViceHook.log` on a ~9.5 km waypoint ride to `(-2982.9, 8101.0)`: AI braked on arrival (`dv=-8.39`, `assist=+0.00`, `slow=true`, virtual speed bled `10.8 → 7.1 m/s`), automatically transitioned to `wander (style=0x23c)`, and smoothly accelerated back up (`7.0/7.1 → 9.1/9.1`, then `assist=+1.12..+1.30` at higher target speed).

---

## 4. UDP v2 Wire Protocol (`crates/protocol`)

Fixed little-endian binary packets exchanged over localhost UDP:

- `MAGIC = 0x4754_4236` (`"GTB6"`), `PROTOCOL_VERSION = 2`
- Default ports: Bridge → Plugin `127.0.0.1:47610`, Plugin → Bridge `127.0.0.1:47611`
- **Stale-link fail-safes:**
  - If `GTBikeVI.asi` receives no `CommandPacket` for `> 1000 ms`, it releases speed/steering override and displays offline status on the HUD.
  - If `gtbikevi-bridge` receives no `TelemetryPacket` for `> 1000 ms`, it sends `0%` grade to any connected FTMS smart trainer (and forces `0%` whenever FTMS is mocked).

### 4.1 `CommandPacket` (Bridge → Plugin, 56 bytes, ~30 Hz)

| Offset | Type | Field | Notes |
|---|---|---|---|
| `0..4` | `u32` | `magic` | `0x4754_4236` |
| `4..6` | `u16` | `version` | `2` |
| `6..8` | `u16` | `flags` | `cmd_flags` bitmask (below) |
| `8..12` | `u32` | `seq` | Monotonic sequence number |
| `12..16` | `f32` | `target_speed_mps` | `VirtualTrainer` solved speed |
| `16..20` | `f32` | `power_w` | Instantaneous watts |
| `20..24` | `f32` | `cadence_rpm` | Cadence RPM |
| `24..28` | `f32` | `heart_rate_bpm` | Heart rate BPM (`0` if unavailable) |
| `28..32` | `f32` | `steer_norm` | Normalized steering (`-1.0..1.0`) |
| `32..36` | `f32` | `steer_angle_deg` | Raw/calibrated Sterzo angle (deg) |
| `36..40` | `f32` | `brake` | Brake (`0.0..1.0`) |
| `40..44` | `f32` | `distance_m` | Recorded ride distance (m) |
| `44..48` | `u32` | `elapsed_s` | Moving time (s) |
| `48..52` | `u32` | `action_seq` | Incremented on each Web UI action |
| `52` | `u8` | `action_code` | `plugin_action` code (below) |
| `53` | `u8` | `action_arg` | Optional arg (e.g., bike index) |
| `54..56` | `[u8; 2]` | *(reserved)* | Zero padding |

- **`cmd_flags`:** `ACTIVE (1<<0)`, `AUTOPILOT (1<<1)`, `TRAINER_OK (1<<2)`, `STERZO_OK (1<<3)`, `RECORDING (1<<4)`, `MOCK_MODE (1<<5)`, `NATIVE_STEER (1<<6)`, `AUTO_NATIVE_AI (1<<7)`, `IMPERIAL_UNITS (1<<8)`.
- **`plugin_action`:** `NONE (0)`, `SPAWN_BIKE (1)`, `CYCLE_BIKE (2)`, `TOGGLE_OVERRIDE (3)`, `TOGGLE_AUTOPILOT (4)`, `TOGGLE_HUD (5)`, `SELECT_BIKE (6)`.

### 4.2 `TelemetryPacket` (Plugin → Bridge, 40 bytes, ~20 Hz)

| Offset | Type | Field | Notes |
|---|---|---|---|
| `0..4` | `u32` | `magic` | `0x4754_4236` |
| `4..6` | `u16` | `version` | `2` |
| `6..8` | `u16` | `flags` | `tel_flags` bitmask (below) |
| `8..12` | `u32` | `seq` | Monotonic sequence number |
| `12..16` | `f32` | `grade_pct` | Smoothed road grade (`%`) |
| `16..20` | `f32` | `actual_speed_mps` | `GET_ENTITY_SPEED(veh)` |
| `20..24` | `f32` | `wind_speed_mps` | `GET_WIND_SPEED()` |
| `24..28` | `f32` | `pos_x` | World X |
| `28..32` | `f32` | `pos_y` | World Y |
| `32..36` | `f32` | `pos_z` | World Z |
| `36..40` | `f32` | `heading_rad` | Heading in radians |

- **`tel_flags`:** `ON_BIKE (1<<0)`, `IN_AIR (1<<1)`, `IN_WATER (1<<2)`, `OVERRIDE_ON (1<<3)`, `AUTOPILOT_ON (1<<4)`, `HUD_ON (1<<5)`, `AI_SLOWING (1<<6)`, `BIKE_IDX_MASK (0x0F00, shift 8)`.

---

## 5. Upstream References

- **ViceHook:** https://github.com/0x000NULL/vicehook (`docs/DRIVING.md`, `docs/SPAWNING.md`, `sdk/inc/main.h`, `menu/spawnlist.h`, `menu/menu.cpp`)
- **GTBikeV:** Decompiled reference `GTBikeV.dll` (`0.8.0.4`) and `BLE_Receiver.dll` (`1.3.0.7`) (`VirtualTrainer.cs`, `GTBikeVScript.cs`, `Utils.cs`, `Config.cs`, `FTMService.cs`)
- **Bluetooth SIG Specs:** FTMS (`0x1826`), Heart Rate (`0x180D`), GPX 1.1 with Garmin `TrackPointExtension`
