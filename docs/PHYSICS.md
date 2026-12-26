# Cycling physics and vehicle control reference

This document specifies GTBikeVI's cycling physics solver, world environment sampling, braking behavior, smart-trainer FTMS control, and in-game speed and steering controllers. Every constant, formula, bitmask, and threshold reflects the current Rust and JavaScript implementation.

## Power-to-speed solver

Source: `crates/physics/src/trainer.rs`, driven at ~30 Hz (`33 ms` tick) by `crates/bridge/src/lib.rs`.

### Configuration parameters

| Parameter | Field / constant | Default | Valid range | Notes |
| --- | --- | --- | --- | --- |
| Gravity | `G_CONST` | `9.806 m/s^2` | fixed | Standard gravity constant |
| Rider mass | `rider_weight_kg` | `75.0 kg` | `30.0..=200.0` | Sanitized in `storage.rs` |
| Bike mass | `bike_weight_kg` | `7.5 kg` (auto per bike) | `3.0..=40.0` | Follows active `BikeProfile::weight_kg` unless `bike_weight_override_kg` is set; `total_mass_kg = max(rider + bike, 1.0)` |
| Drag area | `cda` | `0.40 m^2` (`TrainerConfig::default`) | per bike in bridge | Overridden each tick by active `BikeProfile::cda` (`0.36 m^2` on Endurex Aerobike) |
| Air density | `air_density` ($\rho$) | `1.225 kg/m^3` | fixed in `TrainerConfig` | Sea-level ISA |
| Aero coefficient | `aero_coeff()` ($K_a$) | `0.245 N/(m/s)^2` (default) | $0.5 \cdot C_d A \cdot \rho$ | `0.2205` on Endurex Aerobike (`CdA = 0.36`); fixes GTBikeV's `0.0006885` constructor bug |
| Drivetrain efficiency | none (implicit `1.0`) | `100%` | fixed | Input `power_w` enters force and cubic equations directly without a loss multiplier |
| Base rolling resistance | `crr` | `0.004` | `0.001..=0.050` | Overridden per tick by `BikeProfile::effective_crr(surface_tier)` |
| Road slope scale | `slope_scale` | `0.5` | `0.0..=2.0` | Halves steep GTA VI hills (matches GTBikeV) |
| Trainer difficulty | `trainer_difficulty` | `1.0` (`100%`) | `0.0..=1.0` | Scales positive (uphill) FTMS trainer grade only |
| Virtual speed cap | `max_speed_mps` | `25.0 m/s` (`90 km/h`) | fixed | Hard upper bound on equilibrium and integrated speed |
| Minimum speed threshold | `MIN_SPEED_EPS` | `0.05 m/s` | fixed | Snaps near-zero speeds cleanly to `0.0` |
| Auto-brake timeout | `auto_brake_timeout_s` | `3.0 s` | fixed | Elapsed time at `0 W` and `0 RPM` before auto-brake engages |

### Resistive forces

Given virtual slope fraction $s = \mathrm{clamp}((\text{raw\_grade\_pct} \cdot \text{slope\_scale}) / 100,\ -0.40,\ 0.40)$, the exact trigonometric components are:

$$\text{inv\_hyp} = \frac{1}{\sqrt{s^2 + 1}}, \qquad \sin\theta = s \cdot \text{inv\_hyp}, \qquad \cos\theta = \text{inv\_hyp}$$

At forward speed $v$ (m/s), effective rolling resistance $C_{rr}$, and signed headwind $v_w$ (m/s, positive opposing forward motion):

- Gravitational force: $F_{\text{grav}} = m g \sin\theta$
- Rolling resistance force: $F_{\text{roll}} = m g C_{rr} \cos\theta$
- Aerodynamic drag force: $F_{\text{aero}} = K_a \cdot v_{\text{air}}^2 \cdot \mathrm{sign}(v_{\text{air}})$, where $v_{\text{air}} = v + v_w$
- Total steady-state resistive force: $F_{\text{resist}} = F_{\text{grav}} + F_{\text{roll}} + F_{\text{aero}}$

Using $\mathrm{sign}(v_{\text{air}})$ allows a tailwind stronger than the bike's forward speed ($v + v_w < 0$) to apply forward thrust.

### Cardano cubic equilibrium equation

`VirtualTrainer::solve_equilibrium_speed` solves the steady-state power balance:

$$K_a (v + v_w)^2 v + m g (\sin\theta + C_{rr} \cos\theta) v - P = 0$$

Expanding into standard cubic form $a v^3 + b v^2 + c v + d = 0$:

- $a = K_a$
- $b = 2 K_a v_w$
- $c = m g (\sin\theta + C_{rr} \cos\theta) + K_a v_w^2$
- $d = -\max(P, 0)$

`solve_cubic(a, b, c, d)` reduces the polynomial to the depressed cubic $t^3 + p t + q = 0$ with $t = v + b / (3a)$, where:

$$p = \frac{3ac - b^2}{3a^2}, \qquad q = \frac{2b^3 - 9abc + 27a^2 d}{27a^3}, \qquad \Delta = \frac{q^2}{4} + \frac{p^3}{27}$$

- If $|a| < 10^{-8}$, the solver falls back to quadratic or linear roots.
- If $|p| < 10^{-8}$, it returns $\sqrt[3]{-q}$.
- If $|q| < 10^{-8}$, it returns $0$ (plus $\pm\sqrt{-p}$ when $p < 0$).
- If $|\Delta| < 10^{-8}$, it returns the double-root pair $-1.5 q / p$ and $3 q / p$.
- If $\Delta > 0$, it computes the single real Cardano root $u - p / (3u)$ with $u = \sqrt[3]{-q/2 - \sqrt{\Delta}}$.
- If $\Delta < 0$, it computes all three real roots with the trigonometric formula $r = 2\sqrt{-p/3}$, $\phi = \frac{1}{3}\arccos(\mathrm{clamp}(3q / (pr), -1, 1))$, and $r\cos(\phi - 2\pi k / 3)$ for $k \in \{0, 1, 2\}$.

