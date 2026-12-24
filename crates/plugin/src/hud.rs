//! Concept B — WAHUU physical bike computer 2D overlay for ViceHook.
//!
//! Features:
//! - Aspect-ratio-locked bottom-right layout (identical physical proportions on 16:9 & 21:9)
//! - Cached hardware bezel layer (`sys::layerBegin`/`layerEnd`/`layerDraw`) with side nubs,
//!   recessed LCD glass cutout, section dividers, and etched `WAHUU` chin wordmark
//! - 7 progressive FTP-zone LEDs across the top brow
//! - Full (with 5-min Power+HR and Elevation+Grade BGRA charts), Compact, Minimal, and Off modes
//! - Double-buffered chart textures to satisfy ViceHook's dirty-tracking repaint behavior
//! - Background 1 Hz `RideHistory` recording even while HUD is Off

use std::ffi::CString;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

use gtbikevi_protocol::{cmd_flags, hud_mode, CommandPacket, RouteTarget, BIKE_MODELS};
use vicehook::natives::GRAPHICS;
use vicehook::sys;

use crate::charts::{
    classify_zone, effective_ftp, grade_color_rgba, render_elevation_grade_chart,
    render_power_hr_chart, zone_palette, HistorySample, RideHistory, CHART_H, CHART_PIXELS,
    CHART_W, UPCOMING_WINDOW_M,
};

const REF_ASPECT: f32 = 16.0 / 9.0;
const MIN_ASPECT: f32 = 1.2;
const MAX_ASPECT: f32 = 4.0;
const BOTTOM_MARGIN: f32 = 0.028;
const RIGHT_MARGIN_REF: f32 = 0.018;

const SHELL_W_HU: f32 = 0.250;
const BEZEL_PAD_X_HU: f32 = 0.011;
const LCD_PAD_X_HU: f32 = 0.011;
const BROW_H: f32 = 0.030;
const CHIN_H: f32 = 0.028;
const CHART_H_NORM: f32 = 0.048;
const CHART_W_HU: f32 = CHART_H_NORM * (CHART_W as f32 / CHART_H as f32);

const LCD_H_FULL: f32 = 0.362;
const LCD_H_COMPACT: f32 = 0.260;

// Full-mode vertical band offsets relative to `lcd_y` (colocated Effort + Terrain bands).
// ViceHook Bahnschrift ink spans roughly [y + 0.28 * size, y + 0.97 * size].
const FULL_HERO_HDR_Y: f32 = 0.008;
const FULL_HERO_VAL_Y: f32 = 0.020;
const FULL_HERO_WATTS_SIZE: f32 = 0.033;
const FULL_PWR_CAP_Y: f32 = 0.059;
const FULL_PWR_CHART_Y: f32 = 0.074;
const FULL_DIV_B1_B2: f32 = 0.129;
const FULL_R1_Y: f32 = 0.133;
const FULL_DIV_B2_MID_H: f32 = 0.174;
const FULL_R2_Y: f32 = 0.178;
const FULL_DIV_B2_CROSS_H: f32 = 0.082;
const FULL_DIV_B2_B3: f32 = 0.219;
const FULL_TERR_HDR_Y: f32 = 0.224;
const FULL_ELEV_CHART_Y: f32 = 0.251;
const FULL_DIV_B3_B4: f32 = 0.308;
const FULL_STEER_Y: f32 = 0.315;
const FULL_FOOT_Y: f32 = 0.335;

// Full-mode Band 1 caption font sizes (shared with unit tests to verify horizontal fit).
const FULL_PWR_CAP_FONT_SIZE: f32 = 0.0095;
const FULL_PWR_CAP_RIGHT_SIZE: f32 = 0.009;

// Status footer typography metrics (shared with unit tests to verify horizontal fit).
const FOOTER_FONT_SIZE: f32 = 0.0088;
const FOOTER_DOT_H: f32 = 0.0050;
const FOOTER_GAP_HU: f32 = 0.0022;

// Steer bar row metrics (shared with unit tests to keep center tick stable across modes).
const STEER_LABEL_W_HU: f32 = 0.036;
const STEER_MODE_RESERVE_HU: f32 = 0.054;
const STEER_MODE_FONT_SIZE: f32 = 0.0082;
const STEER_MODE_DOT_H: f32 = 0.0046;
const STEER_MODE_GAP_HU: f32 = 0.0022;

// Route Mode DIST cell typography & padding (shared with unit tests).
const DIST_CELL_RIGHT_PAD_HU: f32 = 0.009;
const DIST_WP_FONT_SIZE: f32 = 0.0082;
const DIST_VAL_FONT_SIZE: f32 = 0.0185;
const DIST_UNIT_FONT_SIZE: f32 = 0.010;
const DIST_REM_FONT_SIZE: f32 = 0.0115;
const DIST_UNIT_GAP_HU: f32 = 0.0020;
const DIST_REM_GAP_HU: f32 = 0.0038;

// Compact-mode vertical band offsets relative to `lcd_y` (no-plot portrait head unit).
const COMPACT_DIV_HERO: f32 = 0.076;
const COMPACT_R1_Y: f32 = 0.080;
const COMPACT_DIV_MID_H: f32 = 0.1215;
const COMPACT_R2_Y: f32 = 0.124;
const COMPACT_DIV_CROSS_H: f32 = 0.084;
const COMPACT_DIV_SEC: f32 = 0.168;
const COMPACT_SEC_Y: f32 = 0.172;
const COMPACT_STEER_Y: f32 = 0.211;
const COMPACT_DIV_FOOT: f32 = 0.230;
const COMPACT_FOOT_Y: f32 = 0.236;

const MINIMAL_W_HU: f32 = 0.440;
const MINIMAL_H: f32 = 0.046;

const FONT_COND_BOLD: i32 = 2; // Bahnschrift Bold Condensed
const FONT_COND_SEMI: i32 = 3; // Bahnschrift SemiBold SemiCondensed

const ALIGN_LEFT: i32 = 0;
const ALIGN_CENTER: i32 = 1;
const ALIGN_RIGHT: i32 = 2;

// Global atomic handle registry for safe teardown in `__gtbikevi_unload`.
static BEZEL_LAYER: AtomicI32 = AtomicI32::new(0);
static PWR_TEX: [AtomicI32; 2] = [AtomicI32::new(-1), AtomicI32::new(-1)];
static ELEV_TEX: [AtomicI32; 2] = [AtomicI32::new(-1), AtomicI32::new(-1)];

/// Releases any cached ViceHook layer and chart textures allocated by the HUD.
/// Safe to call multiple times during unload/hot-reload.
pub fn release_registered_resources() {
    let layer = BEZEL_LAYER.swap(0, Ordering::SeqCst);
    if layer > 0 {
        unsafe { sys::layerFree(layer) };
    }
    for slot in &PWR_TEX {
        let tex = slot.swap(-1, Ordering::SeqCst);
        if tex >= 0 {
            unsafe { sys::releaseTexture(tex) };
        }
    }
    for slot in &ELEV_TEX {
        let tex = slot.swap(-1, Ordering::SeqCst);
        if tex >= 0 {
            unsafe { sys::releaseTexture(tex) };
        }
    }
}

pub fn sanitize_aspect(raw: f32) -> f32 {
    if raw.is_finite() && (MIN_ASPECT..=MAX_ASPECT).contains(&raw) {
        raw
    } else {
        REF_ASPECT
    }
}

