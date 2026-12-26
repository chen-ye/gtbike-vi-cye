# GTA VI & GTBikeV Research Notes

Reference findings gathered while building **GTBikeVI** against **GTA VI** (Xbox Series build `1.0.2.1`, PE timestamp `1794606036`) under **VODKA** + **ViceHook `0.29.2`** (`0x000NULL/vicehook`), and by inspecting **GTBikeV** (`0.8.0.4` `GTBikeV.dll`, `1.3.0.7` `BLE_Receiver.dll`).

---

## 1. GTBikeV Mechanics (What We Ported vs. Fixed)

### 1.1 Power-to-Speed Physics (`VirtualTrainer`)

GTBikeV solves longitudinal cycling equilibrium with Cardano's cubic formula:

$$K_a (v + v_w)^2 v + m g (\sin\theta + C_{rr} \cos\theta) v - P = 0$$

- $\sin\theta = s / \sqrt{s^2 + 1}$, $\cos\theta = 1 / \sqrt{s^2 + 1}$ for fractional slope $s = \text{slopePct} / 100$
- $g = 9.806\ \text{m/s}^2$, $m = m_{\text{rider}} + m_{\text{bike}}$ (default `75 + 7.5 kg` in GTBikeVI)
- $v_w$ = signed headwind (`m/s`), positive opposing forward motion, negative assisting tailwind
- $K_a = 0.5 \cdot C_d A \cdot \rho$ (default `0.5 * 0.40 * 1.225 = 0.245` sea-level ISA)
- $C_{rr}$ = dynamic rolling resistance by surface tier (`0.003` concrete, `0.004` tarmac, `0.006` rough paved, `0.009` hardpack/dirt, `0.010` grass, `0.012` gravel, `0.016` mud, `0.020` sand; `0.5` auto-brake after `3.0 s` at zero power and zero cadence)
- Speed clamp: `< 0.05 m/s → 0`, max `25.0 m/s` (`90 km/h`)
- **Trainer difficulty:** scales **positive (uphill)** grade only; downhill stays unscaled (clamped `-15%..+20%` sent to FTMS trainers).
- **Slope scaling:** GTA hills are unrealistically steep, so GTBikeV multiplies in-game slope by `0.5` (preserved as configurable `--slope-scale`).

### 1.2 Bugs in GTBikeV Intentionally Not Copied

