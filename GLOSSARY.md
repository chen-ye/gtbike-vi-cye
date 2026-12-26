# GTBikeVI

GTBikeVI connects indoor cycling sensors to bicycle riding across Leonida in GTA VI, mapping rider effort and terrain back and forth between physical hardware and the game world. This glossary fixes the canonical terms shared across the rider interface, in-game display, and documentation.

## Language

### Ride Telemetry

**Power**:
Instantaneous pedaling output in watts that drives **Virtual Speed**.

**Heart Rate**:
The rider's pulse rate in beats per minute, sourced from a dedicated monitor or inline from a smart trainer.

**Cadence**:
The rider's pedaling rate in revolutions per minute.

**FTP**:
Functional Threshold Power—the rider's reference sustained **Power** in watts used to calibrate **Zone** boundaries.

**Zone**:
One of seven training-intensity bands (`Z1`–`Z7`) derived from **Power** relative to **FTP**.

**Distance**:
Total distance ridden in the current **Ride** (short UI label `DIST`), paired with **Remaining Distance** when a **Route** is active.
_Avoid_: Trip, odometer

**Remaining Distance**:
Distance left to complete the active **Route**, formatted `<n> left`.
_Avoid_: Dist left, minus distance

**Time**:
Elapsed riding duration of the current **Ride**.
_Avoid_: Duration, timer, clock

### Terrain & Speed

**Grade**:
Percentage steepness of the road beneath the bicycle, positive uphill and negative downhill.
_Avoid_: Road grade, slope, incline

**Elevation**:
Current vertical position above Leonida sea level (short UI label `ELEV`), shown across all live HUD and cockpit readouts instead of **Climb**.
_Avoid_: Altitude, Alt, height

**Climb**:
Cumulative positive **Elevation** gain for a **Ride** or **Route** summary, ignoring jitter and teleports; not shown on the live cockpit or HUD.
_Avoid_: Ascent, vertical, elevation gain, gain

**Virtual Speed**:
Physics-derived speed computed from **Power**, **Grade**, wind, bike profile, and road surface.
_Avoid_: Target speed, trainer speed, simulated speed

**In-Game Speed**:
Actual forward velocity of the bicycle inside GTA VI, which can diverge from **Virtual Speed** during braking, turns, or traffic.
_Avoid_: Actual speed, real speed, game speed

### Controls & Sensors

**Steering**:
Current handlebar deflection angle in degrees from center (short UI label `STEER`), with optional **Brake** pressure override.
_Avoid_: Steer angle

**Brake**:
Retarding pressure applied to slow or hold the bicycle, driven by rider input or automatically when stationary or idle.

**Bike Control**:
Master toggle allowing GTBikeVI physics and **Steering** overrides to govern the in-game bicycle.
_Avoid_: Drive, override, mod active

**Autosteer**:
Automated path following with two modes: `AI` using GTA VI driving AI and `ROAD` using local road-following steering bias.
_Avoid_: Autopilot, self-drive

**Mock**:
Synthetic sensor input toggled for testing, tracked independently per sensor.
_Avoid_: Sim, fake, dummy

**Scanning**:
Active search for a Bluetooth sensor (short UI label `SCAN`).

**HUD Mode**:
Visibility preset (`FULL`, `COMP`, `MIN`, or `OFF`) for the in-game WAHUU bike computer.

### Routes & Sessions

**Route**:
Saved snap-to-road path on the Leonida road graph with optional looping.
_Avoid_: Course, track, path, GPX (when referring to the editable GTBikeVI route)

**Ride**:
Active or recorded cycling session with telemetry history, **Distance**, **Climb**, and **Time**, exportable as GPX 1.1.
