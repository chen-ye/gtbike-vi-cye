//! Opt-in live diagnostic probes for GTA VI (`1.0.2.1` + ViceHook `0.29.2`).
//!
//! All probes default to OFF and add zero per-frame work during normal riding.
//! Hotkeys (chosen to avoid F1-F12, `[`, `]`, `\`, and `Insert`):
//! - `;` (`VK_OEM_1`, `0xBA`): toggle 2 Hz surface material & wind vector probe
//! - `'` (`VK_OEM_7`, `0xDE`): toggle cycling kit Path 1 donor-key test / restore
//! - `,` (`VK_OEM_COMMA`, `0xBC`): cycle cadence animation rate test (OFF -> MOVE_RATE 1.15x -> TRANSFORM_RATE 1.5x)
//! - `.` (`VK_OEM_PERIOD`, `0xBE`): one-shot Leonida `CPathFind` road-graph dump to `leonida-roads.bin`

use std::ffi::CString;
use std::time::{Duration, Instant};

use gtbikevi_protocol::surface;
use vicehook::natives::{ENTITY, MISC, PATHFIND, PED, VEHICLE};
use vicehook::{sys, Entity, Vector3};

use crate::road_dump;
use crate::world_env::{self, joaat, WorldEnv};

pub const VK_OEM_1: u32 = 0xBA; // ';' — toggle 2 Hz surface/wind probe
pub const VK_OEM_7: u32 = 0xDE; // '\'' — toggle cycling kit Path 1 test
pub const VK_OEM_COMMA: u32 = 0xBC; // ',' — cycle cadence anim rate test

const CYCLIST_FEMALE_KEY: u64 = 0x50A5_5E58_98CE_0814; // a_f_y_aa_cyclist_sport_mixed_mid_00
const CYCLIST_MALE_KEY: u64 = 0x81E6_E487_2409_0CAA; // a_m_y_aa_cyclist_sport_mixed_mid_00

const PROBE_INTERVAL: Duration = Duration::from_millis(500);
const CADENCE_MOVE_RATE: f32 = 1.15;
const CADENCE_TRANSFORM_RATE: f32 = 1.5;

const FONT_COND_BOLD: i32 = 2;
const ALIGN_LEFT: i32 = 0;

/// Matches `VhWornKey` in ViceHook `sdk/inc/main.h` (24 bytes).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VhWornKey {
    item: u32,
    category: u32,
    key: [u8; 12],
    has_key: u32,
}

const _: () = assert!(core::mem::size_of::<VhWornKey>() == 24);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CadenceProbeMode {
    Off,
    MoveRate,
    TransformRate,
}

impl CadenceProbeMode {
    fn next(self) -> Self {
        match self {
            Self::Off => Self::MoveRate,
            Self::MoveRate => Self::TransformRate,
            Self::TransformRate => Self::Off,
        }
    }
}

struct SurfaceWindSample {
    mat_hash: u32,
    mat_name: Option<String>,
    tier: Option<u8>,
    surface_flags: u32,
    ground_z: f32,
    ground_ok: bool,
    on_road: bool,
    wind_speed: f32,
    wind_vec: (f32, f32),
    wind_mag: f32,
    wind_deg: f32,
    wind_ovr_rad: f32,
    headwind_mps: f32,
    wind_sig_ok: bool,
}

pub struct Probes {
    surface_wind_on: bool,
    last_probe_at: Option<Instant>,
    last_overlay_line: String,
    saved_outfit: Option<u32>,
    cadence_mode: CadenceProbeMode,
}

impl Default for Probes {
    fn default() -> Self {
        Self::new()
    }
}

impl Probes {
    pub fn new() -> Self {
        Self {
            surface_wind_on: false,
            last_probe_at: None,
            last_overlay_line: String::new(),
            saved_outfit: None,
            cadence_mode: CadenceProbeMode::Off,
        }
    }