1. **Aero constant init bug:** `VirtualTrainer.cs` initializes `_aeroCoefficient = 0.0006885f` (`DEFAULT_K_CONST * 0.0027`) until `AtmosphericCalculation` overwrites it. GTBikeVI always initializes $K_a = 0.5 \cdot C_d A \cdot \rho$.
2. **FTMS Control Point write throttling bug:** `FTMService.cs` throttles writes with `DateTime.Now.Ticks - LastCommandTime > 2000` (`0.2 ms`, not `2000 ms` = `20_000_000` ticks). GTBikeVI explicitly rate-limits FTMS Control Point writes to ≤ ~3 Hz (with immediate writes on meaningful grade, surface, or wind changes).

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
- **Speed actuation difference:** GTBikeV sets `ForwardSpeed = visualSpeed` every frame while keeping AI steering alive in GTA V. In **GTA VI `1.0.2.1`**, calling `SET_VEHICLE_FORWARD_SPEED` every frame **disables** native bicycle AI steering (see §3.5 below).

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
- ViceHook hot-reloads plugins (`Insert` or `` ` `` → `reload`) from a copy in `%TEMP%\ViceHook`, so sockets, layers, markers, and textures must be released in `unloadHandlerRegister` / `DLL_PROCESS_DETACH`.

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
| Direct speed (`road_follower` / manual) | `ForwardSpeed = v` | `VEHICLE::SET_VEHICLE_FORWARD_SPEED(veh, v, false)` (`0x60ED09180606D50B`) | Verified (disables AI steering!) |
| Physics speed cap (`native_ai`) | `HandlingData` | `vehicleHandlingSet(veh, VH_HANDLING_SPEED_CAP, v)` (`0x03F0E258`) | Live-verified `ok=true` on `tribike` |
| Throttle / brake | `Vehicle.Throttle` | `vehiclePedal(veh, VH_PEDAL_GAS/BRAKE, value, ms)` | ViceHook `0.29.2+` (replaces driver pedal input for `ms`) |
| Native steering bias | `SteeringAngle` / control | `VEHICLE::SET_VEHICLE_STEER_BIAS(veh, bias)` | Live-verified on `tribike` |
| Waypoint | `World.WaypointPosition` | `HUD::IS_WAYPOINT_ACTIVE()` + `MAP::_GET_WAYPOINT_COORDS()` + `HUD::SET_WAYPOINT_OFF()` | Live-verified |
| Native GPS route line | `SetNewWaypoint` | `TASK::_0x43D5F41AED047FF0(x, y, z, 0)` (RVA `0x044C3730`, Slot 0 `WaypointManager`) | Implemented in `route_gps.rs` (pending live ride test) |
| Minimap route pin | Blip native | `mapMarkerAdd` / `mapMarkerMove` / `mapMarkerRemove` | ViceHook `0.29.2` export (replaced in Route Mode by Slot-0 GPS waypoint) |
| Road-node lookup | `GetClosestVehicleNode` | `PATHFIND::GET_CLOSEST_VEHICLE_NODE_WITH_HEADING` | Live-verified (heading in radians) |
| Autopilot (waypoint / route) | `Task.DriveTo` | `TASK::TASK_VEHICLE_DRIVE_TO_COORD` (`0x9A6288581D5D55D0`) | Live-verified on `tribike` |
| Autopilot (wander) | `Task.CruiseWithVehicle` | `TASK::TASK_VEHICLE_DRIVE_WANDER` (`0x62CC82FFB7FEBD6A`) | Live-verified |
| Cruise speed update | `Ped.DrivingSpeed` | `TASK::SET_DRIVE_TASK_CRUISE_SPEED` | Verified |
| Prevent knock-off | `KnockOffVehicleType` | `PED::SET_PED_CAN_BE_KNOCKED_OFF_VEHICLE(ped, 1)` (`0xE4B883B7859ACA96`) | Verified |
| Invincible / wanted | `IsInvincible`, `WantedLevel` | `ENTITY::SET_ENTITY_INVINCIBLE`, `PLAYER::CLEAR_PLAYER_WANTED_LEVEL` | Verified |
| Wind speed / live vector | `GET_WIND_SPEED` / `GET_WIND_DIRECTION` | `world_env.rs` signature-guarded live 3D wind vector + `MISC::GET_WIND_SPEED()` (`0xFBEEAF5B004818B1`) fallback | Verified (`GET_WIND_DIRECTION` missing; see §3.6) |
| Ground Z & material | `World.GetGroundHeight` | Raw 7-slot `MISC::_GET_GROUND_Z_AND_MATERIAL_FOR_3D_COORD` (`0x004F7197441A49C1`, RVA `0x3E858B0`) + `phMaterialMgr` (`RVA 0xA9B33C0`) | Implemented in `world_env.rs` (see §3.6; opt-in `;` probe in `probes.rs`) |
| Bicycle model check | `Model.IsBicycle` | `IS_THIS_MODEL_A_BICYCLE` | Missing in `1.0.2.1` (use `IS_PED_ON_ANY_BIKE` / `kM1` keys) |
| Pedaling anim speed | `SET_ENTITY_ANIM_SPEED` | ECS Blackboard -> MoVE pipeline (`0xFD3C3275` float pedal rate, `0x42DA9210` int pedal state; see §3.7) | `SET_ENTITY_ANIM_SPEED` / `TASK_PLAY_ANIM` missing; `MOVE_RATE` & `TRANSFORM_RATE` ruled out on bicycles; opt-in `,` probe in `cadence_probe.rs` (**tabled**, see §3.7) |
| Disabled control read | `GET_DISABLED_CONTROL_NORMAL` | — | Missing in `1.0.2.1` |
| Pause/Map HUD hide | `IS_PAUSE_MENU_ACTIVE` | `CAM::IS_GAMEPLAY_CAM_RENDERING`, `CAM::IS_SCREEN_FADED_IN`, `CAM::IS_CINEMATIC_CAM_RENDERING` | `IS_PAUSE_MENU_ACTIVE` missing; pause/map halts script ticks so ViceHook retains last published frame while paused |
| Outfit / cycling kit | `SET_PED_COMPONENT_VARIATION` | `outfitSave`, `outfitApply`, `outfitRelease`, `pedWornKeys`, `pedWornEquip`, `catalogGet("clothing")` | Built into ViceHook `0.29.2`; opt-in `crates/plugin/src/kit.rs` uses MIT-licensed `ACDevkit/Kerosene` 12-byte MetaPed keys (`[item_le32, pack_le32, (gender<<4)\|1, 0x00, 0x0F, 0xFF]`) with `outfitSave` + `pedWornEquip` |
| 2D HUD overlay | `LemonUI` / sprites | `drawRect`, `drawGradient`, `drawTextFont`, `getTextWidthFont`, `layerBegin`/`layerEnd`/`layerDraw`/`layerFree`, `createTextureFromPixels`/`setTexturePixels`/`drawImage`, `showNotification` | Built into ViceHook |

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

### 3.6 Live World Environment: Signed Headwind & `phMaterialMgr` Surface $C_{rr}$ (`crates/plugin/src/world_env.rs`)

All direct game memory reads use SEH-safe `sys::memRead` gated behind exact `1.0.2.1` instruction byte signatures and strict bounds checks:

- **Live signed headwind:**
  - Verifies the 9-byte prologue signature at `RVA 0x3E950E0` before reading wind globals (`RVA 0xAB46410` direction override, `0x9FEFFB4` flags, `0x9FEFFC0` wind vector, `0x9FEFFCC` scale, and `*(ptr@0x9E44F08) + 0x170/+0x180`).
  - Projects world wind velocity `(wx, wy)` against horizontally normalized bike forward `(fx_u, fy_u)` as `-(wx * fx_u + wy * fy_u)` (positive = headwind, negative = tailwind, clamped `±30 m/s`), falling back to scalar `MISC::GET_WIND_SPEED()` if the signature mismatches or a read fails.
- **Live surface material $C_{rr}$:**
  - Calls `MISC::_GET_GROUND_Z_AND_MATERIAL_FOR_3D_COORD` (`0x004F7197441A49C1`) via raw 7-slot `nativeInit`/`nativePush64`/`nativeCall` with `include_flags = 0x91` (world + props/bridges + water) and 16-byte aligned out-buffers (`ViceHook` `0.29.2`'s generated Rust wrapper had mismatched arg types `p4: Entity`; fixed in the `0.34.0` SDK header to `p4: u64, p5: u64` with the same 7-slot ABI — see §6.1).
  - Verifies the 10-byte code signature at `RVA 0x3EB1CAB` before lazily loading `phMaterialMgr` at `RVA 0xA9B33C0` (`count` at `+0x18`, `stride` at `+0x1C`, `array` at `+0x20`, ASCII name pointer at entry `+0x18`), hashes each name with case-insensitive `joaat`, and maps it via `surface::classify_material_name` into the 8 protocol surface tiers.
  - Samples at **4 Hz** with **2-reading hysteresis** (`~0.5 s`) so curb lines or painted markings do not chatter resistance; falls back to `PATHFIND::IS_POINT_ON_ROAD` (`TARMAC` vs `GRASS`) if ground lookup or material load is unavailable.

### 3.7 Bicycle Pedaling Pipeline: ECS Blackboard → MoVE (`crates/plugin/src/cadence_probe.rs`)

Live testing ruled out both native rate overrides on bicycles in GTA VI `1.0.2.1`:
- `PED::SET_PED_MOVE_RATE_OVERRIDE` (capped at `1.15×`) affects locomotion tasks, not mounted bicycle MoVE clip playback.
- `VEHICLE::SET_TRANSFORM_RATE_FOR_ANIMATION` targets vehicle transform animations (e.g. convertible roofs/doors), not rider pedaling.

Disassembly of `game_scarlett_master.exe` (`1.0.2.1`) established the real 3-stage ECS Blackboard → MoVE bicycle pedaling pipeline:

1. **Stance writer (`0x0127B980` → `0x009F03F0`), `bb_desync` latch (`0x779DE490`), coast bool (`0x0000_0003_43F8_EDCE`), & ActionTree dirty flag (`0x04E371C0`):** Computes bicycle pedaling state (`0` = `COAST`/`FREEWHEEL`, `1` = `KICKOFF`, `2` = `CRUISE`/`PEDAL`, `3` = `SPRINT`) and writes integer key **`0x42DA9210`** (flags `0x8000`, zero-extended `mov edx, 0x42DA9210` at `0x0127BEDE`) plus `veh_control` (`RVA 0x04EC2D10`) fields `+0xE8` (`i32` state), `+0xEC` (`f32` effort), `+0xF0` (`u8` coast flag), and `+0xF1` (`u8` pedal active). At `0x0127BE21`, `0x0127B980` checks the 64-bit coast bool **`0x0000_0003_43F8_EDCE`** (`0x0000_0003_2456_C4E8 + 0x1FA2_28E6` at `0x0127BBAB..0x0127BC16`, read via `BbTryGetBool` `0x0004D4A0`, written via `BbSetBool` `0x00264AC0` with `flags = 3`): when `1`, it jumps straight to `0x0127BECD` to request `state = 0` (`COAST`). At `0x0127BECA..0x0127BFC8`, `0x0127B980` compares `0x42DA9210` against the latched state key **`0x779DE490`** (`mov edx, 0x779DE490` at `0x0127BEF9`, zero-extended to `u64`): if either key is missing or `latched != state`, it sets `bb_desync = 1` and debounces transitions at **`251 ms`** (`0xFB`, `0x0127BF33`) and **`501 ms`** (`0x1F5`, `0x0127BF9F`/`0x0127BFCF`) before edge-calling `0x009F03F0(ped_ptr, veh_id, state)` at `0x0127BFE3` (`E8 rel32`, `disp_mod8 = 4`) and pulsing **`*(u8*)(ActionDirtyComp(ped_id) + 0x62) = 1`** (`0x0127BFF4..0x0127BFFD`, `xchg byte ptr [rax+0x62], cl`). On player peds, **`0x0127BFE8` (`or [rsp+0x40], bl; jne skip`) skips the `+0x62` pulse**, leaving ActionTree stuck in `Pedal (2)` until manually pulsed. Additionally, **`0x02090430`** applies Path-B braking when coasting is requested while `ACT_GAS > 0.0` (and **`0x003C5330`** checks clip tag **`0xB28FD055`** at `0x003C533D`). Releasing `ACT_GAS` via **`vehiclePedal(veh, VH_PEDAL_GAS, 0.0, 60)`** (and running `cadence_probe.tick` *after* `autopilot.tick` so `ACT_GAS` is never overwritten on the same frame) was intended to avoid Path-B braking and yield freewheel coasting at speed with zero code patches while keeping `native_ai` steering intact; live testing of `6e542d4` showed the bike still braked sharply (see **Live Test Outcome** below). In non-`native_ai` (manual / `road_follower`) mode, `autopilot.rs` likewise gates gas (`Some(0.4)`) on `cadence_rpm > 5.0` (preventing flywheel spindown at `rpm == 0` from holding throttle) and explicitly sends `Some(0.0)` when `cadence_rpm <= 5.0 && applied_speed > 0.1`.
2. **Rate runner (`0x01221FE0`, vtable `0x065C7310` → `0x051DB2E0`) & zero-patch live RPM muting:** Evaluates and flushes float key **`0xFD3C3275`** (flags `0x000A`, bicycle pedal rate multiplier) into the rider's `CBlackboard` (`ped_bb_comp + 0x40`). Called at `0x051DB23A` (`E8 rel32`, `disp_mod8 = 3`); **`rdx` (`ctx`) is `CPed*`**, not `CBlackboard*`, so player matching compares `*(u32*)(ctx + 0x9C) == player_ped_id`. To override `0xFD3C3275` with **zero code patching**, `cadence_probe.rs` walks the live signal-runner hash table via SEH-safe `mem_read_*` reads (never caching a raw runner pointer across ticks): `mgr = *(usize*)(base + 0x09FEEFC8)` → `buckets = *(usize*)(mgr + 0xB8)` → `cat_id = *(u32*)(base + 0x09A9E970)` (both version-gated by `[UNIQUE]` signatures `SIG_RUNNER_MGR_CAT` at `0x003205D2` and `SIG_RUNNER_CAT_REM` at `0x020C46AC`) → `bucket = buckets + (ped_id & 0x1FFFF) * 16` (`0x04E7CA20`, `0x008298A7`) → `cat_count`/`cat_entries` (`+0x04`/`+0x08`, stride `0x18`, `cat_id` at `+0x10`) → `cont_count`/`containers` (`+0x04`/`+0x08`) → `run_count`/`runners` (`container + 0x34`/`+0x38`, `0x051DB1E0`) → matches `runner + 0x00 == base + 0x065C7310` and `*(u32*)(*(usize*)(runner + 0x10)) == 0xFD3C3275`. Atomically storing **`runner->count = 0`** (`+0x0C`, `AtomicU32::store(0, Release)`) causes `0x051DB2E0` (`8B 41 0C; test rax, rax; jz skip`) to skip overwriting `0xFD3C3275`, so `0x00320C60(ped_id, 0xFD3C3275, rate)` writes persist across frames. This is **100% destructor-safe**: the destructor **`0x0141CDD0`** (`vtable[3]`) unconditionally zeros `+0x0C` and frees `entries` (`+0x10`) solely by testing `entries != NULL`. Leaving `HookLiveCadence` pedaling, dismounting, changing ped, or unloading (`__gtbikevi_unload`) re-walks the live bucket table and restores `count = 1` if still `0`.
3. **6-phase `fwAnimDirector` → `fwMoveNetworkPlayer` manager (`0x04D9FA40`), child sub-networks, & universal `InsertFloatInner` funnel (`0x04E4DFB2` → `0x04DA2EE0`):** The earlier `CTaskMotionBase` reader `0x05268890` (`0x05268721`, `0x030A433B`) is on-foot only and never runs on `tribike`. Instead, `DumpMove` gets `mgr = 0x04D9FA40(entity_id)` for **both** `player_ped_id` and `player_veh_id` and traverses `fwAnimDirector` via SEH-safe `mem_read_*` calls (keeping `0x05306060`'s signature strictly as a version gate for `RVA_MOVE_COMP_TYPE = 0x0ABBE908` — **never calling `0x05306060`**, because empty `0x1E` slots make it index `mgr + 0xA0 + 0x1E * 8 = mgr + 0x190`, reading `u32 m_ComponentCount` as a pointer and crashing with `0xC0000005`): `move_type = *(u8*)(base + 0x0ABBE908)` (`< 22`), `mgr + 0x18..+0x9C` is the `22 × 6` `u8` index map (`phase = -1..=4`, `k = 0..6`, empty sentinel `0x1E`), `mgr + 0xA0..+0x190` is `fwAnimDirectorComponent* m_Components[30]`, `mgr + 0x190` is `u32 m_ComponentCount` (`<= 30`), `comp + 0x11 == move_type`, and `comp + 0x18` is `fwMoveNetworkPlayer*`. Child sub-network players are linked via `root + 0x218` (`first_child`) → `child + 0x210` (`next_sibling`, bounded to 16 children per slot and deduplicated by pointer). Each `fwMoveNetworkPlayer` holds **5** `mvParameterBuffer`s (stride `0x30`): inputs (`+0x10` idx `0..2`) at **`+0x18`, `+0x48`** and outputs (`+0x78` idx `0..3`) at **`+0x80`, `+0xB0`, `+0xE0`**, each carrying `base` at `+0x08`, **`type_mask: u64` at `+0x18`**, `count` at `+0x24`, `used` at `+0x26`, and `cap` at `+0x28`. `DumpMove` walks those downward-packed buffers (`[base + cap - used .. base + cap]`, bounded by `count.min(512)`), skips tombstones (`ptype == 0`) while advancing `off += stride`, and decodes every `ptype` verified against `InsertFloatInner`'s jump table (`0x04DA2EE0`):
   - `0x00`: tombstone (skipped)
   - `0x02`, `0x03`, `0x0D`: `bool` (`((meta_u16 >> 13) & 1) != 0` at `+0x0C`)
   - `0x04`: `f32` at `+0x10`
   - `0x06`: `i32` at `+0x10`
   - `0x01`, `0x05`, `0x08`, `0x0E`, `0x10`: `u32` at `+0x10`
   - `0x0A`: event (hash at `+0x08`)
   - `0x09`, `0x0B`, `0x0C`: `vec4` (`4 × f32` at `+0x10`)
   - `0x1A`: clip (`u64` at `+0x28`)
   - `0x0F`, `0x11`, `0x13..=0x18`, `0x1B..=0x24`: pointer (`u64` at `+0x10`)
   - Any other `ptype`: raw hex fallback from `+0x10`
   When built with `--features cadence-hooks`, it also sniffs `InsertFloatInner` at **`0x04E4DFB2`** (`disp_mod8 = 3`, `(entry: *mut u8) -> u64`) filtered against the discovered ped/bike `[base, base + cap]` atomic range table.

**How to run the `,` (`VK_OEM_COMMA`) Cadence MoVE Probe:**
All modes default to `OFF` (zero code patching, zero per-frame overhead). Pressing `,` cycles:
`OFF` → `OBSERVE` (4 Hz read-only pre-write telemetry of `bb_rate`, `bb_state`, `latch` [`0x779DE490`], `cb` [`0x0000_0003_43F8_EDCE`], `rm` [`BikePedalRateRunner->count`], `ctrl_state`, `effort`, `f0/f1`, `veh_type` [`8` = bicycle], `rpm`) → `DUMP MOVE` (1-shot 2-second capture of ped+bike 6-slot `fwMoveNetworkPlayer` + child sub-network buffers with `tm=0x...` type masks and all `ptype` entries, plus `0x04E4DFB2` float signals when built with `--features cadence-hooks`, logged once to `ViceHook.log` as `GTBikeVI [MOVE-DUMP]` sorted by `hits` descending) → `HOOK COAST` (default zero-patch build releases `ACT_GAS = 0.0` via `vehiclePedal(veh, VH_PEDAL_GAS, 0.0, 60)`, sets `bb_bool[0x0000_0003_43F8_EDCE] = 1` via `BbSetBool` `0x00264AC0`, and pulses `ActionDirtyComp + 0x62 = 1` while `latch != 0` for instant zero-brake coasting at speed; `--features cadence-hooks` also edge-triggers and intercepts `0x0127BFE3`) → `HOOK LIVE RPM` (`rpm <= 5.0` → zero-patch coast via `VH_PEDAL_GAS = 0.0` + `bb_bool = 1` + `ActionDirtyComp + 0x62` pulse + restore `runner->count = 1`; `rpm > 5.0` → `bb_bool = 0`, mute live `BikePedalRateRunner->count = 0`, `rate = clamp(rpm / 75.0, 0.25, 2.2)` via `0x00320C60`; `--features cadence-hooks` also installs flush & state hooks with the fixed `CPed*` `cm` check). Switching modes, dismounting, or unloading clears `bb_bool[0x0000_0003_43F8_EDCE]` back to `0` and restores `BikePedalRateRunner->count = 1` so neither coasting nor muted rate flushing ever sticks.

**Feature gate (`cadence-hooks`, off by default):** All RWX executable-memory imports (`VirtualAlloc`, `VirtualProtect`, `VirtualFree`, `FlushInstructionCache`, `GetCurrentProcess`) and `E8 rel32` call-site patching (`0x051DB23A`, `0x0127BFE3`, `0x04E4DFB2`) are gated behind `cargo build --features cadence-hooks` (`0683ee1`) so default builds of `GTBikeVI.asi` contain zero runtime code-patching imports. When enabled, hook modes lazily allocate a single 4 KB trampoline page within ±1 GiB of the game image base, verify all 20 `[UNIQUE]` `1.0.2.1` signatures, and patch all 3 call sites atomically via `VirtualProtect` + `AtomicU64::compare_exchange` + `FlushInstructionCache`; `__gtbikevi_unload` clears `bb_bool` and restores `BikePedalRateRunner->count = 1` if modified, restores patched call sites, waits `20 ms`, and frees the trampoline page.

- **Live Test Outcome (`6e542d4`, tabled):** Verified in `C:\Users\Chen Ye\AppData\Local\vodka\mods\ViceHook.log` after hot-reload at `16:11:29.519` (`6 loaded, 0 refused, 0 skipped`; `15:23:53` earlier in the log was the prior 18-signature build without `rm=`).
  - **Load & signatures:** Clean load with zero crashes, AVs, or errors; `[16:14:30.956] GTBikeVI [CADENCE]: all 20 GTA VI 1.0.2.1 signatures verified (base=0x7FFA20080000)`. `OBSERVE` (`16:14:30.956`–`16:14:32.026`, `rpm=82.0`) read `bb_rate=0.61 bb_state=2 latch=2 cb=- rm=1 ctrl_state=2 effort=6.37 f0/f1=0/1` at `spd=5.0/5.1 m/s`. `DUMP MOVE` (`16:14:32.126`–`16:14:34.155`) completed cleanly (`hits=61 slots=14 ranges=52 if_match=0 if_total=0 signals=46 overflow=0`).
  - **Worked — `HOOK LIVE RPM` `rm=0` & persistent `bb_rate` (`16:14:58.888`–`16:19:47.890`):** Zero-patch `BikePedalRateRunner->count = 0` (`rm=0`) succeeded while pedaling (`bb_state=2 latch=2 ctrl_state=2 f0/f1=0/1`), and `bb_rate` persisted across frames at the target `rpm / 75.0`: `82.0 rpm → 1.09` (`58` samples with `rm=0`: `1` at `bb_state=0`, `7` at `1`, `50` at `2`), `90.0 rpm → 1.20` (`15` samples), `105.0 rpm → 1.40` (`120` samples, `spd` up to `11.3/12.2 m/s`), and `70.0 rpm → 0.99` (`1` sample). Dropping to `0.0 rpm` cleanly restored `rm=1` (after one transition frame at `16:15:58.571` with `rm=0 bb_rate=0.25`).
  - **Did not work — `HOOK COAST` still halted (`16:14:34.820`–`16:14:58.816`):** Entered from `spd=5.2/5.3 m/s` (`effort=6.48 f0/f1=0/1`). By `16:14:35.087`, `bb_rate=1.00 bb_state=0 latch=2 cb=1 rm=1 ctrl_state=0 effort=0.00 f0/f1=0/0 dp=8`; `dp` pulsed to `52` until `latch` cleared `2 -> 0` at `16:14:36.695` (`~1.9 s`). By `16:14:37.255` (`~2.4 s`), `spd` dropped to `0.1/1.2 m/s` (`dv=-0.26 slow=true`). Over the next ~22 s, speed oscillated stop-start (`0.1–2.6 m/s`, `dv=-4.65` at `16:14:43.323`) with `cb=1 bb_state=0 latch=0 ctrl_state=0` and brief `effort` spikes (`f0/f1=1/0`, peaking at `2.27–2.41`) repeatedly reset to `0.00` (`f0/f1=0/0`).
  - **Did not work — `HOOK LIVE RPM` at `0 RPM` still halted:**
    - *Episode 1 (`16:15:42.108`–`16:15:47.258`, autopilot cleared `16:15:47.115`):* From `spd=11.2/12.0 m/s` (`16:15:40.710`), `rm=1 bb_rate=1.00 bb_state=0 latch=2 cb=1 ctrl_state=0 effort=0.00 f0/f1=0/0`, `dp` climbed `59 -> 200` until `latch` cleared `2 -> 0` at `16:15:47.258` (`~5.1 s`); speed plunged from `10.9/11.5 m/s` (`16:15:43.725`) to `2.1/2.0 m/s` (`16:15:46.734`, `dv=-4.31 slow=true`).
    - *Episode 2 (`16:15:58.839`–`16:19:47.890`):* From `spd=6.6/6.9 m/s` (`16:15:58.804`), `dp` climbed `208 -> 305` until `latch` cleared `2 -> 0` at `16:16:02.271` (`~3.4 s`), dropping to `spd=1.3/3.1 m/s` (`16:16:01.806`, `dv=-3.57 slow=true`). With `cb=1 bb_state=0 latch=0 ctrl_state=0 dp=305` held, `effort` later ramped up (`f0/f1=1/0`) and plateaued at `4.99` (`360` samples, `spd` up to `8.4/9.2 m/s` at `16:16:25.974`), repeatedly interspersed with sudden drops to `0.0–0.4 m/s` (`dv=-4.57..-1.33 slow=true`).
  - **Open question (tabled):** Why `native_ai` still brakes hard (`dv=-4.65..-1.33`, `slow=true`) and drops to `0.0–1.3 m/s` even after `cb=1`, `bb_state=0`, `latch=0`, `ctrl_state=0`, `effort=0.00`, and `f0/f1=0/0` (and why `f0/f1=1/0` + `effort=4.99` later re-engages while `cb=1` and `bb_state=0` stay forced). Likely another `native_ai` / bicycle-control braking response to `VH_PEDAL_GAS = 0.0` or an unmapped ActionTree gate; work on cadence/coasting is **tabled for now**.

### 3.8 Native GPS Route Waypoint (`crates/plugin/src/route_gps.rs`)

- **Verified `1.0.2.1` native:** `_0x43D5F41AED047FF0` (`SET_NEW_WAYPOINT`, wrapper RVA `0x044C3730`), signature `(x: f32, y: f32, z: f32, flags: i32) -> ()` (pass `0i32` for `flags`). Populates `WaypointManager` **Slot 0**, which drives the native minimap GPS route line.
- **Why not `BLIP_ADD_MODIFIER`:** `MAP::BLIP_ADD_MODIFIER` (`0x40E921D099D2C9B5`) does not trigger GTA VI's Slot-0 GPS pathfinding/route line; custom pins via `mapMarkerAdd` likewise lack native road-line routing and would double-stack on top of Slot 0.
- **Slot-0 coexistence rules (`RouteGpsController`):**
  - Throttles `SET_NEW_WAYPOINT` updates to `> 15 m` 2D displacement to avoid per-frame blip teardown and UI event churn.
  - Yields ownership to manual waypoints whenever Slot 0 is active without plugin ownership or moves `> 5 m` from the plugin's last placed coordinate, passing only *manual* waypoint status into `autopilot_ctrl`.
  - Distinguishes arrival auto-clear (`0x022B3659`, player within `45 m` of Slot 0 while not exiting pause) from a manual clear in the Pause Map (`0x02325684`): arrival re-arms immediately, whereas a manual clear starts a `1.5 s` suppression grace window (`pause_active` is approximated via `!CAM::IS_GAMEPLAY_CAM_RENDERING() || !CAM::IS_SCREEN_FADED_IN()` since `IS_PAUSE_MENU_ACTIVE` is missing in `1.0.2.1`).
  - Clears Slot 0 (`HUD::SET_WAYPOINT_OFF()`) on route teardown and `__gtbikevi_unload` **only** if Slot 0 is active and its coordinates still match the plugin's recorded waypoint within `5 m`.

---

## 4. UDP v8 Wire Protocol (`crates/protocol`)

Typed `serde` + `postcard` binary envelopes exchanged over localhost UDP, prefixed with a 6-byte header (`[MAGIC: u32 LE][PROTOCOL_VERSION: u16 LE][postcard payload]`):

- `MAGIC = 0x4754_4238` (`"GTB8"`), `PROTOCOL_VERSION = 8`
- Default ports: Bridge → Plugin `127.0.0.1:47610`, Plugin → Bridge `127.0.0.1:47611`
- Decoder rejects bad magic, non-v8 versions, truncated frames, invalid variants/bools, and trailing bytes.
- **Stale-link fail-safes:**
  - If `GTBikeVI.asi` receives no `BridgeToPlugin::Command` for `> 1000 ms`, it releases speed/steering override and displays offline status on the HUD; `BridgeToPlugin::Route` expires after `> 3000 ms`.
  - If `gtbikevi-bridge` receives no `PluginToBridge::Telemetry` for `> 1000 ms`, it sends `0%` grade to any connected FTMS smart trainer (and forces `0%` whenever FTMS is mocked).

### 4.1 `BridgeToPlugin` (Bridge → Plugin, port `47610`)

- **`BridgeToPlugin::Command(CommandPacket)` (~30 Hz):** `seq`, `flags` (`cmd_flags`), `target_speed_mps`, `power_w`, `cadence_rpm`, `heart_rate_bpm`, `steer_norm`, `steer_angle_deg`, `brake`, `distance_m`, `elapsed_s`, `action_seq`, `action_code`, `action_arg`, `rider_weight_kg`, `ftp_w`, `trainer_grade_pct` (difficulty-scaled or manually overridden trainer resistance grade matching `UiSnapshot::trainer_grade_pct`; physical FTMS hardware still receives `0.0` when mocked), `grade_override_pct` (manual grade override in percent when `cmd_flags::GRADE_OVERRIDE` is set).
- **`BridgeToPlugin::Route(RouteTarget)` (~5 Hz + immediate on route change):** `active`, `is_final`, `loop_route`, `wp_index`, `wp_total`, `target_x`/`y`/`z`, `distance_done_m`, `distance_remaining_m`, `distance_to_next_m`, `total_distance_m`, `profile_samples: Vec<u8>` (24 normalized elevation points `0..=255` for the Distance cell progress sparkline), `upcoming_step_m: u16` (fixed world-anchored station spacing in meters, `UPCOMING_STEP_M = 25.0`, `0` when unavailable), `upcoming_origin_m: f32` (signed offset in meters of `upcoming_elev_dm[0]` relative to `NOW`, always in `(-upcoming_step_m, 0.0]`, keeping terrain samples fixed to world stations so the Band 3 profile translates smoothly at 5 Hz without vertical morphing), `upcoming_elev_dm: Vec<i16>` (upcoming route elevation samples in decimeters, `(z_m * 10.0).round() as i16`, used for the 2 km Band 3 upcoming terrain plot).
- **`BridgeToPlugin::SpawnAt(SpawnAtTarget)` (on demand):** `bike_idx: u8`, `pos: [f32; 3]` — spawns the selected bicycle and seats the player at the specified Leonida world coordinates (used by `Menu -> Respawn Bike -> At Last Ride Pos`).
- **`cmd_flags`:** `ACTIVE (1<<0)`, `AUTOPILOT (1<<1)`, `TRAINER_OK (1<<2)`, `STERZO_OK (1<<3)`, `RECORDING (1<<4)`, `MOCK_MODE (1<<5)`, `NATIVE_STEER (1<<6)`, `AUTO_NATIVE_AI (1<<7)`, `IMPERIAL_UNITS (1<<8)`, `EQUIP_CYCLING_KIT (1<<9)`, `MOCK_HRM (1<<10)`, `MOCK_STERZO (1<<11)`, `HRM_SCANNING (1<<12)`, `STERZO_SCANNING (1<<13)`, `GRADE_OVERRIDE (1<<14)`, `FTMS_SCANNING (1<<15)`.
- **`plugin_action`:** `NONE (0)`, `SPAWN_BIKE (1)`, `CYCLE_BIKE (2)`, `TOGGLE_OVERRIDE (3)`, `TOGGLE_AUTOPILOT (4)`, `TOGGLE_HUD (5)`, `SELECT_BIKE (6)`, `SET_HUD_MODE (7)`.

### 4.2 `PluginToBridge` (Plugin → Bridge, port `47611`)

- **`PluginToBridge::Telemetry(TelemetryPacket)` (~20 Hz):** `seq`, `flags` (`tel_flags`), `grade_pct`, `actual_speed_mps`, `wind_speed_mps` (signed headwind `+` / tailwind `-` from live 3D wind vector dot-product), `pos_x`/`y`/`z`, `heading_rad`.
- **`tel_flags`:** `ON_BIKE (1<<0)`, `IN_AIR (1<<1)`, `IN_WATER (1<<2)`, `OVERRIDE_ON (1<<3)`, `AUTOPILOT_ON (1<<4)`, `HUD_ON (1<<5)`, `AI_SLOWING (1<<6)`, `BIKE_IDX_MASK (0x0F00, shift 8)`, `HUD_MODE_MASK (0x3000, shift 12)`, `SURFACE_TIER_MASK (0xC080)` (3-bit tier packed in bit `7` as LSB and bits `14..=15` as MSBs; zero collisions across all 16 bits).
- **`hud_mode`:** `FULL (0)`, `COMPACT (1)`, `MINIMAL (2)`, `OFF (3)`.
- **`surface` (8 tiers):** `0` concrete (`0.0030`), `1` tarmac (`0.0040`), `2` rough paved (`0.0060`), `3` hardpack (`0.0090`), `4` grass (`0.0100`), `5` gravel (`0.0120`), `6` mud (`0.0160`), `7` sand (`0.0200`).

---

## 5. ViceHook `0.29.2` 2D Overlay Findings (WAHUU HUD)

Verified against ViceHook `0.29.2` (`sdk/inc/main.h`, `src/overlay.cpp`, `sdk/rust/vicehook/src/sys.rs` @ `883b7e6`):

- **No GTA VI script 2D draw or Scaleform natives:** `DRAW_RECT`, `DRAW_SPRITE`, `DRAW_TEXT`, `REQUEST_SCALEFORM_MOVIE`, and `CREATE_RUNTIME_TXD` do not exist in GTA VI `1.0.2.1`. All custom in-game HUD drawing goes through ViceHook's Direct2D/DirectWrite overlay API (or `presentRegister` for direct D3D12).
- **Coordinate scaling & ultrawide (`21:9`) safety:** `x`/`w` scale by window width `W`, whereas `y`/`h`, `drawGradient` corner `radius`/`line`, `drawLine` thickness, and `drawTextFont` `size` scale by window height `H`. Lock horizontal HUD dimensions via `GRAPHICS::_GET_ASPECT_RATIO()` (`0xF9F0FE6C20641BA6`) so portrait bezels stay proportional on `5120×2160` instead of stretching `1.33×`.
- **Premultiplied BGRA pixel buffers (`createTextureFromPixels` / `setTexturePixels`):** Expect little-endian `u32` `0xAARRGGBB` (bytes `[B, G, R, A]`, `DXGI_FORMAT_B8G8R8A8_UNORM` + `D2D1_ALPHA_MODE_PREMULTIPLIED`).
- **Dirty-tracking quirk:** `setTexturePixels` bumps internal texture version without dirtying the overlay frame, and `Item::operator==` ignores texture version — so repeating `drawImage` with the same handle skips repaints. Pre-allocate a 2-slot ping-pong pair once (never in a loop; `releaseTexture` does not recycle `g_textures` slots) and alternate handles on each 1 Hz chart update.
- **Unload cleanup:** ViceHook does not auto-free plugin layers or textures on reload; register `unloadHandlerRegister` (`__gtbikevi_unload`) to release all `layerBegin`, `mapMarkerAdd`, and `createTextureFromPixels` handles cleanly.
- **v5 HUD & Web UI Reconciliation design system:** Shares canonical labels from [GLOSSARY.md](../GLOSSARY.md) across `GTBikeVI.asi` and `web/`: `3`-size `32/22/11` `Bahnschrift` Condensed hierarchy, `#7c8ba1` muted ink, CSS `text-box-trim` vertical-centering parity on Web UI, `ELEV` everywhere (no live `Climb`), `Style 1` SI units, `POWER • MOCK` / `• SCAN HEART` inline status tokens, `5 min` chart tag, and a quiet footer showing `BIKE CTRL OFF` only when Bike Control is off.

---

## 6. Automated In-Game Capture & Console Driving (`ViceHook 0.33.0`)

Verified against local `0x000NULL/vicehook` (`src/pipe.cpp`, `src/console.cpp`, `src/overlay.cpp`, `src/present.cpp`, `docs/CONSOLE.md`, `tools/live.py`, `tools/mcp.py`) and live against `vodka.exe` + `\\.\pipe\ViceHook`:

- **Control pipe (`\\.\pipe\ViceHook`, `[pipe] on = 1` in `ViceHook.ini`):**
  - Single-instance byte-mode named pipe (`nMaxInstances = 1`, `PIPE_REJECT_REMOTE_CLIENTS`, owner-only DACL `D:P(A;;GA;;;OW)`, max line `4096` bytes). Takes one UTF-8 line ending in `\n` and returns one JSON line: `{"ok":true|false,"lines":["..."]}`.
  - Commands run inside the console's script fiber (natives, `reload`, `where`, `perf`, `log`, `lua`, `menu`, `overlayshot`, `frameshot` all work with the console open or closed); `pad` and `key` execute immediately on the pipe thread even while the pause menu holds scripts. If paused, queued script commands time out after `10 s` and return `ok:false`.
  - **File fallback (`ViceConsole.run` + `ViceConsole.log`):** When the pipe is busy (`ERROR_PIPE_BUSY`) or denied (`ERROR_ACCESS_DENIED`), writing console lines to `<mods_dir>\ViceConsole.run` triggers execution whenever the file changes and appends output to `<mods_dir>\ViceConsole.log`.
- **In-game capture APIs & caveats:**
  - `overlayshot`: Saves the next painted Direct2D overlay frame as premultiplied-BGRA 8-bit RGBA PNG (`<mods_dir>\ViceOverlay.png`), zero focus steal, transparent outside HUD elements. Works whether `[overlay] in_frame` is `0` or `1`.
  - `frameshot` / `captureScreen(utf8Path, overlay)`: Reads back the D3D12 swapchain back buffer to `<mods_dir>\ViceFrame.png`. Only includes the HUD overlay when `ViceHook.ini` sets `[overlay] in_frame = 1` (requires game restart).
  - **HDR swapchain caveat (`DXGI_FORMAT_R16G16B16A16_FLOAT`, format `10`):** `present.cpp::saveFrame` only supports `B8G8R8A8_UNORM(_SRGB)` (`87`/`91`), `R8G8B8A8_UNORM(_SRGB)` (`28`/`29`), and `R10G10B10A2_UNORM` (`24`). On HDR format `10` swapchains, `frameshot` logs `frame: ... not saved: back buffer format 10`. Use `overlayshot --crop` for HUD captures or `ffmpeg` `ddagrab` for HDR desktop captures.
  - **`ffmpeg` window/desktop capture:** Installed `ffmpeg` provides both `gfxcapture` (`hwnd=<H>:display_border=false:capture_border=false:capture_cursor=false:output_fmt=8bit` + `-vf hwdownload,format=bgra`; does **not** show the separate `ViceHookOverlay` window when `[overlay] in_frame = 0`) and `ddagrab` (`offset_x`/`offset_y`/`video_size`/`draw_mouse=false` + `-vf hwdownload,format=bgra`).
- **`scripts/vicehook-dev.py` (stdlib Python 3 CLI, tested by `scripts/test_vicehook_dev.py`):**
  - Discovers `<mods_dir>` with the same modern-first priority + `ViceHook.log` recency tie-breaker as `crates/bridge/src/plugin_deploy.rs`.
  - Subcommands: `status` (read-only), `cmd <line...>`, `reload [--deploy] [--dll PATH]`, `overlayshot [--crop] [--pad N]`, `frameshot`, `capture-hud [--modes full,comp,min] [--crop]` (drives `POST /api/action` `{"action":"set_hud_mode","arg":0..3}` and restores the prior mode), `ffmpeg-capture [--source ddagrab|gfxcapture] [--target game|overlay] [--crop L:T:R:B]`, and `configure-ini [--enable-in-frame|--disable-in-frame] [--dry-run|--apply]` (comment-preserving, dry-run by default).
  - Pure-stdlib 8-bit RGBA PNG decoder/encoder reconstructs all 5 scanline filters (`None`, `Sub`, `Up`, `Average`, `Paeth`) for exact pixel round-tripping during `--crop`.
- **Upstream MCP reference (`tools/mcp.py`):** ViceHook ships a zero-dependency stdio MCP server exposing 15 pipe-backed tools (`console`, `native`, `lua`, `log`, `menu`, `picture`, `reload`, `run_part`, `fixture`, `player`, `world`, `stats`, `log_stream`, `pad`, `wait_until`).

### 6.1 ViceHook `0.33.0` → `0.34.0` Upgrade Findings

- **Compatibility:** ABI, control pipe, and 2D overlay remain compatible (`0.34.0` adds a spawn-wait blink fix).
- **`MISC::_GET_GROUND_Z_AND_MATERIAL_FOR_3D_COORD` (`0x004F7197441A49C1`):** SDK header signature fixed from `p4: Entity` to `p4: u64, p5: u64` — same 7-slot ABI (no runtime dispatch fix; `crates/plugin/src/world_env.rs` already pushes 7 slots manually).
- **Other natives & pin:** `0` other GTBikeVI natives changed between `0.33.0` and `0.34.0`. `Cargo.lock` still pins `0.29.2`.

---

## 7. Leonida Road Graph & `road_nodes.rpf` Schema (`1.0.2.1`)

Verified directly against GTA VI `1.0.2.1`'s `levels.rpf/levels/americas/road_nodes.rpf` (`b7602f9ff0471984.rpf`, **790** `.zmt` XML files: `784` regional `_0x0FC36CB7` + `6` non-regional, converted via `vicerpf`) and cross-matched against the **59,186**-node `road-graph.json`.

### 7.1 Archive Totals, Node Filter & Matching

- **Archive record totals:** `219,087` regional nodes (`_0xA2A107F9`), `456,072` regional links (`_0x7177E247`), `63,808` global promoted records (`_0x0C69A100` / `_0x14DDBC4D`), `145,518` global links (`_0x0F2DA4C2`), and `60,994` `CSpawnLink` records (`_0x21FA92C9` / `_0xBA3E78E9`).
- **Regional link checks:** `0` regional links have `l_from == 0 && l_to == 0`. Edge `no_gps` (`enc & 1`) equals `u.bit0 || v.bit0` (`3,215` edges: `2,284` both, `466` `u` only, `465` `v` only).
- **Exact `(bit 8, bit 3)` split** on the 64-bit node flag mask (`_0x4B621302`):

| `bit 8` (`promoted`) | `bit 3` (`water`) | Node Count | Status |
|---|---|---:|---|
| `1` | `0` | `59,186` | Exact `GTAVIMap` `road-graph.json` (`0` unmatched, max dist `< 0.01 m` on `4.0 m` grid) |
| `1` | `1` | `4,620` | Promoted water/boat nodes |
| `0` | `1` | `19,407` | Unpromoted water/boat nodes |
| `0` | `0` | `135,874` | Excluded unpromoted land nodes (adding `bda=12 \| bda=13 \| bit 23` yields `~68,152` nodes total, `+8,966`) |

### 7.2 XML Field Hash Reference (`*.zmt.xml`)

| Container | Field Hash | Type / Encoding | Meaning |
|---|---|---|---|
| `_0x2FEEA5D2` (nodes) | `_0x0C928991` | `"x,y,z"` (`f32×3`) | 3D world position in Leonida meters |
| `_0x2FEEA5D2` (nodes) | `_0x65F1B6A3` | struct (`_0x9E70E58E`, `_0x3DBCF2F4`) | Node address `(area_id, node_id)` used to join link attributes |
| `_0x2FEEA5D2` (nodes) | `_0x4B621302` | `u64` LE (16 hex) | Node `PNF_*` bitmask (see full verified table below) |
| `_0x2FEEA5D2` (nodes) | `_0x3B407343` | `f32` (`m/s`) | Road speed limit (converted via `× 2.23694` to mph; observed range `4..100 mph`) |
| `_0x2FEEA5D2` (nodes) | `_0xD2CFA3BC` | `u32` hex | Street-name hash (`!= 0` marks `named_street`, `35.52%` of promoted nodes) |
| `_0x2FEEA5D2` (nodes) | `_0xBDA79497` | `u8` enum | `RC_*` road class (`391d8bab`, see table below) |
| `_0x2FEEA5D2` (nodes) | `_0xBD3CA0C8` | `u8` tier | Surface roughness (`>= 3` marks `rough_surface` and classifies non-primary roads `bda ∉ {0, 1, 2, 3}` as `dirt`) |
| `_0xD6353998` (links) | `_0xA0227AD4` | struct (`_0x9E70E58E`, `_0x3DBCF2F4`) | Source node address `A` `(area_id, node_id)` |
| `_0xD6353998` (links) | `_0x888306FE` | struct (`_0x9E70E58E`, `_0x3DBCF2F4`) | Target node address `B` `(area_id, node_id)`, forming directed link `(A, B)` |
| `_0xD6353998` (links) | `_0x4B621302` | `u32` LE (8 hex) | Link `PNLF_*` bitmask (see below) |
| `_0xD6353998` (links) | `_0x5E323133` | `u8` | `LanesFromOtherNode` — lane count traveling `B -> A` (toward source node `A`) |
| `_0xD6353998` (links) | `_0xD85153A7` | `u8` | `LanesToOtherNode` — lane count traveling `A -> B` (toward target node `B`); summed with `_0x5E323133` for total lanes (`1..5`) |
| `_0xD6353998` (links) | `_0x028EA656` | `f32` (meters) | Road/lane width (aggregated as max per node, stored in decimeters; `P10 = 3.0 m`, `P50 = 4.0 m`, `P90 = 5.8 m`, `max = 25.0 m`) |

- **`RC_*` road-class enum (`_0xBDA79497`, `391d8bab`, recovered from `holdmysocks/SixNG`):**

| Value | Name | Notes |
|---:|---|---|
| `0` | `Highway` | Major interstate / highway |
| `1` | `Expressway` | Expressway / divided arterial |
| `2` | `A` | Primary street (`4,630` nodes with `bit 23`) |
| `3` | `B` | Secondary street |
| `4` | `C` | Tertiary / local street |
| `5` | `Offroad` | Dirt / off-road (`1,696` nodes with `bit 23`) |
| `6` | `Alleyway` | Alley / park / mountain (`478` nodes with `bit 23`) |
| `7` | `Private` | Private road |
| `8` | `Restricted` | Restricted road |
| `9` | `Service` | Service road |
| `10` | `CarPark` | Parking lot |
| `11` | `TrainTrack` | Metrorail / rail (`w = 1.50 m`) |
| `12` | `BikeLane` | Dedicated bike/narrow path (`4,098` total, `w_p50 = 1.67 m`, see §7.5) |
| `13` | *(unnamed)* | In `road_nodes.rpf`, `bda=13` overlaps `bit 6` (`956 / 958` nodes; e.g. derelict Keys spans, see §7.6) |

- **Verified node `PNF_*` bitmask (`_0x4B621302`, `u64` LE; `SixNG` joaat + local `1.0.2.1` cross-check):**

| Bit | Name / Meaning | Local `1.0.2.1` Count / Notes |
|---:|---|---|
| `0` | `no_gps` | `u.bit0 \|\| v.bit0` across `3,215` edges (`1,495` promoted nodes) |
| `3` | `water` | `4,620` promoted + `19,407` unpromoted |
| `4` | `junction` | Degree ≥ 3 (`9,928` promoted) |
| `5` | `tunnel` | `180` promoted |
| `6` | *(non-standard / derelict span)* | `958` total (`956` have `bda=13`; e.g. Keys spans §7.6, Kalaga Reservoir §8) |
| `8` | `promoted` | Global road-network inclusion (`63,808` global; `59,186` with `!bit 3`) |
| `12` | `off_main_network` | `36,578` promoted |
| `23` | `PNF_HasBikeLane` (`0x80_0000`) | `7,927` total (`2,848` promoted / `5,079` unpromoted; see §7.5) |
| `24` | `PNF_IsRaceTrack` (`0x100_0000`) | `1,561` total / `129` promoted (Gellhorn / Rusty Town / Kelly County & Ambrosia tracks, `18.45 km`). **Corrects earlier tentative `high_speed_strip` label.** |
| `31` | `FakeJunction` | — |
| `34` | `RailwayCrossing` | — |
| `35` | `Roundabout` | — |
| `37` | `DrawBridge` | `227` total / `7` promoted (see §7.6) |
| `40` | `StayInLane` | — |
| `41` | `Elevated` | `20,406` total / `3,254` promoted (bridges/viaducts) |
| `43` | `ManualBarrier` | — |
| `46` | `HideGPS` | — |
| `47` | `DrawBridgeDeck` | `696` total / `4` promoted (see §7.6) |

- **Verified link `PNLF_*` bitmask (`_0x4B621302`, `u32` LE):**
  - `bit 5` (`SingleTrack`): `152,042 / 152,042` (`100%`) have `(1, 1)` lanes.
  - `bit 6`: **NOT** purely no-ambient-traffic — on `bda=0` and `bda=2`, `100%` of `(l1 > 0, l2 == 0)` links have `lbit 6` set and `0` lack it.
  - `bit 10`: `367,815` links; always set when `lbit 5` is set.
- **`GTAVIMap` `road-graph.json` polarity inversion (LHD root cause):** Upstream `GTAVIMap` emitted `u -> v` from `_0x5E323133` (`LanesFromOtherNode`, `B -> A`) instead of `_0xD85153A7` (`LanesToOtherNode`, `A -> B`), inverting all **`105,454`** directed edges and placing opposing divided-highway carriageways on the wrong side (LHD) relative to US RHD driving polarity. `RoadGraph` (`normalize_raw_oneway_polarity` in `crates/physics/src/routes/graph.rs`) checks antiparallel nearby strictly one-way edge pairs (skipping rail nodes when `road-meta.json` is loaded) and transposes directed links in-place when at least `100` pairs are observed and inverted pairs exceed RHD pairs by more than `3×` — leaving synthetic fixtures untouched and staying idempotent if upstream fixes its exporter.

### 7.3 Verified `road-meta.json` Class & Flag Distribution (`59,186` Nodes)

Generated by `scripts/build-road-meta.py` (`version = 1`, `839,955 bytes` / `820.3 KiB`, 5 parallel arrays: `node_class`, `node_flags`, `node_speed_mph`, `node_lanes`, `node_width_dm`):

| Class ID | Name | Node Count | Share | Classification Rule |
|---|---|---:|---:|---|
| `0` | `paved` | `38,946` | `65.80%` | Default paved surface |
| `1` | `highway` | `4,301` | `7.27%` | `_0xBDA79497 ∈ {0, 1}` |
| `2` | `dirt` | `15,409` | `26.03%` | `_0xBDA79497 == 5` or (`_0xBD3CA0C8 >= 3` and `_0xBDA79497 ∉ {0, 1, 2, 3}`) |
| `3` | `tunnel` | `180` | `0.30%` | Raw flag bit `5` (`0x0004` packed) |
| `4` | `water` | `0` | `0.00%` | Raw flag bit `3` (excluded by `!bit 3` graph filter) |
| `5` | `rail` | `350` | `0.59%` | `_0xBDA79497 == 11` (Metrorail / shuttle / rail corridors) |

Key packed `node_flags` counts: `no_gps` (`0x0001`: `1,495`), `junction` (`0x0002`: `9,928`), `tunnel` (`0x0004`: `180`), `elevated` (`0x0008`: `3,254`), `off_main_network` (`0x0020`: `36,578`), `arterial` (`0x0040`: `3,306`), `service_or_alley` (`0x0080`: `15,512`), `narrow_path` (`0x0100`: `732`), `rough_surface` (`0x0200`: `14,131`), `high_speed_strip` (`0x0400`: `129` — legacy `v1` label for `PNF_IsRaceTrack` / `bit 24`), `rail` (`0x0800`: `361`), `named_street` (`0x1000`: `21,020`).

### 7.4 Builder Script & Runtime Integration

- **`scripts/build-road-meta.py`:** Pure Python 3 stdlib CLI. Reads either pre-extracted XML (`--xml-dir`) or invokes `vicerpf` read-only against a GTA VI install (auto-detecting `--game-dir` / `GTAVI_DIR` and `--vicerpf` / `VICERPF` on Windows, with explicit CLI overrides), writes `~/.config/gtbikevi/leonida-map/road-meta.json` atomically with a round-trip length check, and validates all `59,186` nodes + `11` Leonida landmark spot-checks (`--validate` / `--validate-only`).
- **`RoadGraph` (`crates/physics/src/routes/`) & Bridge (`crates/bridge/src/web/`):** Loads `road-meta.json` alongside `road-graph.json`, derives `edge_class(u, v)` (`rail` > `tunnel` > `dirt` > `highway` > `paved`), applies a `10×` A\* edge penalty on rail corridors so routes stay off Metrorail tracks unless forced, computes `SurfaceBreakdown` + `SurfaceSpan` for every snapped route, and serves the 5-class vector overlay once via cached `GET /api/map/roads`.

### 7.5 Bike Lanes (`bit 23`) vs. Dedicated Paths (`bda=12`)

**Not double-encoded:** only **`241`** nodes carry both `bit 23` (`PNF_HasBikeLane`) and `bda=12` (`RC_BikeLane`).

- **`PNF_HasBikeLane` (`bit 23`, `0x80_0000`):** `7,927` total (`2,848` promoted / `5,079` unpromoted — **`64.1%` dropped** by `road-graph.json`), `72.19 km` across `83` corridors.

| Road Class (`bda`) | Nodes | Notes |
|---|---:|---|
| `1..4` (streets) | `5,222` | `bda=2`: `4,630`, `96.3%` named, `40 mph`, `w_p50 = 4.04 m` |
| `5` (dirt) | `1,696` | `13.2%` named, `p50 = 183 m` from paved |
| `6` (park / mtn) | `478` | `11.1%` named, `p50 = 369 m` from paved |
| `12` (`RC_BikeLane`) | `241` | Overlap with dedicated paths |
| `7, 8, 10, 13` (other) | `290` | Private, restricted, car park, unnamed |

  Top `bit 23` corridors:

| Corridor | Length |
|---|---:|
| Ocean Beach ↔ Vice Beach | `8.49 km` |
| Bobcat Key ↔ Watson Bay | `7.20 km` |
| Leaf Links ↔ Washington Beach | `6.49 km` |
| Peacock Bay / Tequesta / Southside | `6.17 km` |
| Downtown | `4.88 km` |
| Mt. Kalaga NP | `4.68 km` |
| Corsair ↔ Catalan Key | `4.63 km` |

- **`RC_BikeLane` (`bda=12`):** `4,098` total (`732` promoted / `3,366` unpromoted — **`82.1%` dropped** by `road-graph.json`), `37.42 km` across `253` components, `93.7%` self-connected, `1.7%` named, `w_p50 = 1.67 m`.
  - **Strictly bimodal distance to `bda=0..4`:** `2,243` (`54.7%`) `< 10 m` (sidepaths, boardwalks, bridge walkways); `72` (`1.8%`) `10–20 m` trough; `1,783` (`43.5%`) `> 20 m` standalone.
  - **Strictly bimodal speed limit:** `15 mph` paved (`2,129` nodes, `23.35 km`: Gloriana / Catalan / Vice Beach / Rialto / Port VC / Abismo / Artist Village / Ocean Beach) vs. `8 mph` rough (`1,966` nodes, `13.98 km`, `bd3=3/4`: Waning Sands / Manifest Reservoir / Manifest Canyon / Kalaga Reservoir / Mt. Kalaga NP).

### 7.6 Leonida Keys Bridges & Stunt Jumps (`levels.rpf/a45e03f9f92bed82.zmt`)

- **Integrity:** Road graph and overlay are unbroken (`0` dropped edges/shapes, `0` chords `> 40 m` on Keys `bda=12` / `bda=13`).
- **Derelict old Keys spans (`bda=13 && bit 6`):** `956` total / `199` promoted / `47` Keys (`b41=0`).
  - Permit Keys: `1,011.3 m`, `78` nodes, ramps `±15%`, peak `19.9 m`.
  - Abismo Key: `840.1 m`, `56` nodes, flat `~5.0 m` deck.
  - Community guides report derelict parallel **Saltrock Bridge East/West** & **Key Lento Bridge East/West** each have 2 stunt-jump gaps beside intact Route 1A bridges. All 3 saved routes (`leo-loop.json`, `leonida-route-6.json`, `round-and-round.json`) traverse both.
- **Drawbridges (`bda=12 + bit 37 + bit 47`):** Tequesta, Catalan Key, and Gloriana Key (`0` stunt jumps; player-controlled control cabin can raise deck; normally down and crossable).
- **Abismo Key flanking `bda=12 + bit 41`:** Two one-way `1.23 m` tracks hugging `bda=1` (inverted LHD in `GTAVIMap`, fixed by `LanesToOtherNode`).
- **Stunt jumps (`levels.rpf/a45e03f9f92bed82.zmt`, `levels/americas/discovery`):**
  - Container `0x84ED18E1` (`joaat("stunts")`) → `0x07B59C95` (`130` items, single `mapAnchor` point `_0xF6852AB6`); sibling keys include `underthebridge` (`0x0F25B442`, `n = 199`).
  - `128 / 130` match `GTAVIMap` `native-stunt-jumps.json` within `0.000345 m`: `1` duplicate pair at `(-1914.98, -917.27, 6.59)`, `1` extra (`0x36BB6F3C`), and `2` missing (`f98a5000_3360365542`, `f98c4000_2308532323`).
  - **`4 / 130` sit directly on `bda=13 + bit 6`:** 2 Permit Keys / Saltrock (`0x7E56E367`, `0xDC573B3E`), 2 Abismo / Key Lento (`0x4166C660`, `0xBA78A15F`), plus **1 Longneck Trail** (`0xBF96C584`, `8.3–12.5 m`).
  - **Nearest-node distance:** `<= 10 m`: `50`, `10–25 m`: `54`, `25–50 m`: `20`, `> 50 m`: `6`.

---

## 8. NPC Cyclist Spawning Systems & `BIKE_LANE` Location Type (`1.0.2.1`)

- **HUD location type:** `playerInfo.areaName.locationType == 4` → `HUD_AREA_NAME_BACKGROUND_BIKE_LANE` (`data.rpf/7586dd004de05e68.rpf/c85d3373d1cd20f3.zmt`; exact runtime setter from `road_nodes` remains not yet disassembled — see §8.2 for the 4 disassembled bike-lane pathing/spawning subsystems).
- **3 cyclist spawners + 2 non-cyclist-specific pools:**

| System | Source (`1.0.2.1`) | Scope & Verified Details |
|---|---|---|
| `popzonespawnerinfo` | `levels.rpf/4f773976fc1ce6d6.zmt` (`751` zones) | **Only 1** cyclist zone: `0x7F5B59AF` (`americascommon.rpf/28a926c0db863475.zmt`, Vice Beach bbox `[1500.5..1631.7]×[1084.4..1220.7]`, `06:00–22:00`, `cyclists` `0x2DE68B70` weight `20` / `RUNNERS` `40` / `0x9B5CDFA1` `40`, max `5–6`, `0` at night, `21` `bit 23` + `10` `bda=12` nodes; XML carries no flag mask, see §8.2) |
| `scenarioregions.rpf` | `1815a8b5643aea58.rpf` | **2** explicit `cyclists` points, both on `bit 23`: Vice Beach `(1589.4, 1188.9, 3.5)` `08–12`, Kalaga Reservoir `(-2712.7, 6897.3, 128.9)` `10–14` |
| `persistentcharacters` + `pedschedules.rpf` | `ce85980f0f25e964.zmt` → `waypointrec.rpf` | **5** `downhill_bike_route_1..5` MTB NPCs on `erode`: R1–3 Mt. Kalaga NP (`-150.5..-151.2 m`), R4–5 Kalaga Reservoir (`-61.4..-61.9 m`, on `bda=13 + bit 6`); full 3D polylines in §8.3 |
| `CSpawnLink` *(general traffic)* | `road_nodes.rpf` (`60,994` links) | `0` on `bda=12`, `5,109` on `bit 23` streets (`85.4%` unpromoted) |
| Parked / spawn spots *(general)* | `1.0.2.1` spawn/placement data | `3,118` `_0x80264358` + `291` `_0x12B53255` (`0xC1A161DC`) across all 7 bikes (`lombike`, `scorcher`, `erode`, `cruiser`, `bmx`, `tribike`, `crusher`) |

- **Other related definitions & negative results:**
  - `DSN_Bicycle` (see §8.1), `3` tire profiles, `PROG_VEHICLES_UNIQUE_CYCLIST_01..06`, `Boardwalk`, and `Southwind` challenge (`Williams Guest House` → `Chicky's Tiki Bar`).
  - Hashed `popcycle` (`35e313ed3d40b162.zmt`): `0` tested hash hits.
  - `pavement_nodes.rpf` (`101,630` nodes) and `script.rpf`: `0` bike/cyclist text hits.

### 8.1 `DSN_Bicycle` Driving Style (`common.rpf/77693668ecac6ed9`)

- **Source:** `common:/data/ai/VehicleDrivingStyles` (`82,337 B` UTF-8 XML). Maps **7** models: `bmx`, `cruiser`, `lombike`, `trike`, `erode`, `scorcher`, `tribike` (`crusher` absent).
- **Behavior:** Pure PID, steering, and lookahead tuning — **zero** road-class or bike-lane filtering:
  - `BrakeRatio=0.5`, `ThrottleRatio=1.0`, `TurnRatio=0.8`, `MinSteerAngleForMaxThrottle=0.7`
  - `AcceptableSpeedDiffPctToCoastInsteadOfBraking=0.2`, `AllowLaneDrift=true`
  - `fMaxLookaheadForStraight=6.0` (vs. `25.0` on `DSN_Cruise`)

### 8.2 Disassembled Bike-Lane Pathing Subsystems (`game_scarlett_master.exe` `1.0.2.1`)

4 proven subsystems (`ImageBase = 0x140000000`) explicitly inspect `PNF_HasBikeLane` (`byte [node+0x0E] & 0x80`, bit 23) and/or `RC_BikeLane` (`byte [node+0x2B] == 12`):

1. **Lateral bike-lane offset (`0x002F86A0` `UpdateBicycleLaneOffset`, called by `0x051BDDF0` at `0x051BE0AF`):**
   - **Unconditionally executed** by default `native_ai` (`TASK_VEHICLE_DRIVE_TO_COORD` & `TASK_VEHICLE_DRIVE_WANDER`, `0x023C`) for a solo player riding any `VehicleType == 8` bicycle (`VEHICLE_TYPE_BICYCLE` at `0x002F8700`) — no player-vs-NPC, driving-style, or `bit 13` gate; only skipped in an active ped-group formation.
   - **Node check & fallback:** Logical OR on `PNF_HasBikeLane` (`curNode.bit23 || nextNode.bit23` at `0x002F8869`, `0x002F8A18`; `RC_BikeLane` `12` never checked). Fallback `0x002F9180` applies gentle drift when neither node has `bit 23`.
   - **Exact formula (writes `[rdi+0x1ca8]`, always shifts RIGHT — hardcoded RHD `T × ẑ`, no LHD flip; relative to outermost lane center):** `halfW = 0.5 * vehWidth` (`0x144fe3300`), `halfLane = 0.5 * laneWidth` (`[r12+0x7c]`), `edgeTarget = halfLane - 0.5 * halfW`. If `0.5 * (aggr + trait2) < 0.75` (default `0.50`): `targetOffset = halfLane - 2 * halfW`; else deterministic RNG in `[0, edgeTarget)` from `u16` seed `[veh+0xF8]`; if yielding (`[intelSub+0x1BC]` valid): `targetOffset = edgeTarget`. Ramps up `<= +0.15 m/tick`.
   - **Fallback `road_follower` note (deferred):** Because default `native_ai` already executes `0x002F86A0` natively, lateral bike-lane offset is deferred for fallback `road_follower`. `snap_to_road()` (`GET_CLOSEST_VEHICLE_NODE_WITH_HEADING`) returns only `(centerline_pos, heading_rad)` — not `bit 23`, `lane_width`, `median_width`, or `lanes_out` — so applying `0.5 * laneWidth - vehWidth` directly to the centerline would miss the outer-lane edge on multi-lane avenues. If ever added, prefer signature-guarded `CPathFind` reads (reusing `road_dump.rs` offsets `NODE_OFF_FLAGS = 0x0C`, `LINK_OFF_LANE_WIDTH = 0x08`, `LINK_OFF_MEDIAN_WIDTH = 0x0C`, `LINK_OFF_LANES_DIR1 = 0x1B`, `LINK_OFF_LANES_DIR2 = 0x1A` with local-region caching so free roam works without a `v8 → v9` protocol bump) over `RouteTarget` plumbing.
2. **Sticky bike-lane link filter (`0x0057EB70`, called by `0x0530A390` & `0x00589290`):** When `[r15+0x260]` bit 13 (`0x2000`) is set and the current node has `RC_BikeLane` or `PNF_HasBikeLane`, rejects candidate next nodes lacking both (`je 0x14057f3da`). *Limit:* the exact write site setting bit 13 is inferred, not yet disassembly-proven.
3. **Ambient spawner `requireBikeLane` predicate (`0x010F6C20 → 0x03112360`):** `0x010F6F00` checks model hash table `0x14A922F30` (*contents populated at runtime from RPF, not statically verified*); when `ctx->requireBikeLane == 1`, requires `RC_BikeLane (12)` **or** `PNF_HasBikeLane (bit 23)` (`bextr r9d, eax, 0x117`), while rejecting `PNF_BarrierAhead | PNF_IsRaceTrack` (`0x1200000`), `DrawBridge`/`ManualBarrier` (`0x8820` on `+0x10`), and dead ends (`numLinks == 1`). The `popzonespawnerinfo` XML itself carries no flag mask.
4. **General `CPathFind`/A\* exclusion of `RC_BikeLane` (`0x035E81C0`, `0x0064D710`, `0x0064A150`, `0x01440E90`):** `[rdx+0x8d]` excludes `RC_BikeLane` (`12`) alongside `[rdx+0x8e]` excluding `RC_TrainTrack` (`11`); A\* expanders skip `12` unless the allow flag is set.

- **GTBikeVI routing (`crates/physics/src/routes/router.rs`):** `RoutingOptions.prefer_bike_lanes` defaults to `true` (gated on `has_bike_meta()`, admissible `NON_BIKE_LANE_PENALTY = 1.25`), and bike-lane highways override `highway_penalty` while keeping `PREFER_DIRT_PAVED_PENALTY` on paved highway bike lanes under `PreferDirt`.

### 8.3 Full `downhill_bike_route_1..5` Polylines (`waypointrec.rpf`)

Resolved via `pedschedules.rpf` (`ce85980f0f25e964.zmt`) → `_0xC9C3245E` → `data.rpf/def54bf3d89232a1.rpf` (`waypointrec.rpf`):

| Route | Hash | `.zmt` | Points | Length | Elev Δ / Avg Grade | Speed | Notes |
|---|---|---|---:|---:|---:|---:|---|
| `downhill_bike_route_1` | `0x3B1A66D6` | `6f1e4ad18f8ccdba.zmt` | `104` | `520.5 m` | `-150.77 m` (`-29.0%`) | max `22.8 m/s` | Mt. Kalaga NP |
| `downhill_bike_route_2` | `0x045F791D` | `a808e30042cb88ca.zmt` | `109` | `606.1 m` | `-151.17 m` (`-24.9%`) | — | Mt. Kalaga NP; distinct `~85 m` longer mid-mountain switchback diverging `44.20 m` from R1 |
| `downhill_bike_route_3` | `0x1EB32E08` | `0b674c9f650e9d07.zmt` | `82` | `506.1 m` | `-150.51 m` (`-29.7%`) | — | Mt. Kalaga NP |
| `downhill_bike_route_4` | `0xE709BE72` | `4a906ac703487eb7.zmt` | `42` | `150.8 m` | `-61.92 m` (`-41.1%`) | `16.6 m/s` | Kalaga Reservoir |
| `downhill_bike_route_5` | `0xF5535B05` | `00f3f2dc54215a2c.zmt` | `46` | `155.8 m` | `-61.44 m` (`-39.4%`) | `13.2 m/s` | Kalaga Reservoir; diverges `13.88 m` from R4 |

- **`waypointrec` XML fields:** `_0xC90D1C34` → `_0xF0609B59` → `_0xFC3DBC38` entries with `_0x32302F9A` (position), `_0x3822A63D` (heading), `_0xE63580E5` (speed), and `_0x1560D7B9` / `_0xDF12B8CA` (widths).
- **Daily schedules:** R1–3 run at `10:00`/`10:01`/`10:02` and `16:00`; R4–5 run at `10:01` and `16:00`, followed by wander ride-away.
- **Off-graph coverage:** All 5 polylines go `22–80 m` off-graph mid-trail.

---

## 9. Heightmaps / DEMs (`PAMH` & `MHIU`)

| Source | Format / Resolution | Vertical Step / Range | Cycling Grade Suitability |
|---|---|---|---|
| Public DEMs | No GeoTIFF / Terrain-RGB (GTADB `403` / pre-release Aug 2026; `MelonHell/leonida_gis` no LICENSE; OpenGTAMap ML vectors) | — | Unavailable |
| `heightmap.rpf/minmaxheight` (`PAMH`) | `u8` raster, `8 m/cell` | `2.77 m` step, `-302..404 m` | Too coarse |
| `fallback_heightmap.dat` | `u8` raster, `~128 m/cell` | — | Too coarse |
| `pause_map_heightmap.dat` (`MHIU`) | `u8` raster, `2048×2048` | `2.16 m` step, `-50..500 m` | Too coarse |

`pos.z` and `road-graph` `f32` Z coordinates remain authoritative for cycling grades.

---

## 10. Map & Graph Export Formats

- **`.pmf`:** EOL Esri ArcReader format (`0` GTA VI usage).
- **Peer projects:** `PMTiles v3` (`fbritoferreira/gta6`, `davieAd/GTA6`) + JSON/GeoJSON (`SixNG`, `leonida_gis`, `LeonidaPedia`, `gtadb`).
- **GTBikeVI:** `PMTiles v3` for the raster basemap, cached `/api/map/roads` JSON for MapLibre, and unified JSON (`road-graph.json` + `road-shapes.json` + `road-meta.json` v2 target; currently `version = 1` on disk, see §7.3) for Rust A\*.

---

## 11. Upstream References

- **ViceHook:** https://github.com/0x000NULL/vicehook (`docs/DRIVING.md`, `docs/SPAWNING.md`, `sdk/inc/main.h`, `menu/spawnlist.h`, `menu/menu.cpp`)
- **GTBikeV:** Decompiled reference `GTBikeV.dll` (`0.8.0.4`) and `BLE_Receiver.dll` (`1.3.0.7`) (`VirtualTrainer.cs`, `GTBikeVScript.cs`, `Utils.cs`, `Config.cs`, `FTMService.cs`)
- **Bluetooth SIG Specs:** FTMS (`0x1826`), Heart Rate (`0x180D`), GPX 1.1 with Garmin `TrackPointExtension`
- **`holdmysocks/SixNG`** (`paths.rs`) — `RC_*` enum (`391d8bab`) and `PNF_*` / `PNLF_*` bitmasks
- **`letilav0/VISE`** (`zones-pathfind-scripts-1.0.2.1.json`)
- **`GTA6-Asset-Info`** GitLab mirror (`formats/16-roads.md`)
- **`0x000NULL/vicerpf`** (`src/heightmap.rs`)
- **Map / GIS peer projects:** `fbritoferreira/gta6`, `davieAd/GTA6`, `wpenistone/leonida_gis`, `mKenfenheuer/opengtamap-db`, `leonidapedia.wiki/downloads/maps`
- **Leonida Keys bridge & stunt jump references:** `gamebrief.net` (Keys bridge note), `magicgameworld.com` (Saltrock / Key Lento stunt jumps)
