//! GTBikeVI ViceHook plugin (`GTBikeVI.asi`).
//!
//! Thin in-game adapter that communicates with `gtbikevi-bridge` over localhost UDP:
//! - Receives `CommandPacket` on `127.0.0.1:47610`
//! - Sends `TelemetryPacket` to `127.0.0.1:47611` at ~20 Hz
//! - Spawns GTA VI bicycles (`tribike`, `scorcher`, `erode`, `cruiser`, `bmx`)
//! - Drives forward speed, pedaling gas input, no-knockoff, invincibility, autopilot, and 2D HUD.

use std::ffi::CString;
use std::net::UdpSocket;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtbikevi_protocol::{
    cmd_flags, plugin_action, tel_flags, CommandPacket, TelemetryPacket, BIKE_MODELS,
    BRIDGE_UDP_ADDR, PLUGIN_UDP_ADDR,
};
use vicehook::natives::{ENTITY, HUD, MAP, MISC, PATHFIND, PED, PLAYER, TASK, VEHICLE};
use vicehook::{sys, Entity, Vector3};

const VK_F11: u32 = 0x7A;
const VK_F12: u32 = 0x7B;
const VK_OEM_4: u32 = 0xDB; // '[' — cycle bicycle model
const VK_OEM_5: u32 = 0xDC; // '\' — toggle HUD overlay
const VK_OEM_6: u32 = 0xDD; // ']' — toggle autopilot

const VH_PEDAL_GAS: i32 = 0;
const DRIVE_STYLE_AUTOPILOT: u32 = 0x0010_4087; // GTA VI 1.0.2.1 verified everyday driving style (ViceHook docs/DRIVING.md)

#[derive(Clone, Copy, PartialEq)]
enum ActiveDriveTask {
    None,
    Wander { veh: Entity },
    Waypoint { veh: Entity, x: f32, y: f32 },
}

static PLUGIN_SOCKET: Mutex<Option<UdpSocket>> = Mutex::new(None);

fn drop_plugin_socket() {
    if let Ok(mut guard) = PLUGIN_SOCKET.lock() {
        *guard = None;
    }
}

unsafe extern "C" fn __gtbikevi_script() {
    vicehook::run_script(main);
}

