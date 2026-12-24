//! GTBikeVI ViceHook plugin (`GTBikeVI.asi`).
//!
//! Thin in-game adapter that communicates with `gtbikevi-bridge` over localhost UDP (Protocol v6):
//! - Receives `BridgeToPlugin::{Command, Route, SpawnAt}` on `127.0.0.1:47610`
//! - Sends `PluginToBridge::Telemetry` to `127.0.0.1:47611` at ~20 Hz
//! - Spawns GTA VI bicycles (`tribike`, `scorcher`, `erode`, `cruiser`, `bmx`)
//! - Drives forward speed, pedaling gas input, no-knockoff, invincibility, autopilot, and 2D HUD.

mod charts;
mod hud;
mod probes;
mod road_dump;
mod world_env;

use std::net::UdpSocket;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtbikevi_protocol::{
    cmd_flags, hud_mode, plugin_action, tel_flags, BridgeToPlugin, CommandPacket, PluginToBridge,
    RouteTarget, SpawnAtTarget, TelemetryPacket, BIKE_MODELS, BRIDGE_UDP_ADDR, PLUGIN_UDP_ADDR,
};
use vicehook::natives::{CAM, ENTITY, HUD, MAP, PATHFIND, PED, PLAYER, TASK, VEHICLE};
use vicehook::{sys, Entity, Vector3};

const VK_F11: u32 = 0x7A;
const VK_F12: u32 = 0x7B;
const VK_OEM_4: u32 = 0xDB; // '[' — cycle bicycle model
const VK_OEM_5: u32 = 0xDC; // '\' — cycle HUD mode
const VK_OEM_6: u32 = 0xDD; // ']' — toggle autopilot

const VH_PEDAL_GAS: i32 = 0;
const VH_PEDAL_BRAKE: i32 = 1;
const VH_HANDLING_SPEED_CAP: u32 = 0x03F0_E258;
const DRIVE_STYLE_AUTOPILOT: u32 = 0x023C; // GTBikeV-style weave/avoid (0x4|0x8|0x10|0x20|0x200), no dead-stops
const AI_CRUISE_MPS: f32 = 20.0;

#[derive(Clone, Copy, PartialEq)]
enum ActiveDriveTask {
    None,
    Wander { veh: Entity },
    Waypoint {
        veh: Entity,
        wp_x: f32,
        wp_y: f32,
    },
}

static PLUGIN_SOCKET: Mutex<Option<UdpSocket>> = Mutex::new(None);
static ROUTE_MARKER_ID: AtomicI32 = AtomicI32::new(0);

fn drop_plugin_socket() {
    if let Ok(mut guard) = PLUGIN_SOCKET.lock() {
        *guard = None;
    }
}

fn remove_route_marker() {
    let id = ROUTE_MARKER_ID.swap(0, Ordering::SeqCst);
    if id > 0 {
        unsafe { sys::mapMarkerRemove(id) };
    }
}

unsafe extern "C" fn __gtbikevi_script() {
    vicehook::run_script(main);
}

unsafe extern "C" fn __gtbikevi_unload() {
    remove_route_marker();
    hud::release_registered_resources();
    drop_plugin_socket();
}

#[no_mangle]
pub unsafe extern "system" fn DllMain(
    module: vicehook::HMODULE,
    reason: u32,
    _: *mut core::ffi::c_void,
) -> i32 {
    match reason {
        1 => {
            sys::scriptRegister(module, Some(__gtbikevi_script));
            sys::keyboardHandlerRegister(Some(vicehook::on_key));
            sys::unloadHandlerRegister(module, Some(__gtbikevi_unload));
        }
        0 => {
            drop_plugin_socket();
            sys::keyboardHandlerUnregister(Some(vicehook::on_key));
            sys::scriptUnregister(module);
        }
        _ => {}
    }
    1
}

#[repr(C, align(16))]
struct AlignedVec3(Vector3);

#[repr(C, align(16))]
struct AlignedF32x4([f32; 4]);

/// Snap a world coordinate to the nearest vehicle road node (position + heading in radians).
fn snap_to_road(spot: Vector3) -> Option<(Vector3, f32)> {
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

fn dist3(a: (f32, f32, f32), b: (f32, f32, f32)) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1).hypot(a.2 - b.2)
}

fn route_target_is_finite(rt: &RouteTarget) -> bool {
    rt.target_x.is_finite() && rt.target_y.is_finite() && rt.target_z.is_finite()
}

fn snapped_route_target(rt: &RouteTarget) -> Vector3 {
    let raw = Vector3::new(rt.target_x, rt.target_y, rt.target_z);
    snap_to_road(raw).map_or(raw, |(node, _)| node)
}

fn fwd_from_heading(h: f32) -> (f32, f32) {
    (-h.sin(), h.cos())
}

fn rot2(v: (f32, f32), angle: f32) -> (f32, f32) {
    let (s, c) = angle.sin_cos();
    (v.0 * c - v.1 * s, v.0 * s + v.1 * c)
}

fn signed_angle(from: (f32, f32), to: (f32, f32)) -> f32 {
    (from.0 * to.1 - from.1 * to.0).atan2(from.0 * to.0 + from.1 * to.1)
}

