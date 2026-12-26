//! GTBikeVI ViceHook plugin (`GTBikeVI.asi`).
//!
//! Thin in-game adapter that communicates with `gtbikevi-bridge` over localhost UDP (Protocol v6):
//! - Receives `BridgeToPlugin::{Command, Route, SpawnAt}` on `127.0.0.1:47610`
//! - Sends `PluginToBridge::Telemetry` to `127.0.0.1:47611` at ~20 Hz
//! - Spawns GTA VI bicycles (`tribike`, `scorcher`, `erode`, `cruiser`, `bmx`, `gravel` -> `tribike`)
//! - Drives forward speed, pedaling gas input, no-knockoff, invincibility, autopilot, cycling kit, and 2D HUD.

mod autopilot;
mod cadence_probe;
mod charts;
mod hud;
mod hud_gfx;
mod kit;
mod mem;
mod probes;
mod road_dump;
mod route_gps;
mod world_env;

use std::net::UdpSocket;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtbikevi_protocol::{
    bike_model_name, bike_spawn_model, cmd_flags, hud_mode, plugin_action, tel_flags,
    BridgeToPlugin, CommandPacket, PluginToBridge, RouteTarget, SpawnAtTarget, TelemetryPacket,
    BIKE_MODELS, BRIDGE_UDP_ADDR, PLUGIN_UDP_ADDR,
};
use vicehook::natives::{CAM, ENTITY, HUD, MAP, PED, PLAYER};
use vicehook::{sys, Entity, Vector3};

const VK_F11: u32 = 0x7A;
const VK_F12: u32 = 0x7B;
const VK_OEM_4: u32 = 0xDB; // '[' — cycle bicycle model
const VK_OEM_5: u32 = 0xDC; // '\' — cycle HUD mode
const VK_OEM_6: u32 = 0xDD; // ']' — toggle autopilot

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
    cadence_probe::restore_on_unload();
    route_gps::clear_waypoint_on_unload();
    autopilot::reset_active_speed_cap();
    kit::restore_and_release();
    hud_gfx::release_registered_resources();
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

fn resolve_spawn_z(target_z: f32, ground_z: Option<f32>) -> f32 {
    match ground_z {
        Some(gz) if gz.is_finite() => gz + 0.35,
        _ => target_z + 0.5,
    }
}

fn format_bike_label(bike_idx: usize) -> String {
    let idx = bike_idx.min(u8::MAX as usize) as u8;
    let name = bike_model_name(idx);
    let spawn = bike_spawn_model(idx);
    if name != spawn {
        format!("{name} ({spawn})")
    } else {
        name.to_string()
    }
}

fn spawn_bike_at_pos(bike_idx: usize, pos: Vector3, notify_msg: &str) -> Option<Entity> {
    let me = PLAYER::PLAYER_PED_ID();
    let hdg = ENTITY::GET_ENTITY_HEADING(me);
    let idx = bike_idx.min(u8::MAX as usize) as u8;
    let spawn_model = bike_spawn_model(idx);
    let label = format_bike_label(bike_idx);
    match vicehook::spawn_vehicle(spawn_model, pos, hdg) {
        Some(veh) => {
            PED::SET_PED_INTO_VEHICLE(me, veh, -1);
            PED::SET_PED_CAN_BE_KNOCKED_OFF_VEHICLE(me, 1);
            ENTITY::SET_ENTITY_INVINCIBLE(me, true);
            PLAYER::SET_MAX_WANTED_LEVEL(0);
            PLAYER::CLEAR_PLAYER_WANTED_LEVEL(me);
            let (px, py, pz) = (pos.x, pos.y, pos.z);
            vicehook::notify(notify_msg);
            vicehook::log(&format!(
                "GTBikeVI: spawned {label} at ({px:.1}, {py:.1}, {pz:.1})"
            ));
            Some(veh)
        }
        None => {
            vicehook::notify(&format!("Failed to spawn {label} (see ViceHook.log)"));
            None
        }
    }
}