    /// Poll probe hotkeys and execute any active diagnostic probes for this frame.
    pub fn tick(
        &mut self,
        now: Instant,
        me: Entity,
        veh: Entity,
        on_bike: bool,
        env: &mut WorldEnv,
    ) {
        if vicehook::key_pressed(VK_OEM_1) {
            self.toggle_surface_wind(now, env);
        }
        if vicehook::key_pressed(VK_OEM_7) {
            self.toggle_cycling_kit(me);
        }
        if vicehook::key_pressed(VK_OEM_COMMA) {
            self.cycle_cadence_mode(me, veh, on_bike);
        }
        if vicehook::key_pressed(road_dump::VK_OEM_PERIOD) {
            road_dump::dump_leonida_roads();
        }

        if self.cadence_mode != CadenceProbeMode::Off && on_bike {
            match self.cadence_mode {
                CadenceProbeMode::MoveRate => {
                    PED::SET_PED_MOVE_RATE_OVERRIDE(me, CADENCE_MOVE_RATE);
                }
                CadenceProbeMode::TransformRate => {
                    VEHICLE::SET_TRANSFORM_RATE_FOR_ANIMATION(veh, CADENCE_TRANSFORM_RATE);
                }
                CadenceProbeMode::Off => {}
            }
        }

        if self.surface_wind_on {
            let due = self
                .last_probe_at
                .is_none_or(|prev| now.duration_since(prev) >= PROBE_INTERVAL);
            if due {
                self.last_probe_at = Some(now);
                let sample = self.sample_surface_and_wind(now, me, veh, on_bike, env);
                let log_line = format_probe_line(&sample);
                vicehook::log(&log_line);
                self.last_overlay_line = format_overlay_line(&sample);
            }
            if !self.last_overlay_line.is_empty() {
                draw_probe_overlay(&self.last_overlay_line);
            }
        }
    }

    fn toggle_surface_wind(&mut self, now: Instant, env: &mut WorldEnv) {
        self.surface_wind_on = !self.surface_wind_on;
        self.last_probe_at = None;
        if self.surface_wind_on {
            let native_ok = env.ground_native_ok();
            let sig_ok = env.wind_sig_ok();
            env.ensure_materials_loaded(now);
            vicehook::log(&format!(
                "GTBikeVI [PROBE]: ON (ground_native_ok={native_ok}, wind_sig_ok={sig_ok})"
            ));
            vicehook::notify("GTBikeVI: Surface/Wind probe ON (;)");
        } else {
            self.last_overlay_line.clear();
            vicehook::log("GTBikeVI [PROBE]: OFF");
            vicehook::notify("GTBikeVI: Surface/Wind probe OFF");
        }
    }

    fn sample_surface_and_wind(
        &mut self,
        now: Instant,
        me: Entity,
        veh: Entity,
        on_bike: bool,
        env: &mut WorldEnv,
    ) -> SurfaceWindSample {
        env.ensure_materials_loaded(now);
        let ent = if on_bike { veh } else { me };
        let pos = ENTITY::GET_ENTITY_COORDS(ent, false);
        let fwd = ENTITY::GET_ENTITY_FORWARD_VECTOR(ent);
        let (ground_ok, ground_z, mat_hash, surface_flags) = if env.ground_native_ok() {
            world_env::query_ground_z_and_material(pos)
        } else {
            (false, 0.0, 0, 0)
        };
        let (tier, mat_name) = match env.lookup_material(mat_hash) {
            Some((t, n)) => (Some(t), Some(n.to_string())),
            None => (None, None),
        };
        let on_road = if on_bike {
            PATHFIND::IS_POINT_ON_ROAD(pos, veh)
        } else {
            false
        };
        let wind_speed = MISC::GET_WIND_SPEED();
        let wind_sig_ok = env.wind_sig_ok();
        let (wind_vec, wind_ovr_rad) = if wind_sig_ok {
            world_env::read_live_wind_vec().unwrap_or(((0.0, 0.0), 0.0))
        } else {
            ((0.0, 0.0), 0.0)
        };
        let wind_mag = wind_vec.0.hypot(wind_vec.1);
        let wind_deg = wind_vec.1.atan2(wind_vec.0).to_degrees();
        let headwind_mps = if wind_sig_ok {
            world_env::compute_headwind_mps(wind_vec, (fwd.x, fwd.y))
        } else {
            wind_speed
        };

        SurfaceWindSample {
            mat_hash,
            mat_name,
            tier,
            surface_flags,
            ground_z,
            ground_ok,
            on_road,
            wind_speed,
            wind_vec,
            wind_mag,
            wind_deg,
            wind_ovr_rad,
            headwind_mps,
            wind_sig_ok,
        }
    }