#[inline]
fn hu_to_x(hu: f32, aspect: f32) -> f32 {
    hu / aspect
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HudLayout {
    pub aspect: f32,
    pub mode: u8,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub lcd_x: f32,
    pub lcd_y: f32,
    pub lcd_w: f32,
    pub lcd_h: f32,
    pub content_x: f32,
    pub content_w: f32,
    pub right_x: f32,
    pub col_mid_x: f32,
    pub chart_x: f32,
    pub chart_w: f32,
    pub chart_h: f32,
    pub pwr_chart_y: f32,
    pub elev_chart_y: f32,
    pub nub_w: f32,
}

impl HudLayout {
    pub fn compute(screen_aspect: f32, mode: u8) -> Self {
        let aspect = sanitize_aspect(screen_aspect);
        let right_margin = RIGHT_MARGIN_REF * REF_ASPECT / aspect;

        let (shell_w_hu, h, lcd_h) = match mode {
            hud_mode::COMPACT => (SHELL_W_HU, BROW_H + LCD_H_COMPACT + CHIN_H, LCD_H_COMPACT),
            hud_mode::MINIMAL => (MINIMAL_W_HU, MINIMAL_H, MINIMAL_H - 0.008),
            hud_mode::OFF => (0.0, 0.0, 0.0),
            _ => (SHELL_W_HU, BROW_H + LCD_H_FULL + CHIN_H, LCD_H_FULL),
        };

        let w = hu_to_x(shell_w_hu, aspect);
        let x = 1.0 - right_margin - w;
        let y = 1.0 - BOTTOM_MARGIN - h;

        let bezel_pad_x = hu_to_x(BEZEL_PAD_X_HU, aspect);
        let lcd_pad_x = hu_to_x(LCD_PAD_X_HU, aspect);

        let (lcd_x, lcd_y, lcd_w) = if mode == hud_mode::MINIMAL {
            (x + hu_to_x(0.004, aspect), y + 0.004, w - hu_to_x(0.008, aspect))
        } else {
            (x + bezel_pad_x, y + BROW_H, w - bezel_pad_x * 2.0)
        };

        let content_x = lcd_x + lcd_pad_x;
        let content_w = (lcd_w - lcd_pad_x * 2.0).max(0.0);
        let right_x = content_x + content_w;
        let col_mid_x = lcd_x + lcd_w * 0.5;

        let chart_w = hu_to_x(CHART_W_HU, aspect);
        let chart_x = lcd_x + (lcd_w - chart_w) * 0.5;
        let pwr_chart_y = lcd_y + FULL_PWR_CHART_Y;
        let elev_chart_y = lcd_y + FULL_ELEV_CHART_Y;

        Self {
            aspect,
            mode,
            x,
            y,
            w,
            h,
            lcd_x,
            lcd_y,
            lcd_w,
            lcd_h,
            content_x,
            content_w,
            right_x,
            col_mid_x,
            chart_x,
            chart_w,
            chart_h: CHART_H_NORM,
            pwr_chart_y,
            elev_chart_y,
            nub_w: hu_to_x(0.0045, aspect),
        }
    }

    #[cfg(test)]
    pub fn physical_aspect(&self) -> f32 {
        if self.h <= 0.0 {
            0.0
        } else {
            (self.w * self.aspect) / self.h
        }
    }
}

pub struct HudFrame<'a> {
    pub now: Instant,
    pub mode: u8,
    pub cmd: Option<CommandPacket>,
    pub route: Option<&'a RouteTarget>,
    pub smoothed_grade: f32,
    pub actual_speed_mps: f32,
    pub elev_m: f32,
    pub on_bike: bool,
    pub visible: bool,
    pub override_enabled: bool,
    pub autopilot: bool,
    pub bike_idx: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct BezelCacheKey {
    mode: u8,
    online: bool,
    quantized_aspect: i32,
}

pub struct HudRenderer {
    history: RideHistory,
    last_sample_at: Option<Instant>,
    charts_dirty: bool,
    bezel_layer: i32,
    bezel_key: Option<BezelCacheKey>,
    last_logged_aspect: Option<i32>,
    pwr_tex: [i32; 2],
    elev_tex: [i32; 2],
    pwr_active: usize,
    elev_active: usize,
    last_tex_attempt: Option<Instant>,
    pwr_buf: Vec<u32>,
    elev_buf: Vec<u32>,
}

impl Default for HudRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl HudRenderer {
    pub fn new() -> Self {
        Self {
            history: RideHistory::new(),
            last_sample_at: None,
            charts_dirty: true,
            bezel_layer: 0,
            bezel_key: None,
            last_logged_aspect: None,
            pwr_tex: [-1, -1],
            elev_tex: [-1, -1],
            pwr_active: 0,
            elev_active: 0,
            last_tex_attempt: None,
            pwr_buf: vec![0u32; CHART_PIXELS],
            elev_buf: vec![0u32; CHART_PIXELS],
        }
    }

    pub fn update_and_draw(&mut self, frame: &HudFrame<'_>) {
        // Record 1 Hz ride history even when the HUD is hidden so toggling back shows history.
        if let Some(cmd) = frame.cmd {
            if self.history.maybe_reset_for_elapsed(cmd.elapsed_s) {
                self.last_sample_at = None;
                self.charts_dirty = true;
            }
            let due = self
                .last_sample_at
                .is_none_or(|prev| frame.now.duration_since(prev) >= Duration::from_secs(1));
            if due {
                self.history.push(
                    HistorySample {
                        power_w: cmd.power_w,
                        hr_bpm: cmd.heart_rate_bpm,
                        elev_m: frame.elev_m,
                        grade_pct: frame.smoothed_grade,
                    },
                    frame.on_bike,
                );
                self.last_sample_at = Some(frame.now);
                self.charts_dirty = true;
            }
        }

        if !frame.visible || frame.mode == hud_mode::OFF {
            return;
        }

        let raw_aspect = GRAPHICS::_GET_ASPECT_RATIO();
        let layout = HudLayout::compute(raw_aspect, frame.mode);
        let quantized_aspect = (layout.aspect * 1000.0).round() as i32;
        if self.last_logged_aspect != Some(quantized_aspect) {
            self.last_logged_aspect = Some(quantized_aspect);
            vicehook::log(&format!(
                "GTBikeVI: HUD aspect raw={raw_aspect:.3} clamped={:.3}",
                layout.aspect
            ));
        }
        let online = frame.cmd.is_some();

        self.ensure_bezel_layer(&layout, online);
        if self.bezel_layer > 0 {
            unsafe { sys::layerDraw(self.bezel_layer, 0.0, 0.0) };
        }

        match frame.mode {
            hud_mode::MINIMAL => self.draw_minimal(&layout, frame),
            hud_mode::COMPACT => self.draw_head_unit(&layout, frame, false),
            _ => self.draw_head_unit(&layout, frame, true),
        }
    }

    fn ensure_bezel_layer(&mut self, layout: &HudLayout, online: bool) {
        let key = BezelCacheKey {
            mode: layout.mode,
            online,
            quantized_aspect: (layout.aspect * 1000.0).round() as i32,
        };
        if self.bezel_layer > 0 && self.bezel_key == Some(key) {
            return;
        }

        let layer = unsafe { sys::layerBegin(self.bezel_layer.max(0)) };
        if layer <= 0 {
            return;
        }
        self.bezel_layer = layer;
        BEZEL_LAYER.store(layer, Ordering::SeqCst);
        self.bezel_key = Some(key);

        if layout.mode == hud_mode::MINIMAL {
            record_minimal_bezel(layout, online);
        } else {
            record_head_unit_bezel(layout, online);
        }
        unsafe { sys::layerEnd() };
    }

    fn ensure_chart_textures(&mut self, now: Instant) -> bool {
        let all_ready = self.pwr_tex[0] >= 0
            && self.pwr_tex[1] >= 0
            && self.elev_tex[0] >= 0
            && self.elev_tex[1] >= 0;
        if all_ready {
            return true;
        }
        if let Some(prev) = self.last_tex_attempt {
            if now.duration_since(prev) < Duration::from_secs(1) {
                return false;
            }
        }
        self.last_tex_attempt = Some(now);

        let w = CHART_W as i32;
        let h = CHART_H as i32;
        for i in 0..2 {
            if self.pwr_tex[i] < 0 {
                let id = unsafe { sys::createTextureFromPixels(self.pwr_buf.as_ptr(), w, h) };
                if id >= 0 {
                    self.pwr_tex[i] = id;
                    PWR_TEX[i].store(id, Ordering::SeqCst);
                }
            }
            if self.elev_tex[i] < 0 {
                let id = unsafe { sys::createTextureFromPixels(self.elev_buf.as_ptr(), w, h) };
                if id >= 0 {
                    self.elev_tex[i] = id;
                    ELEV_TEX[i].store(id, Ordering::SeqCst);
                }
            }
        }
        self.charts_dirty = true;
        self.pwr_tex[0] >= 0
            && self.pwr_tex[1] >= 0
            && self.elev_tex[0] >= 0
            && self.elev_tex[1] >= 0
    }

    fn upload_charts_if_dirty(&mut self, ftp_w: f32, route: Option<&RouteTarget>) {
        if !self.charts_dirty {
            return;
        }
        render_power_hr_chart(&self.history, ftp_w, &mut self.pwr_buf);
        if let Some(rt) =
            route.filter(|r| r.active && r.upcoming_step_m > 0 && r.upcoming_elev_dm.len() >= 2)
        {
            self.history.render_elevation_with_upcoming(
                &mut self.elev_buf,
                &rt.upcoming_elev_dm,
                rt.upcoming_step_m,
                UPCOMING_WINDOW_M,
            );
        } else {
            render_elevation_grade_chart(&self.history, &mut self.elev_buf);
        }

        let w = CHART_W as i32;
        let h = CHART_H as i32;

        let pwr_next = self.pwr_active ^ 1;
        let pwr_id = self.pwr_tex[pwr_next];
        if pwr_id >= 0 {
            let ok = unsafe { sys::setTexturePixels(pwr_id, self.pwr_buf.as_ptr(), w, h) };
            if ok != 0 {
                self.pwr_active = pwr_next;
            }
        }

        let elev_next = self.elev_active ^ 1;
        let elev_id = self.elev_tex[elev_next];
        if elev_id >= 0 {
            let ok = unsafe { sys::setTexturePixels(elev_id, self.elev_buf.as_ptr(), w, h) };
            if ok != 0 {
                self.elev_active = elev_next;
            }
        }

        self.charts_dirty = false;
    }

    fn draw_head_unit(&mut self, layout: &HudLayout, frame: &HudFrame<'_>, full: bool) {
        // 1. Top 7 progressive FTP-zone LEDs
        let active_zone_idx = frame.cmd.and_then(|c| {
            if c.power_w.is_finite() && c.power_w > 0.5 {
                Some(classify_zone(c.power_w, c.ftp_w).idx)
            } else {
                None
            }
        });
        draw_top_leds(layout, active_zone_idx);

        let Some(cmd) = frame.cmd else {
            draw_offline_lcd(layout, frame.bike_idx);
            return;
        };

        let ftp = effective_ftp(cmd.ftp_w);
        let safe_power = if cmd.power_w.is_finite() {
            cmd.power_w.max(0.0)
        } else {
            0.0
        };
        let zone = classify_zone(safe_power, ftp);
        let has_power = safe_power > 0.5;
        let imperial = (cmd.flags & cmd_flags::IMPERIAL_UNITS) != 0;

        let speed_mps = if frame.on_bike && frame.override_enabled {
            frame.actual_speed_mps.max(0.0)
        } else {
            cmd.target_speed_mps.max(0.0)
        };
        let (speed_val, speed_unit, dist_val, dist_unit) = if imperial {
            (
                speed_mps * 2.236_936_3,
                "mph",
                cmd.distance_m.max(0.0) / 1609.344,
                "mi",
            )
        } else {
            (speed_mps * 3.6, "km/h", cmd.distance_m.max(0.0) / 1000.0, "km")
        };

        let col2_x = layout.col_mid_x + hu_to_x(0.009, layout.aspect);
        let pct_ftp = if has_power {
            (safe_power / ftp * 100.0).round() as i32
        } else {
            0
        };
        let has_weight = cmd.rider_weight_kg.is_finite() && cmd.rider_weight_kg > 0.0;
        let wkg_color = if has_weight && has_power {
            zone.rgba
        } else if has_weight {
            0x94A3_B8FF
        } else {
            0x6474_8BFF
        };
        let has_hr = cmd.heart_rate_bpm.is_finite() && cmd.heart_rate_bpm >= 1.0;

        if full {
            let mock_mode = (cmd.flags & cmd_flags::MOCK_MODE) != 0;
            let trainer_ok = (cmd.flags & cmd_flags::TRAINER_OK) != 0;
            // Band 1: Effort (POWER + zone left / HEART right, colocated W/kg | % FTP caption)
            let y_hero = layout.lcd_y + FULL_HERO_HDR_Y;
            draw_text_font("POWER", layout.content_x, y_hero, 0.0095, 0x6474_8BFF, ALIGN_LEFT, FONT_COND_SEMI);
            let label_tag_x = layout.content_x + hu_to_x(0.036, layout.aspect);
            let zone_tag = if has_power { zone.tag } else { "IDLE" };
            let zone_col = if has_power { zone.rgba } else { 0x6474_8BFF };
            draw_text_font(zone_tag, label_tag_x, y_hero, 0.0095, zone_col, ALIGN_LEFT, FONT_COND_BOLD);
            draw_power_status_badge(
                label_tag_x + measure_text(zone_tag, 0.0095, FONT_COND_BOLD, layout.aspect) + hu_to_x(0.007, layout.aspect),
                y_hero,
                layout.aspect,
                trainer_ok,
                mock_mode,
            );
            draw_text_font("HEART", layout.right_x, y_hero, 0.0095, 0x6474_8BFF, ALIGN_RIGHT, FONT_COND_SEMI);

            let watts_str = format!("{safe_power:.0}");
            let watts_size = FULL_HERO_WATTS_SIZE;
            let watts_y = layout.lcd_y + FULL_HERO_VAL_Y;
            draw_text_font(&watts_str, layout.content_x, watts_y, watts_size, 0xF8FA_FCFF, ALIGN_LEFT, FONT_COND_BOLD);
            let watts_w = measure_text(&watts_str, watts_size, FONT_COND_BOLD, layout.aspect);
            draw_text_font(
                "W",
                layout.content_x + watts_w + hu_to_x(0.0045, layout.aspect),
                watts_y + (watts_size - 0.0135) * 0.92,
                0.0135,
                0x94A3_B8FF,
                ALIGN_LEFT,
                FONT_COND_SEMI,
            );

            // Right-aligned live coral HR directly beneath HEART and above its coral chart trace.
            // Quiet-dark rule: no dot when live; blue dot when MOCK_MODE; muted dot when offline.
            let hr_y = watts_y + 0.0055;
            let hr_val_size = 0.0245;
            let hr_unit = "bpm";
            let hr_unit_size = 0.010;
            let hr_gap = hu_to_x(0.0028, layout.aspect);
            draw_text_font(
                hr_unit,
                layout.right_x,
                hr_y + (hr_val_size - hr_unit_size) * 0.88,
                hr_unit_size,
                0x94A3_B8FF,
                ALIGN_RIGHT,
                FONT_COND_SEMI,
            );
            let hr_unit_w = measure_text(hr_unit, hr_unit_size, FONT_COND_SEMI, layout.aspect);
            let hr_val_str = if has_hr {
                format!("{:.0}", cmd.heart_rate_bpm)
            } else {
                "--".to_string()
            };
            let hr_val_right = layout.right_x - hr_unit_w - hr_gap;
            draw_text_font(
                &hr_val_str,
                hr_val_right,
                hr_y,
                hr_val_size,
                if has_hr { 0xFDA4_AFFF } else { 0x6474_8BFF },
                ALIGN_RIGHT,
                FONT_COND_BOLD,
            );
            let hr_dot_col = if mock_mode {
                Some(0x38BD_F8FF)
            } else if !has_hr {
                Some(0x4755_69FF)
            } else {
                None
            };
            if let Some(dot_col) = hr_dot_col {
                let hr_val_w = measure_text(&hr_val_str, hr_val_size, FONT_COND_BOLD, layout.aspect);
                let hr_dot_h = 0.0052;
                let hr_dot_w = hu_to_x(hr_dot_h, layout.aspect);
                draw_rounded(
                    hr_val_right - hr_val_w - hr_gap - hr_dot_w,
                    hr_y + hr_val_size * 0.62 - hr_dot_h * 0.5,
                    hr_dot_w,
                    hr_dot_h,
                    dot_col,
                    dot_col,
                    hr_dot_h * 0.5,
                    0.0,
                );
            }

            let y_pwr_cap = layout.lcd_y + FULL_PWR_CAP_Y;
            let wkg_val = if has_weight {
                format!("{:.2}", safe_power / cmd.rider_weight_kg)
            } else {
                "--".to_string()
            };
            draw_text_font(
                &format!("{wkg_val} W/kg | {pct_ftp}% FTP"),
                layout.content_x,
                y_pwr_cap,
                FULL_PWR_CAP_FONT_SIZE,
                0x94A3_B8FF,
                ALIGN_LEFT,
                FONT_COND_SEMI,
            );
            draw_text_font(
                &format!("FTP {ftp:.0}W"),
                layout.right_x,
                y_pwr_cap,
                FULL_PWR_CAP_RIGHT_SIZE,
                0x6474_8BFF,
                ALIGN_RIGHT,
                FONT_COND_SEMI,
            );

            // Band 2: 2×2 Riding Stats (zero duplicated Power / HR / Grade)
            let y_r1 = layout.lcd_y + FULL_R1_Y;
            let y_r2 = layout.lcd_y + FULL_R2_Y;
            draw_metric_cell(
                layout.content_x,
                y_r1,
                layout.aspect,
                "SPEED",
                &format!("{speed_val:.1}"),
                speed_unit,
                0xF8FA_FCFF,
            );
            draw_metric_cell(
                col2_x,
                y_r1,
                layout.aspect,
                "CADENCE",
                &format!("{:.0}", cmd.cadence_rpm.max(0.0)),
                "rpm",
                0xF8FA_FCFF,
            );
            if let Some(rt) = frame.route.filter(|r| r.active) {
                draw_route_dist_cell(
                    layout,
                    y_r2 + 0.002,
                    y_r2 + 0.0155,
                    layout.lcd_y + FULL_DIV_B2_MID_H,
                    layout.lcd_y + FULL_DIV_B2_B3,
                    rt,
                    imperial,
                );
            } else {
                draw_metric_cell(
                    layout.content_x,
                    y_r2,
                    layout.aspect,
                    "DIST",
                    &format!("{dist_val:.2}"),
                    dist_unit,
                    0xE2E8_F0FF,
                );
            }
            draw_metric_cell(
                col2_x,
                y_r2,
                layout.aspect,
                "TIME",
                &format_duration(cmd.elapsed_s),
                "",
                0xE2E8_F0FF,
            );

            // Band 3: Terrain (single authoritative Grade + cumulative Climb above profile)
            let y_terr_hdr = layout.lcd_y + FULL_TERR_HDR_Y;
            let grade_val_y = y_terr_hdr + 0.001;
            let grade_val_size = 0.0215;
            let climb_val_size = 0.016;
            let terr_lbl_size = 0.009;
            let terr_lbl_y = grade_val_y + (grade_val_size - terr_lbl_size) * 0.90;
            let climb_val_y = grade_val_y + (grade_val_size - climb_val_size) * 0.90;
            let terr_gap = hu_to_x(0.0045, layout.aspect);

            draw_text_font(
                "GRADE",
                layout.content_x,
                terr_lbl_y,
                terr_lbl_size,
                0x6474_8BFF,
                ALIGN_LEFT,
                FONT_COND_SEMI,
            );
            let grade_lbl_w = measure_text("GRADE", terr_lbl_size, FONT_COND_SEMI, layout.aspect);
            draw_text_font(
                &format!("{:+.1}%", frame.smoothed_grade),
                layout.content_x + grade_lbl_w + terr_gap,
                grade_val_y,
                grade_val_size,
                grade_color_rgba(frame.smoothed_grade),
                ALIGN_LEFT,
                FONT_COND_BOLD,
            );

            let (climb_val, climb_unit) = if imperial {
                (self.history.elev_gain_m() * 3.280_84, "ft")
            } else {
                (self.history.elev_gain_m(), "m")
            };
            let climb_str = format!("+{climb_val:.0}{climb_unit}");
            draw_text_font(
                &climb_str,
                layout.right_x,
                climb_val_y,
                climb_val_size,
                0xCBD5_E1FF,
                ALIGN_RIGHT,
                FONT_COND_BOLD,
            );
            let climb_w = measure_text(&climb_str, climb_val_size, FONT_COND_BOLD, layout.aspect);
            draw_text_font(
                "CLIMB",
                layout.right_x - climb_w - terr_gap,
                terr_lbl_y,
                terr_lbl_size,
                0x6474_8BFF,
                ALIGN_RIGHT,
                FONT_COND_SEMI,
            );

            if self.ensure_chart_textures(frame.now) {
                self.upload_charts_if_dirty(ftp, frame.route);
                let pwr_id = self.pwr_tex[self.pwr_active];
                let elev_id = self.elev_tex[self.elev_active];
                if pwr_id >= 0 {
                    unsafe {
                        sys::drawImage(
                            pwr_id,
                            layout.chart_x,
                            layout.pwr_chart_y,
                            layout.chart_w,
                            layout.chart_h,
                            1.0,
                        );
                    }
                }
                if elev_id >= 0 {
                    unsafe {
                        sys::drawImage(
                            elev_id,
                            layout.chart_x,
                            layout.elev_chart_y,
                            layout.chart_w,
                            layout.chart_h,
                            1.0,
                        );
                    }
                }
                // Crisp inner chart border hairlines
                draw_rounded(
                    layout.chart_x,
                    layout.pwr_chart_y,
                    layout.chart_w,
                    layout.chart_h,
                    0xFFFF_FF1E,
                    0xFFFF_FF1E,
                    0.002,
                    0.001,
                );
                draw_rounded(
                    layout.chart_x,
                    layout.elev_chart_y,
                    layout.chart_w,
                    layout.chart_h,
                    0xFFFF_FF1E,
                    0xFFFF_FF1E,
                    0.002,
                    0.001,
                );
            }

            // Band 4: Steer / Brake bar + Status Footer
            draw_steer_bar(layout, layout.lcd_y + FULL_STEER_Y, cmd, frame.autopilot);
            draw_status_footer(
                layout,
                layout.lcd_y + FULL_FOOT_Y,
                cmd,
                frame.override_enabled,
            );
        } else {
            let mock_mode = (cmd.flags & cmd_flags::MOCK_MODE) != 0;
            let trainer_ok = (cmd.flags & cmd_flags::TRAINER_OK) != 0;
            // Compact mode: no-plot portrait head unit (each metric appears exactly once)
            let y_hero = layout.lcd_y + 0.008;
            draw_text_font("POWER", layout.content_x, y_hero, 0.0095, 0x6474_8BFF, ALIGN_LEFT, FONT_COND_SEMI);
            let label_tag_x = layout.content_x + hu_to_x(0.036, layout.aspect);
            let zone_tag = if has_power { zone.tag } else { "IDLE" };
            let zone_col = if has_power { zone.rgba } else { 0x6474_8BFF };
            draw_text_font(zone_tag, label_tag_x, y_hero, 0.0095, zone_col, ALIGN_LEFT, FONT_COND_BOLD);
            draw_power_status_badge(
                label_tag_x + measure_text(zone_tag, 0.0095, FONT_COND_BOLD, layout.aspect) + hu_to_x(0.007, layout.aspect),
                y_hero,
                layout.aspect,
                trainer_ok,
                mock_mode,
            );
            draw_text_font("W/KG", layout.right_x, y_hero, 0.0095, 0x6474_8BFF, ALIGN_RIGHT, FONT_COND_SEMI);

            let watts_str = format!("{safe_power:.0}");
            let watts_size = 0.044;
            let watts_y = y_hero + 0.013;
            draw_text_font(&watts_str, layout.content_x, watts_y, watts_size, 0xF8FA_FCFF, ALIGN_LEFT, FONT_COND_BOLD);
            let watts_w = measure_text(&watts_str, watts_size, FONT_COND_BOLD, layout.aspect);
            draw_text_font(
                "W",
                layout.content_x + watts_w + hu_to_x(0.003, layout.aspect),
                watts_y + 0.022,
                0.015,
                0x94A3_B8FF,
                ALIGN_LEFT,
                FONT_COND_SEMI,
            );

            let wkg_str = if has_weight {
                format!("{:.2}", safe_power / cmd.rider_weight_kg)
            } else {
                "--".to_string()
            };
            draw_text_font(&wkg_str, layout.right_x, y_hero + 0.014, 0.029, wkg_color, ALIGN_RIGHT, FONT_COND_BOLD);

            draw_text_font(
                &format!("{pct_ftp}% FTP"),
                layout.right_x,
                y_hero + 0.047,
                0.010,
                0x94A3_B8FF,
                ALIGN_RIGHT,
                FONT_COND_SEMI,
            );

            let y_r1 = layout.lcd_y + COMPACT_R1_Y;
            let y_r2 = layout.lcd_y + COMPACT_R2_Y;
            draw_metric_cell(
                layout.content_x,
                y_r1,
                layout.aspect,
                "SPEED",
                &format!("{speed_val:.1}"),
                speed_unit,
                0xF8FA_FCFF,
            );
            draw_metric_cell(
                col2_x,
                y_r1,
                layout.aspect,
                "GRADE",
                &format!("{:+.1}%", frame.smoothed_grade),
                "",
                grade_color_rgba(frame.smoothed_grade),
            );
            draw_metric_cell(
                layout.content_x,
                y_r2,
                layout.aspect,
                "CADENCE",
                &format!("{:.0}", cmd.cadence_rpm.max(0.0)),
                "rpm",
                0xF8FA_FCFF,
            );
            if has_hr {
                draw_metric_cell(
                    col2_x,
                    y_r2,
                    layout.aspect,
                    "HEART",
                    &format!("{:.0}", cmd.heart_rate_bpm),
                    "bpm",
                    0xFDA4_AFFF,
                );
            } else {
                draw_metric_cell(col2_x, y_r2, layout.aspect, "HEART", "--", "bpm", 0x6474_8BFF);
            }
            let compact_hr_dot = if mock_mode {
                Some(0x38BD_F8FF)
            } else if !has_hr {
                Some(0x4755_69FF)
            } else {
                None
            };
            if let Some(dot_col) = compact_hr_dot {
                let dot_h = 0.0046;
                let dot_w = hu_to_x(dot_h, layout.aspect);
                let heart_w = measure_text("HEART", 0.009, FONT_COND_SEMI, layout.aspect);
                draw_rounded(
                    col2_x + heart_w + hu_to_x(0.003, layout.aspect),
                    y_r2 + 0.002 + 0.009 * 0.62 - dot_h * 0.5,
                    dot_w,
                    dot_h,
                    dot_col,
                    dot_col,
                    dot_h * 0.5,
                    0.0,
                );
            }

            let y_sec = layout.lcd_y + COMPACT_SEC_Y;
            if let Some(rt) = frame.route.filter(|r| r.active) {
                draw_route_dist_cell(
                    layout,
                    y_sec,
                    y_sec + 0.012,
                    layout.lcd_y + COMPACT_DIV_SEC,
                    layout.lcd_y + COMPACT_STEER_Y - 0.004,
                    rt,
                    imperial,
                );
            } else {
                draw_text_font("DIST", layout.content_x, y_sec, 0.009, 0x6474_8BFF, ALIGN_LEFT, FONT_COND_SEMI);
                draw_text_font(
                    &format!("{dist_val:.2} {dist_unit}"),
                    layout.content_x,
                    y_sec + 0.011,
                    0.0185,
                    0xE2E8_F0FF,
                    ALIGN_LEFT,
                    FONT_COND_BOLD,
                );
            }
            draw_text_font("TIME", col2_x, y_sec, 0.009, 0x6474_8BFF, ALIGN_LEFT, FONT_COND_SEMI);
            draw_text_font(
                &format_duration(cmd.elapsed_s),
                col2_x,
                y_sec + 0.011,
                0.0185,
                0xE2E8_F0FF,
                ALIGN_LEFT,
                FONT_COND_BOLD,
            );

            draw_steer_bar(layout, layout.lcd_y + COMPACT_STEER_Y, cmd, frame.autopilot);
            draw_status_footer(
                layout,
                layout.lcd_y + COMPACT_FOOT_Y,
                cmd,
                frame.override_enabled,
            );
        }
    }

    fn draw_minimal(&self, layout: &HudLayout, frame: &HudFrame<'_>) {
        let dot_sz_h = 0.011;
        let dot_sz_w = hu_to_x(dot_sz_h, layout.aspect);
        let dot_x = layout.lcd_x + hu_to_x(0.013, layout.aspect);
        let dot_y = layout.y + (layout.h - dot_sz_h) * 0.5;
        let text_y = layout.y + (layout.h - 0.017) * 0.5;

        let Some(cmd) = frame.cmd else {
            draw_rounded(dot_x, dot_y, dot_sz_w, dot_sz_h, 0x6474_8BFF, 0x6474_8BFF, dot_sz_h * 0.5, 0.0);
            let model = BIKE_MODELS[frame.bike_idx.min(BIKE_MODELS.len() - 1)];
            draw_text_font(
                &format!("OFFLINE  |  F11 {model}"),
                dot_x + dot_sz_w + hu_to_x(0.010, layout.aspect),
                text_y,
                0.0155,
                0x94A3_B8FF,
                ALIGN_LEFT,
                FONT_COND_BOLD,
            );
            return;
        };

        let safe_power = if cmd.power_w.is_finite() {
            cmd.power_w.max(0.0)
        } else {
            0.0
        };
        let zone = classify_zone(safe_power, cmd.ftp_w);
        let has_power = safe_power > 0.5;
        let dot_color = if has_power { zone.rgba } else { 0x6474_8BFF };
        draw_rounded(dot_x, dot_y, dot_sz_w, dot_sz_h, dot_color, dot_color, dot_sz_h * 0.5, 0.0);

        let wkg = if cmd.rider_weight_kg.is_finite() && cmd.rider_weight_kg > 0.0 {
            format!("{:.2} W/kg", safe_power / cmd.rider_weight_kg)
        } else {
            "-- W/kg".to_string()
        };
        let speed_mps = if frame.on_bike && frame.override_enabled {
            frame.actual_speed_mps.max(0.0)
        } else {
            cmd.target_speed_mps.max(0.0)
        };
        let speed_str = if (cmd.flags & cmd_flags::IMPERIAL_UNITS) != 0 {
            format!("{:.1} mph", speed_mps * 2.236_936_3)
        } else {
            format!("{:.1} km/h", speed_mps * 3.6)
        };
        let has_hr = cmd.heart_rate_bpm.is_finite() && cmd.heart_rate_bpm >= 1.0;
        let hr_str = if has_hr {
            format!("{:.0} bpm", cmd.heart_rate_bpm)
        } else {
            "-- bpm".to_string()
        };

        let mut cx = dot_x + dot_sz_w + hu_to_x(0.010, layout.aspect);
        let p_str = format!("{safe_power:.0} W");
        draw_text_font(&p_str, cx, text_y, 0.017, 0xF8FA_FCFF, ALIGN_LEFT, FONT_COND_BOLD);
        cx += hu_to_x(0.068, layout.aspect);

        draw_text_font(&wkg, cx, text_y + 0.001, 0.0145, dot_color, ALIGN_LEFT, FONT_COND_BOLD);
        cx += hu_to_x(0.088, layout.aspect);

        draw_text_font(&speed_str, cx, text_y + 0.001, 0.0145, 0xE2E8_F0FF, ALIGN_LEFT, FONT_COND_SEMI);
        cx += hu_to_x(0.088, layout.aspect);

        draw_text_font(
            &format!("{:+.1}%", frame.smoothed_grade),
            cx,
            text_y + 0.001,
            0.0145,
            grade_color_rgba(frame.smoothed_grade),
            ALIGN_LEFT,
            FONT_COND_BOLD,
        );
        draw_text_font(
            &hr_str,
            layout.lcd_x + layout.lcd_w - hu_to_x(0.014, layout.aspect),
            text_y + 0.001,
            0.0145,
            if has_hr { 0xFDA4_AFFF } else { 0x6474_8BFF },
            ALIGN_RIGHT,
            FONT_COND_SEMI,
        );
    }
}

fn record_head_unit_bezel(layout: &HudLayout, online: bool) {
    // Soft offset drop shadow
    draw_rounded(
        layout.x + hu_to_x(0.004, layout.aspect),
        layout.y + 0.005,
        layout.w,
        layout.h,
        0x0000_0066,
        0x0000_0066,
        0.018,
        0.0,
    );

    // 3 rubberized side button nubs protruding from the dark hardware shell
    let nub_col = 0x1A1F_28FF;
    let nub_rim = 0xFFFF_FF18;
    // Left power / page button
    draw_rounded(
        layout.x - layout.nub_w * 0.72,
        layout.y + 0.072,
        layout.nub_w,
        0.044,
        nub_col,
        0x1115_1CFF,
        0.003,
        0.0,
    );
    draw_rounded(
        layout.x - layout.nub_w * 0.72,
        layout.y + 0.072,
        layout.nub_w,
        0.044,
        nub_rim,
        nub_rim,
        0.003,
        0.001,
    );
    // Right up / down buttons
    for offset_y in [0.068f32, 0.124f32] {
        draw_rounded(
            layout.x + layout.w - layout.nub_w * 0.28,
            layout.y + offset_y,
            layout.nub_w,
            0.038,
            nub_col,
            0x1115_1CFF,
            0.003,
            0.0,
        );
        draw_rounded(
            layout.x + layout.w - layout.nub_w * 0.28,
            layout.y + offset_y,
            layout.nub_w,
            0.038,
            nub_rim,
            nub_rim,
            0.003,
            0.001,
        );
    }

    // Matte chamfered portrait hardware body + metallic bevel outline
    draw_rounded(
        layout.x,
        layout.y,
        layout.w,
        layout.h,
        0x2127_31F5,
        0x1216_1DF5,
        0.017,
        0.0,
    );
    draw_rounded(
        layout.x,
        layout.y,
        layout.w,
        layout.h,
        if online { 0x6474_8B66 } else { 0x4755_6944 },
        0x0F17_2A88,
        0.017,
        0.0016,
    );

    // Recessed dark LCD glass cutout + inner hairline rim
    draw_rounded(
        layout.lcd_x,
        layout.lcd_y,
        layout.lcd_w,
        layout.lcd_h,
        0x0A0E_14FA,
        0x0A0E_14FA,
        0.008,
        0.0,
    );
    draw_rounded(
        layout.lcd_x,
        layout.lcd_y,
        layout.lcd_w,
        layout.lcd_h,
        0xFFFF_FF1A,
        0xFFFF_FF1A,
        0.008,
        0.0011,
    );

    if online {
        let div_col = 0xFFFF_FF16;
        let line_h = 0.0011;
        let line_w = hu_to_x(0.0011, layout.aspect);
        if layout.mode == hud_mode::FULL {
            // Band 1 (Effort + Power/HR chart) -> Band 2 (2x2 riding stats)
            unsafe {
                sys::drawRect(
                    layout.content_x,
                    layout.lcd_y + FULL_DIV_B1_B2,
                    layout.content_w,
                    line_h,
                    div_col,
                );
            }
            // Band 2 2x2 grid crosshair (SPEED | CADENCE / DIST | TIME)
            unsafe {
                sys::drawRect(
                    layout.content_x,
                    layout.lcd_y + FULL_DIV_B2_MID_H,
                    layout.content_w,
                    line_h,
                    div_col,
                );
            }
            unsafe {
                sys::drawRect(
                    layout.col_mid_x - line_w * 0.5,
                    layout.lcd_y + FULL_R1_Y,
                    line_w,
                    FULL_DIV_B2_CROSS_H,
                    div_col,
                );
            }
            // Band 2 -> Band 3 (Terrain + Elevation/Grade chart)
            unsafe {
                sys::drawRect(
                    layout.content_x,
                    layout.lcd_y + FULL_DIV_B2_B3,
                    layout.content_w,
                    line_h,
                    div_col,
                );
            }
            // Band 3 -> Band 4 (Steer/Brake + status footer)
            unsafe {
                sys::drawRect(
                    layout.content_x,
                    layout.lcd_y + FULL_DIV_B3_B4,
                    layout.content_w,
                    line_h,
                    div_col,
                );
            }
        } else {
            // Compact hero power divider
            unsafe {
                sys::drawRect(
                    layout.content_x,
                    layout.lcd_y + COMPACT_DIV_HERO,
                    layout.content_w,
                    line_h,
                    div_col,
                );
            }
            // Compact 2x2 grid crosshair (SPEED | GRADE / CADENCE | HEART)
            unsafe {
                sys::drawRect(
                    layout.content_x,
                    layout.lcd_y + COMPACT_DIV_MID_H,
                    layout.content_w,
                    line_h,
                    div_col,
                );
            }
            unsafe {
                sys::drawRect(
                    layout.col_mid_x - line_w * 0.5,
                    layout.lcd_y + COMPACT_R1_Y,
                    line_w,
                    COMPACT_DIV_CROSS_H,
                    div_col,
                );
            }
            // Compact secondary dist/time divider
            unsafe {
                sys::drawRect(
                    layout.content_x,
                    layout.lcd_y + COMPACT_DIV_SEC,
                    layout.content_w,
                    line_h,
                    div_col,
                );
            }
            // Compact footer divider
            unsafe {
                sys::drawRect(
                    layout.content_x,
                    layout.lcd_y + COMPACT_DIV_FOOT,
                    layout.content_w,
                    line_h,
                    div_col,
                );
            }
        }
    }

    // Subtle deadpan etched chin wordmark centered below the LCD
    let chin_center_x = layout.x + layout.w * 0.5;
    let chin_y = layout.lcd_y + layout.lcd_h + 0.0065;
    draw_text_font(
        "WAHUU",
        chin_center_x,
        chin_y,
        0.014,
        0x6474_8BCC,
        ALIGN_CENTER,
        FONT_COND_BOLD,
    );
}

fn record_minimal_bezel(layout: &HudLayout, online: bool) {
    draw_rounded(
        layout.x + hu_to_x(0.003, layout.aspect),
        layout.y + 0.004,
        layout.w,
        layout.h,
        0x0000_0055,
        0x0000_0055,
        layout.h * 0.5,
        0.0,
    );
    draw_rounded(
        layout.x,
        layout.y,
        layout.w,
        layout.h,
        0x1B21_2BF0,
        0x0C10_17F2,
        layout.h * 0.5,
        0.0,
    );
    draw_rounded(
        layout.x,
        layout.y,
        layout.w,
        layout.h,
        if online { 0x6474_8B55 } else { 0x4755_6940 },
        0xFFFF_FF18,
        layout.h * 0.5,
        0.0014,
    );
}

fn draw_top_leds(layout: &HudLayout, active_zone_idx: Option<usize>) {
    let palette = zone_palette();
    let count = palette.len();
    let gap = hu_to_x(0.006, layout.aspect);
    let led_w = (layout.lcd_w - gap * (count - 1) as f32) / count as f32;
    let led_h = 0.0078;
    let led_y = layout.y + 0.011;
    let radius = led_h * 0.45;

    for (i, z) in palette.iter().enumerate() {
        let lx = layout.lcd_x + i as f32 * (led_w + gap);
        let lit = active_zone_idx.is_some_and(|idx| i <= idx);
        if lit {
            let halo = (z.rgba & 0xFFFF_FF00) | 0x44;
            let pad_x = hu_to_x(0.0022, layout.aspect);
            let pad_y = 0.0026;
            draw_rounded(
                lx - pad_x,
                led_y - pad_y,
                led_w + pad_x * 2.0,
                led_h + pad_y * 2.0,
                halo,
                halo,
                radius + pad_y * 0.6,
                0.0,
            );
            draw_rounded(lx, led_y, led_w, led_h, z.rgba, z.rgba, radius, 0.0);
        } else {
            draw_rounded(lx, led_y, led_w, led_h, 0xFFFF_FF1A, 0xFFFF_FF1A, radius, 0.0);
        }
    }
}

fn draw_offline_lcd(layout: &HudLayout, bike_idx: usize) {
    let cx = layout.lcd_x + layout.lcd_w * 0.5;
    let mid_y = layout.lcd_y + layout.lcd_h * 0.36;
    let model = BIKE_MODELS[bike_idx.min(BIKE_MODELS.len() - 1)];

    draw_text_font(
        "BRIDGE OFFLINE",
        cx,
        mid_y,
        0.020,
        0xF871_71FF,
        ALIGN_CENTER,
        FONT_COND_BOLD,
    );
    draw_text_font(
        "Start gtbikevi-bridge.exe",
        cx,
        mid_y + 0.028,
        0.013,
        0x94A3_B8FF,
        ALIGN_CENTER,
        FONT_COND_SEMI,
    );
    draw_text_font(
        &format!("F11 {model}  |  [ Model"),
        cx,
        mid_y + 0.056,
        0.0115,
        0x6474_8BFF,
        ALIGN_CENTER,
        FONT_COND_SEMI,
    );
    draw_text_font(
        "\\ Cycle HUD  |  ] Auto",
        cx,
        mid_y + 0.074,
        0.0115,
        0x6474_8BFF,
        ALIGN_CENTER,
        FONT_COND_SEMI,
    );
}

fn draw_metric_cell(x: f32, y: f32, aspect: f32, label: &str, value: &str, unit: &str, value_rgba: u32) {
    draw_text_font(label, x, y + 0.002, 0.009, 0x6474_8BFF, ALIGN_LEFT, FONT_COND_SEMI);
    let val_y = y + 0.013;
    let val_size = 0.0245;
    let unit_size = 0.0105;
    draw_text_font(value, x, val_y, val_size, value_rgba, ALIGN_LEFT, FONT_COND_BOLD);
    if !unit.is_empty() {
        let vw = measure_text(value, val_size, FONT_COND_BOLD, aspect);
        draw_text_font(
            unit,
            x + vw + hu_to_x(0.0028, aspect),
            val_y + (val_size - unit_size) * 0.88,
            unit_size,
            0x94A3_B8FF,
            ALIGN_LEFT,
            FONT_COND_SEMI,
        );
    }
}

#[derive(Debug, Clone, PartialEq)]
struct RouteDistDisplay {
    done_text: String,
    unit_text: &'static str,
    rem_text: String,
    wp_text: String,
    progress: f32,
}

pub fn route_progress(rt: &RouteTarget) -> f32 {
    if !rt.total_distance_m.is_finite() || rt.total_distance_m <= 1.0 || !rt.distance_done_m.is_finite()
    {
        return 0.0;
    }
    (rt.distance_done_m / rt.total_distance_m).clamp(0.0, 1.0)
}

fn format_route_dist(rt: &RouteTarget, imperial: bool) -> RouteDistDisplay {
    let done_m = if rt.distance_done_m.is_finite() {
        rt.distance_done_m.max(0.0)
    } else {
        0.0
    };
    let rem_m = if rt.distance_remaining_m.is_finite() {
        rt.distance_remaining_m.max(0.0)
    } else if rt.total_distance_m.is_finite() {
        (rt.total_distance_m - done_m).max(0.0)
    } else {
        0.0
    };
    let (divisor, unit_text) = if imperial {
        (1609.344, "mi")
    } else {
        (1000.0, "km")
    };
    let done_val = done_m / divisor;
    let rem_val = rem_m / divisor;
    let rem_text = if rem_val < 0.05 {
        "0.0".to_string()
    } else {
        format!("-{rem_val:.1}")
    };
    let wp_text = if rt.wp_total > 0 {
        let wp_cur = rt.wp_index.saturating_add(1).min(rt.wp_total);
        if rt.loop_route {
            format!("WP {wp_cur}/{} LP", rt.wp_total)
        } else {
            format!("WP {wp_cur}/{}", rt.wp_total)
        }
    } else if rt.loop_route {
        "LOOP".to_string()
    } else {
        String::new()
    };

    RouteDistDisplay {
        done_text: format!("{done_val:.1}"),
        unit_text,
        rem_text,
        wp_text,
        progress: route_progress(rt),
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_route_dist_sparkline(
    cell_x: f32,
    cell_w: f32,
    cell_top: f32,
    cell_bot: f32,
    aspect: f32,
    rt: &RouteTarget,
    progress: f32,
) {
    if cell_w <= 0.0 || cell_bot <= cell_top {
        return;
    }
    let inner_bot = cell_bot - 0.002;
    let max_bar_h = ((cell_bot - cell_top) * 0.60).max(0.004);

    if rt.profile_samples.len() >= 2 {
        let n = rt.profile_samples.len().min(24);
        let gap = hu_to_x(0.0008, aspect);
        let bar_w = ((cell_w - gap * (n - 1) as f32) / n as f32).max(hu_to_x(0.001, aspect));
        let cap_h: f32 = 0.0015;
        for i in 0..n {
            let idx = if n == rt.profile_samples.len() {
                i
            } else {
                i * (rt.profile_samples.len() - 1) / (n - 1)
            };
            let norm = (rt.profile_samples[idx] as f32 / 255.0).clamp(0.0, 1.0);
            let bar_h = max_bar_h * (0.18 + 0.82 * norm);
            let bar_x = cell_x + i as f32 * (bar_w + gap);
            let bar_y = inner_bot - bar_h;
            let col_frac = (i as f32 + 0.5) / n as f32;
            let (fill_col, cap_col) = if col_frac <= progress {
                (0x38BD_F830, 0x38BD_F870)
            } else {
                (0x94A3_B81C, 0x94A3_B83A)
            };
            unsafe {
                sys::drawRect(bar_x, bar_y, bar_w, bar_h, fill_col);
                sys::drawRect(bar_x, bar_y, bar_w, cap_h.min(bar_h), cap_col);
            }
        }
    } else {
        let fill_w = cell_w * progress;
        let line_h = 0.0016;
        if fill_w > 0.0 {
            unsafe {
                sys::drawRect(
                    cell_x,
                    inner_bot - max_bar_h,
                    fill_w,
                    max_bar_h,
                    0x38BD_F828,
                );
            }
        }
        unsafe {
            sys::drawRect(cell_x, inner_bot - line_h, cell_w, line_h, 0x94A3_B824);
            if fill_w > 0.0 {
                sys::drawRect(cell_x, inner_bot - line_h, fill_w, line_h, 0x38BD_F8B0);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_route_dist_cell(
    layout: &HudLayout,
    y_hdr: f32,
    y_val: f32,
    cell_top: f32,
    cell_bot: f32,
    rt: &RouteTarget,
    imperial: bool,
) {
    let display = format_route_dist(rt, imperial);
    let spark_x = layout.content_x - hu_to_x(0.005, layout.aspect);
    let spark_right = layout.col_mid_x - hu_to_x(0.003, layout.aspect);
    draw_route_dist_sparkline(
        spark_x,
        (spark_right - spark_x).max(0.0),
        cell_top,
        cell_bot,
        layout.aspect,
        rt,
        display.progress,
    );

    let cell_right = layout.col_mid_x - hu_to_x(DIST_CELL_RIGHT_PAD_HU, layout.aspect);
    draw_text_font(
        "DIST",
        layout.content_x,
        y_hdr,
        0.009,
        0x6474_8BFF,
        ALIGN_LEFT,
        FONT_COND_SEMI,
    );
    if !display.wp_text.is_empty() {
        draw_text_font(
            &display.wp_text,
            cell_right,
            y_hdr + 0.0005,
            DIST_WP_FONT_SIZE,
            0x7DD3_FCFF,
            ALIGN_RIGHT,
            FONT_COND_BOLD,
        );
    }

    let mut cx = layout.content_x;
    draw_text_font(
        &display.done_text,
        cx,
        y_val,
        DIST_VAL_FONT_SIZE,
        0xF8FA_FCFF,
        ALIGN_LEFT,
        FONT_COND_BOLD,
    );
    cx += measure_text(&display.done_text, DIST_VAL_FONT_SIZE, FONT_COND_BOLD, layout.aspect)
        + hu_to_x(DIST_UNIT_GAP_HU, layout.aspect);

    draw_text_font(
        display.unit_text,
        cx,
        y_val + (DIST_VAL_FONT_SIZE - DIST_UNIT_FONT_SIZE) * 0.88,
        DIST_UNIT_FONT_SIZE,
        0x94A3_B8FF,
        ALIGN_LEFT,
        FONT_COND_SEMI,
    );
    cx += measure_text(display.unit_text, DIST_UNIT_FONT_SIZE, FONT_COND_SEMI, layout.aspect)
        + hu_to_x(DIST_REM_GAP_HU, layout.aspect);

    draw_text_font(
        &display.rem_text,
        cx,
        y_val + (DIST_VAL_FONT_SIZE - DIST_REM_FONT_SIZE) * 0.88,
        DIST_REM_FONT_SIZE,
        0x7DD3_FCFF,
        ALIGN_LEFT,
        FONT_COND_SEMI,
    );
}

fn draw_power_status_badge(x: f32, y: f32, aspect: f32, trainer_ok: bool, mock_mode: bool) {
    let (label, col) = if mock_mode {
        ("MOCK", 0x38BD_F8FF)
    } else if !trainer_ok {
        ("SCAN", 0xF59E_0BFF)
    } else {
        return; // Quiet-dark rule: no extra indicator when trainer is connected live
    };
    let dot_h = 0.0048;
    let dot_w = hu_to_x(dot_h, aspect);
    let font_size = 0.0082;
    let text_y = y + (0.0095 - font_size) * 0.65;
    draw_rounded(
        x,
        y + 0.0095 * 0.62 - dot_h * 0.5,
        dot_w,
        dot_h,
        col,
        col,
        dot_h * 0.5,
        0.0,
    );
    draw_text_font(
        label,
        x + dot_w + hu_to_x(0.0022, aspect),
        text_y,
        font_size,
        col,
        ALIGN_LEFT,
        FONT_COND_BOLD,
    );
}

fn draw_steer_bar(layout: &HudLayout, y_steer: f32, cmd: CommandPacket, autopilot: bool) {
    let braking = cmd.brake.is_finite() && cmd.brake > 0.05;
    let mock_mode = (cmd.flags & cmd_flags::MOCK_MODE) != 0;
    let sterzo_ok = (cmd.flags & cmd_flags::STERZO_OK) != 0;
    let label_w = hu_to_x(STEER_LABEL_W_HU, layout.aspect);
    let mode_reserve_w = hu_to_x(STEER_MODE_RESERVE_HU, layout.aspect);
    let track_x = layout.content_x + label_w;
    let track_w = (layout.content_w - label_w - mode_reserve_w).max(0.0);
    let track_y = y_steer + 0.003;
    let track_h = 0.006;

    let label = if braking { "BRAKE" } else { "STEER" };
    let label_col = if braking {
        0xF871_71FF
    } else if autopilot || mock_mode || sterzo_ok {
        0x6474_8BFF
    } else {
        0x4755_69FF
    };
    draw_text_font(
        label,
        layout.content_x,
        y_steer,
        0.0095,
        label_col,
        ALIGN_LEFT,
        FONT_COND_BOLD,
    );

    draw_rounded(track_x, track_y, track_w, track_h, 0x1820_2CFF, 0x1820_2CFF, 0.003, 0.0);
    let center_x = track_x + track_w * 0.5;
    if braking {
        let frac = cmd.brake.clamp(0.0, 1.0);
        let fill_w = (track_w * frac).max(hu_to_x(0.004, layout.aspect));
        draw_rounded(
            center_x - fill_w * 0.5,
            track_y,
            fill_w,
            track_h,
            0xEF44_44FF,
            0xDC26_26FF,
            0.003,
            0.0,
        );
    } else {
        let steer = if cmd.steer_norm.is_finite() {
            cmd.steer_norm.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        if steer.abs() > 0.02 {
            let half_w = track_w * 0.5 * steer.abs();
            let bar_x = if steer < 0.0 {
                center_x - half_w
            } else {
                center_x
            };
            draw_rounded(bar_x, track_y, half_w, track_h, 0x38BD_F8FF, 0x0EA5_E9FF, 0.002, 0.0);
        }
    }
    // Center tick mark
    let tick_w = hu_to_x(0.0014, layout.aspect);
    unsafe { sys::drawRect(center_x - tick_w * 0.5, track_y - 0.0015, tick_w, track_h + 0.003, 0xFFFF_FF66) };

    // Right-aligned unified steering mode indicator (quiet-dark: no dot when live connected or manual).
    let (mode_label, mode_dot, mode_col) = if autopilot {
        ("AUTOSTEER", Some(0xF59E_0BFF), 0xF59E_0BFF)
    } else if mock_mode {
        ("STERZO", Some(0x38BD_F8FF), 0x38BD_F8FF)
    } else if sterzo_ok {
        ("STERZO", None, 0x6474_8BFF)
    } else {
        ("MANUAL", None, 0x4755_69FF)
    };
    let mode_y = y_steer + (0.0095 - STEER_MODE_FONT_SIZE) * 0.65;
    draw_text_font(
        mode_label,
        layout.right_x,
        mode_y,
        STEER_MODE_FONT_SIZE,
        mode_col,
        ALIGN_RIGHT,
        FONT_COND_BOLD,
    );
    if let Some(dot_col) = mode_dot {
        let dot_w = hu_to_x(STEER_MODE_DOT_H, layout.aspect);
        let gap = hu_to_x(STEER_MODE_GAP_HU, layout.aspect);
        let mode_w = measure_text(mode_label, STEER_MODE_FONT_SIZE, FONT_COND_BOLD, layout.aspect);
        draw_rounded(
            layout.right_x - mode_w - gap - dot_w,
            y_steer + 0.0095 * 0.62 - STEER_MODE_DOT_H * 0.5,
            dot_w,
            STEER_MODE_DOT_H,
            dot_col,
            dot_col,
            STEER_MODE_DOT_H * 0.5,
            0.0,
        );
    }
}

fn draw_status_footer(layout: &HudLayout, y: f32, cmd: CommandPacket, override_enabled: bool) {
    let dot_h = FOOTER_DOT_H;
    let dot_w = hu_to_x(dot_h, layout.aspect);
    let dot_y = y + FOOTER_FONT_SIZE * 0.62 - dot_h * 0.5;
    let gap = hu_to_x(FOOTER_GAP_HU, layout.aspect);

    // Quiet-dark footer: DRIVE override state on left, recording state on right.
    let (drive_label, drive_dot, drive_txt) = if override_enabled {
        ("DRIVE", None, 0x4755_69FF)
    } else {
        ("DRIVE OFF", Some(0xF59E_0BFF), 0xF59E_0BFF)
    };
    let rec_on = (cmd.flags & cmd_flags::RECORDING) != 0;

    let mut cx = layout.content_x;
    if let Some(col) = drive_dot {
        draw_rounded(cx, dot_y, dot_w, dot_h, col, col, dot_h * 0.5, 0.0);
        cx += dot_w + gap;
    }
    draw_text_font(drive_label, cx, y, FOOTER_FONT_SIZE, drive_txt, ALIGN_LEFT, FONT_COND_BOLD);

    // Right-aligned recording chip
    if rec_on {
        draw_text_font("REC", layout.right_x, y, FOOTER_FONT_SIZE, 0xFCA5_A5FF, ALIGN_RIGHT, FONT_COND_BOLD);
        let rec_w = measure_text("REC", FOOTER_FONT_SIZE, FONT_COND_BOLD, layout.aspect);
        draw_rounded(
            layout.right_x - rec_w - gap - dot_w,
            dot_y,
            dot_w,
            dot_h,
            0xEF44_44FF,
            0xEF44_44FF,
            dot_h * 0.5,
            0.0,
        );
    } else {
        draw_text_font("IDLE", layout.right_x, y, FOOTER_FONT_SIZE, 0x4755_69FF, ALIGN_RIGHT, FONT_COND_BOLD);
    }
}

fn estimate_text_width_hu(text: &str, size: f32) -> f32 {
    let units: f32 = text
        .chars()
        .map(|ch| match ch {
            '.' | ',' | ':' | ';' | '!' | '|' => 0.22,
            'i' | 'l' | 'I' | '1' | ' ' => 0.28,
            '-' | '/' => 0.34,
            'm' | 'w' | 'M' | 'W' | '%' => 0.60,
            _ => 0.45,
        })
        .sum();
    units * size
}

pub fn format_duration(elapsed_s: u32) -> String {
    let h = elapsed_s / 3600;
    let m = (elapsed_s % 3600) / 60;
    let s = elapsed_s % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn draw_rounded(x: f32, y: f32, w: f32, h: f32, from: u32, to: u32, radius: f32, line: f32) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    unsafe { sys::drawGradient(x, y, w, h, from, to, 0, radius, line) };
}

fn draw_text_font(text: &str, x: f32, y: f32, size: f32, rgba: u32, align: i32, font: i32) {
    let c = CString::new(text.replace('\0', " ")).unwrap_or_default();
    unsafe { sys::drawTextFont(c.as_ptr(), x, y, size, rgba, align, font) };
}

fn measure_text(text: &str, size: f32, font: i32, aspect: f32) -> f32 {
    let c = CString::new(text.replace('\0', " ")).unwrap_or_default();
    let w = unsafe { sys::getTextWidthFont(c.as_ptr(), size, font) };
    if w.is_finite() && w > 0.0 {
        w
    } else {
        estimate_text_width_hu(text, size) / aspect
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_aspect_clamps_and_falls_back() {
        assert!((sanitize_aspect(16.0 / 9.0) - (16.0 / 9.0)).abs() < 1e-5);
        assert!((sanitize_aspect(5120.0 / 2160.0) - (5120.0 / 2160.0)).abs() < 1e-5);
        assert!((sanitize_aspect(0.0) - REF_ASPECT).abs() < 1e-5);
        assert!((sanitize_aspect(-2.0) - REF_ASPECT).abs() < 1e-5);
        assert!((sanitize_aspect(f32::NAN) - REF_ASPECT).abs() < 1e-5);
        assert!((sanitize_aspect(f32::INFINITY) - REF_ASPECT).abs() < 1e-5);
        assert!((sanitize_aspect(10.0) - REF_ASPECT).abs() < 1e-5);
    }

    #[test]
    fn aspect_locked_layout_preserves_proportions_and_bounds() {
        let a_16_9 = 16.0 / 9.0;
        let a_21_9 = 5120.0 / 2160.0;

        for mode in [hud_mode::FULL, hud_mode::COMPACT, hud_mode::MINIMAL] {
            let l1 = HudLayout::compute(a_16_9, mode);
            let l2 = HudLayout::compute(a_21_9, mode);

            // Physical aspect ratio is identical on 16:9 and 21:9
            assert!(
                (l1.physical_aspect() - l2.physical_aspect()).abs() < 1e-4,
                "mode {mode}: 16:9 ratio {} != 21:9 ratio {}",
                l1.physical_aspect(),
                l2.physical_aspect()
            );

            // Heights stay identical across monitors
            assert!((l1.h - l2.h).abs() < 1e-5);

            // All elements (including side nubs) stay inside [0.0, 1.0]
            for l in [l1, l2] {
                assert!(l.x - l.nub_w >= 0.0, "left nub out of bounds for mode {mode}");
                assert!(l.x + l.w + l.nub_w <= 1.0, "right nub out of bounds for mode {mode}");
                assert!(l.y >= 0.0, "top out of bounds for mode {mode}");
                assert!(l.y + l.h <= 1.0, "bottom out of bounds for mode {mode}");
                assert!(l.lcd_x >= l.x && l.lcd_x + l.lcd_w <= l.x + l.w);
                assert!(l.lcd_y >= l.y && l.lcd_y + l.lcd_h <= l.y + l.h);
                if mode == hud_mode::FULL {
                    assert!(l.chart_x >= l.lcd_x && l.chart_x + l.chart_w <= l.lcd_x + l.lcd_w);
                    // Band 1: Effort header -> hero -> caption -> Power+HR chart -> divider
                    assert!(FULL_HERO_HDR_Y > 0.0);
                    assert!(FULL_HERO_HDR_Y + 0.0095 < FULL_HERO_VAL_Y);
                    assert!(FULL_HERO_VAL_Y + FULL_HERO_WATTS_SIZE + 0.005 < FULL_PWR_CAP_Y);
                    assert!(FULL_PWR_CAP_Y + 0.011 < FULL_PWR_CHART_Y);
                    assert!((l.pwr_chart_y - (l.lcd_y + FULL_PWR_CHART_Y)).abs() < 1e-5);
                    assert!(FULL_PWR_CHART_Y + l.chart_h < FULL_DIV_B1_B2);
                    // Band 2: symmetric 2x2 riding stats (SPEED|CADENCE / DIST|TIME) -> divider
                    let r1_top_pad = FULL_R1_Y - FULL_DIV_B1_B2;
                    let r2_top_pad = FULL_R2_Y - FULL_DIV_B2_MID_H;
                    assert!((r1_top_pad - r2_top_pad).abs() < 1e-5);
                    let r1_h = FULL_DIV_B2_MID_H - FULL_DIV_B1_B2;
                    let r2_h = FULL_DIV_B2_B3 - FULL_DIV_B2_MID_H;
                    assert!((r1_h - r2_h).abs() < 1e-5);
                    assert!(FULL_DIV_B1_B2 < FULL_R1_Y);
                    assert!(FULL_R1_Y + 0.036 < FULL_DIV_B2_MID_H);
                    assert!(FULL_DIV_B2_MID_H < FULL_R2_Y);
                    assert!(FULL_R2_Y + 0.036 < FULL_DIV_B2_B3);
                    let cross_bot = FULL_R1_Y + FULL_DIV_B2_CROSS_H;
                    assert!(((FULL_DIV_B2_B3 - cross_bot) - r1_top_pad).abs() < 1e-5);
                    // Band 3: Terrain header (GRADE + CLIMB) -> Elevation+Grade chart -> divider
                    assert!(FULL_DIV_B2_B3 < FULL_TERR_HDR_Y);
                    assert!(FULL_TERR_HDR_Y + 0.022 < FULL_ELEV_CHART_Y);
                    assert!((l.elev_chart_y - (l.lcd_y + FULL_ELEV_CHART_Y)).abs() < 1e-5);
                    assert!(l.pwr_chart_y + l.chart_h < l.elev_chart_y);
                    assert!(FULL_ELEV_CHART_Y + l.chart_h + 0.008 < FULL_DIV_B3_B4);
                    // Band 4: Steer/Brake bar -> Footer -> LCD bottom
                    assert!(FULL_DIV_B3_B4 < FULL_STEER_Y);
                    assert!(FULL_STEER_Y + 0.011 < FULL_FOOT_Y);
                    assert!(FULL_FOOT_Y + 0.010 < l.lcd_h);
                    assert!(l.elev_chart_y + l.chart_h < l.lcd_y + l.lcd_h);
                    // Chart texture physical aspect matches 240:56 exactly
                    let chart_phys_aspect = (l.chart_w * l.aspect) / l.chart_h;
                    let tex_aspect = CHART_W as f32 / CHART_H as f32;
                    assert!((chart_phys_aspect - tex_aspect).abs() < 1e-3);
                } else if mode == hud_mode::COMPACT {
                    assert!(COMPACT_DIV_HERO < COMPACT_R1_Y);
                    assert!(COMPACT_R1_Y + 0.038 < COMPACT_DIV_MID_H);
                    assert!(COMPACT_DIV_MID_H < COMPACT_R2_Y);
                    assert!(COMPACT_R2_Y + 0.038 < COMPACT_DIV_SEC);
                    assert!(COMPACT_R1_Y + COMPACT_DIV_CROSS_H < COMPACT_DIV_SEC);
                    assert!(COMPACT_DIV_SEC < COMPACT_SEC_Y);
                    assert!(COMPACT_SEC_Y + 0.030 < COMPACT_STEER_Y);
                    assert!(COMPACT_STEER_Y + 0.011 < COMPACT_DIV_FOOT);
                    assert!(COMPACT_DIV_FOOT < COMPACT_FOOT_Y);
                    assert!(COMPACT_FOOT_Y + 0.010 < l.lcd_h);
                }
            }
        }
    }

    #[test]
    fn footer_chips_fit_within_content_width() {
        let right_candidates = [("REC", true), ("IDLE", false)];
        for aspect in [16.0 / 9.0, 5120.0 / 2160.0] {
            for mode in [hud_mode::FULL, hud_mode::COMPACT] {
                let layout = HudLayout::compute(aspect, mode);
                let dot_w = hu_to_x(FOOTER_DOT_H, layout.aspect);
                let gap = hu_to_x(FOOTER_GAP_HU, layout.aspect);

                let left_w = dot_w + gap + estimate_text_width_hu("DRIVE OFF", FOOTER_FONT_SIZE) / layout.aspect;

                for (r_label, has_dot) in right_candidates {
                    let right_w = if has_dot {
                        dot_w + gap + estimate_text_width_hu(r_label, FOOTER_FONT_SIZE) / layout.aspect
                    } else {
                        estimate_text_width_hu(r_label, FOOTER_FONT_SIZE) / layout.aspect
                    };
                    let min_clear = hu_to_x(0.016, layout.aspect);
                    assert!(
                        left_w + min_clear + right_w <= layout.content_w,
                        "footer overflow for mode={mode} aspect={aspect:.3} right={r_label}: left={left_w:.4} right={right_w:.4} content_w={:.4}",
                        layout.content_w
                    );
                }

                // Steer bar row: left label + crisp track + right unified AUTOSTEER indicator.
                let mode_w_hu = STEER_MODE_DOT_H
                    + STEER_MODE_GAP_HU
                    + estimate_text_width_hu("AUTOSTEER", STEER_MODE_FONT_SIZE);
                assert!(
                    mode_w_hu + 0.004 <= STEER_MODE_RESERVE_HU,
                    "AUTOSTEER indicator ({mode_w_hu:.4} HU) too tight for reserve ({STEER_MODE_RESERVE_HU:.4} HU)"
                );
                let track_w = layout.content_w
                    - hu_to_x(STEER_LABEL_W_HU, layout.aspect)
                    - hu_to_x(STEER_MODE_RESERVE_HU, layout.aspect);
                assert!(
                    track_w >= hu_to_x(0.100, layout.aspect),
                    "steer track too narrow for mode={mode} aspect={aspect:.3}: track_w={track_w:.4}"
                );
            }
        }
    }

    #[test]
    fn full_power_caption_fits_within_content_width() {
        for aspect in [16.0 / 9.0, 5120.0 / 2160.0] {
            let layout = HudLayout::compute(aspect, hud_mode::FULL);
            let left_w = estimate_text_width_hu("6.50 W/kg | 180% FTP", FULL_PWR_CAP_FONT_SIZE) / layout.aspect;
            let right_w = estimate_text_width_hu("FTP 250W", FULL_PWR_CAP_RIGHT_SIZE) / layout.aspect;
            let min_clear = hu_to_x(0.016, layout.aspect);
            assert!(
                left_w + min_clear + right_w <= layout.content_w,
                "power caption overflow for aspect={aspect:.3}: left={left_w:.4} right={right_w:.4} content_w={:.4}",
                layout.content_w
            );
        }
    }

    #[test]
    fn format_duration_handles_minutes_and_hours() {
        assert_eq!(format_duration(0), "00:00");
        assert_eq!(format_duration(65), "01:05");
        assert_eq!(format_duration(3599), "59:59");
        assert_eq!(format_duration(3600), "1:00:00");
        assert_eq!(format_duration(3725), "1:02:05");
    }

    #[test]
    fn route_progress_clamps_and_sanitizes() {
        let base = RouteTarget {
            active: true,
            total_distance_m: 1000.0,
            distance_done_m: 250.0,
            ..RouteTarget::default()
        };
        assert!((route_progress(&base) - 0.25).abs() < 1e-6);

        let over = RouteTarget {
            distance_done_m: 1500.0,
            ..base.clone()
        };
        assert_eq!(route_progress(&over), 1.0);

        let neg = RouteTarget {
            distance_done_m: -50.0,
            ..base.clone()
        };
        assert_eq!(route_progress(&neg), 0.0);

        let zero_total = RouteTarget {
            total_distance_m: 0.0,
            distance_done_m: 500.0,
            ..base.clone()
        };
        assert_eq!(route_progress(&zero_total), 0.0);

        let tiny_total = RouteTarget {
            total_distance_m: 1.0,
            distance_done_m: 0.5,
            ..base.clone()
        };
        assert_eq!(route_progress(&tiny_total), 0.0);

        let nan_total = RouteTarget {
            total_distance_m: f32::NAN,
            distance_done_m: 500.0,
            ..base.clone()
        };
        assert_eq!(route_progress(&nan_total), 0.0);

        let nan_done = RouteTarget {
            distance_done_m: f32::NAN,
            ..base
        };
        assert_eq!(route_progress(&nan_done), 0.0);
    }

    #[test]
    fn route_mode_dist_cell_fits_left_column_on_16_9_and_21_9() {
        let routes = [
            RouteTarget {
                active: true,
                loop_route: false,
                wp_index: 2,
                wp_total: 12,
                distance_done_m: 4200.0,
                distance_remaining_m: 11_800.0,
                total_distance_m: 16_000.0,
                ..RouteTarget::default()
            },
            RouteTarget {
                active: true,
                loop_route: true,
                wp_index: 2,
                wp_total: 12,
                distance_done_m: 6759.2448,
                distance_remaining_m: 18_990.2592,
                total_distance_m: 25_749.504,
                ..RouteTarget::default()
            },
            RouteTarget {
                active: true,
                loop_route: true,
                wp_index: 98,
                wp_total: 99,
                distance_done_m: 102_400.0,
                distance_remaining_m: 128_600.0,
                total_distance_m: 231_000.0,
                ..RouteTarget::default()
            },
        ];

        // Verify formatting details explicitly
        let km_fmt = format_route_dist(&routes[0], false);
        assert_eq!(km_fmt.done_text, "4.2");
        assert_eq!(km_fmt.unit_text, "km");
        assert_eq!(km_fmt.rem_text, "-11.8");
        assert_eq!(km_fmt.wp_text, "WP 3/12");

        let mi_fmt = format_route_dist(&routes[1], true);
        assert_eq!(mi_fmt.done_text, "4.2");
        assert_eq!(mi_fmt.unit_text, "mi");
        assert_eq!(mi_fmt.rem_text, "-11.8");
        assert_eq!(mi_fmt.wp_text, "WP 3/12 LP");

        // Near-zero remaining avoids "-0.0"
        let finished = RouteTarget {
            active: true,
            wp_index: 11,
            wp_total: 12,
            distance_done_m: 16_000.0,
            distance_remaining_m: 10.0,
            total_distance_m: 16_000.0,
            ..RouteTarget::default()
        };
        assert_eq!(format_route_dist(&finished, false).rem_text, "0.0");

        for aspect in [16.0 / 9.0, 5120.0 / 2160.0] {
            for mode in [hud_mode::FULL, hud_mode::COMPACT] {
                let layout = HudLayout::compute(aspect, mode);
                let cell_right = layout.col_mid_x - hu_to_x(DIST_CELL_RIGHT_PAD_HU, layout.aspect);
                let col_w = cell_right - layout.content_x;

                for rt in &routes {
                    for imperial in [false, true] {
                        let d = format_route_dist(rt, imperial);

                        // Header row: "DIST" + gap + "WP X/Y [LP]"
                        let hdr_left = estimate_text_width_hu("DIST", 0.009) / layout.aspect;
                        let hdr_right =
                            estimate_text_width_hu(&d.wp_text, DIST_WP_FONT_SIZE) / layout.aspect;
                        let hdr_clear = hu_to_x(0.006, layout.aspect);
                        assert!(
                            hdr_left + hdr_clear + hdr_right <= col_w,
                            "DIST header overflow mode={mode} aspect={aspect:.3} wp={} hdr={:.4} col_w={col_w:.4}",
                            d.wp_text,
                            hdr_left + hdr_clear + hdr_right
                        );

                        // Value row: done + gap + unit + gap + rem
                        let val_w =
                            estimate_text_width_hu(&d.done_text, DIST_VAL_FONT_SIZE) / layout.aspect
                                + hu_to_x(DIST_UNIT_GAP_HU, layout.aspect)
                                + estimate_text_width_hu(d.unit_text, DIST_UNIT_FONT_SIZE)
                                    / layout.aspect
                                + hu_to_x(DIST_REM_GAP_HU, layout.aspect)
                                + estimate_text_width_hu(&d.rem_text, DIST_REM_FONT_SIZE)
                                    / layout.aspect;
                        assert!(
                            val_w <= col_w,
                            "DIST value overflow mode={mode} aspect={aspect:.3} imp={imperial} val='{} {} {}' val_w={val_w:.4} col_w={col_w:.4}",
                            d.done_text,
                            d.unit_text,
                            d.rem_text
                        );
                    }
                }
            }
        }
    }
}
