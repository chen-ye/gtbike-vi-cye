//! Cycling autopilot & speed controller (`native_ai`, `road_follower`, and manual Sterzo steer).
//!
//! Invariants:
//! - NEVER call `SET_VEHICLE_FORWARD_SPEED` in `native_ai` mode (it disables GTA VI AI steering).
//! - Preserve `DRIVE_STYLE_AUTOPILOT = 0x023C` (no dead-stop flags `0x1`/`0x2`/`0x80`).
//! - Share a single `cached_route_snap` between `native_ai` and `road_follower`.
//! - Track the currently speed-capped bicycle globally so `__gtbikevi_unload()` restores handling.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtbikevi_protocol::{cmd_flags, CommandPacket, RouteTarget};
use vicehook::natives::{ENTITY, MAP, PATHFIND, TASK, VEHICLE};
use vicehook::{sys, Entity, Vector3};

pub const VH_PEDAL_GAS: i32 = 0;
pub const VH_PEDAL_BRAKE: i32 = 1;
pub const VH_HANDLING_SPEED_CAP: u32 = 0x03F0_E258;
pub const DRIVE_STYLE_AUTOPILOT: u32 = 0x023C; // GTBikeV-style weave/avoid (0x4|0x8|0x10|0x20|0x200), no dead-stops
pub const AI_CRUISE_MPS: f32 = 20.0;

const ROUTE_SNAP_MAX_DIST_M: f32 = 1.5;
const ROUTE_SNAP_TTL: Duration = Duration::from_millis(500);
const DT_REF_60HZ: f32 = 1.0 / 60.0;
const STEER_DT_MIN_S: f32 = 0.001;
const STEER_DT_MAX_S: f32 = 0.1;
const STEER_KEEP_60HZ: f32 = 0.78;
const STEER_MAX_DELTA_60HZ: f32 = 0.055;
const LOOKAHEAD_MIN_M: f32 = 10.0;
const LOOKAHEAD_STRAIGHT_MIN_M: f32 = 14.0;
const LOOKAHEAD_MAX_M: f32 = 30.0;
const LOOKAHEAD_CURVATURE_DEADZONE: f32 = 0.15;
const LOOKAHEAD_CURVATURE_SHRINK: f32 = 0.55;
const COAST_MARGIN_FRAC: f32 = 0.2;
const COAST_MARGIN_MIN_MPS: f32 = 0.5;
const COM_ASSIST_VEL_ALIGN_MIN_MPS: f32 = 2.0;
const COM_ASSIST_YAW_FULL_RAD_S: f32 = 0.05;
const COM_ASSIST_YAW_ZERO_RAD_S: f32 = 0.12;
const COM_ASSIST_LEAN_FULL_DEG: f32 = 4.0;
const COM_ASSIST_LEAN_ZERO_DEG: f32 = 9.0;

/// Hash for `ENTITY::GET_ENTITY_SPEED_VECTOR(Entity, bool relative) -> Vector3`.
/// Called via `vicehook::invoke` because the generated wrapper in `vicehook::natives::ENTITY`
/// types `p0` as `Vector3` instead of `Entity`.
const NATIVE_GET_ENTITY_SPEED_VECTOR: u64 = 0x95BE_623A_0D24_F67E;

fn get_entity_speed_vector(veh: Entity, relative: bool) -> Vector3 {
    unsafe { vicehook::invoke::<Vector3>(NATIVE_GET_ENTITY_SPEED_VECTOR, &[&veh, &relative]) }
}

fn unit_vec3(v: Vector3) -> Option<Vector3> {
    if !(v.x.is_finite() && v.y.is_finite() && v.z.is_finite()) {
        return None;
    }
    let mag = (v.x * v.x + v.y * v.y + v.z * v.z).sqrt();
    if mag.is_finite() && mag > 1e-4 {
        Some(Vector3::new(v.x / mag, v.y / mag, v.z / mag))
    } else {
        None
    }
}

fn linear_taper(value: f32, full: f32, zero: f32) -> f32 {
    if !value.is_finite() {
        return 0.0;
    }
    ((zero - value) / (zero - full)).clamp(0.0, 1.0)
}

static APPLIED_SPEED_CAP_VEH: Mutex<Option<Entity>> = Mutex::new(None);

fn set_global_speed_cap_veh(veh: Option<Entity>) {
    if let Ok(mut guard) = APPLIED_SPEED_CAP_VEH.lock() {
        *guard = veh;
    }
}