    fn toggle_cycling_kit(&mut self, me: Entity) {
        if let Some(saved) = self.saved_outfit.take() {
            let ok = unsafe { sys::outfitApply(me, saved) != 0 };
            unsafe { sys::outfitRelease(saved) };
            vicehook::log(&format!("GTBikeVI [KIT]: restore saved=0x{saved:08X} ok={ok}"));
            vicehook::notify("GTBikeVI: Kit restored");
            return;
        }

        let feat_apply = unsafe { sys::getHookFeature(c"outfitApply".as_ptr()) };
        let feat_equip = unsafe { sys::getHookFeature(c"pedWornEquip".as_ptr()) };
        let feat_keys = unsafe { sys::getHookFeature(c"pedWornKeys".as_ptr()) };
        vicehook::log(&format!(
            "GTBikeVI [KIT]: features outfitApply={feat_apply} pedWornEquip={feat_equip} pedWornKeys={feat_keys}"
        ));

        let saved = unsafe { sys::outfitSave(me) };
        let is_male = PED::IS_PED_MALE(me);
        let player_keys = if feat_keys != 0 {
            read_worn_keys(me)
        } else {
            Vec::new()
        };
        let player_gender_nibble = player_keys
            .iter()
            .find(|k| k.has_key != 0)
            .map(|k| k.key[8] >> 4);
        vicehook::log(&format!(
            "GTBikeVI [KIT]: saved=0x{saved:08X} is_male={is_male} player_worn={} key_gender_nibble={player_gender_nibble:?}",
            player_keys.len()
        ));

        let donor_key = if is_male {
            CYCLIST_MALE_KEY
        } else {
            CYCLIST_FEMALE_KEY
        };
        let pos = ENTITY::GET_ENTITY_COORDS(me, false);
        let hdg = ENTITY::GET_ENTITY_HEADING(me);
        let fwd = (-hdg.sin(), hdg.cos());
        let spawn_pos = Vector3::new(pos.x - fwd.0 * 12.0, pos.y - fwd.1 * 12.0, pos.z + 2.0);

        let mut donor = Entity::default();
        let spawned = unsafe { sys::spawnPed(donor_key, spawn_pos, hdg, &mut donor) != 0 };
        if !spawned || !donor.valid() {
            vicehook::log(&format!(
                "GTBikeVI [KIT]: donor spawn failed (key=0x{donor_key:016X})"
            ));
            if saved != 0 {
                unsafe { sys::outfitRelease(saved) };
            }
            vicehook::notify("GTBikeVI: Kit donor spawn failed (see log)");
            return;
        }

        // Wait a few frames so the donor's look / worn keys populate before querying.
        vicehook::wait(50);

        let donor_keys = if feat_keys != 0 {
            read_worn_keys(donor)
        } else {
            Vec::new()
        };
        vicehook::log(&format!(
            "GTBikeVI [KIT]: donor key=0x{donor_key:016X} worn_count={}",
            donor_keys.len()
        ));
        for (i, entry) in donor_keys.iter().enumerate() {
            vicehook::log(&format!(
                "GTBikeVI [KIT]: donor[{i}] item=0x{:08X} cat=0x{:08X} hasKey={} key={}",
                entry.item,
                entry.category,
                entry.has_key,
                format_key_hex(&entry.key),
            ));
        }

        // Delete donor using entity pointer (ViceHook DELETE_ENTITY takes Any = &Entity).
        if ENTITY::DOES_ENTITY_EXIST(donor) {
            ENTITY::DELETE_ENTITY((&mut donor as *mut Entity) as u64);
        }
        if ENTITY::DOES_ENTITY_EXIST(donor) {
            ENTITY::SET_ENTITY_AS_NO_LONGER_NEEDED((&mut donor as *mut Entity) as u64);
        }

        let mut tried = 0usize;
        let mut equipped = 0usize;
        if feat_equip != 0 && saved != 0 {
            for (i, entry) in donor_keys.iter().enumerate() {
                if entry.has_key == 0 || entry.key[11] != 0xFF {
                    continue;
                }
                if is_identity_category(entry.category) {
                    vicehook::log(&format!(
                        "GTBikeVI [KIT]: [skip-id] donor[{i}] item=0x{:08X} cat=0x{:08X}",
                        entry.item, entry.category
                    ));
                    continue;
                }
                // Log BEFORE calling pedWornEquip so if one piece crashes or blocks, ViceHook.log identifies it.
                vicehook::log(&format!(
                    "GTBikeVI [KIT]: [begin] donor[{i}] item=0x{:08X} cat=0x{:08X}",
                    entry.item, entry.category
                ));
                tried += 1;
                let ok = unsafe { sys::pedWornEquip(me, entry.key.as_ptr()) != 0 };
                if ok {
                    equipped += 1;
                }
                vicehook::log(&format!(
                    "GTBikeVI [KIT]: [done] donor[{i}] item=0x{:08X} cat=0x{:08X} equip_ok={ok}",
                    entry.item, entry.category
                ));
                // Yield one frame between pieces so game streaming & ViceHook ticks stay responsive.
                vicehook::wait(0);
            }
        } else {
            vicehook::log(&format!(
                "GTBikeVI [KIT]: skipping pedWornEquip (feat_equip={feat_equip}, saved=0x{saved:08X})"
            ));
        }

        if saved != 0 {
            self.saved_outfit = Some(saved);
        }
        vicehook::notify(&format!(
            "GTBikeVI: Kit {equipped}/{tried} equipped ({} keys) — ' restores",
            donor_keys.len()
        ));
    }