unsafe extern "C" fn __gtbikevi_unload() {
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

fn draw_text_font(text: &str, x: f32, y: f32, size: f32, rgba: u32, align: i32, font: i32) {
    let c = CString::new(text.replace('\0', " ")).unwrap_or_default();
    unsafe { sys::drawTextFont(c.as_ptr(), x, y, size, rgba, align, font) };
}

fn draw_rect(x: f32, y: f32, w: f32, h: f32, rgba: u32) {
    unsafe { sys::drawRect(x, y, w, h, rgba) };
}

fn grade_color(grade_pct: f32) -> u32 {
    if grade_pct >= 8.0 {
        0xEF4444FF // red
    } else if grade_pct >= 3.0 {
        0xF59E0BFF // amber
    } else if grade_pct <= -1.0 {
        0x22C55EFF // green
    } else {
        0xE2E8F0FF // slate white
    }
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

fn spawn_bike(bike_idx: usize) -> Option<Entity> {
    let me = PLAYER::PLAYER_PED_ID();
    let pos = ENTITY::GET_ENTITY_COORDS(me, false);
    let hdg = ENTITY::GET_ENTITY_HEADING(me);
    let name = BIKE_MODELS[bike_idx];
    match vicehook::spawn_vehicle(name, pos, hdg) {
        Some(veh) => {
            PED::SET_PED_INTO_VEHICLE(me, veh, -1);
            PED::SET_PED_CAN_BE_KNOCKED_OFF_VEHICLE(me, 1);
            ENTITY::SET_ENTITY_INVINCIBLE(me, true);
            PLAYER::SET_MAX_WANTED_LEVEL(0);
            PLAYER::CLEAR_PLAYER_WANTED_LEVEL(me);
            vicehook::notify(&format!("Spawned {name}"));
            vicehook::log(&format!("GTBikeVI: spawned {name}"));
            Some(veh)
        }
        None => {
            vicehook::notify(&format!("Failed to spawn {name} (see ViceHook.log)"));
            None
        }
    }
}

fn toggle_override_state(override_enabled: &mut bool) {
    *override_enabled = !*override_enabled;
    vicehook::notify(if *override_enabled {
        "GTBikeVI override: ON"
    } else {
        "GTBikeVI override: OFF"
    });
}

fn toggle_autopilot_state(autopilot: &mut bool, active_drive: &mut ActiveDriveTask) {
    *autopilot = !*autopilot;
    if !*autopilot {
        let me = PLAYER::PLAYER_PED_ID();
        TASK::CLEAR_PED_TASKS(me, true, false);
        *active_drive = ActiveDriveTask::None;
    }
    vicehook::log(if *autopilot {
        "GTBikeVI: autopilot toggled ON"
    } else {
        "GTBikeVI: autopilot toggled OFF"
    });
    vicehook::notify(if *autopilot {
        "GTBikeVI autopilot: ON"
    } else {
        "GTBikeVI autopilot: OFF"
    });
}

fn main() {
    vicehook::log("GTBikeVI: plugin started (F11 bike, F12 on/off, [ model, ] auto, \\ HUD)");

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
    let mut show_hud = true;
    let mut applied_steer_bias = false;
    let mut last_action_seq: Option<u32> = None;

    let mut latest_cmd: Option<(CommandPacket, Instant)> = None;
    let mut tel_seq: u32 = 0;
    let mut smoothed_grade: f32 = 0.0;
    let mut last_tel_send = Instant::now() - Duration::from_millis(100);
    let mut active_drive = ActiveDriveTask::None;
    let mut last_cruise_update = Instant::now() - Duration::from_secs(1);
    let mut last_auto_diag = Instant::now() - Duration::from_secs(5);
    let mut recv_buf = [0u8; 128];

    loop {
        // 1. Hotkeys (non-numpad friendly)
        if vicehook::key_pressed(VK_OEM_4) {
            bike_idx = (bike_idx + 1) % BIKE_MODELS.len();
            vicehook::notify(&format!("GTBikeVI bike: {}", BIKE_MODELS[bike_idx]));
        }
        if vicehook::key_pressed(VK_OEM_5) {
            show_hud = !show_hud;
        }
        if vicehook::key_pressed(VK_F12) {
            toggle_override_state(&mut override_enabled);
        }
        if vicehook::key_pressed(VK_OEM_6) {
            toggle_autopilot_state(&mut autopilot, &mut active_drive);
        }
        if vicehook::key_pressed(VK_F11) {
            if let Some(veh) = spawn_bike(bike_idx) {
                last_spawned_bike = Some(veh);
            }
        }

        // 2. Drain UDP commands from bridge (keep newest) and dispatch Web UI actions
        if let Ok(guard) = PLUGIN_SOCKET.lock() {
            if let Some(sock) = guard.as_ref() {
                while let Ok((n, _)) = sock.recv_from(&mut recv_buf) {
                    if let Some(pkt) = CommandPacket::from_bytes(&recv_buf[..n]) {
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
                                        toggle_autopilot_state(&mut autopilot, &mut active_drive);
                                    }
                                    plugin_action::TOGGLE_HUD => {
                                        show_hud = !show_hud;
                                    }
                                    _ => {}
                                }
                            }
                            Some(_) => {}
                        }
                        latest_cmd = Some((pkt, Instant::now()));
                    }
                }
            }
        }

        let now = Instant::now();
        let cmd_fresh = latest_cmd
            .as_ref()
            .filter(|(_, ts)| now.duration_since(*ts) <= Duration::from_millis(1000))
            .map(|(pkt, _)| *pkt);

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
                    let hdg = ENTITY::GET_ENTITY_HEADING(me);
                    let wind = MISC::GET_WIND_SPEED();
                    let mut flags = tel_flags::encode_bike_idx(bike_idx);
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
                    if show_hud {
                        flags |= tel_flags::HUD_ON;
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
                    let _ = sock.send_to(&tel.to_bytes(), BRIDGE_UDP_ADDR);
                }
            }
        }

        // 5. Apply physics target speed, native steering bias, & cycling protections
        let mut steer_applied_this_frame = false;
        let mut want_drive = false;
        let mut drive_speed_mps = 0.0f32;
        if let Some(cmd) = cmd_fresh {
            if override_enabled && on_bike && (cmd.flags & cmd_flags::ACTIVE) != 0 {
                ENTITY::SET_ENTITY_INVINCIBLE(me, true);
                PED::SET_PED_CAN_BE_KNOCKED_OFF_VEHICLE(me, 1);
                PLAYER::CLEAR_PLAYER_WANTED_LEVEL(me);

                if !in_air {
                    VEHICLE::SET_VEHICLE_FORWARD_SPEED(veh, cmd.target_speed_mps, false);
                }
                if (cmd.cadence_rpm > 0.0 || cmd.power_w > 5.0) && cmd.target_speed_mps > 0.1 {
                    unsafe {
                        sys::vehiclePedal(veh, VH_PEDAL_GAS, 0.4, 60);
                    }
                }

                if !autopilot
                    && (cmd.flags & cmd_flags::STERZO_OK) != 0
                    && (cmd.flags & cmd_flags::NATIVE_STEER) != 0
                {
                    VEHICLE::SET_VEHICLE_STEER_BIAS(veh, (-cmd.steer_norm).clamp(-1.0, 1.0));
                    applied_steer_bias = true;
                    steer_applied_this_frame = true;
                } else if applied_steer_bias {
                    VEHICLE::SET_VEHICLE_STEER_BIAS(veh, 0.0);
                    applied_steer_bias = false;
                }

                if autopilot && cmd.target_speed_mps > 0.2 {
                    want_drive = true;
                    drive_speed_mps = cmd.target_speed_mps;
                }
            }
        }
        if want_drive {
            let cruise = drive_speed_mps.max(2.0);
            if HUD::IS_WAYPOINT_ACTIVE() {
                let wp = MAP::_GET_WAYPOINT_COORDS();
                let (wx, wy) = (wp.x, wp.y);
                let same_wp = matches!(
                    active_drive,
                    ActiveDriveTask::Waypoint { veh: v, x, y }
                        if v == veh && (wx - x).hypot(wy - y) < 5.0
                );
                if !same_wp {
                    let approx_z = PATHFIND::GET_APPROX_HEIGHT_FOR_POINT(wx, wy);
                    let probe = Vector3::new(wx, wy, approx_z);
                    let (goal, snapped) = match snap_to_road(probe) {
                        Some((node, _)) => (node, true),
                        None => (probe, false),
                    };
                    let (gx, gy, gz) = (goal.x, goal.y, goal.z);
                    TASK::TASK_VEHICLE_DRIVE_TO_COORD(
                        me,
                        veh,
                        goal,
                        cruise,
                        0,
                        0,
                        DRIVE_STYLE_AUTOPILOT as i32,
                        10.0,
                        -1.0,
                    );
                    TASK::SET_DRIVE_TASK_CRUISE_SPEED(me, cruise);
                    TASK::SET_DRIVE_TASK_MAX_CRUISE_SPEED(me, cruise);
                    last_cruise_update = now;
                    active_drive = ActiveDriveTask::Waypoint {
                        veh,
                        x: wx,
                        y: wy,
                    };
                    if snapped {
                        vicehook::log(&format!(
                            "GTBikeVI: autopilot -> waypoint ({wx:.1}, {wy:.1}) snapped to road ({gx:.1}, {gy:.1}, {gz:.1}) at {cruise:.1} m/s"
                        ));
                    } else {
                        vicehook::log(&format!(
                            "GTBikeVI: autopilot -> waypoint ({wx:.1}, {wy:.1}, z~{gz:.1}) [no road node] at {cruise:.1} m/s"
                        ));
                    }
                } else if now.duration_since(last_cruise_update) >= Duration::from_millis(250) {
                    TASK::SET_DRIVE_TASK_CRUISE_SPEED(me, cruise);
                    TASK::SET_DRIVE_TASK_MAX_CRUISE_SPEED(me, cruise);
                    last_cruise_update = now;
                }
            } else {
                let same_wander = active_drive == ActiveDriveTask::Wander { veh };
                if !same_wander {
                    TASK::TASK_VEHICLE_DRIVE_WANDER(
                        me,
                        veh,
                        cruise,
                        DRIVE_STYLE_AUTOPILOT,
                        false,
                    );
                    TASK::SET_DRIVE_TASK_CRUISE_SPEED(me, cruise);
                    TASK::SET_DRIVE_TASK_MAX_CRUISE_SPEED(me, cruise);
                    last_cruise_update = now;
                    active_drive = ActiveDriveTask::Wander { veh };
                    vicehook::log(&format!(
                        "GTBikeVI: autopilot -> wander at {:.1} m/s",
                        cruise
                    ));
                } else if now.duration_since(last_cruise_update) >= Duration::from_millis(250) {
                    TASK::SET_DRIVE_TASK_CRUISE_SPEED(me, cruise);
                    TASK::SET_DRIVE_TASK_MAX_CRUISE_SPEED(me, cruise);
                    last_cruise_update = now;
                }
            }
            if now.duration_since(last_auto_diag) >= Duration::from_secs(3) {
                last_auto_diag = now;
                let pos = ENTITY::GET_ENTITY_COORDS(veh, false);
                let (px, py, pz) = (pos.x, pos.y, pos.z);
                let hdg = ENTITY::GET_ENTITY_HEADING(veh);
                let on_road = PATHFIND::IS_POINT_ON_ROAD(pos, veh);
                if let Some((rn, rhdg)) = snap_to_road(pos) {
                    let (rx, ry) = (rn.x, rn.y);
                    let dist = (px - rx).hypot(py - ry);
                    vicehook::log(&format!(
                        "GTBikeVI: auto diag pos=({px:.1},{py:.1},{pz:.1}) hdg={hdg:.2}rad spd={actual_speed:.1}/{cruise:.1} on_road={on_road} road_dist={dist:.1}m rhdg={rhdg:.2}rad"
                    ));
                } else {
                    vicehook::log(&format!(
                        "GTBikeVI: auto diag pos=({px:.1},{py:.1},{pz:.1}) hdg={hdg:.2}rad spd={actual_speed:.1}/{cruise:.1} on_road={on_road} road=none"
                    ));
                }
            }
        } else if active_drive != ActiveDriveTask::None {
            TASK::CLEAR_PED_TASKS(me, true, false);
            active_drive = ActiveDriveTask::None;
            vicehook::log("GTBikeVI: autopilot -> cleared");
        }
        if !steer_applied_this_frame && applied_steer_bias {
            if on_bike {
                VEHICLE::SET_VEHICLE_STEER_BIAS(veh, 0.0);
            }
            applied_steer_bias = false;
        }

        // 6. Minimal top-right 2D telemetry HUD
        if show_hud {
            draw_rect(0.73, 0.02, 0.25, 0.105, 0x0F172AD8);
            let accent = match cmd_fresh {
                Some(c) if (c.flags & cmd_flags::MOCK_MODE) != 0 => 0x38BDF8FF,
                Some(c) if (c.flags & cmd_flags::TRAINER_OK) != 0 => 0x22C55EFF,
                Some(_) => 0xF59E0BFF,
                None => 0x64748BFF,
            };
            draw_rect(0.73, 0.02, 0.004, 0.105, accent);

            if let Some(cmd) = cmd_fresh {
                let hr_str = if cmd.heart_rate_bpm > 0.0 {
                    format!("{:.0}", cmd.heart_rate_bpm)
                } else {
                    "--".to_string()
                };
                let line1 = format!(
                    "{:.0} W  |  {:.0} RPM  |  {} BPM",
                    cmd.power_w, cmd.cadence_rpm, hr_str
                );
                let line2 = format!(
                    "{:.1} km/h  |  {:.2} km",
                    cmd.target_speed_mps * 3.6,
                    cmd.distance_m / 1000.0
                );
                let grade_str = format!("{:+.1}%", smoothed_grade);
                let mode = if (cmd.flags & cmd_flags::MOCK_MODE) != 0 {
                    "MOCK"
                } else if (cmd.flags & cmd_flags::TRAINER_OK) != 0 {
                    "FTMS"
                } else {
                    "SCAN"
                };
                let sterzo = if (cmd.flags & cmd_flags::STERZO_OK) != 0 {
                    format!("STR {:+.0}°", cmd.steer_angle_deg)
                } else {
                    "STR --".to_string()
                };
                let rec = if (cmd.flags & cmd_flags::RECORDING) != 0 {
                    "REC"
                } else {
                    "IDLE"
                };
                let auto = if autopilot { "AUTO" } else { "MAN" };
                let ovr = if override_enabled { "ON" } else { "OFF" };
                let status = format!("{mode} | {sterzo} | {auto} | {rec} | {ovr}");

                draw_text_font(&line1, 0.742, 0.028, 0.022, 0xF8FAFCFF, 0, 2);
                draw_text_font(&line2, 0.742, 0.058, 0.019, 0xCBD5E1FF, 0, 3);
                draw_text_font(
                    &grade_str,
                    0.970,
                    0.056,
                    0.022,
                    grade_color(smoothed_grade),
                    2,
                    2,
                );
                draw_text_font(&status, 0.742, 0.088, 0.013, 0x94A3B8FF, 0, 3);
            } else {
                draw_text_font("BRIDGE OFFLINE", 0.742, 0.032, 0.021, 0xF87171FF, 0, 2);
                draw_text_font(
                    "Start gtbikevi-bridge.exe",
                    0.742,
                    0.062,
                    0.016,
                    0x94A3B8FF,
                    0,
                    3,
                );
                draw_text_font(
                    &format!("F11 {} | [ Model", BIKE_MODELS[bike_idx]),
                    0.742,
                    0.088,
                    0.013,
                    0x64748BFF,
                    0,
                    3,
                );
            }
        }

        vicehook::wait(0);
    }
}