/// Reset handling speed cap on the active bicycle during `__gtbikevi_unload`.
pub fn reset_active_speed_cap() {
    let veh = APPLIED_SPEED_CAP_VEH.lock().ok().and_then(|mut g| g.take());
    if let Some(v) = veh {
        if v.valid() {
            unsafe { sys::vehicleHandlingReset(v) };
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ActiveDriveTask {
    None,
    Wander {
        veh: Entity,
    },
    Waypoint {
        veh: Entity,
        wp_x: f32,
        wp_y: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutoTarget {
    pub x: f32,
    pub y: f32,
    pub road_dir: Option<(f32, f32)>,
    pub mode: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NativeAiState {
    pub active_drive: ActiveDriveTask,
    pub applied_speed_cap: Option<(Entity, f32)>,
    pub applied_cruise_speed: Option<(Entity, f32)>,
    pub drive_task_issued_at: Instant,
    pub speed_cap_ok: bool,
    pub ai_slowing: bool,
    pub stopped: bool,
}

impl NativeAiState {
    pub fn new(now: Instant) -> Self {
        Self {
            active_drive: ActiveDriveTask::None,
            applied_speed_cap: None,
            applied_cruise_speed: None,
            drive_task_issued_at: now - Duration::from_secs(5),
            speed_cap_ok: false,
            ai_slowing: false,
            stopped: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoadFollowerState {
    pub auto_target: Option<AutoTarget>,
    pub auto_steer: f32,
    pub last_auto_probe: Instant,
    pub last_steer_at: Instant,
}

impl RoadFollowerState {
    pub fn new(now: Instant) -> Self {
        Self {
            auto_target: None,
            auto_steer: 0.0,
            last_auto_probe: now - Duration::from_secs(1),
            last_steer_at: now - Duration::from_secs_f32(DT_REF_60HZ),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DriveMode {
    Idle,
    NativeAi(NativeAiState),
    RoadFollower(RoadFollowerState),
    ManualSteer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeKind {
    Idle,
    NativeAi,
    RoadFollower,
    ManualSteer,
}

impl DriveMode {
    #[cfg(test)]
    pub fn kind(&self) -> ModeKind {
        match self {
            Self::Idle => ModeKind::Idle,
            Self::NativeAi(_) => ModeKind::NativeAi,
            Self::RoadFollower(_) => ModeKind::RoadFollower,
            Self::ManualSteer => ModeKind::ManualSteer,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModeInput {
    pub autopilot: bool,
    pub use_native_ai: bool,
    pub sterzo_active: bool,
    pub target_speed_mps: f32,
    pub steer_norm: f32,
    pub actual_speed_mps: f32,
    pub brake: f32,
    pub power_w: f32,
    pub cadence_rpm: f32,
    pub has_active_drive_task: bool,
}

/// Pure drive-mode classifier. Returns `(mode_kind, native_ai_should_drive)`.
pub fn step_mode(input: &ModeInput) -> (ModeKind, bool) {
    if input.autopilot && input.use_native_ai {
        let brake_to_stop = input.brake >= 0.5 && input.actual_speed_mps < 1.5;
        let should_drive = if brake_to_stop {
            false
        } else if input.has_active_drive_task {
            input.target_speed_mps > 0.35
        } else {
            input.target_speed_mps > 0.45
                && (input.power_w > 5.0
                    || input.cadence_rpm > 5.0
                    || input.target_speed_mps > 1.2)
        };
        return (ModeKind::NativeAi, should_drive);
    }
    if input.autopilot && input.target_speed_mps > 0.15 {
        if input.sterzo_active && input.steer_norm.abs() > 0.08 {
            return (ModeKind::ManualSteer, false);
        }
        return (ModeKind::RoadFollower, false);
    }
    if input.sterzo_active {
        return (ModeKind::ManualSteer, false);
    }
    (ModeKind::Idle, false)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpeedControlInput {
    pub target_speed_mps: f32,
    pub power_w: f32,
    pub cadence_rpm: f32,
    pub brake: f32,
    pub actual_speed_mps: f32,
    pub smoothed_grade: f32,
    pub smoothed_yaw_rate: f32,
    pub raw_yaw_rate: f32,
    pub roll_deg: f32,
    pub smoothed_accel: f32,
    pub in_air: bool,
    pub in_water: bool,
    pub speed_cap_ok: bool,
    pub autopilot: bool,
    pub auto_steer: f32,
    pub native_ai_active: bool,
    pub native_ai_stopped: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpeedControlDecision {
    pub desired_cap_mps: Option<f32>,
    pub desired_cruise: Option<(f32, f32)>, // (speed_mps, epsilon)
    pub forward_speed_mps: Option<f32>,    // ALWAYS None in native_ai mode
    pub pedal_brake: Option<f32>,
    pub pedal_gas: Option<f32>,
    pub com_assist_accel: f32,
    pub ai_slowing: bool,
}

/// Pure physics/pedal decision for both `native_ai` (Layers 1–3) and non-`native_ai` paths.
pub fn compute_speed_control(inp: &SpeedControlInput) -> SpeedControlDecision {
    if inp.native_ai_active {
        let desired_cap = inp.target_speed_mps.max(0.25);
        let decelerating = inp.power_w <= 5.0
            || inp.brake > 0.05
            || inp.actual_speed_mps > inp.target_speed_mps + 0.4;
        let desired_cruise = if decelerating {
            (inp.target_speed_mps.clamp(0.5, 25.0), 0.4)
        } else {
            ((inp.target_speed_mps + 1.5).clamp(4.0, 25.0), 1.0)
        };

        let ai_turning = inp.smoothed_yaw_rate.abs() > 0.22;
        let ai_braking =
            inp.smoothed_accel < -0.65 && inp.target_speed_mps >= inp.actual_speed_mps - 0.2;
        let ai_slowing = ai_turning
            || ai_braking
            || (inp.actual_speed_mps + 0.8 < inp.target_speed_mps && inp.smoothed_accel < -0.25);

        let mut pedal_brake = None;
        let mut com_assist_accel = 0.0;
        if !inp.in_air && !inp.in_water {
            if inp.brake > 0.05 {
                pedal_brake = Some(inp.brake.clamp(0.15, 1.0));
            } else if inp.power_w <= 1.0
                && inp.cadence_rpm <= 1.0
                && inp.actual_speed_mps > inp.target_speed_mps + 0.45
            {
                pedal_brake = Some(
                    ((inp.actual_speed_mps - inp.target_speed_mps - 0.35) * 0.45)
                        .clamp(0.15, 0.90),
                );
            }

            let speed_err = inp.target_speed_mps - inp.actual_speed_mps;
            let yaw_mag = if inp.smoothed_yaw_rate.is_finite() && inp.raw_yaw_rate.is_finite() {
                inp.smoothed_yaw_rate.abs().max(inp.raw_yaw_rate.abs())
            } else {
                f32::NAN
            };
            let yaw_factor = linear_taper(yaw_mag, COM_ASSIST_YAW_FULL_RAD_S, COM_ASSIST_YAW_ZERO_RAD_S);
            let lean_factor = linear_taper(
                inp.roll_deg.abs(),
                COM_ASSIST_LEAN_FULL_DEG,
                COM_ASSIST_LEAN_ZERO_DEG,
            );
            let want_assist = !ai_slowing
                && !ai_braking
                && inp.brake <= 0.05
                && (inp.power_w > 5.0 || inp.smoothed_grade < -1.5);
            com_assist_accel = if want_assist && speed_err > 0.8 {
                ((speed_err - 0.8) * 0.9).clamp(0.0, 1.5) * yaw_factor * lean_factor
            } else if !inp.speed_cap_ok && speed_err < -0.5 {
                (speed_err * 3.0).clamp(-6.0, 0.0)
            } else {
                0.0
            };
        }

        return SpeedControlDecision {
            desired_cap_mps: Some(desired_cap),
            desired_cruise: Some(desired_cruise),
            forward_speed_mps: None, // Never call SET_VEHICLE_FORWARD_SPEED in native_ai
            pedal_brake,
            pedal_gas: None,
            com_assist_accel,
            ai_slowing,
        };
    }

    if inp.native_ai_stopped {
        let pedal_brake = if !inp.in_air {
            if inp.actual_speed_mps > 0.15 {
                Some(0.85)
            } else if inp.smoothed_grade.abs() > 1.5 {
                Some(0.4)
            } else {
                None
            }
        } else {
            None
        };
        return SpeedControlDecision {
            desired_cap_mps: None,
            desired_cruise: None,
            forward_speed_mps: None,
            pedal_brake,
            pedal_gas: None,
            com_assist_accel: 0.0,
            ai_slowing: false,
        };
    }

    let applied_speed = if inp.autopilot && inp.auto_steer.abs() > 0.45 {
        let turn_cap = (11.0 - (inp.auto_steer.abs() - 0.45) * 9.0).max(5.5);
        inp.target_speed_mps.min(turn_cap)
    } else {
        inp.target_speed_mps
    };
    let forward_speed_mps = (!inp.in_air).then_some(applied_speed);
    let coast_margin = (COAST_MARGIN_FRAC * inp.target_speed_mps).max(COAST_MARGIN_MIN_MPS);
    let coast_ceil = inp.target_speed_mps + coast_margin;
    let zero_effort_braking =
        inp.power_w <= 1.0 && inp.cadence_rpm <= 1.0 && inp.actual_speed_mps > coast_ceil;
    let (pedal_brake, pedal_gas) = if inp.brake > 0.05 || zero_effort_braking {
        let brk = (!inp.in_air).then(|| {
            if inp.brake > 0.05 {
                inp.brake.clamp(0.15, 1.0)
            } else {
                ((inp.actual_speed_mps - coast_ceil) * 0.45).clamp(0.0, 0.90)
            }
        });
        (brk, None)
    } else if inp.cadence_rpm > 5.0 && applied_speed > 0.1 {
        (None, Some(0.4))
    } else if inp.cadence_rpm <= 5.0 && applied_speed > 0.1 {
        (None, Some(0.0))
    } else {
        (None, None)
    };

    SpeedControlDecision {
        desired_cap_mps: None,
        desired_cruise: None,
        forward_speed_mps,
        pedal_brake,
        pedal_gas,
        com_assist_accel: 0.0,
        ai_slowing: false,
    }
}

pub fn dist3(a: (f32, f32, f32), b: (f32, f32, f32)) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1).hypot(a.2 - b.2)
}

pub fn route_target_is_finite(rt: &RouteTarget) -> bool {
    rt.target_x.is_finite() && rt.target_y.is_finite() && rt.target_z.is_finite()
}

pub fn is_route_snap_fresh(
    prev_raw: (f32, f32, f32),
    prev_ts: Instant,
    raw: (f32, f32, f32),
    now: Instant,
) -> bool {
    dist3(raw, prev_raw) <= ROUTE_SNAP_MAX_DIST_M && now.duration_since(prev_ts) < ROUTE_SNAP_TTL
}

#[repr(C, align(16))]
struct AlignedVec3(Vector3);

#[repr(C, align(16))]
struct AlignedF32x4([f32; 4]);

/// Snap a world coordinate to the nearest vehicle road node (position + heading in radians).
pub fn snap_to_road(spot: Vector3) -> Option<(Vector3, f32)> {
    let mut node = AlignedVec3(Vector3::default());
    let mut heading = AlignedF32x4([0.0; 4]);
    let ok = PATHFIND::GET_CLOSEST_VEHICLE_NODE_WITH_HEADING(
        spot,
        (&mut node as *mut AlignedVec3) as u64,
        (&mut heading as *mut AlignedF32x4) as u64,
        1,
        3.0,
        false,
    );
    if ok {
        Some((node.0, heading.0[0]))
    } else {
        None
    }
}

fn snapped_route_target(rt: &RouteTarget) -> Vector3 {
    let raw = Vector3::new(rt.target_x, rt.target_y, rt.target_z);
    snap_to_road(raw).map_or(raw, |(node, _)| node)
}

pub fn fwd_from_heading(h: f32) -> (f32, f32) {
    (-h.sin(), h.cos())
}

fn rot2(v: (f32, f32), angle: f32) -> (f32, f32) {
    let (s, c) = angle.sin_cos();
    (v.0 * c - v.1 * s, v.0 * s + v.1 * c)
}

fn signed_angle(from: (f32, f32), to: (f32, f32)) -> f32 {
    (from.0 * to.1 - from.1 * to.0).atan2(from.0 * to.0 + from.1 * to.1)
}

pub fn wrap_angle_rad(delta: f32) -> f32 {
    delta.sin().atan2(delta.cos())
}

fn align_road_dir(rhdg: f32, fwd: (f32, f32)) -> (f32, f32) {
    let r = fwd_from_heading(rhdg);
    if r.0 * fwd.0 + r.1 * fwd.1 < 0.0 {
        (-r.0, -r.1)
    } else {
        r
    }
}

/// Compute road-node probe lookahead distance in meters, modestly shrinking into sharp bends.
pub fn compute_lookahead_m(speed_mps: f32, abs_steer: f32) -> f32 {
    let speed = if speed_mps.is_finite() {
        speed_mps.max(0.0)
    } else {
        0.0
    };
    let base = (speed * 2.0).clamp(LOOKAHEAD_STRAIGHT_MIN_M, LOOKAHEAD_MAX_M);
    let steer_mag = if abs_steer.is_finite() {
        abs_steer.abs().clamp(0.0, 1.0)
    } else {
        0.0
    };
    let curve = ((steer_mag - LOOKAHEAD_CURVATURE_DEADZONE)
        / (1.0 - LOOKAHEAD_CURVATURE_DEADZONE))
        .clamp(0.0, 1.0);
    let scale = 1.0 - LOOKAHEAD_CURVATURE_SHRINK * curve;
    (base * scale).clamp(LOOKAHEAD_MIN_M, LOOKAHEAD_MAX_M)
}

/// Advance road-follower steering with `dt`-normalized IIR blend and slew clamp (`60 Hz` parity).
pub fn step_auto_steer(current_steer: f32, desired_steer: f32, dt_s: f32) -> f32 {
    let dt = if dt_s.is_finite() {
        dt_s.clamp(STEER_DT_MIN_S, STEER_DT_MAX_S)
    } else {
        DT_REF_60HZ
    };
    let frames = dt / DT_REF_60HZ;
    let alpha = 1.0 - STEER_KEEP_60HZ.powf(frames);
    let max_delta = STEER_MAX_DELTA_60HZ * frames;
    let cur = if current_steer.is_finite() {
        current_steer.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let des = if desired_steer.is_finite() {
        desired_steer.clamp(-1.0, 1.0)
    } else {
        cur
    };
    let delta = ((des - cur) * alpha).clamp(-max_delta, max_delta);
    (cur + delta).clamp(-1.0, 1.0)
}

fn pick_autopilot_target(
    pos: Vector3,
    fwd: (f32, f32),
    speed_mps: f32,
    abs_steer: f32,
    waypoint: Option<(f32, f32)>,
    prev_dir: Option<(f32, f32)>,
) -> Option<AutoTarget> {
    let (px, py, pz) = (pos.x, pos.y, pos.z);
    let lookahead = compute_lookahead_m(speed_mps, abs_steer);
    let wp_dir = waypoint.and_then(|(wx, wy)| {
        let d = (wx - px).hypot(wy - py);
        if d > 18.0 {
            Some(((wx - px) / d, (wy - py) / d))
        } else {
            None
        }
    });

    let mut best: Option<(f32, AutoTarget)> = None;
    let eval_probes = |probes: &[(f32, f32, bool)], best: &mut Option<(f32, AutoTarget)>| {
        for &(ang, dist, is_straight) in probes {
            let dir = rot2(fwd, ang);
            let probe = Vector3::new(px + dir.0 * dist, py + dir.1 * dist, pz);
            if let Some((node, rhdg)) = snap_to_road(probe) {
                let (nx, ny, nz) = (node.x, node.y, node.z);
                let dx = nx - px;
                let dy = ny - py;
                let d = dx.hypot(dy);
                if !(4.5..=65.0).contains(&d) || (nz - pz).abs() > 8.0 {
                    continue;
                }
                let to_node = (dx / d, dy / d);
                let fwd_dot = to_node.0 * fwd.0 + to_node.1 * fwd.1;
                if fwd_dot < 0.15 {
                    continue;
                }
                let raw_road = fwd_from_heading(rhdg);
                let native_dot = raw_road.0 * fwd.0 + raw_road.1 * fwd.1;
                let lane_bonus = if native_dot > 0.30 { 0.25 } else { 0.0 };
                let cont_bonus =
                    prev_dir.map_or(0.0, |p| (to_node.0 * p.0 + to_node.1 * p.1).max(0.0) * 0.30);

                let (score, mode) = if let Some(wdir) = wp_dir {
                    let wp_dot = to_node.0 * wdir.0 + to_node.1 * wdir.1;
                    let straight_bonus = if is_straight { 0.15 } else { 0.0 };
                    (
                        wp_dot * 1.2 + fwd_dot * 0.45 + straight_bonus + lane_bonus + cont_bonus,
                        "wp_road",
                    )
                } else {
                    let straight_bonus = if is_straight { 0.22 } else { 0.0 };
                    (fwd_dot + straight_bonus + lane_bonus + cont_bonus, "road")
                };
                if best.as_ref().is_none_or(|(s, _)| score > *s) {
                    *best = Some((
                        score,
                        AutoTarget {
                            x: nx,
                            y: ny,
                            road_dir: Some(align_road_dir(rhdg, fwd)),
                            mode,
                        },
                    ));
                }
            }
        }
    };

    let stage1: [(f32, f32, bool); 5] = [
        (0.0, lookahead, true),
        (0.42, lookahead, false),
        (-0.42, lookahead, false),
        (0.84, lookahead * 0.9, false),
        (-0.84, lookahead * 0.9, false),
    ];
    eval_probes(&stage1, &mut best);

    let need_sharp =
        best.is_none() || wp_dir.is_some_and(|wdir| signed_angle(fwd, wdir).abs() > 0.85);
    if need_sharp {
        let stage2: [(f32, f32, bool); 2] = [
            (1.26, lookahead * 0.85, false),
            (-1.26, lookahead * 0.85, false),
        ];
        eval_probes(&stage2, &mut best);
    }

    if let Some((_, target)) = best {
        return Some(target);
    }

    // Off-road recovery fallback: steer toward closest loaded road node around the player.
    let left = rot2(fwd, 1.57);
    let right = rot2(fwd, -1.57);
    let recover_probes = [
        pos,
        Vector3::new(px + fwd.0 * 45.0, py + fwd.1 * 45.0, pz),
        Vector3::new(px + left.0 * 45.0, py + left.1 * 45.0, pz),
        Vector3::new(px + right.0 * 45.0, py + right.1 * 45.0, pz),
        Vector3::new(px + fwd.0 * 80.0, py + fwd.1 * 80.0, pz),
    ];
    let mut best_recover: Option<(f32, AutoTarget)> = None;
    for probe in recover_probes {
        if let Some((node, rhdg)) = snap_to_road(probe) {
            let (nx, ny, nz) = (node.x, node.y, node.z);
            let d = (nx - px).hypot(ny - py);
            if !(3.0..=95.0).contains(&d) || (nz - pz).abs() > 12.0 {
                continue;
            }
            if best_recover.as_ref().is_none_or(|(bd, _)| d < *bd) {
                best_recover = Some((
                    d,
                    AutoTarget {
                        x: nx,
                        y: ny,
                        road_dir: Some(align_road_dir(rhdg, fwd)),
                        mode: "recover",
                    },
                ));
            }
        }
    }
    if let Some((_, target)) = best_recover {
        return Some(target);
    }

    // Direct waypoint fallback when no road nodes are streamed nearby.
    if let (Some((wx, wy)), Some(_)) = (waypoint, wp_dir) {
        return Some(AutoTarget {
            x: wx,
            y: wy,
            road_dir: None,
            mode: "wp_direct",
        });
    }
    None
}

pub struct AutopilotFrame<'a> {
    pub now: Instant,
    pub me: Entity,
    pub veh: Entity,
    pub on_bike: bool,
    pub in_air: bool,
    pub in_water: bool,
    pub override_enabled: bool,
    pub autopilot: bool,
    pub cmd: Option<CommandPacket>,
    pub route: Option<&'a RouteTarget>,
    pub manual_wp_active: bool,
    pub actual_speed_mps: f32,
    pub smoothed_grade: f32,
    pub smoothed_yaw_rate: f32,
    pub raw_yaw_rate: f32,
    pub roll_deg: f32,
    pub smoothed_accel: f32,
}

pub struct AutopilotController {
    mode: DriveMode,
    cached_route_snap: Option<((f32, f32, f32), Instant, Vector3)>,
    applied_steer_bias: bool,
    last_auto_diag: Instant,
}

impl AutopilotController {
    pub fn new(now: Instant) -> Self {
        Self {
            mode: DriveMode::Idle,
            cached_route_snap: None,
            applied_steer_bias: false,
            last_auto_diag: now - Duration::from_secs(5),
        }
    }

    pub fn clear_route_snap(&mut self) {
        self.cached_route_snap = None;
    }

    #[cfg(test)]
    pub fn mode(&self) -> DriveMode {
        self.mode
    }

    #[cfg(test)]
    pub fn reset_state(&mut self) {
        self.mode = DriveMode::Idle;
        self.cached_route_snap = None;
        self.applied_steer_bias = false;
        set_global_speed_cap_veh(None);
    }

    /// Unified cached route target snap shared by both `native_ai` and `road_follower`.
    fn resolve_route_snap(&mut self, rt: &RouteTarget, now: Instant) -> Vector3 {
        let raw_pos = (rt.target_x, rt.target_y, rt.target_z);
        if let Some((prev, ts, node)) = self.cached_route_snap {
            if is_route_snap_fresh(prev, ts, raw_pos, now) {
                return node;
            }
        }
        let node = snapped_route_target(rt);
        self.cached_route_snap = Some((raw_pos, now, node));
        node
    }

    /// Clear any active AI drive task, handling speed cap, steering bias, and route snap cache.
    pub fn reset(&mut self, me: Entity, veh: Entity, on_bike: bool) {
        if let DriveMode::NativeAi(ai) = self.mode {
            if ai.active_drive != ActiveDriveTask::None {
                TASK::CLEAR_PED_TASKS(me, true, false);
                vicehook::log("GTBikeVI: autopilot [native_ai] -> cleared");
            }
            if let Some((capped_veh, _)) = ai.applied_speed_cap {
                unsafe { sys::vehicleHandlingReset(capped_veh) };
                set_global_speed_cap_veh(None);
            }
        }
        if self.applied_steer_bias {
            if on_bike {
                VEHICLE::SET_VEHICLE_STEER_BIAS(veh, 0.0);
            }
            self.applied_steer_bias = false;
        }
        self.mode = DriveMode::Idle;
        self.cached_route_snap = None;
    }

    fn clear_native_ai_if_active(&mut self, me: Entity) {
        if let DriveMode::NativeAi(ai) = self.mode {
            if ai.active_drive != ActiveDriveTask::None {
                TASK::CLEAR_PED_TASKS(me, true, false);
                vicehook::log("GTBikeVI: autopilot [native_ai] -> cleared");
            }
            if let Some((capped_veh, _)) = ai.applied_speed_cap {
                unsafe { sys::vehicleHandlingReset(capped_veh) };
                set_global_speed_cap_veh(None);
            }
        }
    }

    /// Execute one script-fiber frame of steering/speed/AI control.
    /// Returns `ai_slowing` for telemetry.
    pub fn tick(&mut self, frame: &AutopilotFrame<'_>) -> bool {
        let Some(cmd) = frame.cmd else {
            self.reset(frame.me, frame.veh, frame.on_bike);
            return false;
        };

        if !(frame.override_enabled && frame.on_bike && (cmd.flags & cmd_flags::ACTIVE) != 0) {
            self.reset(frame.me, frame.veh, frame.on_bike);
            return false;
        }

        let sterzo_active = (cmd.flags & cmd_flags::STERZO_OK) != 0
            && (cmd.flags & cmd_flags::NATIVE_STEER) != 0;
        let use_native_ai = (cmd.flags & cmd_flags::AUTO_NATIVE_AI) != 0;
        let has_active_drive_task = matches!(
            self.mode,
            DriveMode::NativeAi(ai) if ai.active_drive != ActiveDriveTask::None
        );
        let (target_kind, should_drive) = step_mode(&ModeInput {
            autopilot: frame.autopilot,
            use_native_ai,
            sterzo_active,
            target_speed_mps: cmd.target_speed_mps,
            steer_norm: cmd.steer_norm,
            actual_speed_mps: frame.actual_speed_mps,
            brake: cmd.brake,
            power_w: cmd.power_w,
            cadence_rpm: cmd.cadence_rpm,
            has_active_drive_task,
        });

        let mut steer_applied_this_frame = false;
        let mut native_ai_active = false;
        let mut native_ai_stopped = false;
        let mut auto_steer_for_speed = 0.0;
        let mut speed_cap_ok_for_speed = false;

        match target_kind {
            ModeKind::NativeAi => {
                let mut ai = match self.mode {
                    DriveMode::NativeAi(prev) => prev,
                    _ => NativeAiState::new(frame.now),
                };
                if should_drive {
                    native_ai_active = true;
                    ai.stopped = false;

                    let target_wp = if frame.manual_wp_active {
                        Some((MAP::_GET_WAYPOINT_COORDS(), "driveToWaypoint"))
                    } else if let Some(rt) = frame.route.filter(|r| route_target_is_finite(r)) {
                        Some((self.resolve_route_snap(rt, frame.now), "driveToRoute"))
                    } else {
                        None
                    };

                    if let Some((wp, label)) = target_wp {
                        let (wx, wy) = (wp.x, wp.y);
                        let need_issue = !matches!(
                            ai.active_drive,
                            ActiveDriveTask::Waypoint {
                                veh: v,
                                wp_x,
                                wp_y,
                            } if v == frame.veh && (wx - wp_x).hypot(wy - wp_y) < 5.0
                        );
                        if need_issue {
                            TASK::TASK_VEHICLE_DRIVE_TO_COORD(
                                frame.me,
                                frame.veh,
                                wp,
                                25.0,
                                0,
                                0,
                                DRIVE_STYLE_AUTOPILOT as i32,
                                10.0,
                                -1.0,
                            );
                            ai.active_drive = ActiveDriveTask::Waypoint {
                                veh: frame.veh,
                                wp_x: wx,
                                wp_y: wy,
                            };
                            ai.drive_task_issued_at = frame.now;
                            ai.applied_cruise_speed = None;
                            vicehook::log(&format!(
                                "GTBikeVI: autopilot [native_ai] -> {label} ({wx:.1}, {wy:.1}) (style=0x23c)"
                            ));
                        }
                    } else if ai.active_drive != (ActiveDriveTask::Wander { veh: frame.veh }) {
                        TASK::TASK_VEHICLE_DRIVE_WANDER(
                            frame.me,
                            frame.veh,
                            AI_CRUISE_MPS,
                            DRIVE_STYLE_AUTOPILOT,
                            false,
                        );
                        TASK::SET_DRIVE_TASK_CRUISE_SPEED(frame.me, AI_CRUISE_MPS);
                        ai.active_drive = ActiveDriveTask::Wander { veh: frame.veh };
                        ai.drive_task_issued_at = frame.now;
                        ai.applied_cruise_speed = None;
                        vicehook::log("GTBikeVI: autopilot [native_ai] -> wander (style=0x23c)");
                    }

                    // Layer 1: VH_HANDLING_SPEED_CAP (never SET_VEHICLE_FORWARD_SPEED in native_ai)
                    let desired_cap = cmd.target_speed_mps.max(0.25);
                    let need_cap_update = match ai.applied_speed_cap {
                        Some((v, prev)) => v != frame.veh || (prev - desired_cap).abs() >= 0.15,
                        None => true,
                    };
                    if need_cap_update {
                        if let Some((prev_veh, _)) = ai.applied_speed_cap {
                            if prev_veh != frame.veh {
                                unsafe { sys::vehicleHandlingReset(prev_veh) };
                            }
                        }
                        let ok = unsafe {
                            sys::vehicleHandlingSet(frame.veh, VH_HANDLING_SPEED_CAP, desired_cap)
                                != 0
                        };
                        if ai.applied_speed_cap.is_none_or(|(v, _)| v != frame.veh) {
                            vicehook::log(&format!(
                                "GTBikeVI: native_ai speed cap {desired_cap:.1} m/s -> ok={ok}"
                            ));
                        }
                        ai.speed_cap_ok = ok;
                        ai.applied_speed_cap = Some((frame.veh, desired_cap));
                        set_global_speed_cap_veh(Some(frame.veh));
                    }
                    speed_cap_ok_for_speed = ai.speed_cap_ok;
                } else {
                    native_ai_stopped = true;
                    ai.stopped = true;
                    ai.ai_slowing = false;
                    if ai.active_drive != ActiveDriveTask::None {
                        TASK::CLEAR_PED_TASKS(frame.me, true, false);
                        ai.active_drive = ActiveDriveTask::None;
                        ai.applied_cruise_speed = None;
                        vicehook::log("GTBikeVI: autopilot [native_ai] -> cleared");
                    }
                    if let Some((capped_veh, _)) = ai.applied_speed_cap.take() {
                        unsafe { sys::vehicleHandlingReset(capped_veh) };
                        ai.speed_cap_ok = false;
                        set_global_speed_cap_veh(None);
                    }
                }
                self.mode = DriveMode::NativeAi(ai);
            }
            ModeKind::RoadFollower => {
                self.clear_native_ai_if_active(frame.me);
                let mut rf = match self.mode {
                    DriveMode::RoadFollower(prev) => prev,
                    _ => RoadFollowerState::new(frame.now),
                };

                let pos = ENTITY::GET_ENTITY_COORDS(frame.veh, false);
                let (px, py) = (pos.x, pos.y);
                let hdg = ENTITY::GET_ENTITY_HEADING(frame.veh);
                let fwd = fwd_from_heading(hdg);

                if frame.now.duration_since(rf.last_auto_probe) >= Duration::from_millis(100) {
                    let wp = if frame.manual_wp_active {
                        let w = MAP::_GET_WAYPOINT_COORDS();
                        Some((w.x, w.y))
                    } else if let Some(rt) = frame.route.filter(|r| route_target_is_finite(r)) {
                        let tgt = self.resolve_route_snap(rt, frame.now);
                        Some((tgt.x, tgt.y))
                    } else {
                        None
                    };
                    let prev_dir = rf.auto_target.as_ref().and_then(|t| {
                        let dx = t.x - px;
                        let dy = t.y - py;
                        let d = dx.hypot(dy);
                        if d > 1.0 {
                            Some((dx / d, dy / d))
                        } else {
                            None
                        }
                    });
                    rf.auto_target = pick_autopilot_target(
                        pos,
                        fwd,
                        cmd.target_speed_mps.max(frame.actual_speed_mps),
                        rf.auto_steer.abs(),
                        wp,
                        prev_dir,
                    );
                    rf.last_auto_probe = frame.now;
                }

                let steer_denom = 0.72 + (cmd.target_speed_mps * 0.045).min(0.45);
                let (desired_steer, combined_err) = if let Some(ref tgt) = rf.auto_target {
                    let dx = tgt.x - px;
                    let dy = tgt.y - py;
                    let d = dx.hypot(dy);
                    if d > 0.5 {
                        let to_tgt = (dx / d, dy / d);
                        let alpha = signed_angle(fwd, to_tgt);
                        let err = if let Some(rdir) = tgt.road_dir {
                            if d < 22.0 {
                                0.75 * alpha + 0.25 * signed_angle(fwd, rdir)
                            } else {
                                alpha
                            }
                        } else {
                            alpha
                        };
                        ((err / steer_denom).clamp(-1.0, 1.0), err)
                    } else {
                        (0.0, 0.0)
                    }
                } else {
                    (0.0, 0.0)
                };

                let dt_steer = frame.now.duration_since(rf.last_steer_at).as_secs_f32();
                rf.last_steer_at = frame.now;
                rf.auto_steer = step_auto_steer(rf.auto_steer, desired_steer, dt_steer);
                VEHICLE::SET_VEHICLE_STEER_BIAS(frame.veh, rf.auto_steer);
                self.applied_steer_bias = true;
                steer_applied_this_frame = true;
                auto_steer_for_speed = rf.auto_steer;

                if frame.now.duration_since(self.last_auto_diag) >= Duration::from_secs(3) {
                    self.last_auto_diag = frame.now;
                    if let Some(ref tgt) = rf.auto_target {
                        vicehook::log(&format!(
                            "GTBikeVI: auto [{}] pos=({px:.1},{py:.1}) hdg={hdg:.2} tgt=({:.1},{:.1}) err={combined_err:+.2}rad steer={:+.2} spd={:.1}/{:.1}",
                            tgt.mode, tgt.x, tgt.y, rf.auto_steer, frame.actual_speed_mps, cmd.target_speed_mps
                        ));
                    } else {
                        vicehook::log(&format!(
                            "GTBikeVI: auto [none] pos=({px:.1},{py:.1}) hdg={hdg:.2} steer={:+.2} spd={:.1}/{:.1}",
                            rf.auto_steer, frame.actual_speed_mps, cmd.target_speed_mps
                        ));
                    }
                }
                self.mode = DriveMode::RoadFollower(rf);
            }
            ModeKind::ManualSteer => {
                self.clear_native_ai_if_active(frame.me);
                let bias = (-cmd.steer_norm).clamp(-1.0, 1.0);
                VEHICLE::SET_VEHICLE_STEER_BIAS(frame.veh, bias);
                self.applied_steer_bias = true;
                steer_applied_this_frame = true;
                auto_steer_for_speed = if frame.autopilot { bias } else { 0.0 };
                self.mode = DriveMode::ManualSteer;
            }
            ModeKind::Idle => {
                self.clear_native_ai_if_active(frame.me);
                self.mode = DriveMode::Idle;
            }
        }

        let decision = compute_speed_control(&SpeedControlInput {
            target_speed_mps: cmd.target_speed_mps,
            power_w: cmd.power_w,
            cadence_rpm: cmd.cadence_rpm,
            brake: cmd.brake,
            actual_speed_mps: frame.actual_speed_mps,
            smoothed_grade: frame.smoothed_grade,
            smoothed_yaw_rate: frame.smoothed_yaw_rate,
            raw_yaw_rate: frame.raw_yaw_rate,
            roll_deg: frame.roll_deg,
            smoothed_accel: frame.smoothed_accel,
            in_air: frame.in_air,
            in_water: frame.in_water,
            speed_cap_ok: speed_cap_ok_for_speed,
            autopilot: frame.autopilot,
            auto_steer: auto_steer_for_speed,
            native_ai_active,
            native_ai_stopped,
        });

        if let DriveMode::NativeAi(ref mut ai) = self.mode {
            if native_ai_active {
                if let Some((desired_cruise, cruise_eps)) = decision.desired_cruise {
                    if frame.now.duration_since(ai.drive_task_issued_at) >= Duration::from_millis(250)
                    {
                        let need_cruise = match ai.applied_cruise_speed {
                            Some((v, prev)) => {
                                v != frame.veh || (prev - desired_cruise).abs() >= cruise_eps
                            }
                            None => true,
                        };
                        if need_cruise {
                            TASK::SET_DRIVE_TASK_CRUISE_SPEED(frame.me, desired_cruise);
                            ai.applied_cruise_speed = Some((frame.veh, desired_cruise));
                        }
                    }
                }
                ai.ai_slowing = decision.ai_slowing;
                if decision.com_assist_accel != 0.0 {
                    let dir = if frame.actual_speed_mps > COM_ASSIST_VEL_ALIGN_MIN_MPS {
                        let vel = get_entity_speed_vector(frame.veh, false);
                        unit_vec3(vel).unwrap_or_else(|| ENTITY::GET_ENTITY_FORWARD_VECTOR(frame.veh))
                    } else {
                        ENTITY::GET_ENTITY_FORWARD_VECTOR(frame.veh)
                    };
                    let a = decision.com_assist_accel;
                    ENTITY::APPLY_FORCE_TO_ENTITY_CENTER_OF_MASS(
                        frame.veh,
                        1,
                        Vector3::new(dir.x * a, dir.y * a, dir.z * a),
                        false,
                        false,
                        true,
                        false,
                    );
                }
                if frame.now.duration_since(self.last_auto_diag) >= Duration::from_secs(3) {
                    self.last_auto_diag = frame.now;
                    let pos = ENTITY::GET_ENTITY_COORDS(frame.veh, false);
                    let (px, py) = (pos.x, pos.y);
                    let hdg = ENTITY::GET_ENTITY_HEADING(frame.veh);
                    let on_road = PATHFIND::IS_POINT_ON_ROAD(pos, frame.veh);
                    let cruise = ai.applied_cruise_speed.map_or(0.0, |(_, c)| c);
                    if let Some((rn, rhdg)) = snap_to_road(pos) {
                        let dist = (px - rn.x).hypot(py - rn.y);
                        vicehook::log(&format!(
                            "GTBikeVI: auto [native_ai] pos=({px:.1},{py:.1}) hdg={hdg:.2} spd={:.1}/{:.1} cruise={cruise:.1} cap_ok={} yaw={:+.2} raw_yaw={:+.2} roll={:+.1} dv={:+.2} assist={:+.2} slow={} on_road={on_road} road_dist={dist:.1}m rhdg={rhdg:.2}",
                            frame.actual_speed_mps,
                            cmd.target_speed_mps,
                            ai.speed_cap_ok,
                            frame.smoothed_yaw_rate,
                            frame.raw_yaw_rate,
                            frame.roll_deg,
                            frame.smoothed_accel,
                            decision.com_assist_accel,
                            decision.ai_slowing,
                        ));
                    } else {
                        vicehook::log(&format!(
                            "GTBikeVI: auto [native_ai] pos=({px:.1},{py:.1}) hdg={hdg:.2} spd={:.1}/{:.1} cruise={cruise:.1} cap_ok={} yaw={:+.2} raw_yaw={:+.2} roll={:+.1} dv={:+.2} assist={:+.2} slow={} on_road={on_road} road=none",
                            frame.actual_speed_mps,
                            cmd.target_speed_mps,
                            ai.speed_cap_ok,
                            frame.smoothed_yaw_rate,
                            frame.raw_yaw_rate,
                            frame.roll_deg,
                            frame.smoothed_accel,
                            decision.com_assist_accel,
                            decision.ai_slowing,
                        ));
                    }
                }
            }
        }

        if let Some(spd) = decision.forward_speed_mps {
            VEHICLE::SET_VEHICLE_FORWARD_SPEED(frame.veh, spd, false);
        }
        if let Some(brk) = decision.pedal_brake {
            unsafe { sys::vehiclePedal(frame.veh, VH_PEDAL_BRAKE, brk, 60) };
        } else if let Some(gas) = decision.pedal_gas {
            unsafe { sys::vehiclePedal(frame.veh, VH_PEDAL_GAS, gas, 60) };
        }

        if !steer_applied_this_frame && self.applied_steer_bias {
            VEHICLE::SET_VEHICLE_STEER_BIAS(frame.veh, 0.0);
            self.applied_steer_bias = false;
        }

        decision.ai_slowing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_mode_input() -> ModeInput {
        ModeInput {
            autopilot: false,
            use_native_ai: false,
            sterzo_active: false,
            target_speed_mps: 8.0,
            steer_norm: 0.0,
            actual_speed_mps: 8.0,
            brake: 0.0,
            power_w: 200.0,
            cadence_rpm: 85.0,
            has_active_drive_task: false,
        }
    }

    fn base_speed_input() -> SpeedControlInput {
        SpeedControlInput {
            target_speed_mps: 10.0,
            power_w: 220.0,
            cadence_rpm: 90.0,
            brake: 0.0,
            actual_speed_mps: 8.0,
            smoothed_grade: 0.0,
            smoothed_yaw_rate: 0.0,
            raw_yaw_rate: 0.0,
            roll_deg: 0.0,
            smoothed_accel: 0.0,
            in_air: false,
            in_water: false,
            speed_cap_ok: true,
            autopilot: true,
            auto_steer: 0.0,
            native_ai_active: true,
            native_ai_stopped: false,
        }
    }

    #[test]
    fn step_mode_transitions_and_sterzo_override() {
        // Default off -> Idle.
        assert_eq!(step_mode(&base_mode_input()), (ModeKind::Idle, false));

        // Manual Sterzo without autopilot -> ManualSteer.
        let mut inp = base_mode_input();
        inp.sterzo_active = true;
        assert_eq!(step_mode(&inp), (ModeKind::ManualSteer, false));

        // Autopilot road follower (no native AI).
        let mut inp = base_mode_input();
        inp.autopilot = true;
        assert_eq!(step_mode(&inp), (ModeKind::RoadFollower, false));

        // Sterzo override takes precedence over road follower when |steer_norm| > 0.08.
        inp.sterzo_active = true;
        inp.steer_norm = 0.08;
        assert_eq!(step_mode(&inp), (ModeKind::RoadFollower, false));
        inp.steer_norm = 0.09;
        assert_eq!(step_mode(&inp), (ModeKind::ManualSteer, false));

        // Native AI hysteresis: starts > 0.45 with effort/speed, stays active > 0.35.
        let mut ai = base_mode_input();
        ai.autopilot = true;
        ai.use_native_ai = true;
        assert_eq!(step_mode(&ai), (ModeKind::NativeAi, true));

        ai.target_speed_mps = 0.40;
        ai.power_w = 10.0;
        ai.has_active_drive_task = false;
        assert_eq!(step_mode(&ai), (ModeKind::NativeAi, false));
        ai.has_active_drive_task = true;
        assert_eq!(step_mode(&ai), (ModeKind::NativeAi, true));
        ai.target_speed_mps = 0.34;
        assert_eq!(step_mode(&ai), (ModeKind::NativeAi, false));

        // Brake hold stops native AI when near standstill.
        ai.target_speed_mps = 5.0;
        ai.actual_speed_mps = 1.4;
        ai.brake = 0.5;
        assert_eq!(step_mode(&ai), (ModeKind::NativeAi, false));
        ai.actual_speed_mps = 2.0;
        assert_eq!(step_mode(&ai), (ModeKind::NativeAi, true));
    }

    #[test]
    fn native_ai_never_sets_forward_speed_and_gates_assist() {
        let dec = compute_speed_control(&base_speed_input());
        assert!(dec.forward_speed_mps.is_none());
        assert_eq!(dec.desired_cap_mps, Some(10.0));
        assert!(dec.com_assist_accel > 0.0);
        assert!(dec.pedal_brake.is_none());

        // Turning suppresses CoM assist and flags ai_slowing.
        let mut turning = base_speed_input();
        turning.smoothed_yaw_rate = 0.30;
        let dec = compute_speed_control(&turning);
        assert!(dec.forward_speed_mps.is_none());
        assert_eq!(dec.com_assist_accel, 0.0);
        assert!(dec.ai_slowing);

        // AI braking suppresses CoM assist.
        let mut braking = base_speed_input();
        braking.smoothed_accel = -0.8;
        braking.actual_speed_mps = 9.0;
        let dec = compute_speed_control(&braking);
        assert!(dec.forward_speed_mps.is_none());
        assert_eq!(dec.com_assist_accel, 0.0);
        assert!(dec.ai_slowing);

        // Fallback deceleration when handling speed cap failed.
        let mut overspeed = base_speed_input();
        overspeed.speed_cap_ok = false;
        overspeed.actual_speed_mps = 12.0;
        let dec = compute_speed_control(&overspeed);
        assert!(dec.forward_speed_mps.is_none());
        assert!(dec.com_assist_accel < 0.0);

        // Stopped native AI holds brake while moving or on steep grade.
        let mut stopped = base_speed_input();
        stopped.native_ai_active = false;
        stopped.native_ai_stopped = true;
        stopped.actual_speed_mps = 0.5;
        assert_eq!(compute_speed_control(&stopped).pedal_brake, Some(0.85));
        stopped.actual_speed_mps = 0.05;
        stopped.smoothed_grade = 3.0;
        assert_eq!(compute_speed_control(&stopped).pedal_brake, Some(0.4));
        stopped.smoothed_grade = 0.5;
        assert_eq!(compute_speed_control(&stopped).pedal_brake, None);
    }

    #[test]
    fn road_follower_turn_cap_braking_and_controller_reset() {
        let mut inp = base_speed_input();
        inp.native_ai_active = false;
        inp.target_speed_mps = 14.0;
        inp.auto_steer = 0.85; // 11.0 - (0.85 - 0.45)*9.0 = 7.4
        let dec = compute_speed_control(&inp);
        assert!((dec.forward_speed_mps.unwrap() - 7.4).abs() < 1e-4);
        assert_eq!(dec.pedal_gas, Some(0.4));
        assert!(dec.pedal_brake.is_none());

        // Zero-effort overspeed triggers proportional brake above the 20% / 0.5 m/s coast margin.
        inp.auto_steer = 0.0;
        inp.power_w = 0.0;
        inp.cadence_rpm = 0.0;
        inp.target_speed_mps = 6.0; // coast_ceil = 7.2
        inp.actual_speed_mps = 8.0; // excess = 0.8 -> 0.8 * 0.45 = 0.36
        let dec = compute_speed_control(&inp);
        assert!((dec.pedal_brake.unwrap() - 0.36).abs() < 1e-4);
        assert!(dec.pedal_gas.is_none());

        // Flywheel spindown (power > 5 W but cadence <= 5 RPM) explicitly releases ACT_GAS to 0.0.
        inp.power_w = 25.0;
        inp.cadence_rpm = 0.0;
        inp.target_speed_mps = 6.0;
        inp.actual_speed_mps = 6.0;
        let dec = compute_speed_control(&inp);
        assert!(dec.pedal_brake.is_none());
        assert_eq!(dec.pedal_gas, Some(0.0));

        // Deadzone edge: 5.0 RPM releases gas, 5.1 RPM applies 0.4, stopped bike sends None.
        inp.power_w = 0.0;
        inp.cadence_rpm = 5.0;
        assert_eq!(compute_speed_control(&inp).pedal_gas, Some(0.0));
        inp.cadence_rpm = 5.1;
        assert_eq!(compute_speed_control(&inp).pedal_gas, Some(0.4));
        inp.cadence_rpm = 0.0;
        inp.target_speed_mps = 0.05;
        assert_eq!(compute_speed_control(&inp).pedal_gas, None);

        // Route snap cache freshness guard.
        let t0 = Instant::now();
        assert!(is_route_snap_fresh((1.0, 2.0, 3.0), t0, (1.5, 2.5, 3.0), t0 + Duration::from_millis(100)));
        assert!(!is_route_snap_fresh((1.0, 2.0, 3.0), t0, (4.0, 2.0, 3.0), t0 + Duration::from_millis(100)));
        assert!(!is_route_snap_fresh((1.0, 2.0, 3.0), t0, (1.0, 2.0, 3.0), t0 + ROUTE_SNAP_TTL));

        // Reset clears mode, cached snap, and steer bias state.
        let mut ctrl = AutopilotController::new(t0);
        ctrl.mode = DriveMode::RoadFollower(RoadFollowerState::new(t0));
        assert_eq!(ctrl.mode().kind(), ModeKind::RoadFollower);
        ctrl.cached_route_snap = Some(((1.0, 2.0, 3.0), t0, Vector3::new(1.0, 2.0, 3.0)));
        ctrl.applied_steer_bias = true;
        ctrl.reset_state();
        assert_eq!(ctrl.mode(), DriveMode::Idle);
        assert_eq!(ctrl.mode().kind(), ModeKind::Idle);
        assert!(ctrl.cached_route_snap.is_none());
        assert!(!ctrl.applied_steer_bias);
    }

    #[test]
    fn native_ai_com_assist_yaw_lean_taper_and_slowing_gate() {
        // Straight & upright with speed_err = 2.0 -> ((2.0 - 0.8) * 0.9) = 1.08 m/s^2.
        let base = compute_speed_control(&base_speed_input());
        assert!((base.com_assist_accel - 1.08).abs() < 1e-4);
        assert!(!base.ai_slowing);

        // Threshold deadband (speed_err <= 0.8) and gentle peak clamp (1.5).
        let mut small_err = base_speed_input();
        small_err.actual_speed_mps = 9.25;
        assert_eq!(compute_speed_control(&small_err).com_assist_accel, 0.0);

        let mut large_err = base_speed_input();
        large_err.actual_speed_mps = 4.0;
        assert!((compute_speed_control(&large_err).com_assist_accel - 1.5).abs() < 1e-4);

        // Small yaw (<= 0.05 rad/s) and small roll (<= 4.0 deg) keep full assist.
        let mut slight = base_speed_input();
        slight.smoothed_yaw_rate = 0.05;
        slight.roll_deg = -4.0;
        assert!((compute_speed_control(&slight).com_assist_accel - base.com_assist_accel).abs() < 1e-4);

        // Sweeping curve (0.14 rad/s, below old 0.22 cutoff) suppresses assist via either yaw signal.
        let mut sweep_smooth = base_speed_input();
        sweep_smooth.smoothed_yaw_rate = 0.14;
        let dec = compute_speed_control(&sweep_smooth);
        assert_eq!(dec.com_assist_accel, 0.0);
        assert!(!dec.ai_slowing);

        let mut sweep_raw = base_speed_input();
        sweep_raw.raw_yaw_rate = -0.14;
        assert_eq!(compute_speed_control(&sweep_raw).com_assist_accel, 0.0);

        // Leaned bike (10 deg, even with yaw=0) suppresses assist completely.
        let mut leaned = base_speed_input();
        leaned.roll_deg = 10.0;
        assert_eq!(compute_speed_control(&leaned).com_assist_accel, 0.0);
        leaned.roll_deg = -10.0;
        assert_eq!(compute_speed_control(&leaned).com_assist_accel, 0.0);

        // Mid-taper smoothly attenuates assist to ~50%.
        let mut mid_yaw = base_speed_input();
        mid_yaw.smoothed_yaw_rate = 0.085;
        assert!((compute_speed_control(&mid_yaw).com_assist_accel - base.com_assist_accel * 0.5).abs() < 1e-4);

        let mut mid_lean = base_speed_input();
        mid_lean.roll_deg = 6.5;
        assert!((compute_speed_control(&mid_lean).com_assist_accel - base.com_assist_accel * 0.5).abs() < 1e-4);

        // Combined taper multiplies both factors (0.5 * 0.5 = 0.25).
        let mut mid_both = base_speed_input();
        mid_both.raw_yaw_rate = 0.085;
        mid_both.roll_deg = -6.5;
        assert!((compute_speed_control(&mid_both).com_assist_accel - base.com_assist_accel * 0.25).abs() < 1e-4);

        // ai_slowing (smoothed_accel = -0.35, below old -0.65 braking cutoff) suppresses assist.
        let mut slowing = base_speed_input();
        slowing.smoothed_accel = -0.35;
        let dec = compute_speed_control(&slowing);
        assert!(dec.ai_slowing);
        assert_eq!(dec.com_assist_accel, 0.0);

        // Non-finite yaw/roll inputs safely disable positive assist.
        let mut nan_yaw = base_speed_input();
        nan_yaw.raw_yaw_rate = f32::NAN;
        assert_eq!(compute_speed_control(&nan_yaw).com_assist_accel, 0.0);

        let mut nan_roll = base_speed_input();
        nan_roll.roll_deg = f32::NAN;
        assert_eq!(compute_speed_control(&nan_roll).com_assist_accel, 0.0);
    }

    #[test]
    fn unit_vec3_normalizes_and_rejects_degenerate() {
        let u = unit_vec3(Vector3::new(3.0, 4.0, 0.0)).unwrap();
        assert!((u.x - 0.6).abs() < 1e-5);
        assert!((u.y - 0.8).abs() < 1e-5);
        assert!(u.z.abs() < 1e-5);
        assert!(unit_vec3(Vector3::new(0.0, 0.0, 0.0)).is_none());
        assert!(unit_vec3(Vector3::new(f32::NAN, 1.0, 0.0)).is_none());
    }

    #[test]
    fn road_follower_lookahead_scales_with_curvature_and_holds_floor() {
        // Straight / small corrections preserve exact (speed * 2.0).clamp(14.0, 30.0) behavior.
        assert!((compute_lookahead_m(5.0, 0.0) - 14.0).abs() < 1e-5);
        assert!((compute_lookahead_m(10.0, 0.15) - 20.0).abs() < 1e-5);
        assert!((compute_lookahead_m(18.0, 0.0) - 30.0).abs() < 1e-5);

        // High curvature shrinks smoothly toward 10.0-13.5 m without dropping below 10.0 m.
        let mid = compute_lookahead_m(15.0, 0.575);
        assert!((mid - 21.75).abs() < 1e-4);
        assert!((compute_lookahead_m(15.0, 1.0) - 13.5).abs() < 1e-4);
        assert!((compute_lookahead_m(10.0, 1.0) - 10.0).abs() < 1e-4);
        assert!((compute_lookahead_m(5.0, 1.0) - 10.0).abs() < 1e-4);
        assert!(compute_lookahead_m(5.0, -1.0) >= 10.0);

        // Non-finite inputs fall back safely.
        assert!((compute_lookahead_m(f32::NAN, f32::NAN) - 14.0).abs() < 1e-5);
    }

    #[test]
    fn road_follower_steer_dt_parity_and_frame_rate_invariance() {
        // Exact 60 Hz parity with legacy 0.78/0.22 blend and +-0.055 slew clamp.
        let s1 = step_auto_steer(0.0, 0.2, DT_REF_60HZ);
        assert!((s1 - 0.044).abs() < 1e-6);
        let s_clamped = step_auto_steer(0.0, 1.0, DT_REF_60HZ);
        assert!((s_clamped - 0.055).abs() < 1e-6);
        let s_neg_clamped = step_auto_steer(0.0, -1.0, DT_REF_60HZ);
        assert!((s_neg_clamped + 0.055).abs() < 1e-6);

        // Unsaturated IIR convergence matches across 30/60/120/240 Hz over 0.5 s.
        let simulate = |hz: usize, desired: f32, seconds: f32| {
            let dt = 1.0 / hz as f32;
            let steps = (seconds * hz as f32).round() as usize;
            let mut steer = 0.0_f32;
            for _ in 0..steps {
                steer = step_auto_steer(steer, desired, dt);
            }
            steer
        };
        let iir_30 = simulate(30, 0.2, 0.5);
        let iir_60 = simulate(60, 0.2, 0.5);
        let iir_120 = simulate(120, 0.2, 0.5);
        let iir_240 = simulate(240, 0.2, 0.5);
        assert!((iir_30 - iir_60).abs() < 1e-5);
        assert!((iir_120 - iir_60).abs() < 1e-5);
        assert!((iir_240 - iir_60).abs() < 1e-5);

        // Slew-limited ramp matches across 30/60/120/240 Hz over 0.1 s (3.30 / s -> 0.33).
        let slew_30 = simulate(30, 1.0, 0.1);
        let slew_60 = simulate(60, 1.0, 0.1);
        let slew_120 = simulate(120, 1.0, 0.1);
        let slew_240 = simulate(240, 1.0, 0.1);
        assert!((slew_30 - 0.33).abs() < 1e-4);
        assert!((slew_60 - 0.33).abs() < 1e-4);
        assert!((slew_120 - 0.33).abs() < 1e-4);
        assert!((slew_240 - 0.33).abs() < 1e-4);

        // dt clamp prevents unbounded jump after a stall frame.
        let stalled = step_auto_steer(0.0, 1.0, 5.0);
        let clamped_max = step_auto_steer(0.0, 1.0, STEER_DT_MAX_S);
        assert!((stalled - clamped_max).abs() < 1e-6);
        assert!((stalled - 0.33).abs() < 1e-5);
    }

    #[test]
    fn road_follower_coast_before_brake_margin_and_smooth_ramp() {
        let mut inp = base_speed_input();
        inp.native_ai_active = false;
        inp.auto_steer = 0.0;
        inp.power_w = 0.0;
        inp.cadence_rpm = 0.0;

        // 15 m/s target -> +20% margin = +3.0 m/s -> coast_ceil = 18.0 m/s.
        inp.target_speed_mps = 15.0;
        inp.actual_speed_mps = 17.5; // +16.7% coasts
        assert!(compute_speed_control(&inp).pedal_brake.is_none());
        inp.actual_speed_mps = 18.0; // exact threshold still coasts
        assert!(compute_speed_control(&inp).pedal_brake.is_none());
        inp.actual_speed_mps = 18.02; // just past threshold: smooth ramp from 0.0 (no jump)
        assert!((compute_speed_control(&inp).pedal_brake.unwrap() - 0.009).abs() < 1e-4);
        inp.actual_speed_mps = 18.5; // +23.3%: excess = 0.5 -> 0.225
        assert!((compute_speed_control(&inp).pedal_brake.unwrap() - 0.225).abs() < 1e-4);

        // Low-speed 2.5 m/s still holds the 0.5 m/s floor (coast_ceil = 3.0 m/s).
        inp.target_speed_mps = 2.5;
        inp.actual_speed_mps = 2.95;
        assert!(compute_speed_control(&inp).pedal_brake.is_none());
        inp.actual_speed_mps = 3.0;
        assert!(compute_speed_control(&inp).pedal_brake.is_none());
        inp.actual_speed_mps = 3.2; // excess = 0.2 -> 0.09
        assert!((compute_speed_control(&inp).pedal_brake.unwrap() - 0.09).abs() < 1e-4);

        // Explicit brake remains immediate even inside the coast margin.
        inp.target_speed_mps = 15.0;
        inp.actual_speed_mps = 15.0;
        inp.brake = 0.4;
        assert!((compute_speed_control(&inp).pedal_brake.unwrap() - 0.4).abs() < 1e-4);
    }

    #[test]
    fn drive_style_preserves_0x023c() {
        assert_eq!(DRIVE_STYLE_AUTOPILOT, 0x023C);
    }
}