    fn cycle_cadence_mode(&mut self, me: Entity, veh: Entity, on_bike: bool) {
        let prev = self.cadence_mode;
        self.cadence_mode = prev.next();

        // Reset whichever rate native was previously active so it never stays stuck.
        match prev {
            CadenceProbeMode::MoveRate => {
                PED::SET_PED_MOVE_RATE_OVERRIDE(me, 1.0);
            }
            CadenceProbeMode::TransformRate if on_bike => {
                VEHICLE::SET_TRANSFORM_RATE_FOR_ANIMATION(veh, 1.0);
            }
            _ => {}
        }

        let msg = match self.cadence_mode {
            CadenceProbeMode::Off => "GTBikeVI: Cadence probe OFF",
            CadenceProbeMode::MoveRate => "GTBikeVI: Cadence probe MOVE_RATE 1.15x",
            CadenceProbeMode::TransformRate => "GTBikeVI: Cadence probe TRANSFORM_RATE 1.5x",
        };
        vicehook::log(msg);
        vicehook::notify(msg);
    }
}

fn read_worn_keys(ped: Entity) -> Vec<VhWornKey> {
    let mut cap = 64usize;
    loop {
        let mut buf = vec![VhWornKey::default(); cap];
        let n = unsafe { sys::pedWornKeys(ped, buf.as_mut_ptr().cast(), cap as i32) };
        if n <= 0 {
            return Vec::new();
        }
        let n = n as usize;
        if n <= cap {
            buf.truncate(n);
            return buf;
        }
        cap = n.min(256);
        if cap < n {
            buf.resize(cap, VhWornKey::default());
            let _ = unsafe { sys::pedWornKeys(ped, buf.as_mut_ptr().cast(), cap as i32) };
            return buf;
        }
    }
}

fn format_key_hex(key: &[u8; 12]) -> String {
    let mut out = String::with_capacity(24);
    for b in key {
        use core::fmt::Write;
        let _ = write!(&mut out, "{b:02X}");
    }
    out
}

fn is_identity_category(cat: u32) -> bool {
    const SKIP: [u32; 21] = [
        joaat("head"),
        joaat("heads"),
        joaat("hair"),
        joaat("face"),
        joaat("beard"),
        joaat("facial_hair"),
        joaat("eyes"),
        joaat("eyebrows"),
        joaat("eyelashes"),
        joaat("teeth"),
        joaat("mouth"),
        joaat("nose"),
        joaat("ears"),
        joaat("makeup"),
        joaat("blush"),
        joaat("lipstick"),
        joaat("freckles"),
        joaat("blemishes"),
        joaat("ageing"),
        joaat("complexion"),
        joaat("skin"),
    ];
    SKIP.contains(&cat)
}

fn format_surface_label(s: &SurfaceWindSample) -> String {
    match (&s.mat_name, s.tier) {
        (Some(name), Some(tier)) => {
            format!(
                "{name} -> {} {:.3}",
                surface::as_str(tier),
                surface::crr(tier)
            )
        }
        _ => format!("mat=0x{:08X}", s.mat_hash),
    }
}

fn format_overlay_line(s: &SurfaceWindSample) -> String {
    let surf = format_surface_label(s);
    if s.wind_sig_ok {
        format!(
            "PROBE {surf} mat=0x{:08X} f=0x{:X} gz={:.2} road={} | headwind={:+.1}m/s w={:.2} ({:.2},{:.2}) {:.1}deg",
            s.mat_hash,
            s.surface_flags,
            s.ground_z,
            s.on_road as u8,
            s.headwind_mps,
            s.wind_speed,
            s.wind_vec.0,
            s.wind_vec.1,
            s.wind_deg,
        )
    } else {
        format!(
            "PROBE {surf} mat=0x{:08X} f=0x{:X} gz={:.2} road={} | headwind={:+.1}m/s w={:.2} sig=MISMATCH",
            s.mat_hash,
            s.surface_flags,
            s.ground_z,
            s.on_road as u8,
            s.headwind_mps,
            s.wind_speed,
        )
    }
}