After shifting each root back by $-b / (3a)$, `solve_equilibrium_speed` selects the smallest strictly positive finite root if any positive root exists, or the largest non-positive root otherwise. Roots below `MIN_SPEED_EPS` (`0.05 m/s`) return `0.0`; larger roots clamp to `max_speed_mps` (`25.0 m/s`).

### Speed-tracking inertia and integration

`VirtualTrainer::step_with_crr` integrates speed forward using force balance rather than jumping to the equilibrium root:

1. Clamp $\Delta t$ to `[0.0, 0.5]` s (`crates/bridge/src/lib.rs` passes `dt_s` clamped to `[0.001, 0.25]` s).
2. Clamp `surface_crr` to `[0.001, 0.050]` (falling back to `cfg.crr` when non-finite) and sanitize non-finite wind to `0.0`.
3. Compute the drive force from pedaling power:
   $$F_{\text{drive}} = \begin{cases} \min\!\left(\dfrac{P}{\max(v, 1.5)},\ m \cdot 4.5\right) & P > 0 \\ 0 & P \le 0 \end{cases}$$
   Flooring the denominator at `1.5 m/s` prevents infinite force at standstill, and the `4.5 * m` ceiling limits drive-force acceleration to `4.5 m/s^2`.
4. Compute net acceleration $a = (F_{\text{drive}} - F_{\text{resist}}) / m$ and step $v_{\text{next}} = v + a \cdot \Delta t$. Deceleration has no hard artificial clamp beyond the physical resistive and braking forces.
5. Prevent equilibrium overshoot: if $a > 0$, $v < v_{\text{eq}}$, and $v_{\text{next}} > v_{\text{eq}}$, clamp $v_{\text{next}} = v_{\text{eq}}$. Apply the symmetric clamp when $a < 0$, $v > v_{\text{eq}}$, and $v_{\text{next}} < v_{\text{eq}}$.
6. Snap to `0.0` when $v_{\text{next}} < 0.05$ m/s, $P \le 0$, and $v_{\text{eq}} = 0$. Clamp the result to `[0.0, max_speed_mps]`.

### External deceleration sync (`sync_external_decel`)

When GTA VI's native AI driver brakes for a corner, traffic, or an obstacle, the virtual bike speed would otherwise remain pinned at steady-state cruise speed and cause a sudden surge on exit. `VirtualTrainer::sync_external_decel(dt_s, actual_speed_mps, active)` bleeds virtual speed downward to track the real in-game bike:

- Active only in `native_ai` autopilot when the bike is grounded, override is enabled, and either `tel_flags::AI_SLOWING` is set or the bike is stalled (`actual_speed_mps < 0.5 && target_speed_mps > 2.5`).
- Computes a target floor `floor = max(actual_speed_mps, 0.0) + 0.5` m/s.
- Only blends downward (`floor < current_speed_mps`); it never pulls virtual speed upward.
- Uses first-order exponential decay with time constant $\tau = 0.35$ s ($\Delta t$ clamped to `[0.0, 0.5]` s):
  $$\alpha = 1 - e^{-\Delta t / 0.35}, \qquad v \leftarrow v + (\text{floor} - v)\alpha$$
- Snaps to `0.0` if $v < 0.05$ m/s.

The `+0.5 m/s` headroom lets the native AI begin accelerating out of a corner apex before hitting `VH_HANDLING_SPEED_CAP`.

## Road grade, wind, and surface rolling resistance

Sources: `crates/plugin/src/lib.rs`, `crates/plugin/src/world_env.rs`, `crates/protocol/src/lib.rs`, `crates/physics/src/trainer.rs`.

### Road grade extraction, slope scale, and trainer difficulty

On every plugin tick where `on_bike && !in_air && !in_water`, `GTBikeVI.asi` reads the bicycle forward vector `fwd = ENTITY::GET_ENTITY_FORWARD_VECTOR(veh)` and computes:

$$\text{horiz} = \max\!\left(\sqrt{f_x^2 + f_y^2},\ 0.01\right), \qquad \text{raw\_grade} = \frac{f_z}{\text{horiz}} \cdot 100$$

The plugin discards non-finite values and samples outside `[-40.0%, +40.0%]`. Valid readings pass through a per-frame IIR filter:

$$\text{smoothed\_grade} \leftarrow 0.96 \cdot \text{smoothed\_grade} + 0.04 \cdot \text{raw\_grade}$$

The plugin transmits `smoothed_grade` in `TelemetryPacket::grade_pct` at ~20 Hz (`50 ms` interval). When the player is off the bike and `mock_grade_override` is false, the bridge feeds `0.0%` to the physics solver.

Two separate scaling factors apply downstream in `TrainerConfig`:

1. `slope_scale` (default `0.5`, range `0.0..=2.0`) scales both the physics solver slope (`scaled_slope`, clamped to `[-0.40, +0.40]` fraction) and the base grade sent to smart trainers.
2. `trainer_difficulty` (default `1.0`, range `0.0..=1.0`, exposed as `0..=100%` in settings) scales **only positive (uphill)** grades in `trainer_grade_pct`:
   $$\text{trainer\_grade\_pct} = \mathrm{clamp}\!\left(\text{raw\_grade\_pct} \cdot \text{slope\_scale} \cdot d,\ -15.0,\ 20.0\right), \quad d = \begin{cases} \text{trainer\_difficulty} & \text{raw\_grade\_pct} \cdot \text{slope\_scale} > 0 \\ 1.0 & \text{otherwise} \end{cases}$$
   Descents keep full `1.0` difficulty scaling so downhill resistance remains predictable.