fn wrap_angle_rad(delta: f32) -> f32 {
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

struct AutoTarget {
    x: f32,
    y: f32,
    road_dir: Option<(f32, f32)>,
    mode: &'static str,
}

fn pick_autopilot_target(
    pos: Vector3,
    fwd: (f32, f32),
    speed_mps: f32,
    waypoint: Option<(f32, f32)>,
    prev_dir: Option<(f32, f32)>,
) -> Option<AutoTarget> {
    let (px, py, pz) = (pos.x, pos.y, pos.z);
    let lookahead = (speed_mps * 2.0).clamp(14.0, 30.0);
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

fn resolve_spawn_z(target_z: f32, ground_z: Option<f32>) -> f32 {
    match ground_z {
        Some(gz) if gz.is_finite() => gz + 0.35,
        _ => target_z + 0.5,
    }
}

fn spawn_bike_at_pos(bike_idx: usize, pos: Vector3, notify_msg: &str) -> Option<Entity> {
    let me = PLAYER::PLAYER_PED_ID();
    let hdg = ENTITY::GET_ENTITY_HEADING(me);
    let name = BIKE_MODELS[bike_idx];
    match vicehook::spawn_vehicle(name, pos, hdg) {
        Some(veh) => {
            PED::SET_PED_INTO_VEHICLE(me, veh, -1);
            PED::SET_PED_CAN_BE_KNOCKED_OFF_VEHICLE(me, 1);
            ENTITY::SET_ENTITY_INVINCIBLE(me, true);
            PLAYER::SET_MAX_WANTED_LEVEL(0);
            PLAYER::CLEAR_PLAYER_WANTED_LEVEL(me);
            let (px, py, pz) = (pos.x, pos.y, pos.z);
            vicehook::notify(notify_msg);
            vicehook::log(&format!(
                "GTBikeVI: spawned {name} at ({px:.1}, {py:.1}, {pz:.1})"
            ));
            Some(veh)
        }
        None => {
            vicehook::notify(&format!("Failed to spawn {name} (see ViceHook.log)"));
            None
        }
    }
}

fn spawn_bike(bike_idx: usize) -> Option<Entity> {
    let me = PLAYER::PLAYER_PED_ID();
    let pos = ENTITY::GET_ENTITY_COORDS(me, false);
    let name = BIKE_MODELS[bike_idx];
    spawn_bike_at_pos(bike_idx, pos, &format!("Spawned {name}"))
}

fn spawn_bike_at(
    bike_idx: usize,
    target_pos: [f32; 3],
    world_env: &mut world_env::WorldEnv,
) -> Option<Entity> {
    let [tx, ty, tz] = target_pos;
    if !tx.is_finite() || !ty.is_finite() || !tz.is_finite() {
        vicehook::log("GTBikeVI: ignored SpawnAt with non-finite coordinates");
        return None;
    }
    let ground_z = if world_env.ground_native_ok() {
        let (ok, gz, _, _) = world_env::query_ground_z_and_material(Vector3::new(tx, ty, tz));
        ok.then_some(gz)
    } else {
        None
    };
    let spawn_z = resolve_spawn_z(tz, ground_z);
    let pos = Vector3::new(tx, ty, spawn_z);
    spawn_bike_at_pos(bike_idx, pos, "Respawned at last ride position")
}

fn toggle_override_state(override_enabled: &mut bool) {
    *override_enabled = !*override_enabled;
    vicehook::notify(if *override_enabled {
        "GTBikeVI override: ON"
    } else {
        "GTBikeVI override: OFF"
    });
}

fn toggle_autopilot_state(autopilot: &mut bool, latest_flags: Option<u16>) {
    *autopilot = !*autopilot;
    if *autopilot {
        let mode_label = match latest_flags {
            Some(flags) if (flags & cmd_flags::AUTO_NATIVE_AI) != 0 => "native AI",
            Some(_) => "road follower",
            None => "waiting for bridge",
        };
        let msg = format!("GTBikeVI: Autosteer ON ({mode_label})");
        vicehook::log(&msg);
        vicehook::notify(&msg);
    } else {
        vicehook::log("GTBikeVI: Autosteer OFF");
        vicehook::notify("GTBikeVI: Autosteer OFF");
    }
}

fn main() {
    vicehook::log(
        "GTBikeVI: plugin started (F11 bike, F12 on/off, [ model, ] auto, \\ HUD; probes: ; surf/wind, ' kit, , cadence, . roads)",
    );

    let bound = match UdpSocket::bind(PLUGIN_UDP_ADDR) {
        Ok(s) => Some(s),
        Err(err) => {
            vicehook::log(&format!(
                "GTBikeVI: UDP bind {PLUGIN_UDP_ADDR} failed ({err}); falling back to ephemeral port"
            ));
            match UdpSocket::bind("127.0.0.1:0") {
                Ok(s) => Some(s),
                Err(fallback_err) => {
                    vicehook::log(&format!(
                        "GTBikeVI: UDP ephemeral bind failed: {fallback_err}"
                    ));
                    None
                }
            }
        }
    };
    if let Some(s) = bound {
        let _ = s.set_nonblocking(true);
        let addr_str = s
            .local_addr()
            .map(|a| a.to_string())
            .unwrap_or_else(|_| "unknown".to_string());
        vicehook::log(&format!("GTBikeVI: UDP bound on {addr_str}"));
        if let Ok(mut guard) = PLUGIN_SOCKET.lock() {
            *guard = Some(s);
        }
    }

    let mut bike_idx: usize = 0;
    let mut last_spawned_bike: Option<Entity> = None;
    let mut override_enabled = true;
    let mut autopilot = false;
    let mut hud_mode = hud_mode::FULL;
    let mut hud_renderer = hud::HudRenderer::new();
    let mut world_env = world_env::WorldEnv::new();
    let mut probes = probes::Probes::new();
    let mut last_elev_m: f32 = 0.0;
    let mut applied_steer_bias = false;
    let mut last_action_seq: Option<u32> = None;

    let mut latest_cmd: Option<(CommandPacket, Instant)> = None;
    let mut latest_route: Option<(RouteTarget, Instant)> = None;
    let mut route_marker_id: i32 = 0;
    let mut route_marker_pos: Option<(f32, f32, f32)> = None;
    let mut cached_route_snap: Option<((f32, f32, f32), Instant, Vector3)> = None;
    let mut tel_seq: u32 = 0;
    let mut smoothed_grade: f32 = 0.0;
    let mut last_tel_send = Instant::now() - Duration::from_millis(100);
    let mut auto_target: Option<AutoTarget> = None;
    let mut auto_steer: f32 = 0.0;
    let mut active_drive = ActiveDriveTask::None;
    let mut applied_speed_cap: Option<(Entity, f32)> = None;
    let mut applied_cruise_speed: Option<(Entity, f32)> = None;
    let mut drive_task_issued_at = Instant::now() - Duration::from_secs(5);
    let mut prev_kinematics: Option<(Entity, Instant, f32, f32)> = None;
    let mut smoothed_yaw_rate: f32 = 0.0;
    let mut smoothed_accel: f32 = 0.0;
    let mut ai_slowing_for_tel = false;
    let mut speed_cap_ok = false;
    let mut last_auto_probe = Instant::now() - Duration::from_secs(1);
    let mut last_auto_diag = Instant::now() - Duration::from_secs(5);
    let mut recv_buf = [0u8; 512];

    loop {
        // 1. Hotkeys (non-numpad friendly)
        if vicehook::key_pressed(VK_OEM_4) {
            bike_idx = (bike_idx + 1) % BIKE_MODELS.len();
            vicehook::notify(&format!("GTBikeVI bike: {}", BIKE_MODELS[bike_idx]));
        }
        if vicehook::key_pressed(VK_OEM_5) {
            hud_mode = hud_mode::next(hud_mode);
            vicehook::notify(&format!(
                "GTBikeVI: HUD {}",
                hud_mode::as_str(hud_mode).to_uppercase()
            ));
        }
        if vicehook::key_pressed(VK_F12) {
            toggle_override_state(&mut override_enabled);
        }
        if vicehook::key_pressed(VK_OEM_6) {
            toggle_autopilot_state(
                &mut autopilot,
                latest_cmd.as_ref().map(|(c, _)| c.flags),
            );
        }
        if vicehook::key_pressed(VK_F11) {
            if let Some(veh) = spawn_bike(bike_idx) {
                last_spawned_bike = Some(veh);
            }
        }

        // 2. Drain UDP envelopes from bridge (keep newest) and dispatch Web UI actions
        let mut pending_spawn_at: Option<SpawnAtTarget> = None;
        if let Ok(guard) = PLUGIN_SOCKET.lock() {
            if let Some(sock) = guard.as_ref() {
                while let Ok((n, _)) = sock.recv_from(&mut recv_buf) {
                    match BridgeToPlugin::from_bytes(&recv_buf[..n]) {
                        Some(BridgeToPlugin::Command(pkt)) => {
                            match last_action_seq {
                                None => {
                                    last_action_seq = Some(pkt.action_seq);
                                }
                                Some(prev) if pkt.action_seq != prev => {
                                    last_action_seq = Some(pkt.action_seq);
                                    match pkt.action_code {
                                        plugin_action::SPAWN_BIKE => {
                                            if (pkt.action_arg as usize) < BIKE_MODELS.len() {
                                                bike_idx = pkt.action_arg as usize;
                                            }
                                            if let Some(veh) = spawn_bike(bike_idx) {
                                                last_spawned_bike = Some(veh);
                                            }
                                        }
                                        plugin_action::CYCLE_BIKE => {
                                            bike_idx = (bike_idx + 1) % BIKE_MODELS.len();
                                            vicehook::notify(&format!(
                                                "GTBikeVI bike: {}",
                                                BIKE_MODELS[bike_idx]
                                            ));
                                        }
                                        plugin_action::SELECT_BIKE => {
                                            if (pkt.action_arg as usize) < BIKE_MODELS.len() {
                                                bike_idx = pkt.action_arg as usize;
                                                vicehook::notify(&format!(
                                                    "GTBikeVI bike: {}",
                                                    BIKE_MODELS[bike_idx]
                                                ));
                                            }
                                        }
                                        plugin_action::TOGGLE_OVERRIDE => {
                                            toggle_override_state(&mut override_enabled);
                                        }
                                        plugin_action::TOGGLE_AUTOPILOT => {
                                            toggle_autopilot_state(&mut autopilot, Some(pkt.flags));
                                        }
                                        plugin_action::TOGGLE_HUD => {
                                            hud_mode = hud_mode::next(hud_mode);
                                            vicehook::notify(&format!(
                                                "GTBikeVI: HUD {}",
                                                hud_mode::as_str(hud_mode).to_uppercase()
                                            ));
                                        }
                                        plugin_action::SET_HUD_MODE => {
                                            let target = pkt.action_arg.min(hud_mode::OFF);
                                            if hud_mode != target {
                                                hud_mode = target;
                                                vicehook::notify(&format!(
                                                    "GTBikeVI: HUD {}",
                                                    hud_mode::as_str(hud_mode).to_uppercase()
                                                ));
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                                Some(_) => {}
                            }
                            latest_cmd = Some((pkt, Instant::now()));
                        }
                        Some(BridgeToPlugin::Route(rt)) => {
                            latest_route = if rt.active {
                                Some((rt, Instant::now()))
                            } else {
                                None
                            };
                        }
                        Some(BridgeToPlugin::SpawnAt(target)) => {
                            pending_spawn_at = Some(target);
                        }
                        None => {}
                    }
                }
            }
        }
        if let Some(target) = pending_spawn_at {
            bike_idx = (target.bike_idx as usize).min(BIKE_MODELS.len().saturating_sub(1));
            if let Some(veh) = spawn_bike_at(bike_idx, target.pos, &mut world_env) {
                last_spawned_bike = Some(veh);
            }
        }

        let now = Instant::now();
        let cmd_fresh = latest_cmd
            .as_ref()
            .filter(|(_, ts)| now.duration_since(*ts) <= Duration::from_millis(1000))
            .map(|(pkt, _)| *pkt);
        let route_fresh = latest_route
            .as_ref()
            .filter(|(_, t)| now.duration_since(*t) < Duration::from_secs(3))
            .map(|(r, _)| r);
        let manual_wp_active = HUD::IS_WAYPOINT_ACTIVE();

        // Keep minimap route target pin in sync (manual in-game waypoint takes precedence).
        if let Some(rt) = route_fresh.filter(|r| !manual_wp_active && route_target_is_finite(r)) {
            let raw_pos = (rt.target_x, rt.target_y, rt.target_z);
            let marker_vec = Vector3::new(raw_pos.0, raw_pos.1, raw_pos.2);
            if route_marker_id == 0 {
                let id = unsafe { sys::mapMarkerAdd(marker_vec, 0) };
                if id > 0 {
                    route_marker_id = id;
                    ROUTE_MARKER_ID.store(id, Ordering::SeqCst);
                    route_marker_pos = Some(raw_pos);
                }
            } else if route_marker_pos.is_none_or(|prev| dist3(raw_pos, prev) > 1.5) {
                unsafe { sys::mapMarkerMove(route_marker_id, marker_vec) };
                route_marker_pos = Some(raw_pos);
            }
        } else if route_marker_id > 0 {
            remove_route_marker();
            route_marker_id = 0;
            route_marker_pos = None;
            cached_route_snap = None;
        } else {
            cached_route_snap = None;
        }

        // 3. Read player & bike state
        let me = PLAYER::PLAYER_PED_ID();
        let veh = PED::GET_VEHICLE_PED_IS_USING(me, false);
        let in_veh = veh.valid();
        let on_bike = in_veh
            && (PED::IS_PED_ON_ANY_BIKE(me)
                || last_spawned_bike.is_some_and(|b| b == veh));
        let in_air = on_bike && ENTITY::IS_ENTITY_IN_AIR(veh);
        let in_water = on_bike && ENTITY::IS_ENTITY_IN_WATER(veh);
        let actual_speed = if on_bike {
            ENTITY::GET_ENTITY_SPEED(veh)
        } else {
            0.0
        };
        probes.tick(now, me, veh, on_bike, &mut world_env);
        world_env.tick_surface(now, veh, on_bike);

        if on_bike {
            let veh_hdg = ENTITY::GET_ENTITY_HEADING(veh);
            match prev_kinematics {
                Some((v, prev_ts, prev_spd, prev_hdg)) if v == veh => {
                    let dt = now.duration_since(prev_ts).as_secs_f32();
                    if (0.005..=0.25).contains(&dt) {
                        let inst_yaw = wrap_angle_rad(veh_hdg - prev_hdg) / dt;
                        let inst_acc = (actual_speed - prev_spd) / dt;
                        smoothed_yaw_rate = smoothed_yaw_rate * 0.75 + inst_yaw * 0.25;
                        smoothed_accel = smoothed_accel * 0.75 + inst_acc * 0.25;
                    }
                }
                _ => {
                    smoothed_yaw_rate = 0.0;
                    smoothed_accel = 0.0;
                }
            }
            prev_kinematics = Some((veh, now, actual_speed, veh_hdg));
        } else {
            prev_kinematics = None;
            smoothed_yaw_rate = 0.0;
            smoothed_accel = 0.0;
        }

        if on_bike && !in_air && !in_water {
            let fwd = ENTITY::GET_ENTITY_FORWARD_VECTOR(veh);
            let horiz = (fwd.x * fwd.x + fwd.y * fwd.y).sqrt().max(0.01);
            let raw_grade = (fwd.z / horiz) * 100.0;
            if raw_grade.is_finite() && raw_grade.abs() <= 40.0 {
                smoothed_grade = smoothed_grade * 0.96 + raw_grade * 0.04;
            }
        }

        // 4. Send telemetry at ~20 Hz
        if now.duration_since(last_tel_send) >= Duration::from_millis(50) {
            if let Ok(guard) = PLUGIN_SOCKET.lock() {
                if let Some(sock) = guard.as_ref() {
                    last_tel_send = now;
                    let pos = ENTITY::GET_ENTITY_COORDS(me, false);
                    last_elev_m = pos.z;
                    let hdg = ENTITY::GET_ENTITY_HEADING(me);
                    let fwd = ENTITY::GET_ENTITY_FORWARD_VECTOR(if on_bike { veh } else { me });
                    let wind = world_env.sample_headwind_mps((fwd.x, fwd.y));
                    let mut flags = tel_flags::encode_bike_idx(bike_idx)
                        | tel_flags::encode_surface_tier(world_env.active_tier());
                    if on_bike {
                        flags |= tel_flags::ON_BIKE;
                    }
                    if in_air {
                        flags |= tel_flags::IN_AIR;
                    }
                    if in_water {
                        flags |= tel_flags::IN_WATER;
                    }
                    if override_enabled {
                        flags |= tel_flags::OVERRIDE_ON;
                    }
                    if autopilot {
                        flags |= tel_flags::AUTOPILOT_ON;
                    }
                    if hud_mode != hud_mode::OFF {
                        flags |= tel_flags::HUD_ON;
                    }
                    flags |= tel_flags::encode_hud_mode(hud_mode);
                    if ai_slowing_for_tel {
                        flags |= tel_flags::AI_SLOWING;
                    }
                    tel_seq = tel_seq.wrapping_add(1);
                    let tel = TelemetryPacket {
                        seq: tel_seq,
                        flags,
                        grade_pct: smoothed_grade,
                        actual_speed_mps: actual_speed,
                        wind_speed_mps: wind,
                        pos_x: pos.x,
                        pos_y: pos.y,
                        pos_z: pos.z,
                        heading_rad: hdg,
                    };
                    let _ = sock.send_to(&PluginToBridge::Telemetry(tel).to_bytes(), BRIDGE_UDP_ADDR);
                }
            }
        }

        // 5. Apply physics target speed, native steering bias / autopilot (road follower or native AI), & cycling protections
        let mut steer_applied_this_frame = false;
        let mut native_ai_active = false;
        let mut native_ai_stopped = false;
        ai_slowing_for_tel = false;
        let mut last_assist_accel: f32 = 0.0;
        if let Some(cmd) = cmd_fresh {
            if override_enabled && on_bike && (cmd.flags & cmd_flags::ACTIVE) != 0 {
                ENTITY::SET_ENTITY_INVINCIBLE(me, true);
                PED::SET_PED_CAN_BE_KNOCKED_OFF_VEHICLE(me, 1);
                PLAYER::CLEAR_PLAYER_WANTED_LEVEL(me);

                let sterzo_active = (cmd.flags & cmd_flags::STERZO_OK) != 0
                    && (cmd.flags & cmd_flags::NATIVE_STEER) != 0;
                let use_native_ai = (cmd.flags & cmd_flags::AUTO_NATIVE_AI) != 0;

                if autopilot && use_native_ai {
                    auto_steer = 0.0;
                    auto_target = None;
                    let brake_to_stop = cmd.brake >= 0.5 && actual_speed < 1.5;
                    let should_drive = if brake_to_stop {
                        false
                    } else if active_drive != ActiveDriveTask::None {
                        cmd.target_speed_mps > 0.35
                    } else {
                        cmd.target_speed_mps > 0.45
                            && (cmd.power_w > 5.0
                                || cmd.cadence_rpm > 5.0
                                || cmd.target_speed_mps > 1.2)
                    };
                    if should_drive {
                        native_ai_active = true;
                        let target_wp = if manual_wp_active {
                            Some((MAP::_GET_WAYPOINT_COORDS(), "driveToWaypoint"))
                        } else if let Some(rt) = route_fresh.filter(|r| route_target_is_finite(r)) {
                            let raw_pos = (rt.target_x, rt.target_y, rt.target_z);
                            let snapped = match cached_route_snap {
                                Some((prev, ts, node))
                                    if dist3(raw_pos, prev) <= 1.5
                                        && now.duration_since(ts) < Duration::from_millis(500) =>
                                {
                                    node
                                }
                                _ => {
                                    let node = snapped_route_target(rt);
                                    cached_route_snap = Some((raw_pos, now, node));
                                    node
                                }
                            };
                            Some((snapped, "driveToRoute"))
                        } else {
                            None
                        };
                        if let Some((wp, label)) = target_wp {
                            let (wx, wy) = (wp.x, wp.y);
                            let need_issue = !matches!(
                                active_drive,
                                ActiveDriveTask::Waypoint {
                                    veh: v,
                                    wp_x,
                                    wp_y,
                                } if v == veh && (wx - wp_x).hypot(wy - wp_y) < 5.0
                            );
                            if need_issue {
                                TASK::TASK_VEHICLE_DRIVE_TO_COORD(
                                    me,
                                    veh,
                                    wp,
                                    25.0,
                                    0,
                                    0,
                                    DRIVE_STYLE_AUTOPILOT as i32,
                                    10.0,
                                    -1.0,
                                );
                                active_drive = ActiveDriveTask::Waypoint {
                                    veh,
                                    wp_x: wx,
                                    wp_y: wy,
                                };
                                drive_task_issued_at = now;
                                applied_cruise_speed = None;
                                vicehook::log(&format!(
                                    "GTBikeVI: autopilot [native_ai] -> {label} ({wx:.1}, {wy:.1}) (style=0x23c)"
                                ));
                            }
                        } else if active_drive != (ActiveDriveTask::Wander { veh }) {
                            TASK::TASK_VEHICLE_DRIVE_WANDER(
                                me,
                                veh,
                                AI_CRUISE_MPS,
                                DRIVE_STYLE_AUTOPILOT,
                                false,
                            );
                            TASK::SET_DRIVE_TASK_CRUISE_SPEED(me, AI_CRUISE_MPS);
                            active_drive = ActiveDriveTask::Wander { veh };
                            drive_task_issued_at = now;
                            applied_cruise_speed = None;
                            vicehook::log(
                                "GTBikeVI: autopilot [native_ai] -> wander (style=0x23c)",
                            );
                        }

                        // Layer 1: VH_HANDLING_SPEED_CAP + synced drive task cruise speed
                        // Never call SET_VEHICLE_FORWARD_SPEED in native_ai mode — it overrides
                        // bicycle steering physics and disables GTA VI's AI driver.
                        let desired_cap = cmd.target_speed_mps.max(0.25);
                        let need_cap_update = match applied_speed_cap {
                            Some((v, prev)) => v != veh || (prev - desired_cap).abs() >= 0.15,
                            None => true,
                        };
                        if need_cap_update {
                            if let Some((prev_veh, _)) = applied_speed_cap {
                                if prev_veh != veh {
                                    unsafe { sys::vehicleHandlingReset(prev_veh) };
                                }
                            }
                            let ok = unsafe {
                                sys::vehicleHandlingSet(veh, VH_HANDLING_SPEED_CAP, desired_cap)
                                    != 0
                            };
                            if applied_speed_cap.is_none_or(|(v, _)| v != veh) {
                                vicehook::log(&format!(
                                    "GTBikeVI: native_ai speed cap {desired_cap:.1} m/s -> ok={ok}"
                                ));
                            }
                            speed_cap_ok = ok;
                            applied_speed_cap = Some((veh, desired_cap));
                        }
                        let decelerating = cmd.power_w <= 5.0
                            || cmd.brake > 0.05
                            || actual_speed > cmd.target_speed_mps + 0.4;
                        if now.duration_since(drive_task_issued_at) >= Duration::from_millis(250) {
                            let desired_cruise = if decelerating {
                                cmd.target_speed_mps.clamp(0.5, 25.0)
                            } else {
                                (cmd.target_speed_mps + 1.5).clamp(4.0, 25.0)
                            };
                            let cruise_eps = if decelerating { 0.4 } else { 1.0 };
                            let need_cruise = match applied_cruise_speed {
                                Some((v, prev)) => {
                                    v != veh || (prev - desired_cruise).abs() >= cruise_eps
                                }
                                None => true,
                            };
                            if need_cruise {
                                TASK::SET_DRIVE_TASK_CRUISE_SPEED(me, desired_cruise);
                                applied_cruise_speed = Some((veh, desired_cruise));
                            }
                        }

                        // Layer 2: yaw/brake-gated gentle CoM assist + proportional braking
                        let ai_turning = smoothed_yaw_rate.abs() > 0.22;
                        let ai_braking = smoothed_accel < -0.65
                            && cmd.target_speed_mps >= actual_speed - 0.2;
                        ai_slowing_for_tel = ai_turning
                            || ai_braking
                            || (actual_speed + 0.8 < cmd.target_speed_mps
                                && smoothed_accel < -0.25);

                        if !in_air && !in_water {
                            if cmd.brake > 0.05 {
                                unsafe {
                                    sys::vehiclePedal(
                                        veh,
                                        VH_PEDAL_BRAKE,
                                        cmd.brake.clamp(0.15, 1.0),
                                        60,
                                    );
                                }
                            } else if cmd.power_w <= 1.0
                                && cmd.cadence_rpm <= 1.0
                                && actual_speed > cmd.target_speed_mps + 0.45
                            {
                                let brk = ((actual_speed - cmd.target_speed_mps - 0.35) * 0.45)
                                    .clamp(0.15, 0.90);
                                unsafe {
                                    sys::vehiclePedal(veh, VH_PEDAL_BRAKE, brk, 60);
                                }
                            }

                            let speed_err = cmd.target_speed_mps - actual_speed;
                            let want_assist = !ai_turning
                                && !ai_braking
                                && cmd.brake <= 0.05
                                && (cmd.power_w > 5.0 || smoothed_grade < -1.5);
                            let accel = if want_assist && speed_err > 0.6 {
                                ((speed_err - 0.6) * 1.2).clamp(0.0, 2.2)
                            } else if !speed_cap_ok && speed_err < -0.5 {
                                (speed_err * 3.0).clamp(-6.0, 0.0)
                            } else {
                                0.0
                            };
                            last_assist_accel = accel;
                            if accel != 0.0 {
                                let fwd = ENTITY::GET_ENTITY_FORWARD_VECTOR(veh);
                                let (fx, fy, fz) = (fwd.x, fwd.y, fwd.z);
                                ENTITY::APPLY_FORCE_TO_ENTITY_CENTER_OF_MASS(
                                    veh,
                                    1,
                                    Vector3::new(fx * accel, fy * accel, fz * accel),
                                    false,
                                    false,
                                    true,
                                    false,
                                );
                            }
                        }

                        if now.duration_since(last_auto_diag) >= Duration::from_secs(3) {
                            last_auto_diag = now;
                            let pos = ENTITY::GET_ENTITY_COORDS(veh, false);
                            let (px, py) = (pos.x, pos.y);
                            let hdg = ENTITY::GET_ENTITY_HEADING(veh);
                            let on_road = PATHFIND::IS_POINT_ON_ROAD(pos, veh);
                            let cruise = applied_cruise_speed.map_or(0.0, |(_, c)| c);
                            if let Some((rn, rhdg)) = snap_to_road(pos) {
                                let (rx, ry) = (rn.x, rn.y);
                                let dist = (px - rx).hypot(py - ry);
                                vicehook::log(&format!(
                                    "GTBikeVI: auto [native_ai] pos=({px:.1},{py:.1}) hdg={hdg:.2} spd={actual_speed:.1}/{:.1} cruise={cruise:.1} cap_ok={speed_cap_ok} yaw={smoothed_yaw_rate:+.2} dv={smoothed_accel:+.2} assist={last_assist_accel:+.2} slow={ai_slowing_for_tel} on_road={on_road} road_dist={dist:.1}m rhdg={rhdg:.2}",
                                    cmd.target_speed_mps
                                ));
                            } else {
                                vicehook::log(&format!(
                                    "GTBikeVI: auto [native_ai] pos=({px:.1},{py:.1}) hdg={hdg:.2} spd={actual_speed:.1}/{:.1} cruise={cruise:.1} cap_ok={speed_cap_ok} yaw={smoothed_yaw_rate:+.2} dv={smoothed_accel:+.2} assist={last_assist_accel:+.2} slow={ai_slowing_for_tel} on_road={on_road} road=none",
                                    cmd.target_speed_mps
                                ));
                            }
                        }
                    } else {
                        // Layer 3: clean coast-to-stop & standstill
                        native_ai_stopped = true;
                        if !in_air {
                            let hold_brake = if actual_speed > 0.15 {
                                Some(0.85)
                            } else if smoothed_grade.abs() > 1.5 {
                                Some(0.4)
                            } else {
                                None
                            };
                            if let Some(brk) = hold_brake {
                                unsafe {
                                    sys::vehiclePedal(veh, VH_PEDAL_BRAKE, brk, 60);
                                }
                            }
                        }
                    }
                } else if autopilot && cmd.target_speed_mps > 0.15 {
                    if sterzo_active && cmd.steer_norm.abs() > 0.08 {
                        let bias = (-cmd.steer_norm).clamp(-1.0, 1.0);
                        auto_steer = bias;
                        VEHICLE::SET_VEHICLE_STEER_BIAS(veh, bias);
                        applied_steer_bias = true;
                        steer_applied_this_frame = true;
                    } else {
                        let pos = ENTITY::GET_ENTITY_COORDS(veh, false);
                        let (px, py) = (pos.x, pos.y);
                        let hdg = ENTITY::GET_ENTITY_HEADING(veh);
                        let fwd = fwd_from_heading(hdg);

                        if now.duration_since(last_auto_probe) >= Duration::from_millis(100) {
                            let wp = if manual_wp_active {
                                let w = MAP::_GET_WAYPOINT_COORDS();
                                Some((w.x, w.y))
                            } else if let Some(rt) =
                                route_fresh.filter(|r| route_target_is_finite(r))
                            {
                                let tgt = snapped_route_target(rt);
                                Some((tgt.x, tgt.y))
                            } else {
                                None
                            };
                            let prev_dir = auto_target.as_ref().and_then(|t| {
                                let dx = t.x - px;
                                let dy = t.y - py;
                                let d = dx.hypot(dy);
                                if d > 1.0 {
                                    Some((dx / d, dy / d))
                                } else {
                                    None
                                }
                            });
                            auto_target = pick_autopilot_target(
                                pos,
                                fwd,
                                cmd.target_speed_mps.max(actual_speed),
                                wp,
                                prev_dir,
                            );
                            last_auto_probe = now;
                        }

                        let steer_denom = 0.72 + (cmd.target_speed_mps * 0.045).min(0.45);
                        let (desired_steer, combined_err) = if let Some(ref tgt) = auto_target {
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

                        let blended = auto_steer * 0.78 + desired_steer * 0.22;
                        let delta = (blended - auto_steer).clamp(-0.055, 0.055);
                        auto_steer = (auto_steer + delta).clamp(-1.0, 1.0);
                        VEHICLE::SET_VEHICLE_STEER_BIAS(veh, auto_steer);
                        applied_steer_bias = true;
                        steer_applied_this_frame = true;

                        if now.duration_since(last_auto_diag) >= Duration::from_secs(3) {
                            last_auto_diag = now;
                            if let Some(ref tgt) = auto_target {
                                vicehook::log(&format!(
                                    "GTBikeVI: auto [{}] pos=({px:.1},{py:.1}) hdg={hdg:.2} tgt=({:.1},{:.1}) err={combined_err:+.2}rad steer={auto_steer:+.2} spd={actual_speed:.1}/{:.1}",
                                    tgt.mode, tgt.x, tgt.y, cmd.target_speed_mps
                                ));
                            } else {
                                vicehook::log(&format!(
                                    "GTBikeVI: auto [none] pos=({px:.1},{py:.1}) hdg={hdg:.2} steer={auto_steer:+.2} spd={actual_speed:.1}/{:.1}",
                                    cmd.target_speed_mps
                                ));
                            }
                        }
                    }
                } else {
                    auto_steer = 0.0;
                    auto_target = None;
                    if sterzo_active {
                        VEHICLE::SET_VEHICLE_STEER_BIAS(veh, (-cmd.steer_norm).clamp(-1.0, 1.0));
                        applied_steer_bias = true;
                        steer_applied_this_frame = true;
                    }
                }

                if !native_ai_active && !native_ai_stopped {
                    let applied_speed = if autopilot && auto_steer.abs() > 0.45 {
                        let turn_cap = (11.0 - (auto_steer.abs() - 0.45) * 9.0).max(5.5);
                        cmd.target_speed_mps.min(turn_cap)
                    } else {
                        cmd.target_speed_mps
                    };
                    if !in_air {
                        VEHICLE::SET_VEHICLE_FORWARD_SPEED(veh, applied_speed, false);
                    }
                    let zero_effort_braking = cmd.power_w <= 1.0
                        && cmd.cadence_rpm <= 1.0
                        && actual_speed > cmd.target_speed_mps + 0.5;
                    if cmd.brake > 0.05 || zero_effort_braking {
                        if !in_air {
                            let brk = if cmd.brake > 0.05 {
                                cmd.brake.clamp(0.15, 1.0)
                            } else {
                                ((actual_speed - cmd.target_speed_mps - 0.35) * 0.45)
                                    .clamp(0.15, 0.90)
                            };
                            unsafe {
                                sys::vehiclePedal(veh, VH_PEDAL_BRAKE, brk, 60);
                            }
                        }
                    } else if (cmd.cadence_rpm > 0.0 || cmd.power_w > 5.0) && applied_speed > 0.1 {
                        unsafe {
                            sys::vehiclePedal(veh, VH_PEDAL_GAS, 0.4, 60);
                        }
                    }
                }
            }
        }
        if !native_ai_active && active_drive != ActiveDriveTask::None {
            TASK::CLEAR_PED_TASKS(me, true, false);
            active_drive = ActiveDriveTask::None;
            applied_cruise_speed = None;
            vicehook::log("GTBikeVI: autopilot [native_ai] -> cleared");
        }
        if !native_ai_active {
            applied_cruise_speed = None;
            if let Some((capped_veh, _)) = applied_speed_cap.take() {
                unsafe { sys::vehicleHandlingReset(capped_veh) };
                speed_cap_ok = false;
            }
        }
        if !autopilot || !on_bike {
            auto_steer = 0.0;
            auto_target = None;
        }
        if !steer_applied_this_frame && applied_steer_bias {
            if on_bike {
                VEHICLE::SET_VEHICLE_STEER_BIAS(veh, 0.0);
            }
            applied_steer_bias = false;
        }

        // 6. Concept B — WAHUU physical bike computer 2D HUD (records 1 Hz history even when hidden)
        let hud_visible_context = on_bike
            && CAM::IS_GAMEPLAY_CAM_RENDERING()
            && CAM::IS_SCREEN_FADED_IN()
            && !CAM::IS_CINEMATIC_CAM_RENDERING();
        hud_renderer.update_and_draw(&hud::HudFrame {
            now,
            mode: hud_mode,
            cmd: cmd_fresh,
            route: route_fresh,
            smoothed_grade,
            actual_speed_mps: actual_speed,
            elev_m: last_elev_m,
            on_bike,
            visible: hud_visible_context,
            override_enabled,
            autopilot,
            bike_idx,
        });

        vicehook::wait(0);
    }
}