fn format_probe_line(s: &SurfaceWindSample) -> String {
    let surf = format_surface_label(s);
    let base = format!(
        "GTBikeVI [PROBE] {surf} mat=0x{:08X} flags=0x{:X} gz={:.2} on_road={} | headwind={:+.1}m/s wind_spd={:.2} vec=({:.2},{:.2}) mag={:.2} dir={:.1}deg ovr={:.2}",
        s.mat_hash,
        s.surface_flags,
        s.ground_z,
        s.on_road,
        s.headwind_mps,
        s.wind_speed,
        s.wind_vec.0,
        s.wind_vec.1,
        s.wind_mag,
        s.wind_deg,
        s.wind_ovr_rad,
    );
    if !s.ground_ok && !s.wind_sig_ok {
        format!("{base} (gok=0 wind_sig=MISMATCH)")
    } else if !s.ground_ok {
        format!("{base} (gok=0)")
    } else if !s.wind_sig_ok {
        format!("{base} (wind_sig=MISMATCH)")
    } else {
        base
    }
}

fn draw_probe_overlay(line: &str) {
    let x = 0.012;
    let y = 0.014;
    let size = 0.0125;
    let c = CString::new(line.replace('\0', " ")).unwrap_or_default();
    let tw = unsafe { sys::getTextWidthFont(c.as_ptr(), size, FONT_COND_BOLD) };
    let pad_x = 0.005;
    let bg_w = if tw.is_finite() && tw > 0.0 {
        tw + pad_x * 2.0
    } else {
        0.36
    };
    unsafe {
        sys::drawGradient(x - pad_x, y - 0.002, bg_w, 0.019, 0x0A0E_14D8, 0x0A0E_14D8, 0, 0.003, 0.0);
        sys::drawTextFont(c.as_ptr(), x, y, size, 0xE2E8_F0FF, ALIGN_LEFT, FONT_COND_BOLD);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worn_key_matches_main_h_layout() {
        assert_eq!(core::mem::size_of::<VhWornKey>(), 24);
    }

    #[test]
    fn cadence_mode_cycles_cleanly() {
        let m = CadenceProbeMode::Off;
        assert_eq!(m.next(), CadenceProbeMode::MoveRate);
        assert_eq!(m.next().next(), CadenceProbeMode::TransformRate);
        assert_eq!(m.next().next().next(), CadenceProbeMode::Off);
    }

    #[test]
    fn joaat_and_identity_filter_work() {
        assert_eq!(joaat(""), 0);
        assert_eq!(joaat("HEAD"), joaat("head"));
        assert!(is_identity_category(joaat("hair")));
        assert!(!is_identity_category(joaat("helmet")));
    }

    #[test]
    fn probe_line_and_key_hex_format_cleanly() {
        let key = [0x12, 0x34, 0x56, 0x78, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x03, 0xFF];
        assert_eq!(format_key_hex(&key), "1234567800000000100003FF");

        let s = SurfaceWindSample {
            mat_hash: 0xDEAD_BEEF,
            mat_name: Some("ROAD_TARMAC_NEW".to_string()),
            tier: Some(surface::TARMAC),
            surface_flags: 0x80,
            ground_z: 12.345,
            ground_ok: true,
            on_road: true,
            wind_speed: 3.5,
            wind_vec: (3.0, 4.0),
            wind_mag: 5.0,
            wind_deg: 53.13,
            wind_ovr_rad: 0.25,
            headwind_mps: 1.2,
            wind_sig_ok: true,
        };
        assert_eq!(
            format_probe_line(&s),
            "GTBikeVI [PROBE] ROAD_TARMAC_NEW -> tarmac 0.004 mat=0xDEADBEEF flags=0x80 gz=12.35 on_road=true | headwind=+1.2m/s wind_spd=3.50 vec=(3.00,4.00) mag=5.00 dir=53.1deg ovr=0.25"
        );
        assert!(format_overlay_line(&s).contains("ROAD_TARMAC_NEW -> tarmac 0.004"));
        assert!(format_overlay_line(&s).contains("headwind=+1.2m/s"));
    }
}
