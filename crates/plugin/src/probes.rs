//! Opt-in live diagnostic probes for GTA VI (`1.0.2.1` + ViceHook `0.29.2`).
//!
//! All probes default to OFF and add zero per-frame work during normal riding.
//! Hotkeys (chosen to avoid F1-F12, `[`, `]`, `\`, and `Insert`):
//! - `;` (`VK_OEM_1`, `0xBA`): toggle 2 Hz surface material & wind vector probe
//! - `,` (`VK_OEM_COMMA`, `0xBC`): cycle bicycle cadence MoVE probe (see `cadence_probe.rs`)
//! - `.` (`VK_OEM_PERIOD`, `0xBE`): one-shot Leonida `CPathFind` road-graph dump to `leonida-roads.bin`

use std::time::{Duration, Instant};

use gtbikevi_protocol::surface;
use vicehook::natives::{ENTITY, MISC, PATHFIND};
use vicehook::Entity;

use crate::cadence_probe::CadenceProbe;
pub use crate::cadence_probe::VK_OEM_COMMA;
use crate::hud_gfx::{draw_rounded, draw_text_font, measure_text_raw, ALIGN_LEFT, FONT_COND_BOLD};
use crate::road_dump;
use crate::world_env::{self, WorldEnv};

pub const VK_OEM_1: u32 = 0xBA; // ';' — toggle 2 Hz surface/wind probe

const PROBE_INTERVAL: Duration = Duration::from_millis(500);
const SURFACE_OVERLAY_Y: f32 = 0.014;
const CADENCE_OVERLAY_Y: f32 = 0.036;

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
    cadence: CadenceProbe,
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
            cadence: CadenceProbe::new(),
        }
    }

    /// Poll probe hotkeys and execute any active diagnostic probes for this frame.
    pub fn tick(
        &mut self,
        now: Instant,
        me: Entity,
        veh: Entity,
        on_bike: bool,
        cadence_rpm: f32,
        env: &mut WorldEnv,
    ) {
        if vicehook::key_pressed(VK_OEM_1) {
            self.toggle_surface_wind(now, env);
        }
        if vicehook::key_pressed(VK_OEM_COMMA) {
            self.cadence.cycle_mode();
        }
        if vicehook::key_pressed(road_dump::VK_OEM_PERIOD) {
            road_dump::dump_leonida_roads();
        }

        if let Some(line) = self.cadence.tick(now, me, veh, on_bike, cadence_rpm) {
            draw_probe_overlay_at(line, CADENCE_OVERLAY_Y);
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
                draw_probe_overlay_at(&self.last_overlay_line, SURFACE_OVERLAY_Y);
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

fn draw_probe_overlay_at(line: &str, y: f32) {
    let x = 0.012;
    let size = 0.0125;
    let pad_x = 0.005;
    let bg_w = measure_text_raw(line, size, FONT_COND_BOLD)
        .map_or(0.36, |tw| tw + pad_x * 2.0);
    draw_rounded(x - pad_x, y - 0.002, bg_w, 0.019, 0x0A0E_14D8, 0x0A0E_14D8, 0.003, 0.0);
    draw_text_font(line, x, y, size, 0xE2E8_F0FF, ALIGN_LEFT, FONT_COND_BOLD);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_line_formats_cleanly() {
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