fn spawn_bike(bike_idx: usize) -> Option<Entity> {
    let me = PLAYER::PLAYER_PED_ID();
    let pos = ENTITY::GET_ENTITY_COORDS(me, false);
    let label = format_bike_label(bike_idx);
    spawn_bike_at_pos(bike_idx, pos, &format!("Spawned {label}"))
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
        "GTBikeVI: plugin started (F11 bike, F12 on/off, [ model, ] auto, \\ HUD; probes: ; surf/wind, , cadence, . roads)",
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

    let start_now = Instant::now();
    let mut bike_idx: usize = 0;
    let mut last_spawned_bike: Option<Entity> = None;
    let mut override_enabled = true;
    let mut autopilot_on = false;
    let mut hud_mode = hud_mode::FULL;
    let mut hud_renderer = hud::HudRenderer::new();
    let mut world_env = world_env::WorldEnv::new();
    let mut probes = probes::Probes::new();
    let mut cycling_kit = kit::CyclingKit::new();
    let mut autopilot_ctrl = autopilot::AutopilotController::new(start_now);
    let mut last_elev_m: f32 = 0.0;
    let mut last_action_seq: Option<u32> = None;

    let mut latest_cmd: Option<(CommandPacket, Instant)> = None;
    let mut latest_route: Option<(RouteTarget, Instant)> = None;
    let mut route_gps = route_gps::RouteGpsController::new();
    let mut tel_seq: u32 = 0;
    let mut smoothed_grade: f32 = 0.0;
    let mut last_tel_send = start_now - Duration::from_millis(100);
    let mut prev_kinematics: Option<(Entity, Instant, f32, f32)> = None;
    let mut smoothed_yaw_rate: f32 = 0.0;
    let mut raw_yaw_rate: f32 = 0.0;
    let mut smoothed_accel: f32 = 0.0;
    let mut ai_slowing_for_tel = false;
    let mut recv_buf = [0u8; 512];

    loop {
        // 1. Hotkeys (non-numpad friendly)
        if vicehook::key_pressed(VK_OEM_4) {
            bike_idx = (bike_idx + 1) % BIKE_MODELS.len();
            vicehook::notify(&format!("GTBikeVI bike: {}", format_bike_label(bike_idx)));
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
                &mut autopilot_on,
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
                                                format_bike_label(bike_idx)
                                            ));
                                        }
                                        plugin_action::SELECT_BIKE => {
                                            if (pkt.action_arg as usize) < BIKE_MODELS.len() {
                                                bike_idx = pkt.action_arg as usize;
                                                vicehook::notify(&format!(
                                                    "GTBikeVI bike: {}",
                                                    format_bike_label(bike_idx)
                                                ));
                                            }
                                        }
                                        plugin_action::TOGGLE_OVERRIDE => {
                                            toggle_override_state(&mut override_enabled);
                                        }
                                        plugin_action::TOGGLE_AUTOPILOT => {
                                            toggle_autopilot_state(&mut autopilot_on, Some(pkt.flags));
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
        let wp_active = HUD::IS_WAYPOINT_ACTIVE();
        let wp_coords = if wp_active {
            let w = MAP::_GET_WAYPOINT_COORDS();
            (w.x.is_finite() && w.y.is_finite()).then_some((w.x, w.y))
        } else {
            None
        };
        let me = PLAYER::PLAYER_PED_ID();
        let player_pos_for_gps = if !wp_active && route_gps.has_owned_waypoint() {
            let p = ENTITY::GET_ENTITY_COORDS(me, false);
            (p.x.is_finite() && p.y.is_finite()).then_some((p.x, p.y))
        } else {
            None
        };
        let gameplay_cam = CAM::IS_GAMEPLAY_CAM_RENDERING();
        let faded_in = CAM::IS_SCREEN_FADED_IN();
        let pause_active = !gameplay_cam || !faded_in;

        // Drive GTA VI's native Slot-0 GPS route line for Route Mode while respecting manual waypoints.
        let route_target = route_fresh
            .filter(|r| autopilot::route_target_is_finite(r))
            .map(|r| (r.target_x, r.target_y, r.target_z));
        match route_gps.decide(
            now,
            route_target,
            player_pos_for_gps,
            wp_active,
            wp_coords,
            pause_active,
        ) {
            route_gps::RouteGpsAction::SetWaypoint(x, y, z) => {
                route_gps::set_global_waypoint(Some((x, y, z)));
                route_gps::set_new_waypoint(x, y, z);
            }
            route_gps::RouteGpsAction::ClearWaypoint => {
                route_gps::set_global_waypoint(None);
                HUD::SET_WAYPOINT_OFF();
            }
            route_gps::RouteGpsAction::None => {
                route_gps::set_global_waypoint(route_gps.owned_waypoint());
            }
        }
        let manual_wp_active = route_gps.is_manual_waypoint_active(wp_active);
        if route_target.is_none() || manual_wp_active {
            autopilot_ctrl.clear_route_snap();
        }

        // 3. Read player & bike state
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
        let cadence_rpm = cmd_fresh.map_or(0.0, |c| c.cadence_rpm);
        world_env.tick_surface(now, veh, on_bike);

        let roll_deg = if on_bike {
            let veh_hdg = ENTITY::GET_ENTITY_HEADING(veh);
            // Rotation order 2 returns (pitch, roll, yaw) in degrees.
            let rot = ENTITY::GET_ENTITY_ROTATION(veh, 2);
            match prev_kinematics {
                Some((v, prev_ts, prev_spd, prev_hdg)) if v == veh => {
                    let dt = now.duration_since(prev_ts).as_secs_f32();
                    if (0.005..=0.25).contains(&dt) {
                        let inst_yaw = autopilot::wrap_angle_rad(veh_hdg - prev_hdg) / dt;
                        let inst_acc = (actual_speed - prev_spd) / dt;
                        raw_yaw_rate = if inst_yaw.is_finite() { inst_yaw } else { 0.0 };
                        smoothed_yaw_rate = smoothed_yaw_rate * 0.75 + raw_yaw_rate * 0.25;
                        smoothed_accel = smoothed_accel * 0.75 + inst_acc * 0.25;
                    } else if dt > 0.25 {
                        raw_yaw_rate = 0.0;
                    }
                }
                _ => {
                    smoothed_yaw_rate = 0.0;
                    raw_yaw_rate = 0.0;
                    smoothed_accel = 0.0;
                }
            }
            prev_kinematics = Some((veh, now, actual_speed, veh_hdg));
            if rot.y.is_finite() {
                rot.y
            } else {
                0.0
            }
        } else {
            prev_kinematics = None;
            smoothed_yaw_rate = 0.0;
            raw_yaw_rate = 0.0;
            smoothed_accel = 0.0;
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
                    if autopilot_on {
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

        // 5. Cycling protections, opt-in cycling kit, and autopilot/speed controller
        if let Some(cmd) = cmd_fresh {
            if override_enabled && on_bike && (cmd.flags & cmd_flags::ACTIVE) != 0 {
                ENTITY::SET_ENTITY_INVINCIBLE(me, true);
                PED::SET_PED_CAN_BE_KNOCKED_OFF_VEHICLE(me, 1);
                PLAYER::CLEAR_PLAYER_WANTED_LEVEL(me);
            }
        }
        let equip_kit = cmd_fresh.is_some_and(|c| kit::is_kit_requested(c.flags));
        cycling_kit.tick(now, me, on_bike, equip_kit);

        ai_slowing_for_tel = autopilot_ctrl.tick(&autopilot::AutopilotFrame {
            now,
            me,
            veh,
            on_bike,
            in_air,
            in_water,
            override_enabled,
            autopilot: autopilot_on,
            cmd: cmd_fresh,
            route: route_fresh,
            manual_wp_active,
            actual_speed_mps: actual_speed,
            smoothed_grade,
            smoothed_yaw_rate,
            raw_yaw_rate,
            roll_deg,
            smoothed_accel,
        });

        // Run probes after autopilot so cadence coasting's vehiclePedal(VH_PEDAL_GAS, 0.0, 60)
        // is never overwritten by autopilot on the same frame.
        probes.tick(now, me, veh, on_bike, cadence_rpm, &mut world_env);

        // 6. Concept B — WAHUU physical bike computer 2D HUD (records 1 Hz history even when hidden)
        let hud_visible_context =
            on_bike && gameplay_cam && faded_in && !CAM::IS_CINEMATIC_CAM_RENDERING();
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
            autopilot: autopilot_on,
            bike_idx,
        });

        vicehook::wait(0);
    }
}