### Live wind vector

At ~20 Hz inside the telemetry loop, `WorldEnv::sample_headwind_mps` reads GTA VI's live world wind velocity `(wx, wy)` in m/s using SEH-safe `sys::memRead` gated behind a 9-byte `1.0.2.1` prologue signature at `WIND_SIG_RVA = 0x3E9_50E0` (`[0xC5, 0xFA, 0x11, 0x05, 0x28, 0x13, 0xCB, 0x06, 0xC3]`):

1. Read `flags` (`u32`) at `RVA_WIND_FLAGS = 0x9FE_FFB4`.
2. If bit 7 (`1 << 7`) is set, read `scale` (`f32`) at `RVA_WIND_SCALE = 0x9FE_FFCC` and vector `v` (`[f32; 4]`) at `RVA_WIND_VEC = 0x9FE_FFC0`, producing `(v[0] * scale, v[1] * scale)`.
3. Otherwise, read pointer `ptr` at `RVA_WIND_PTR = 0x9E4_4F08`. If non-null, read two `[f32; 4]` vectors at `ptr + 0x170` (`WIND_PTR_OFF_A`) and `ptr + 0x180` (`WIND_PTR_OFF_B`) and sum `(a[0] + b[0], a[1] + b[1])`.

`compute_headwind_mps` projects the wind vector onto the horizontally normalized bike forward vector `(fx, fy)` (using the player ped's forward vector when off the bike):

$$h = \sqrt{f_x^2 + f_y^2}, \qquad (f_{x,u}, f_{y,u}) = \left(\frac{f_x}{h},\ \frac{f_y}{h}\right), \qquad v_w = \mathrm{clamp}\!\left(-(w_x f_{x,u} + w_y f_{y,u}),\ -30.0,\ 30.0\right)$$

Normalizing `(fx, fy)` in the horizontal plane prevents steep climbs from attenuating horizontal headwind. Positive $v_w$ is a headwind opposing motion, negative $v_w$ is a tailwind assisting motion, pure crosswinds resolve to `0.0`, and degenerate (`h < 1e-4`) or non-finite inputs return `0.0`.

If the `1.0.2.1` signature does not match or any memory read fails, `sample_headwind_mps` falls back to scalar `MISC::GET_WIND_SPEED()`, clamped to `[-30.0, 30.0]` m/s (`MAX_HEADWIND_MPS`).

### Surface rolling resistance (`phMaterialMgr`)

The plugin samples the ground material under the bicycle at `4 Hz` (`SURFACE_SAMPLE_INTERVAL = 250 ms`) while `on_bike` via a raw 7-slot native call to `MISC::_GET_GROUND_Z_AND_MATERIAL_FOR_3D_COORD` (`0x004F_7197_441A_49C1`) at `(pos.x, pos.y, pos.z + 1.0)` with `include_flags = 0x91` (bit 0 world/map, bit 4 props/bridges, bit 7 water) and `exclude_flags = 0`.

Once per session (retrying every `5 s` on empty results), `WorldEnv::ensure_materials_loaded` verifies a 10-byte code signature at `MAT_MGR_SIG_RVA = 0x3EB_1CAB`, reads the `phMaterialMgr` pointer at `RVA_PH_MATERIAL_MGR = 0xA9B_33C0`, validates `count` (`+0x18`, `1..=2048`) and `stride` (`+0x1C`, `0x20..=0x400`), and walks the material array (`+0x20`). For each entry, it reads the ASCII name pointer at `+0x18` (up to `64` bytes), hashes the name with case-insensitive Jenkins one-at-a-time (`joaat`), and classifies it into one of eight tiers:

| Tier ID | Constant | String label | $C_{rr}$ | FTMS `crr` byte (`0x11`) |
| --- | --- | --- | --- | --- |
| `0` | `SMOOTH_PAVED` | `concrete` | `0.0030` | `30` |
| `1` | `TARMAC` | `tarmac` | `0.0040` | `40` |
| `2` | `ROUGH_PAVED` | `rough_paved` | `0.0060` | `60` |
| `3` | `HARDPACK` | `hardpack` | `0.0090` | `90` |
| `4` | `GRASS` | `grass` | `0.0100` | `100` |
| `5` | `GRAVEL` | `gravel` | `0.0120` | `120` |
| `6` | `MUD` | `mud` | `0.0160` | `160` |
| `7` | `SAND` | `sand` | `0.0200` | `200` |

#### Material-name classification rules

`surface::classify_material_name` trims and uppercases the RAGE material name and applies rules in strict order:

1. Empty string or `"DEFAULT"` -> `TARMAC` (`1`)
2. Prefix `"ROAD_CONCRETE"` -> `SMOOTH_PAVED` (`0`)
3. Exact `"ROAD_SAND_TRACK"`, or substring `"SAND_TRACK"` or `"SAND_COMPACT"` -> `HARDPACK` (`3`)
4. Prefix `"ROAD_TARMAC"` -> `ROUGH_PAVED` (`2`) if it contains `"POTHOLE"`, `"CRACK"`, `"ROUGH"`, `"DAMAGED"`, or `"GRAVEL"`; otherwise `TARMAC` (`1`)
5. Prefix `"TERRAIN_GRAVEL"` or substring `"GRAVEL"` -> `GRAVEL` (`5`)
6. Prefix `"TERRAIN_MUD"` or substring `"MUD"`, `"MARSH"`, `"SWAMP"` -> `MUD` (`6`)
7. Prefix `"TERRAIN_SAND"`, or substring `"SAND"` without `"SANDSTONE"` -> `SAND` (`7`)
8. Prefix `"TERRAIN_GRASS"` or substring `"GRASS"` -> `GRASS` (`4`)
9. Substring `"COBBLE"`, `"BRICK"`, `"WOOD"`, or `"SANDSTONE"` -> `ROUGH_PAVED` (`2`)
10. Substring `"HARDPACK"`, `"DIRT"`, or `"SOIL"` -> `HARDPACK` (`3`)
11. Substring `"CONCRETE"` or `"PAVEMENT"` -> `SMOOTH_PAVED` (`0`)
12. Substring `"TARMAC"` or `"ASPHALT"` -> `TARMAC` (`1`)
13. Unmatched fallback -> `TARMAC` (`1`)

#### Fallback, hysteresis, and wire packing

- **Fallback (`select_surface_tier`):** If the ground native does not exist, fails, or returns a material hash absent from the loaded `phMaterialMgr` table, the plugin queries `PATHFIND::IS_POINT_ON_ROAD(pos, veh)` and selects `TARMAC` on road or `GRASS` off road.
- **Hysteresis (`SurfaceHysteresis`):** Starts at `TARMAC`. Switching `active_tier` requires `SURFACE_HYSTERESIS_COUNT = 2` consecutive identical candidate observations (~`0.5 s` at `4 Hz`), filtering out single-frame curbs and lane markings. Any observation matching the active tier clears the pending counter; alternating between two non-active tiers resets the pending count to `1`. Dismounting resets hysteresis to `TARMAC`.
- **Wire encoding:** The 3-bit tier (`0..=7`) packs into `TelemetryPacket::flags` across bit `7` (LSB, `0x0080`) and bits `14..=15` (MSBs, `0xC000`), combined mask `0xC080`. When off bike or when telemetry is stale, the bridge uses `TARMAC` (`0.0040`).

## Per-bike profiles

Source: `crates/protocol/src/lib.rs` (`BIKE_PROFILES`, `bike_profile`), applied per tick in `crates/bridge/src/lib.rs`.

Each in-game bicycle (or physics variant sharing a base `spawn_model`) maps to a `BikeProfile` defining mass, aerodynamic drag area (`CdA`), and separate paved vs. off-road rolling resistance multipliers:

| Index | ID | Bike | Archetype | Weight | `CdA` | Paved $C_{rr}$ mult (`0..=2`) | Off-road $C_{rr}$ mult (`3..=7`) |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `0` | `tribike` | Endurex Aerobike | Road | `7.5 kg` | `0.36 m²` | `1.00×` | `1.50×` |
| `1` | `scorcher` | Del Perro Scorcher | Classic MTB | `13.5 kg` | `0.50 m²` | `1.45×` | `0.72×` |
| `2` | `erode` | Del Perro Erode | Modern MTB | `11.5 kg` | `0.46 m²` | `1.35×` | `0.70×` |
| `3` | `cruiser` | Walter Cruiser | Beach Cruiser | `16.0 kg` | `0.60 m²` | `1.45×` | `0.80×` |
| `4` | `bmx` | Tuff BMX | BMX | `11.0 kg` | `0.54 m²` | `1.25×` | `0.95×` |
| `5` | `gravel` (spawns `tribike`) | Endurex Gravel | Gravel | `9.0 kg` | `0.41 m²` | `1.10×` | `0.82×` |

- **Effective rolling resistance:** `BikeProfile::effective_crr(surface_tier)` multiplies the base `surface::crr(surface_tier)` by `paved_crr_mult` for paved tiers `0..=2` (`SMOOTH_PAVED`, `TARMAC`, `ROUGH_PAVED`) and by `offroad_crr_mult` for off-road tiers `3..=7` (`HARDPACK`, `GRASS`, `GRAVEL`, `MUD`, `SAND`). For example, on `TARMAC` (`0.0040`), Endurex Aerobike yields `0.0040`, Endurex Gravel yields `0.0044`, and Del Perro Erode yields `0.0054`; on `GRAVEL` (`0.0120`), Endurex Aerobike yields `0.0180`, Endurex Gravel yields `0.00984`, and Del Perro Erode yields `0.0084`.
- **Weight override:** Setting `bike_weight_override_kg` overrides only `weight_kg`; `cda` and the paved/off-road $C_{rr}$ multipliers continue to follow the active bicycle. Out-of-range bike indices fall back to `tribike` (`BIKE_PROFILES[0]`).

## Coasting and braking

Sources: `crates/physics/src/trainer.rs`, `crates/plugin/src/autopilot.rs`.

### Zero-effort auto-brake

`VirtualTrainer::step_with_crr` tracks `zero_effort_elapsed_s`:

- If **both** `power_w <= 0.0` and `cadence_rpm <= 0.0`, `zero_effort_elapsed_s` increments by `dt`.
- If either `power_w > 0.0` or `cadence_rpm > 0.0` (including spinning lightly at `0 W`), `zero_effort_elapsed_s` resets to `0.0`, so freewheeling with nonzero cadence continues coasting on the road's normal $C_{rr}$.
- Once `zero_effort_elapsed_s >= auto_brake_timeout_s` (`3.0 s`), effective $C_{rr}$ rises to `AUTO_BRAKE_CRR = 0.5`, bringing the virtual bike smoothly to `0.0 m/s`.

### Explicit brake input

If `brake > 0.0` (clamped to `[0.0, 1.0]`), explicit braking takes priority over auto-brake in `step_with_crr`:

$$C_{rr,\text{eff}} = \text{base\_crr} + \text{BRAKING\_CRR\_SCALE} \cdot 10.0 \cdot \text{brake} = \text{base\_crr} + 0.5 \cdot \text{brake}$$

### In-game `VH_PEDAL_BRAKE` and stopped-bike grade holding

`GTBikeVI.asi` drives GTA VI's brake pedal through `sys::vehiclePedal(veh, VH_PEDAL_BRAKE, level, 60)` (`VH_PEDAL_BRAKE = 1`, `60 ms` pulse duration) whenever the bike is not airborne:

- **Active `native_ai` driving (`!in_air && !in_water`):**
  - Explicit brake (`cmd.brake > 0.05`): applies `cmd.brake.clamp(0.15, 1.0)`.
  - Zero-effort slowdown (`cmd.power_w <= 1.0 && cmd.cadence_rpm <= 1.0 && actual_speed > cmd.target_speed_mps + 0.45`): applies proportional brake `((actual_speed - cmd.target_speed_mps - 0.35) * 0.45).clamp(0.15, 0.90)`.
- **Stopped `native_ai` (Layer 3 standstill & hill-hold, `!in_air`):**
  - Rolling down to stop (`actual_speed > 0.15 m/s`): holds `0.85` brake.
  - Stopped on a hill (`actual_speed <= 0.15 m/s` and `|smoothed_grade| > 1.5%`): holds `0.40` brake so the bike stays parked on slopes.
  - Stopped on flat ground (`|smoothed_grade| <= 1.5%`): releases brake.
- **`road_follower` and manual steering (`!in_air`):**
  - Explicit brake (`cmd.brake > 0.05`): applies `cmd.brake.clamp(0.15, 1.0)`.
  - Zero-effort slowdown (`cmd.power_w <= 1.0 && cmd.cadence_rpm <= 1.0 && actual_speed > coast_ceil`, where `coast_ceil = target_speed_mps + max(0.2 * target_speed_mps, 0.5)`): applies `((actual_speed - coast_ceil) * 0.45).clamp(0.0, 0.90)` (smooth ramp from `0.0` above the `20%` / `0.5 m/s` margin, with no step jump).
  - Otherwise, if `cmd.cadence_rpm > 5.0 && applied_speed > 0.1`, applies `VH_PEDAL_GAS` (`0`) at `0.4` for `60 ms` to drive the pedaling animation; if `cmd.cadence_rpm <= 5.0 && applied_speed > 0.1`, sends `VH_PEDAL_GAS` at `0.0` to release pedaling during flywheel spindown or coasting.

## Smart-trainer FTMS feedback and safety

Sources: `crates/bridge/src/ble_ftms.rs`, `crates/bridge/src/sensors.rs`, `crates/bridge/src/lib.rs`, `web/src/webbt.js`, `web/src/ble-parsers.js`.

### BLE FTMS initialization and `0x11` payload layout

The native BLE client connects to FTMS Service `0x1826`, subscribes to Indoor Bike Data (`0x2AD2`) and Control Point (`0x2AD9`), and writes the four-step initialization sequence `[0x00]` (Request Control), `[0x01]` (Reset), `[0x00]` (Request Control), `[0x07]` (Start/Resume) with response.

Both `encode_sim_params` (Rust) and `encodeFtmsSimParams` (Web Bluetooth) encode FTMS Control Point opcode `0x11` (Set Indoor Bike Simulation Parameters) as a 7-byte little-endian frame:

| Byte offset | Type | Field | Resolution / encoding | Clamp range |
| --- | --- | --- | --- | --- |
| `0` | `u8` | Opcode | `0x11` | fixed |
| `1..=2` | `i16` LE | Wind speed | `round(wind_mps * 1000.0)` (`0.001 m/s`) | `-32768..=32767` (`-32.768..=+32.767 m/s`) |
| `3..=4` | `i16` LE | Grade | `round(grade_pct * 100.0)` (`0.01%`) | `-1500..=2000` (`-15.00%..=+20.00%`) |
| `5` | `u8` | Rolling resistance ($C_{rr}$) | `round(crr * 10_000.0)` (`0.0001`) | `0..=255` (`0.0000..=0.0255`) |
| `6` | `u8` | Wind resistance ($C_w$) | `round(cw * 100.0)` (`0.01 kg/m`) | `0..=255` (`0.00..=2.55 kg/m`) |

During live ticks, `crates/bridge/src/lib.rs` computes FTMS wind resistance directly as `cw = (active_profile.cda * trainer.cfg.air_density).clamp(0.1, 2.0)` (no `0.5` factor, matching the FTMS specification: `0.36 * 1.225 = 0.44 kg/m`, byte `44` for Endurex Aerobike; `0.41 * 1.225 = 0.50 kg/m`, byte `50` for Endurex Gravel; `0.60 * 1.225 = 0.74 kg/m`, byte `74` for Walter Cruiser). `SimTarget::default()` and disconnect safety resets use `wind_mps = 0.0`, `grade_pct = 0.0`, `crr = 0.004`, and `cw = 0.49` (byte `49`).

### Update throttling and watchdogs

- **Native BLE (`ble_ftms.rs`):** A `100 ms` write timer checks `SimTarget`. Each write waits at least `MIN_SIM_WRITE_INTERVAL = 350 ms` after the previous write (avoiding GTBikeV's `0.2 ms` write-flood bug). After `350 ms`, the task writes a frame when `should_send_sim_update` detects any delta meeting:
  - `|grade_pct - last.grade_pct| >= 0.1%`
  - `|crr - last.crr| >= 0.001`
  - `|wind_mps - last.wind_mps| >= 0.5 m/s`
  - `|cw - last.cw| >= 0.02 kg/m`
  or when `SIM_KEEPALIVE_INTERVAL = 2 s` elapses without a write. Five consecutive Control Point write errors tear down and reconnect the session. `STREAM_WATCHDOG = 5 s` verifies GATT connectivity if `0x2AD2` notifications stall.
- **Web Bluetooth relay (`web/src/webbt.js`):** Writes the same 7-byte `0x11` frame to `0x2AD9` from bridge snapshots using the same `350 ms` minimum interval and `2000 ms` keepalive, triggering early whenever `|grade_pct - lastSimGradePct| >= 0.1%`.

### Hardware safety rule

Physical trainers never hold stale or mocked climbs:

1. `crates/bridge/src/lib.rs` drops `tel_fresh` when `now - last_tel_ts > 1000 ms`, setting `on_bike = false` and `game_grade_pct = 0.0`. Without an explicit `mock_grade_override` on a non-mocked trainer, `grade_active` becomes `false` and the bridge commands `0.0%` grade.
2. `physical_trainer_grade_pct` returns `0.0%` whenever `ctrl.mock_ftms` is true or `!grade_active`, even if `mock_grade_override` is enabled for testing virtual physics.
3. `run_ftms_task`, bridge shutdown in `crates/bridge/src/lib.rs`, and `webbt.js` `dispose()` each write a best-effort `0.0%` grade frame before disconnecting from the trainer.

### Sensor source precedence

`resolve_sensors` (`crates/bridge/src/sensors.rs`) resolves active inputs per sensor independently:

- **FTMS:** `Mock` -> `Webbt` (`WEBBT_STALE_TIMEOUT = 10 s`) -> `Native` -> `None`.
- **HRM:** `Mock` -> `Webbt` -> `Native` -> live FTMS HR -> `None` (mock FTMS never leaks HR into live HRM fallback).
- **Sterzo:** `Mock` (forces `center_deg = 0.0`) -> `Webbt` -> `Native` -> `None`.

## In-game speed and steering controllers

Sources: `crates/plugin/src/autopilot.rs`, `crates/plugin/src/lib.rs`, `crates/physics/src/sterzo.rs`, `crates/bridge/src/ble_sterzo.rs`, `crates/bridge/src/vicehook_pipe.rs`.

The plugin applies active vehicle control only when `override_enabled && on_bike && (cmd.flags & cmd_flags::ACTIVE) != 0` and the latest `CommandPacket` is at most `1000 ms` old. While active, it enforces `SET_ENTITY_INVINCIBLE(me, true)`, `SET_PED_CAN_BE_KNOCKED_OFF_VEHICLE(me, 1)`, and `CLEAR_PLAYER_WANTED_LEVEL(me)`.

### 4-layer `native_ai` controller

Selected when autopilot is enabled and `cmd_flags::AUTO_NATIVE_AI` is set (default `autopilot_mode = "native_ai"`).

`GTBikeVI.asi` **never** calls `VEHICLE::SET_VEHICLE_FORWARD_SPEED` in `native_ai` mode because directly writing forward velocity overrides GTA VI's bicycle steering physics and disables the native AI driver.

#### Driving style and task target

Both route/waypoint driving and free wander use `DRIVE_STYLE_AUTOPILOT = 0x023C` (`0x04 | 0x08 | 0x10 | 0x20 | 0x200`: weave and avoid vehicles, pedestrians, and objects while omitting dead-stop traffic-light and yield bits `0x01`, `0x02`, and `0x80`).

Target priority when driving:

1. Manual in-game map waypoint (`HUD::IS_WAYPOINT_ACTIVE()` -> `MAP::_GET_WAYPOINT_COORDS()`).
2. Active bridge `RouteTarget` (fresh `< 3 s`, finite coordinates, snapped to the nearest vehicle road node via `PATHFIND::GET_CLOSEST_VEHICLE_NODE_WITH_HEADING`, cached for `500 ms` when the raw target moves `<= 1.5 m`).
3. Free roam via `TASK::TASK_VEHICLE_DRIVE_WANDER(me, veh, 20.0, 0x023C, false)`.

Waypoint and route targets issue `TASK::TASK_VEHICLE_DRIVE_TO_COORD(me, veh, wp, 25.0, 0, 0, 0x023C, 10.0, -1.0)` and re-issue only when the vehicle changes or the snapped target shifts by `>= 5.0 m`.

#### Layer 1: handling speed cap and synced cruise speed

- Writes `sys::vehicleHandlingSet(veh, VH_HANDLING_SPEED_CAP, cmd.target_speed_mps.max(0.25))` (`VH_HANDLING_SPEED_CAP = 0x03F0_E258`) whenever the vehicle changes or `|prev - desired_cap| >= 0.15 m/s`. Switching vehicles resets the previous vehicle via `sys::vehicleHandlingReset`.
- Starting `250 ms` after issuing a drive task, syncs `TASK::SET_DRIVE_TASK_CRUISE_SPEED(me, desired_cruise)`:
  - Decelerating (`power_w <= 5.0 || brake > 0.05 || actual_speed > target_speed_mps + 0.4`): sets `target_speed_mps.clamp(0.5, 25.0)` with a `0.4 m/s` update deadband.
  - Normal pedaling or climbing: sets `(target_speed_mps + 1.5).clamp(4.0, 25.0)` with a `1.0 m/s` update deadband so the AI accelerates briskly right up to the handling cap.

#### Layer 2: yaw/lean-tapered CoM assist and proportional braking

The plugin estimates instantaneous and smoothed yaw rate and longitudinal acceleration from frame deltas (`dt` in `0.005..=0.25 s`) using a `0.75 / 0.25` IIR filter (`raw_yaw_rate` and `smoothed_yaw_rate` in rad/s, `smoothed_accel` in m/s^2), plus bicycle lean angle `roll_deg` from `ENTITY::GET_ENTITY_ROTATION(veh, 2).y`:

- `ai_turning = |smoothed_yaw_rate| > 0.22 rad/s`
- `ai_braking = smoothed_accel < -0.65 m/s^2 && target_speed_mps >= actual_speed - 0.2`

When `!in_air && !in_water`:

- Braking applies `VH_PEDAL_BRAKE` for explicit `cmd.brake > 0.05` or zero-effort deceleration (`power_w <= 1.0 && cadence_rpm <= 1.0 && actual_speed > target_speed_mps + 0.45`), as described in [Coasting and braking](#coasting-and-braking).
- Forward assist runs only when `!ai_slowing && !ai_braking && cmd.brake <= 0.05 && (cmd.power_w > 5.0 || smoothed_grade < -1.5)` (with `ai_slowing` defined in Layer 4). With `speed_err = target_speed_mps - actual_speed`:
  - Two linear tapers attenuate positive assist smoothly into corners:
    - `yaw_mag = max(|smoothed_yaw_rate|, |raw_yaw_rate|)`: `yaw_factor` is `1.0` for `yaw_mag <= 0.05 rad/s`, tapering linearly to `0.0` at `0.12 rad/s`.
    - `lean_factor` is `1.0` for `|roll_deg| <= 4.0°`, tapering linearly to `0.0` at `9.0°`.
    - Non-finite yaw or roll safely yields `0.0`.
  - If `speed_err > 0.8 m/s`, applies `accel = ((speed_err - 0.8) * 0.9).clamp(0.0, 1.5) * yaw_factor * lean_factor m/s^2` via `ENTITY::APPLY_FORCE_TO_ENTITY_CENTER_OF_MASS` (`forceType = 1`).
  - If `VH_HANDLING_SPEED_CAP` failed (`!speed_cap_ok`) and `speed_err < -0.5 m/s`, applies fallback retarding force `(speed_err * 3.0).clamp(-6.0, 0.0) m/s^2`.
  - Force direction aligns along the unit 3D world velocity vector (`ENTITY::GET_ENTITY_SPEED_VECTOR` `0x95BE_623A_0D24_F67E` invoked with `relative = false`) whenever `actual_speed > 2.0 m/s`, falling back to `GET_ENTITY_FORWARD_VECTOR` at low launch speed (`<= 2.0 m/s`) or degenerate velocity, so CoM assist never injects lateral force during steering or counter-steering.

#### Layer 3: coast-to-stop and standstill hysteresis

Driving stays active (`should_drive = true`) with hysteresis:

- `brake_to_stop = cmd.brake >= 0.5 && actual_speed < 1.5` immediately forces `should_drive = false`.
- While already driving (`active_drive != None`): remains driving while `target_speed_mps > 0.35 m/s`.
- While stopped (`active_drive == None`): resumes only when `target_speed_mps > 0.45 m/s` and (`power_w > 5.0 || cadence_rpm > 5.0 || target_speed_mps > 1.2`).

When `should_drive` becomes `false`, the plugin calls `TASK::CLEAR_PED_TASKS(me, true, false)`, resets `VH_HANDLING_SPEED_CAP` via `sys::vehicleHandlingReset`, and holds `VH_PEDAL_BRAKE` (`0.85` while rolling `> 0.15 m/s`, `0.40` hill-hold on `|smoothed_grade| > 1.5%`).

#### Layer 4: corner and obstacle deceleration sync

The plugin sets `tel_flags::AI_SLOWING` (`1 << 6`) whenever:

```text
ai_turning || ai_braking || (actual_speed + 0.8 < target_speed_mps && smoothed_accel < -0.25)
```

On the bridge side, `crates/bridge/src/lib.rs` invokes `VirtualTrainer::sync_external_decel` whenever `AI_SLOWING` is set or when the bike is stalled (`actual_speed_mps < 0.5 && target_speed_mps > 2.5`), pulling virtual target speed down toward `actual_speed_mps + 0.5` m/s.

### `road_follower` fallback

Selected when autopilot is enabled without `AUTO_NATIVE_AI` and `target_speed_mps > 0.15 m/s`:

- **Sterzo override:** When `STERZO_OK && NATIVE_STEER` and `|cmd.steer_norm| > 0.08` (`> 8%`), the plugin bypasses road probing and writes `VEHICLE::SET_VEHICLE_STEER_BIAS(veh, (-cmd.steer_norm).clamp(-1.0, 1.0))`.
- **10 Hz node probing (`pick_autopilot_target`, `100 ms` interval):**
  - Lookahead distance (`compute_lookahead_m`): base `(max(target_speed_mps, actual_speed) * 2.0).clamp(14.0, 30.0)` m, scaled down linearly for `|auto_steer| > 0.15` by `1.0 - 0.55 * clamp((|auto_steer| - 0.15) / 0.85, 0.0, 1.0)` (down to `0.45×` at full lock), clamped to `[10.0, 30.0]` m so Stage 1 (`0.9×`) and Stage 2 (`0.85×`) probes stay above the `4.5 m` node floor.
  - Stage 1 probes five forward rays: `0 rad` and `±0.42 rad` at `lookahead`, plus `±0.84 rad` at `0.9 * lookahead`.
  - Stage 2 probes `±1.26 rad` at `0.85 * lookahead` if Stage 1 finds no valid node or if an active waypoint lies `> 0.85 rad` off the current heading.
  - Valid nodes must be `4.5..=65.0 m` away horizontally, within `±8.0 m` vertically, with forward dot product `>= 0.15`.
  - Candidate score sums directional alignment (`fwd_dot` alone in free roam, or `1.2 * wp_dot + 0.45 * fwd_dot` when a waypoint is `> 18.0 m` away), straight-ray bonus (`+0.22` free roam / `+0.15` waypoint), lane-direction bonus (`+0.25` when raw road heading dot product `> 0.30`), and continuity bonus (`+0.30 * max(dot(to_node, prev_dir), 0)`).
  - Off-road recovery probes `[pos, +45 m fwd, +45 m left, +45 m right, +80 m fwd]` (accepting `3.0..=95.0 m` horizontal, `±12.0 m` vertical) and selects the closest road node. If no road nodes exist, it falls back directly to the active waypoint.
- **Steering smoothing (`step_auto_steer`):** Heading error blends `0.75 * bearing_err + 0.25 * road_heading_err` when distance to target is `< 22.0 m` (pure bearing error beyond `22.0 m`), divided by `steer_denom = 0.72 + min(target_speed_mps * 0.045, 0.45)`. With `dt` clamped to `[0.001, 0.1]` s and `frames = dt / (1 / 60)`, the output blends with `alpha = 1.0 - 0.78^frames` (exact `0.22` at `60 Hz`) and rate-clamps `delta` to `±0.055 * frames` (exact `±0.055` at `60 Hz`, `3.30/s`), then writes `VEHICLE::SET_VEHICLE_STEER_BIAS`.
- **Corner speed cap:** When `|auto_steer| > 0.45`, the plugin limits target speed to:
  $$\text{turn\_cap} = \max\!\left(11.0 - (|\text{auto\_steer}| - 0.45) \cdot 9.0,\ 5.5\right)\text{ m/s}$$
  and writes `min(target_speed_mps, turn_cap)` directly via `VEHICLE::SET_VEHICLE_FORWARD_SPEED(veh, applied_speed, false)` when `!in_air`.

### Sterzo Smart calibration and steering injection

Sources: `crates/physics/src/sterzo.rs`, `crates/bridge/src/ble_sterzo.rs`, `crates/bridge/src/vicehook_pipe.rs`.

The Elite Sterzo Smart connects over BLE service `347b0001-7635-408b-8918-8ff3949ce592`. After writing `[0x03, 0x10]` to `347b0031`, the bridge answers the 16-bit challenge `c` from `347b0032` with:

$$\text{reply} = \left((c + 38550 \bmod 2^{16}) \oplus \mathrm{rotl}_{16}(c,\ c \bmod 11)\right) \bmod 65336$$

sent as `[0x03, 0x11, lo, hi]`, followed by `[0x02, 0x02]` to unlock `f32` angle notifications on `347b0030`.

`SterzoCalibration::normalize(angle_deg, speed_mps)` converts raw steering angle to `[-1.0, 1.0]`:

| Parameter | Default | Range | Behavior |
| --- | --- | --- | --- |
| `center_deg` | `0.0 deg` | `-45.0..=45.0 deg` | Set by Zero Sterzo action and persisted in `config.toml`; forced to `0.0` when Sterzo is mocked |
| `max_angle_deg` | `34.0 deg` | fixed | Full-lock angle reference |
| `deadzone_deg` | `1.5 deg` | `0.0..=15.0 deg` | Angles with `|delta| <= deadzone_deg` output `0.0` |
| `scale` | `1.0` | `0.1..=3.0` | Output gain multiplier |
| `invert` | `false` | boolean | Negates `delta = angle_deg - center_deg` |

For finite angles outside the deadband:

1. Linear deflection: `mag = clamp((|delta| - deadzone_deg) / max(max_angle_deg - deadzone_deg, 1.0), 0.0, 1.0)`.
2. Speed-sensitive damping above `5.0 m/s` (`18 km/h`):
   $$\text{damping} = \begin{cases} 1.0 & v \le 5.0 \\ \max\!\left(1.0 - \mathrm{clamp}\!\left(\dfrac{v - 5.0}{30.0},\ 0.0,\ 0.35\right),\ 0.65\right) & v > 5.0 \end{cases}$$
   Damping tapers linearly from `1.0` at `5.0 m/s` to its `0.65` floor at `15.5 m/s` (`55.8 km/h`).
3. Final output: `clamp(mag * damping * max(scale, 0.0), 0.0, 1.0)` with the sign of `delta`.

Steering reaches GTA VI according to `steer_mode` (`native`, `pipe`, or `both`):

- `native`: `GTBikeVI.asi` applies `VEHICLE::SET_VEHICLE_STEER_BIAS(veh, (-steer_norm).clamp(-1.0, 1.0))` (inverted to match RAGE steer-bias sign) and resets bias to `0.0` on the first frame steering is inactive.
- `pipe`: `vicehook_pipe.rs` connects to `\\.\pipe\ViceHook` (`pad CONNECT`), polls at `25 Hz` (`40 ms`), and sends `pad LX=<norm> 250\n` whenever `|norm - prev| > 0.005` or every `120 ms` while active. Deactivation sends `pad LX=0.000 50\n`.
