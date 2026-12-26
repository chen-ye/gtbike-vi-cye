//! Concept B — WAHUU physical bike computer 2D overlay for ViceHook (v5 parity).
//!
//! Features:
//! - Aspect-ratio-locked bottom-right layout (identical physical proportions on 16:9 & 21:9)
//! - Unified 3-size Bahnschrift Condensed hierarchy (`32 : 22 : 11`) with OpenType win-metric
//!   cap-top and alphabetic baseline alignment
//! - Calm `#7C8BA1` muted palette (`C_MUTED`), unit-colored `%`, and per-sensor Protocol v7 status
//!   tokens (`MOCK` / `SCAN` / `AUTO · AI` / `AUTO · ROAD`)
//! - Cached hardware bezel layer (`sys::layerBegin`/`layerEnd`/`layerDraw`) with side nubs,
//!   recessed LCD glass cutout, section dividers, and etched `WAHUU` chin wordmark
//! - 7 progressive FTP-zone LEDs across the top brow with `Z1`–`Z7` labels
//! - Full (with 5-min Power+HR and split Elevation+Grade BGRA charts), Compact, Minimal, and Off modes
//! - Double-buffered chart textures to satisfy ViceHook's dirty-tracking repaint behavior
//! - Background 1 Hz `RideHistory` recording even while HUD is Off

use std::time::{Duration, Instant};

use gtbikevi_protocol::{bike_model_name, cmd_flags, hud_mode, CommandPacket, RouteTarget};
use vicehook::natives::GRAPHICS;
use vicehook::sys;

use crate::charts::{
    classify_zone, effective_ftp, grade_color_rgba, render_elevation_grade_chart,
    render_power_hr_chart, zone_palette, HistorySample, RideHistory, CHART_H, CHART_PIXELS,
    CHART_W, UPCOMING_NOW_X, UPCOMING_WINDOW_M,
};
use crate::hud_gfx::{
    draw_rect, draw_rounded, draw_text_font, measure_text, register_layer, register_texture,
    ALIGN_CENTER, ALIGN_LEFT, ALIGN_RIGHT, FONT_COND_BOLD, FONT_COND_SEMI,
};

const REF_ASPECT: f32 = 16.0 / 9.0;
const MIN_ASPECT: f32 = 1.2;
const MAX_ASPECT: f32 = 4.0;
const BOTTOM_MARGIN: f32 = 0.028;
const RIGHT_MARGIN_REF: f32 = 0.018;

const SHELL_W_HU: f32 = 0.250;
const BEZEL_PAD_X_HU: f32 = 0.008;
const LCD_PAD_X_HU: f32 = 0.0085;
const CELL_MID_GAP_HU: f32 = 0.006;
const BROW_H: f32 = 0.038;
const CHIN_H: f32 = 0.026;
const CHART_H_NORM: f32 = 0.050;
const CHART_W_HU: f32 = CHART_H_NORM * (CHART_W as f32 / CHART_H as f32);

const LCD_H_FULL: f32 = 0.362;
const LCD_H_COMPACT: f32 = 0.247;

// 3 proportional DirectWrite text sizes matching prototype 32 : 22 : 11
// (at 1080p: 32.4 px / 22.3 px / 11.1 px; at 2160p: 64.8 px / 44.6 px / 22.3 px).
const T_HERO: f32 = 0.030;
const T_VAL: f32 = T_HERO * (22.0 / 32.0);
const T_META: f32 = T_HERO * (11.0 / 32.0);
const T_SUB: f32 = T_META;
const T_LABEL: f32 = T_META;
const T_TAG: f32 = T_META;
const T_UNIT: f32 = T_META;

// Bahnschrift OpenType win-metrics (upm=2048, usWinAscent=2036, sCapHeight=1454)
// matching DirectWrite's top-anchored line box (verified against live ViceHook ink bounds).
const FONT_CAP_TOP_FRAC: f32 = (2036.0 - 1454.0) / 2048.0; // ~0.2842
const FONT_BASELINE_FRAC: f32 = 2036.0 / 2048.0; // ~0.9941
const FONT_CAP_H_FRAC: f32 = FONT_BASELINE_FRAC - FONT_CAP_TOP_FRAC; // ~0.7100

// Unified v5 dark-surface palette.
const C_PRIMARY: u32 = 0xF8FA_FCFF;
const C_SOFT: u32 = 0xE2E8_F0FF;
const C_MUTED: u32 = 0x7C8B_A1FF; // WCAG AA 5.59:1 on #0a0e14, 5.34:1 on #0e141d
const C_HR_LIVE: u32 = 0xFDA4_AFFF;
const C_BRAKE: u32 = 0xF871_71FF;
const C_MOCK_DOT: u32 = 0x38BD_F8FF;
const C_MOCK_TXT: u32 = 0x7DD3_FCFF;
const C_WARN_DOT: u32 = 0xF59E_0BFF;
const C_WARN_TXT: u32 = 0xFCD3_4DFF;
const C_ERR_DOT: u32 = 0xEF44_44FF;
const C_ERR_TXT: u32 = 0xFCA5_A5FF;
const C_DIV: u32 = 0xFFFF_FF17;
const C_CHART_BORDER: u32 = 0x1D25_32FF;

// Spacing tokens (HU = fraction of screen height).
const UNIT_GAP_HU: f32 = 0.0026;
const PCT_GAP_HU: f32 = 0.0010;
const SUB_GAP_HU: f32 = 0.0022;
const INLINE_SUB_GAP_HU: f32 = 0.0040;
const TOKEN_DOT_H: f32 = 0.0048;
const TOKEN_DOT_GAP_HU: f32 = 0.0022;
const HDR_TOKEN_GAP_HU: f32 = 0.0045;

// Thresholds for selective inline secondary readouts.
const TRAINER_GRADE_DIFF_THRESH_PCT: f32 = 0.25;
const SPEED_DIFF_THRESH_IMP_MPH: f32 = 0.3;
const SPEED_DIFF_THRESH_MET_KPH: f32 = 0.5;

// Full-mode vertical band offsets relative to `lcd_y`.
const FULL_B1_LBL_CAP_Y: f32 = 0.0090;
const FULL_B1_HERO_CAP_Y: f32 = 0.0223;
const FULL_PWR_CHART_Y: f32 = 0.0506;
const FULL_DIV_B1_B2: f32 = 0.1080;

const FULL_B2_LBL_CAP_Y: f32 = 0.1170;
const FULL_B2_HERO_CAP_Y: f32 = 0.1303;
const FULL_ELEV_CHART_Y: f32 = 0.1586;
const FULL_DIV_B2_B3: f32 = 0.2160;

const FULL_R1_LBL_CAP_Y: f32 = 0.2240;
const FULL_R1_VAL_CAP_Y: f32 = 0.2368;
const FULL_DIV_B3_MID_H: f32 = 0.2640;

const FULL_R2_LBL_CAP_Y: f32 = 0.2705;
const FULL_R2_VAL_CAP_Y: f32 = 0.2828;
const FULL_DIV_B3_B4: f32 = 0.3120;

const FULL_STEER_BAND_H: f32 = 0.0260;
const FULL_DIV_B4_FOOT: f32 = 0.3380;
const FULL_FOOT_BAND_H: f32 = 0.0240;

// Compact-mode vertical band offsets relative to `lcd_y`.
const COMPACT_HDR_CAP_Y: f32 = 0.0090;
const COMPACT_HERO_CAP_Y: f32 = 0.0223;
const COMPACT_SUB_CAP_Y: f32 = 0.0476;
const COMPACT_DIV_HERO: f32 = 0.0630;

const COMPACT_R1_LBL_CAP_Y: f32 = 0.0710;
const COMPACT_R1_VAL_CAP_Y: f32 = 0.0838;
const COMPACT_DIV_MID_H: f32 = 0.1060;

const COMPACT_R2_LBL_CAP_Y: f32 = 0.1140;
const COMPACT_R2_VAL_CAP_Y: f32 = 0.1268;
const COMPACT_DIV_SEC: f32 = 0.1490;

const COMPACT_SEC_LBL_CAP_Y: f32 = 0.1555;
const COMPACT_SEC_VAL_CAP_Y: f32 = 0.1678;
const COMPACT_DIV_STEER: f32 = 0.1970;

const COMPACT_STEER_BAND_H: f32 = 0.0260;
const COMPACT_DIV_FOOT: f32 = 0.2230;
const COMPACT_FOOT_BAND_H: f32 = 0.0240;

// Steer bar row metrics (shared with unit tests to keep center tick stable across modes).
const STEER_LABEL_W_HU: f32 = 0.029;
const STEER_ANGLE_RESERVE_HU: f32 = 0.026;
const STEER_ANGLE_MODE_GAP_HU: f32 = 0.004;
const STEER_MODE_RESERVE_HU: f32 = 0.055;
const STEER_RIGHT_RESERVE_HU: f32 =
    STEER_ANGLE_RESERVE_HU + STEER_ANGLE_MODE_GAP_HU + STEER_MODE_RESERVE_HU;

// Minimal pill metrics.
const MINIMAL_W_HU: f32 = 0.360;
const MINIMAL_H: f32 = 0.044;
const MINIMAL_PAD_X_HU: f32 = 0.012;
const MINIMAL_DOT_H: f32 = 0.009;
const MINIMAL_ITEM_GAP_HU: f32 = 0.012;

// Route sparkline confined to the lower ~22% of the DIST cell with zero left bleed.
const SPARK_MAX_HEIGHT_FRAC: f32 = 0.22;
const SPARK_BOTTOM_PAD: f32 = 0.0012;
const SPARK_RIGHT_PAD_HU: f32 = 0.0020;
const SPARK_COLS: usize = 56;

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

#[inline]
pub fn cap_h(font_size: f32) -> f32 {
    FONT_CAP_H_FRAC * font_size
}

#[inline]
pub fn text_y_for_cap_top(cap_top_y: f32, font_size: f32) -> f32 {
    cap_top_y - FONT_CAP_TOP_FRAC * font_size
}

#[inline]
pub fn text_y_for_baseline(baseline_y: f32, font_size: f32) -> f32 {
    baseline_y - FONT_BASELINE_FRAC * font_size
}

#[inline]
pub fn baseline_from_cap_top(cap_top_y: f32, font_size: f32) -> f32 {
    cap_top_y + cap_h(font_size)
}

#[inline]
fn hud_grade_color(grade_pct: f32) -> u32 {
    if !grade_pct.is_finite() {
        C_PRIMARY
    } else if grade_pct >= 8.0 || grade_pct >= 3.0 || grade_pct <= -1.0 {
        grade_color_rgba(grade_pct)
    } else {
        C_PRIMARY
    }
}

#[inline]
fn clean_signed_tenth(v: f32) -> f32 {
    if !v.is_finite() {
        return 0.0;
    }
    let rounded = (v * 10.0).round() * 0.1;
    if rounded == 0.0 {
        0.0
    } else {
        rounded
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StatusBadge {
    label: &'static str,
    dot_rgba: u32,
    txt_rgba: u32,
}

fn power_status_badge(flags: u16) -> Option<StatusBadge> {
    if (flags & cmd_flags::MOCK_MODE) != 0 {
        Some(StatusBadge {
            label: "MOCK",
            dot_rgba: C_MOCK_DOT,
            txt_rgba: C_MOCK_TXT,
        })
    } else if (flags & cmd_flags::FTMS_SCANNING) != 0 || (flags & cmd_flags::TRAINER_OK) == 0 {
        Some(StatusBadge {
            label: "SCAN",
            dot_rgba: C_WARN_DOT,
            txt_rgba: C_WARN_TXT,
        })
    } else {
        None
    }
}

fn hr_status_badge(flags: u16, has_hr: bool) -> Option<StatusBadge> {
    if (flags & cmd_flags::MOCK_HRM) != 0 {
        Some(StatusBadge {
            label: "MOCK",
            dot_rgba: C_MOCK_DOT,
            txt_rgba: C_MOCK_TXT,
        })
    } else if (flags & cmd_flags::HRM_SCANNING) != 0 && !has_hr {
        Some(StatusBadge {
            label: "SCAN",
            dot_rgba: C_WARN_DOT,
            txt_rgba: C_WARN_TXT,
        })
    } else {
        None
    }
}

fn steer_status_badge(flags: u16, autopilot: bool) -> Option<StatusBadge> {
    if autopilot {
        let label = if (flags & cmd_flags::AUTO_NATIVE_AI) != 0 {
            "AUTO · AI"
        } else {
            "AUTO · ROAD"
        };
        Some(StatusBadge {
            label,
            dot_rgba: C_WARN_DOT,
            txt_rgba: C_WARN_TXT,
        })
    } else if (flags & cmd_flags::MOCK_STERZO) != 0 {
        Some(StatusBadge {
            label: "MOCK",
            dot_rgba: C_MOCK_DOT,
            txt_rgba: C_MOCK_TXT,
        })
    } else if (flags & cmd_flags::STERZO_SCANNING) != 0 && (flags & cmd_flags::STERZO_OK) == 0 {
        Some(StatusBadge {
            label: "SCAN",
            dot_rgba: C_WARN_DOT,
            txt_rgba: C_WARN_TXT,
        })
    } else {
        None
    }
}

fn effective_display_grade_pct(cmd: &CommandPacket, smoothed_grade: f32) -> f32 {
    if (cmd.flags & cmd_flags::GRADE_OVERRIDE) != 0 && cmd.grade_override_pct.is_finite() {
        cmd.grade_override_pct
    } else if smoothed_grade.is_finite() {
        smoothed_grade
    } else {
        0.0
    }
}

fn should_show_trainer_grade(cmd: &CommandPacket, display_grade_pct: f32) -> bool {
    cmd.trainer_grade_pct.is_finite()
        && (cmd.trainer_grade_pct - display_grade_pct).abs() >= TRAINER_GRADE_DIFF_THRESH_PCT
}

fn resolve_speed_readout(
    cmd: &CommandPacket,
    actual_speed_mps: f32,
    on_bike: bool,
    imperial: bool,
) -> (f32, Option<f32>, &'static str) {
    let (scale, unit, thresh) = if imperial {
        (2.236_936_3, "mph", SPEED_DIFF_THRESH_IMP_MPH)
    } else {
        (3.6, "km/h", SPEED_DIFF_THRESH_MET_KPH)
    };
    let virtual_mps = if cmd.target_speed_mps.is_finite() {
        cmd.target_speed_mps.max(0.0)
    } else {
        0.0
    };
    let actual_mps = if actual_speed_mps.is_finite() {
        actual_speed_mps.max(0.0)
    } else {
        0.0
    };
    let virt_disp = virtual_mps * scale;
    let actual_disp = actual_mps * scale;
    let show_ingame = on_bike && (virt_disp - actual_disp).abs() >= thresh;
    (virt_disp, show_ingame.then_some(actual_disp), unit)
}

fn has_upcoming_route_profile(route: Option<&RouteTarget>) -> bool {
    route.is_some_and(|r| r.active && r.upcoming_step_m > 0 && r.upcoming_elev_dm.len() >= 2)
}

fn format_upcoming_terrain_tag(route: Option<&RouteTarget>, imperial: bool) -> Option<String> {
    let rt = route.filter(|r| r.active && r.upcoming_step_m > 0 && r.upcoming_elev_dm.len() >= 2)?;
    let step_m = f32::from(rt.upcoming_step_m);
    let max_idx = rt.upcoming_elev_dm.len() - 1;
    let total_m = (max_idx as f32 * step_m).min(UPCOMING_WINDOW_M);
    if !total_m.is_finite() || total_m <= 0.0 {
        return None;
    }
    let mut min_dm = i32::MAX;
    let mut max_dm = i32::MIN;
    let mut prev_d = 0.0f32;
    for (i, &dm) in rt.upcoming_elev_dm.iter().enumerate() {
        let cur_d = i as f32 * step_m;
        if cur_d <= UPCOMING_WINDOW_M {
            min_dm = min_dm.min(i32::from(dm));
            max_dm = max_dm.max(i32::from(dm));
            prev_d = cur_d;
        } else if i > 0 && prev_d < UPCOMING_WINDOW_M {
            let prev = f32::from(rt.upcoming_elev_dm[i - 1]);
            let cur = f32::from(dm);
            let t = ((UPCOMING_WINDOW_M - prev_d) / step_m).clamp(0.0, 1.0);
            let interp = (prev + (cur - prev) * t).round() as i32;
            min_dm = min_dm.min(interp);
            max_dm = max_dm.max(interp);
            break;
        }
    }
    let span_m = ((max_dm - min_dm).max(0) as f32) * 0.1;
    if imperial {
        let dist_mi = total_m / 1609.344;
        let elev_ft = span_m * 3.280_84;
        Some(format!("NEXT {dist_mi:.1} mi · Δ {elev_ft:.0} ft"))
    } else {
        let dist_km = total_m / 1000.0;
        Some(format!("NEXT {dist_km:.1} km · Δ {span_m:.0} m"))
    }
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
    pub col2_x: f32,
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
            hud_mode::MINIMAL => (MINIMAL_W_HU, MINIMAL_H, MINIMAL_H - 0.006),
            hud_mode::OFF => (0.0, 0.0, 0.0),
            _ => (SHELL_W_HU, BROW_H + LCD_H_FULL + CHIN_H, LCD_H_FULL),
        };

        let w = hu_to_x(shell_w_hu, aspect);
        let x = 1.0 - right_margin - w;
        let y = 1.0 - BOTTOM_MARGIN - h;

        let bezel_pad_x = hu_to_x(BEZEL_PAD_X_HU, aspect);
        let lcd_pad_x = hu_to_x(LCD_PAD_X_HU, aspect);

        let (lcd_x, lcd_y, lcd_w) = if mode == hud_mode::MINIMAL {
            (
                x + hu_to_x(0.003, aspect),
                y + 0.003,
                w - hu_to_x(0.006, aspect),
            )
        } else {
            (x + bezel_pad_x, y + BROW_H, w - bezel_pad_x * 2.0)
        };

        let content_x = lcd_x + lcd_pad_x;
        let content_w = (lcd_w - lcd_pad_x * 2.0).max(0.0);
        let right_x = content_x + content_w;
        let col_mid_x = lcd_x + lcd_w * 0.5;
        let col2_x = col_mid_x + hu_to_x(CELL_MID_GAP_HU, aspect);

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
            col2_x,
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
        register_layer(layer);
        self.bezel_key = Some(key);

        if layout.mode == hud_mode::MINIMAL {
            record_minimal_bezel(layout, online);
        } else {
            record_head_unit_bezel(layout, online);
        }
        unsafe { sys::layerEnd() };
    }

    fn render_charts(&mut self, ftp_w: f32, route: Option<&RouteTarget>) {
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
    }

    fn ensure_chart_textures(
        &mut self,
        now: Instant,
        ftp_w: f32,
        route: Option<&RouteTarget>,
    ) -> bool {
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

        // Render real chart pixels once before initial allocation to avoid uploading zeroed buffers.
        self.render_charts(ftp_w, route);
        let pwr_active_was_missing = self.pwr_tex[self.pwr_active] < 0;
        let elev_active_was_missing = self.elev_tex[self.elev_active] < 0;

        let w = CHART_W as i32;
        let h = CHART_H as i32;
        for i in 0..2 {
            if self.pwr_tex[i] < 0 {
                let id = unsafe { sys::createTextureFromPixels(self.pwr_buf.as_ptr(), w, h) };
                if id >= 0 {
                    self.pwr_tex[i] = id;
                    register_texture(id);
                }
            }
            if self.elev_tex[i] < 0 {
                let id = unsafe { sys::createTextureFromPixels(self.elev_buf.as_ptr(), w, h) };
                if id >= 0 {
                    self.elev_tex[i] = id;
                    register_texture(id);
                }
            }
        }
        let now_ready = self.pwr_tex[0] >= 0
            && self.pwr_tex[1] >= 0
            && self.elev_tex[0] >= 0
            && self.elev_tex[1] >= 0;
        self.charts_dirty = !(now_ready && pwr_active_was_missing && elev_active_was_missing);
        now_ready
    }

    fn upload_charts_if_dirty(&mut self, ftp_w: f32, route: Option<&RouteTarget>) {
        if !self.charts_dirty {
            return;
        }
        self.render_charts(ftp_w, route);

        let w = CHART_W as i32;
        let h = CHART_H as i32;

        let pwr_next = self.pwr_active ^ 1;
        let pwr_id = self.pwr_tex[pwr_next];
        let mut pwr_ok = false;
        if pwr_id >= 0 {
            let ok = unsafe { sys::setTexturePixels(pwr_id, self.pwr_buf.as_ptr(), w, h) };
            if ok != 0 {
                self.pwr_active = pwr_next;
                pwr_ok = true;
            }
        }

        let elev_next = self.elev_active ^ 1;
        let elev_id = self.elev_tex[elev_next];
        let mut elev_ok = false;
        if elev_id >= 0 {
            let ok = unsafe { sys::setTexturePixels(elev_id, self.elev_buf.as_ptr(), w, h) };
            if ok != 0 {
                self.elev_active = elev_next;
                elev_ok = true;
            }
        }

        if pwr_ok && elev_ok {
            self.charts_dirty = false;
        }
    }

    fn draw_head_unit(&mut self, layout: &HudLayout, frame: &HudFrame<'_>, full: bool) {
        // 1. Top 7 progressive FTP-zone LEDs with Z1-Z7 labels underneath.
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

        let (virt_speed, ingame_speed, speed_unit) =
            resolve_speed_readout(&cmd, frame.actual_speed_mps, frame.on_bike, imperial);
        let (dist_val, dist_unit) = if imperial {
            (cmd.distance_m.max(0.0) / 1609.344, "mi")
        } else {
            (cmd.distance_m.max(0.0) / 1000.0, "km")
        };

        let pct_ftp = if has_power {
            (safe_power / ftp * 100.0).round() as i32
        } else {
            0
        };
        let has_weight = cmd.rider_weight_kg.is_finite() && cmd.rider_weight_kg > 0.0;
        let wkg_str = if has_weight {
            format!("{:.2}", safe_power / cmd.rider_weight_kg)
        } else {
            "--".to_string()
        };
        let has_hr = cmd.heart_rate_bpm.is_finite() && cmd.heart_rate_bpm >= 1.0;
        let display_grade = effective_display_grade_pct(&cmd, frame.smoothed_grade);
        let show_trainer = should_show_trainer_grade(&cmd, display_grade);
        let pwr_badge = power_status_badge(cmd.flags);
        let hr_badge = hr_status_badge(cmd.flags, has_hr);

        if full {
            // === Band 1: POWER / HEART + 5 min chart ===
            let b1_lbl_cap_y = layout.lcd_y + FULL_B1_LBL_CAP_Y;
            let b1_hero_cap_y = layout.lcd_y + FULL_B1_HERO_CAP_Y;
            let b1_hero_base_y = baseline_from_cap_top(b1_hero_cap_y, T_HERO);

            draw_label_with_trailing_badge(
                "POWER",
                layout.content_x,
                b1_lbl_cap_y,
                layout.aspect,
                pwr_badge,
            );
            draw_label_with_leading_badge(
                "HEART",
                layout.right_x,
                b1_lbl_cap_y,
                layout.aspect,
                hr_badge,
            );

            // POWER hero + baseline-locked `W` + right-stacked `W/kg` (cap-top flush) / `% FTP` (baseline flush).
            let watts_str = format!("{safe_power:.0}");
            let mut lx = layout.content_x;
            draw_text_font(
                &watts_str,
                lx,
                text_y_for_cap_top(b1_hero_cap_y, T_HERO),
                T_HERO,
                C_PRIMARY,
                ALIGN_LEFT,
                FONT_COND_BOLD,
            );
            lx += measure_text(&watts_str, T_HERO, FONT_COND_BOLD, layout.aspect)
                + hu_to_x(UNIT_GAP_HU, layout.aspect);
            draw_text_font(
                "W",
                lx,
                text_y_for_baseline(b1_hero_base_y, T_UNIT),
                T_UNIT,
                C_MUTED,
                ALIGN_LEFT,
                FONT_COND_SEMI,
            );
            lx += measure_text("W", T_UNIT, FONT_COND_SEMI, layout.aspect)
                + hu_to_x(0.0065, layout.aspect);

            draw_value_with_muted_unit_cap_top(
                &wkg_str,
                "W/kg",
                lx,
                b1_hero_cap_y,
                layout.aspect,
                if has_weight { C_PRIMARY } else { C_MUTED },
                SUB_GAP_HU,
            );
            draw_value_with_muted_unit_baseline(
                &format!("{pct_ftp}"),
                "% FTP",
                lx,
                b1_hero_base_y,
                layout.aspect,
                if has_power { C_PRIMARY } else { C_MUTED },
                PCT_GAP_HU,
            );

            // HEART hero right-aligned, sharing exact baseline & cap-top with POWER hero.
            let hr_val_str = if has_hr {
                format!("{:.0}", cmd.heart_rate_bpm)
            } else {
                "--".to_string()
            };
            draw_value_unit_right_baseline(
                &hr_val_str,
                "bpm",
                layout.right_x,
                b1_hero_base_y,
                layout.aspect,
                T_HERO,
                FONT_COND_BOLD,
                if has_hr { C_HR_LIVE } else { C_MUTED },
                UNIT_GAP_HU,
            );

            // === Band 2: GRADE / ELEV + upcoming terrain chart ===
            let b2_lbl_cap_y = layout.lcd_y + FULL_B2_LBL_CAP_Y;
            let b2_hero_cap_y = layout.lcd_y + FULL_B2_HERO_CAP_Y;
            let b2_hero_base_y = baseline_from_cap_top(b2_hero_cap_y, T_HERO);

            draw_text_font(
                "GRADE",
                layout.content_x,
                text_y_for_cap_top(b2_lbl_cap_y, T_LABEL),
                T_LABEL,
                C_MUTED,
                ALIGN_LEFT,
                FONT_COND_SEMI,
            );
            draw_text_font(
                "ELEV",
                layout.right_x,
                text_y_for_cap_top(b2_lbl_cap_y, T_LABEL),
                T_LABEL,
                C_MUTED,
                ALIGN_RIGHT,
                FONT_COND_SEMI,
            );

            let grade_num = format!("{:+.1}", clean_signed_tenth(display_grade));
            let mut gx = layout.content_x;
            draw_text_font(
                &grade_num,
                gx,
                text_y_for_cap_top(b2_hero_cap_y, T_HERO),
                T_HERO,
                hud_grade_color(display_grade),
                ALIGN_LEFT,
                FONT_COND_BOLD,
            );
            gx += measure_text(&grade_num, T_HERO, FONT_COND_BOLD, layout.aspect)
                + hu_to_x(PCT_GAP_HU, layout.aspect);
            draw_text_font(
                "%",
                gx,
                text_y_for_baseline(b2_hero_base_y, T_UNIT),
                T_UNIT,
                C_MUTED,
                ALIGN_LEFT,
                FONT_COND_SEMI,
            );
            if show_trainer {
                gx += measure_text("%", T_UNIT, FONT_COND_SEMI, layout.aspect)
                    + hu_to_x(INLINE_SUB_GAP_HU, layout.aspect);
                let tr_num = format!("{:+.1}", clean_signed_tenth(cmd.trainer_grade_pct));
                draw_value_with_muted_unit_baseline(
                    &tr_num,
                    "% TRAINER",
                    gx,
                    b2_hero_base_y,
                    layout.aspect,
                    C_PRIMARY,
                    PCT_GAP_HU,
                );
            }

            let (elev_val, elev_unit) = if imperial {
                (frame.elev_m.max(0.0) * 3.280_84, "ft")
            } else {
                (frame.elev_m.max(0.0), "m")
            };
            let elev_num = if frame.elev_m.is_finite() {
                format!("{:.0}", elev_val)
            } else {
                "--".to_string()
            };
            draw_value_unit_right_baseline(
                &elev_num,
                elev_unit,
                layout.right_x,
                b2_hero_base_y,
                layout.aspect,
                T_HERO,
                FONT_COND_BOLD,
                if frame.elev_m.is_finite() {
                    C_SOFT
                } else {
                    C_MUTED
                },
                UNIT_GAP_HU,
            );

            // Render & draw 56px premultiplied BGRA charts + v5 corner labels.
            if self.ensure_chart_textures(frame.now, ftp, frame.route) {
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
                draw_rounded(
                    layout.chart_x,
                    layout.pwr_chart_y,
                    layout.chart_w,
                    layout.chart_h,
                    C_CHART_BORDER,
                    C_CHART_BORDER,
                    0.0025,
                    0.001,
                );
                draw_rounded(
                    layout.chart_x,
                    layout.elev_chart_y,
                    layout.chart_w,
                    layout.chart_h,
                    C_CHART_BORDER,
                    C_CHART_BORDER,
                    0.0025,
                    0.001,
                );
            }

            // Chart tags stay legible even before texture init completes.
            let chart_pad_x = hu_to_x(0.005, layout.aspect);
            let pwr_tag_y = text_y_for_cap_top(layout.pwr_chart_y + 0.004, T_TAG);
            draw_text_font(
                "5 min",
                layout.chart_x + chart_pad_x,
                pwr_tag_y,
                T_TAG,
                C_MUTED,
                ALIGN_LEFT,
                FONT_COND_SEMI,
            );
            draw_text_font(
                &format!("FTP {ftp:.0} W"),
                layout.chart_x + layout.chart_w - chart_pad_x,
                pwr_tag_y,
                T_TAG,
                C_MUTED,
                ALIGN_RIGHT,
                FONT_COND_SEMI,
            );

            if let Some(next_tag) = format_upcoming_terrain_tag(frame.route, imperial) {
                let elev_tag_y = text_y_for_cap_top(layout.elev_chart_y + 0.004, T_TAG);
                draw_text_font(
                    &next_tag,
                    layout.chart_x + layout.chart_w - chart_pad_x,
                    elev_tag_y,
                    T_TAG,
                    C_MUTED,
                    ALIGN_RIGHT,
                    FONT_COND_SEMI,
                );
            }
            if has_upcoming_route_profile(frame.route) {
                draw_chart_now_tag(layout);
            }

            // === Band 3: 2x2 Grid (SPEED | CADENCE / DIST | TIME) ===
            let r1_lbl_cap_y = layout.lcd_y + FULL_R1_LBL_CAP_Y;
            let r1_val_cap_y = layout.lcd_y + FULL_R1_VAL_CAP_Y;
            let r2_lbl_cap_y = layout.lcd_y + FULL_R2_LBL_CAP_Y;
            let r2_val_cap_y = layout.lcd_y + FULL_R2_VAL_CAP_Y;

            draw_speed_cell(
                layout.content_x,
                r1_lbl_cap_y,
                r1_val_cap_y,
                layout.aspect,
                virt_speed,
                ingame_speed,
                speed_unit,
            );
            draw_metric_cell(
                layout.col2_x,
                r1_lbl_cap_y,
                r1_val_cap_y,
                layout.aspect,
                "CADENCE",
                &format!("{:.0}", cmd.cadence_rpm.max(0.0)),
                "rpm",
                C_PRIMARY,
            );

            if let Some(rt) = frame.route.filter(|r| r.active) {
                draw_route_dist_cell(
                    layout,
                    r2_lbl_cap_y,
                    r2_val_cap_y,
                    layout.lcd_y + FULL_DIV_B3_MID_H,
                    layout.lcd_y + FULL_DIV_B3_B4,
                    rt,
                    imperial,
                );
            } else {
                draw_metric_cell(
                    layout.content_x,
                    r2_lbl_cap_y,
                    r2_val_cap_y,
                    layout.aspect,
                    "DIST",
                    &format!("{dist_val:.1}"),
                    dist_unit,
                    C_SOFT,
                );
            }
            draw_metric_cell(
                layout.col2_x,
                r2_lbl_cap_y,
                r2_val_cap_y,
                layout.aspect,
                "TIME",
                &format_duration(cmd.elapsed_s),
                "",
                C_SOFT,
            );

            // === Band 4: Full-width STEER bar + quiet Footer ===
            draw_steer_bar(
                layout,
                layout.lcd_y + FULL_DIV_B3_B4,
                FULL_STEER_BAND_H,
                cmd,
                frame.autopilot,
            );
            draw_status_footer(
                layout,
                layout.lcd_y + FULL_DIV_B4_FOOT,
                FULL_FOOT_BAND_H,
                cmd,
                frame.override_enabled,
            );
        } else {
            // === Compact mode: no-plot portrait head unit ===
            let hdr_cap_y = layout.lcd_y + COMPACT_HDR_CAP_Y;
            let hero_cap_y = layout.lcd_y + COMPACT_HERO_CAP_Y;
            let hero_base_y = baseline_from_cap_top(hero_cap_y, T_HERO);

            draw_label_with_trailing_badge(
                "POWER",
                layout.content_x,
                hdr_cap_y,
                layout.aspect,
                pwr_badge,
            );
            draw_text_font(
                "W/KG",
                layout.right_x,
                text_y_for_cap_top(hdr_cap_y, T_LABEL),
                T_LABEL,
                C_MUTED,
                ALIGN_RIGHT,
                FONT_COND_SEMI,
            );

            let watts_str = format!("{safe_power:.0}");
            draw_text_font(
                &watts_str,
                layout.content_x,
                text_y_for_cap_top(hero_cap_y, T_HERO),
                T_HERO,
                C_PRIMARY,
                ALIGN_LEFT,
                FONT_COND_BOLD,
            );
            let watts_w = measure_text(&watts_str, T_HERO, FONT_COND_BOLD, layout.aspect);
            draw_text_font(
                "W",
                layout.content_x + watts_w + hu_to_x(UNIT_GAP_HU, layout.aspect),
                text_y_for_baseline(hero_base_y, T_UNIT),
                T_UNIT,
                C_MUTED,
                ALIGN_LEFT,
                FONT_COND_SEMI,
            );

            let wkg_color = if has_weight && has_power {
                zone.rgba
            } else if has_weight {
                C_PRIMARY
            } else {
                C_MUTED
            };
            draw_text_font(
                &wkg_str,
                layout.right_x,
                text_y_for_cap_top(hero_cap_y, T_HERO),
                T_HERO,
                wkg_color,
                ALIGN_RIGHT,
                FONT_COND_BOLD,
            );
            let sub_base_y = baseline_from_cap_top(layout.lcd_y + COMPACT_SUB_CAP_Y, T_SUB);
            draw_value_unit_right_baseline(
                &format!("{pct_ftp}"),
                "% FTP",
                layout.right_x,
                sub_base_y,
                layout.aspect,
                T_SUB,
                FONT_COND_SEMI,
                if has_power { C_PRIMARY } else { C_MUTED },
                PCT_GAP_HU,
            );

            // 2x2 Grid: SPEED | GRADE / CADENCE | • SCAN HEART
            let r1_lbl = layout.lcd_y + COMPACT_R1_LBL_CAP_Y;
            let r1_val = layout.lcd_y + COMPACT_R1_VAL_CAP_Y;
            let r2_lbl = layout.lcd_y + COMPACT_R2_LBL_CAP_Y;
            let r2_val = layout.lcd_y + COMPACT_R2_VAL_CAP_Y;

            draw_speed_cell(
                layout.content_x,
                r1_lbl,
                r1_val,
                layout.aspect,
                virt_speed,
                ingame_speed,
                speed_unit,
            );
            draw_metric_cell_tight(
                layout.col2_x,
                r1_lbl,
                r1_val,
                layout.aspect,
                "GRADE",
                &format!("{:+.1}", clean_signed_tenth(display_grade)),
                "%",
                hud_grade_color(display_grade),
                PCT_GAP_HU,
            );
            draw_metric_cell(
                layout.content_x,
                r2_lbl,
                r2_val,
                layout.aspect,
                "CADENCE",
                &format!("{:.0}", cmd.cadence_rpm.max(0.0)),
                "rpm",
                C_PRIMARY,
            );
            draw_label_with_leading_badge(
                "HEART",
                layout.right_x,
                r2_lbl,
                layout.aspect,
                hr_badge,
            );
            let hr_val_str = if has_hr {
                format!("{:.0}", cmd.heart_rate_bpm)
            } else {
                "--".to_string()
            };
            let r2_base_y = baseline_from_cap_top(r2_val, T_VAL);
            let mut hx = layout.col2_x;
            draw_text_font(
                &hr_val_str,
                hx,
                text_y_for_cap_top(r2_val, T_VAL),
                T_VAL,
                if has_hr { C_HR_LIVE } else { C_MUTED },
                ALIGN_LEFT,
                FONT_COND_BOLD,
            );
            hx += measure_text(&hr_val_str, T_VAL, FONT_COND_BOLD, layout.aspect)
                + hu_to_x(UNIT_GAP_HU, layout.aspect);
            draw_text_font(
                "bpm",
                hx,
                text_y_for_baseline(r2_base_y, T_UNIT),
                T_UNIT,
                C_MUTED,
                ALIGN_LEFT,
                FONT_COND_SEMI,
            );

            // Secondary row: DIST (+ smooth clipped sparkline) | TIME
            let sec_lbl = layout.lcd_y + COMPACT_SEC_LBL_CAP_Y;
            let sec_val = layout.lcd_y + COMPACT_SEC_VAL_CAP_Y;
            if let Some(rt) = frame.route.filter(|r| r.active) {
                draw_route_dist_cell(
                    layout,
                    sec_lbl,
                    sec_val,
                    layout.lcd_y + COMPACT_DIV_SEC,
                    layout.lcd_y + COMPACT_DIV_STEER,
                    rt,
                    imperial,
                );
            } else {
                draw_metric_cell(
                    layout.content_x,
                    sec_lbl,
                    sec_val,
                    layout.aspect,
                    "DIST",
                    &format!("{dist_val:.1}"),
                    dist_unit,
                    C_SOFT,
                );
            }
            draw_metric_cell(
                layout.col2_x,
                sec_lbl,
                sec_val,
                layout.aspect,
                "TIME",
                &format_duration(cmd.elapsed_s),
                "",
                C_SOFT,
            );

            draw_steer_bar(
                layout,
                layout.lcd_y + COMPACT_DIV_STEER,
                COMPACT_STEER_BAND_H,
                cmd,
                frame.autopilot,
            );
            draw_status_footer(
                layout,
                layout.lcd_y + COMPACT_DIV_FOOT,
                COMPACT_FOOT_BAND_H,
                cmd,
                frame.override_enabled,
            );
        }
    }

    fn draw_minimal(&self, layout: &HudLayout, frame: &HudFrame<'_>) {
        let mid_y = layout.y + layout.h * 0.5;
        let dot_sz_h = MINIMAL_DOT_H;
        let dot_sz_w = hu_to_x(dot_sz_h, layout.aspect);
        let dot_x = layout.lcd_x + hu_to_x(MINIMAL_PAD_X_HU, layout.aspect);
        let dot_y = mid_y - dot_sz_h * 0.5;
        let meta_cap_top = mid_y - cap_h(T_META) * 0.5;
        let meta_base_y = baseline_from_cap_top(meta_cap_top, T_META);

        let Some(cmd) = frame.cmd else {
            draw_rounded(
                dot_x,
                dot_y,
                dot_sz_w,
                dot_sz_h,
                C_MUTED,
                C_MUTED,
                dot_sz_h * 0.5,
                0.0,
            );
            let model = bike_model_name(frame.bike_idx.min(u8::MAX as usize) as u8);
            draw_text_font(
                &format!("OFFLINE  |  F11 {model}"),
                dot_x + dot_sz_w + hu_to_x(0.010, layout.aspect),
                text_y_for_cap_top(meta_cap_top, T_META),
                T_META,
                C_MUTED,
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
        let dot_color = if has_power { zone.rgba } else { C_MUTED };
        draw_rounded(
            dot_x,
            dot_y,
            dot_sz_w,
            dot_sz_h,
            dot_color,
            dot_color,
            dot_sz_h * 0.5,
            0.0,
        );

        let imperial = (cmd.flags & cmd_flags::IMPERIAL_UNITS) != 0;
        let (virt_speed, _, speed_unit) =
            resolve_speed_readout(&cmd, frame.actual_speed_mps, frame.on_bike, imperial);
        let display_grade = effective_display_grade_pct(&cmd, frame.smoothed_grade);
        let has_weight = cmd.rider_weight_kg.is_finite() && cmd.rider_weight_kg > 0.0;
        let wkg_num = if has_weight {
            format!("{:.2}", safe_power / cmd.rider_weight_kg)
        } else {
            "--".to_string()
        };
        let has_hr = cmd.heart_rate_bpm.is_finite() && cmd.heart_rate_bpm >= 1.0;
        let hr_num = if has_hr {
            format!("{:.0}", cmd.heart_rate_bpm)
        } else {
            "--".to_string()
        };
        let gap = hu_to_x(MINIMAL_ITEM_GAP_HU, layout.aspect);

        let mut cx = dot_x + dot_sz_w + hu_to_x(0.009, layout.aspect);

        // 1. Power (`150 W` at T_VAL + muted T_UNIT, centered vertically on pill mid)
        let val_cap_top = mid_y - cap_h(T_VAL) * 0.5;
        let val_base_y = baseline_from_cap_top(val_cap_top, T_VAL);
        let p_num = format!("{safe_power:.0}");
        draw_text_font(
            &p_num,
            cx,
            text_y_for_cap_top(val_cap_top, T_VAL),
            T_VAL,
            C_PRIMARY,
            ALIGN_LEFT,
            FONT_COND_BOLD,
        );
        cx += measure_text(&p_num, T_VAL, FONT_COND_BOLD, layout.aspect)
            + hu_to_x(UNIT_GAP_HU, layout.aspect);
        draw_text_font(
            "W",
            cx,
            text_y_for_baseline(val_base_y, T_UNIT),
            T_UNIT,
            C_MUTED,
            ALIGN_LEFT,
            FONT_COND_SEMI,
        );
        cx += measure_text("W", T_UNIT, FONT_COND_SEMI, layout.aspect) + gap;

        // 2. W/kg
        cx = draw_value_with_muted_unit_baseline(
            &wkg_num,
            "W/kg",
            cx,
            meta_base_y,
            layout.aspect,
            if has_weight { dot_color } else { C_MUTED },
            SUB_GAP_HU,
        ) + gap;

        // 3. Virtual speed
        cx = draw_value_with_muted_unit_baseline(
            &format!("{virt_speed:.1}"),
            speed_unit,
            cx,
            meta_base_y,
            layout.aspect,
            C_PRIMARY,
            SUB_GAP_HU,
        ) + gap;

        // 4. Grade with muted `%`
        cx = draw_value_with_muted_unit_baseline(
            &format!("{:+.1}", clean_signed_tenth(display_grade)),
            "%",
            cx,
            meta_base_y,
            layout.aspect,
            hud_grade_color(display_grade),
            PCT_GAP_HU,
        ) + gap;

        // 5. Heart rate
        cx = draw_value_with_muted_unit_baseline(
            &hr_num,
            "bpm",
            cx,
            meta_base_y,
            layout.aspect,
            if has_hr { C_HR_LIVE } else { C_MUTED },
            SUB_GAP_HU,
        );

        // 6. Optional `• CTRL OFF` only when Bike Control is disabled.
        if !frame.override_enabled {
            let badge = StatusBadge {
                label: "CTRL OFF",
                dot_rgba: C_ERR_DOT,
                txt_rgba: C_ERR_TXT,
            };
            draw_status_badge_left(cx + gap, meta_cap_top, layout.aspect, badge);
        }
    }
}

/// Draw `value` (`T_SUB`) + muted `unit` (`T_SUB`) aligned to `baseline_y`, returning end X.
fn draw_value_with_muted_unit_baseline(
    value: &str,
    unit: &str,
    x: f32,
    baseline_y: f32,
    aspect: f32,
    val_rgba: u32,
    gap_hu: f32,
) -> f32 {
    let ty = text_y_for_baseline(baseline_y, T_SUB);
    draw_text_font(value, x, ty, T_SUB, val_rgba, ALIGN_LEFT, FONT_COND_SEMI);
    let mut end_x = x + measure_text(value, T_SUB, FONT_COND_SEMI, aspect);
    if !unit.is_empty() {
        end_x += hu_to_x(gap_hu, aspect);
        draw_text_font(unit, end_x, ty, T_SUB, C_MUTED, ALIGN_LEFT, FONT_COND_SEMI);
        end_x += measure_text(unit, T_SUB, FONT_COND_SEMI, aspect);
    }
    end_x
}

/// Draw `value` (`T_SUB`) + muted `unit` (`T_SUB`) aligned to `cap_top_y`.
fn draw_value_with_muted_unit_cap_top(
    value: &str,
    unit: &str,
    x: f32,
    cap_top_y: f32,
    aspect: f32,
    val_rgba: u32,
    gap_hu: f32,
) {
    let base_y = baseline_from_cap_top(cap_top_y, T_SUB);
    draw_value_with_muted_unit_baseline(value, unit, x, base_y, aspect, val_rgba, gap_hu);
}

#[allow(clippy::too_many_arguments)]
fn draw_value_unit_right_baseline(
    value: &str,
    unit: &str,
    right_x: f32,
    baseline_y: f32,
    aspect: f32,
    val_size: f32,
    val_font: i32,
    val_rgba: u32,
    gap_hu: f32,
) {
    let mut val_right = right_x;
    if !unit.is_empty() {
        draw_text_font(
            unit,
            right_x,
            text_y_for_baseline(baseline_y, T_UNIT),
            T_UNIT,
            C_MUTED,
            ALIGN_RIGHT,
            FONT_COND_SEMI,
        );
        val_right -= measure_text(unit, T_UNIT, FONT_COND_SEMI, aspect) + hu_to_x(gap_hu, aspect);
    }
    draw_text_font(
        value,
        val_right,
        text_y_for_baseline(baseline_y, val_size),
        val_size,
        val_rgba,
        ALIGN_RIGHT,
        val_font,
    );
}

fn draw_status_badge_left(x: f32, cap_top_y: f32, aspect: f32, badge: StatusBadge) -> f32 {
    let dot_h = TOKEN_DOT_H;
    let dot_w = hu_to_x(dot_h, aspect);
    let cy = cap_top_y + cap_h(T_TAG) * 0.5;
    draw_status_dot(x, cy, dot_h, aspect, badge.dot_rgba);
    let tx = x + dot_w + hu_to_x(TOKEN_DOT_GAP_HU, aspect);
    draw_text_font(
        badge.label,
        tx,
        text_y_for_cap_top(cap_top_y, T_TAG),
        T_TAG,
        badge.txt_rgba,
        ALIGN_LEFT,
        FONT_COND_BOLD,
    );
    tx + measure_text(badge.label, T_TAG, FONT_COND_BOLD, aspect)
}

fn draw_status_badge_right(right_x: f32, cap_top_y: f32, aspect: f32, badge: StatusBadge) -> f32 {
    let text_w = measure_text(badge.label, T_TAG, FONT_COND_BOLD, aspect);
    let dot_h = TOKEN_DOT_H;
    let dot_w = hu_to_x(dot_h, aspect);
    let gap = hu_to_x(TOKEN_DOT_GAP_HU, aspect);
    draw_text_font(
        badge.label,
        right_x,
        text_y_for_cap_top(cap_top_y, T_TAG),
        T_TAG,
        badge.txt_rgba,
        ALIGN_RIGHT,
        FONT_COND_BOLD,
    );
    let dot_x = right_x - text_w - gap - dot_w;
    draw_status_dot(dot_x, cap_top_y + cap_h(T_TAG) * 0.5, dot_h, aspect, badge.dot_rgba);
    dot_x
}

fn draw_label_with_trailing_badge(
    label: &str,
    x: f32,
    cap_top_y: f32,
    aspect: f32,
    badge: Option<StatusBadge>,
) {
    draw_text_font(
        label,
        x,
        text_y_for_cap_top(cap_top_y, T_LABEL),
        T_LABEL,
        C_MUTED,
        ALIGN_LEFT,
        FONT_COND_SEMI,
    );
    if let Some(b) = badge {
        let lbl_w = measure_text(label, T_LABEL, FONT_COND_SEMI, aspect);
        draw_status_badge_left(
            x + lbl_w + hu_to_x(HDR_TOKEN_GAP_HU, aspect),
            cap_top_y,
            aspect,
            b,
        );
    }
}

fn draw_label_with_leading_badge(
    label: &str,
    right_x: f32,
    cap_top_y: f32,
    aspect: f32,
    badge: Option<StatusBadge>,
) {
    draw_text_font(
        label,
        right_x,
        text_y_for_cap_top(cap_top_y, T_LABEL),
        T_LABEL,
        C_MUTED,
        ALIGN_RIGHT,
        FONT_COND_SEMI,
    );
    if let Some(b) = badge {
        let lbl_w = measure_text(label, T_LABEL, FONT_COND_SEMI, aspect);
        let badge_right = right_x - lbl_w - hu_to_x(HDR_TOKEN_GAP_HU, aspect);
        draw_status_badge_right(badge_right, cap_top_y, aspect, b);
    }
}

fn draw_chart_now_tag(layout: &HudLayout) {
    let now_x = layout.chart_x + layout.chart_w * (UPCOMING_NOW_X as f32 / (CHART_W - 1) as f32);
    let tag_x = now_x + hu_to_x(0.0040, layout.aspect);
    let tag_cap_top = layout.elev_chart_y + layout.chart_h - 0.0040 - cap_h(T_TAG);
    let tag_w = measure_text("NOW", T_TAG, FONT_COND_BOLD, layout.aspect);
    let pad_x = hu_to_x(0.0020, layout.aspect);
    let pad_y = 0.0014;
    draw_rounded(
        tag_x - pad_x,
        tag_cap_top - pad_y,
        tag_w + pad_x * 2.0,
        cap_h(T_TAG) + pad_y * 2.0,
        0x0A0E_14CC,
        0x0A0E_14CC,
        0.0018,
        0.0,
    );
    draw_text_font(
        "NOW",
        tag_x,
        text_y_for_cap_top(tag_cap_top, T_TAG),
        T_TAG,
        C_SOFT,
        ALIGN_LEFT,
        FONT_COND_BOLD,
    );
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
        0xFFFF_FF1F,
        0xFFFF_FF1F,
        0.008,
        0.0011,
    );

    if online {
        let line_h = 0.0011;
        let line_w = hu_to_x(0.0011, layout.aspect);
        if layout.mode == hud_mode::FULL {
            draw_rect(layout.lcd_x, layout.lcd_y + FULL_DIV_B1_B2, layout.lcd_w, line_h, C_DIV);
            draw_rect(layout.lcd_x, layout.lcd_y + FULL_DIV_B2_B3, layout.lcd_w, line_h, C_DIV);
            draw_rect(layout.lcd_x, layout.lcd_y + FULL_DIV_B3_MID_H, layout.lcd_w, line_h, C_DIV);
            draw_rect(
                layout.col_mid_x - line_w * 0.5,
                layout.lcd_y + FULL_DIV_B2_B3,
                line_w,
                FULL_DIV_B3_B4 - FULL_DIV_B2_B3,
                C_DIV,
            );
            draw_rect(layout.lcd_x, layout.lcd_y + FULL_DIV_B3_B4, layout.lcd_w, line_h, C_DIV);
            draw_rect(layout.lcd_x, layout.lcd_y + FULL_DIV_B4_FOOT, layout.lcd_w, line_h, C_DIV);
        } else {
            draw_rect(layout.lcd_x, layout.lcd_y + COMPACT_DIV_HERO, layout.lcd_w, line_h, C_DIV);
            draw_rect(layout.lcd_x, layout.lcd_y + COMPACT_DIV_MID_H, layout.lcd_w, line_h, C_DIV);
            draw_rect(layout.lcd_x, layout.lcd_y + COMPACT_DIV_SEC, layout.lcd_w, line_h, C_DIV);
            draw_rect(
                layout.col_mid_x - line_w * 0.5,
                layout.lcd_y + COMPACT_DIV_HERO,
                line_w,
                COMPACT_DIV_STEER - COMPACT_DIV_HERO,
                C_DIV,
            );
            draw_rect(layout.lcd_x, layout.lcd_y + COMPACT_DIV_STEER, layout.lcd_w, line_h, C_DIV);
            draw_rect(layout.lcd_x, layout.lcd_y + COMPACT_DIV_FOOT, layout.lcd_w, line_h, C_DIV);
        }
    }

    // Subtle deadpan etched chin wordmark centered below the LCD in C_MUTED.
    let chin_center_x = layout.x + layout.w * 0.5;
    let chin_cap_top = layout.lcd_y + layout.lcd_h + (CHIN_H - cap_h(T_META)) * 0.5;
    draw_text_font(
        "WAHUU",
        chin_center_x,
        text_y_for_cap_top(chin_cap_top, T_META),
        T_META,
        C_MUTED,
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
    let gap = hu_to_x(0.005, layout.aspect);
    let led_w = (layout.lcd_w - gap * (count - 1) as f32) / count as f32;
    let led_h = 0.0062;
    let led_y = layout.y + 0.011;
    let radius = led_h * 0.5;
    let lbl_cap_top = led_y + led_h + 0.0045;
    let lbl_y = text_y_for_cap_top(lbl_cap_top, T_TAG);

    for (i, z) in palette.iter().enumerate() {
        let lx = layout.lcd_x + i as f32 * (led_w + gap);
        let lit = active_zone_idx.is_some_and(|idx| i <= idx);
        if lit {
            let halo = (z.rgba & 0xFFFF_FF00) | 0x44;
            let pad_x = hu_to_x(0.0018, layout.aspect);
            let pad_y = 0.0020;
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
        draw_text_font(
            z.short,
            lx + led_w * 0.5,
            lbl_y,
            T_TAG,
            if lit { z.rgba } else { C_MUTED },
            ALIGN_CENTER,
            FONT_COND_BOLD,
        );
    }
}

fn draw_offline_lcd(layout: &HudLayout, bike_idx: usize) {
    let cx = layout.lcd_x + layout.lcd_w * 0.5;
    let mid_y = layout.lcd_y + layout.lcd_h * 0.36;
    let model = bike_model_name(bike_idx.min(u8::MAX as usize) as u8);

    draw_text_font(
        "BRIDGE OFFLINE",
        cx,
        text_y_for_cap_top(mid_y, T_VAL),
        T_VAL,
        C_BRAKE,
        ALIGN_CENTER,
        FONT_COND_BOLD,
    );
    draw_text_font(
        "Start GTBikeVI.exe",
        cx,
        text_y_for_cap_top(mid_y + 0.025, T_META),
        T_META,
        C_MUTED,
        ALIGN_CENTER,
        FONT_COND_SEMI,
    );
    draw_text_font(
        &format!("F11 {model}  |  [ Model"),
        cx,
        text_y_for_cap_top(mid_y + 0.050, T_META),
        T_META,
        C_MUTED,
        ALIGN_CENTER,
        FONT_COND_SEMI,
    );
    draw_text_font(
        "\\ Cycle HUD  |  ] Auto",
        cx,
        text_y_for_cap_top(mid_y + 0.066, T_META),
        T_META,
        C_MUTED,
        ALIGN_CENTER,
        FONT_COND_SEMI,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_metric_cell_tight(
    x: f32,
    lbl_cap_y: f32,
    val_cap_y: f32,
    aspect: f32,
    label: &str,
    value: &str,
    unit: &str,
    value_rgba: u32,
    unit_gap_hu: f32,
) {
    draw_text_font(
        label,
        x,
        text_y_for_cap_top(lbl_cap_y, T_LABEL),
        T_LABEL,
        C_MUTED,
        ALIGN_LEFT,
        FONT_COND_SEMI,
    );
    let base_y = baseline_from_cap_top(val_cap_y, T_VAL);
    draw_text_font(
        value,
        x,
        text_y_for_cap_top(val_cap_y, T_VAL),
        T_VAL,
        value_rgba,
        ALIGN_LEFT,
        FONT_COND_BOLD,
    );
    if !unit.is_empty() {
        let vw = measure_text(value, T_VAL, FONT_COND_BOLD, aspect);
        draw_text_font(
            unit,
            x + vw + hu_to_x(unit_gap_hu, aspect),
            text_y_for_baseline(base_y, T_UNIT),
            T_UNIT,
            C_MUTED,
            ALIGN_LEFT,
            FONT_COND_SEMI,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_metric_cell(
    x: f32,
    lbl_cap_y: f32,
    val_cap_y: f32,
    aspect: f32,
    label: &str,
    value: &str,
    unit: &str,
    value_rgba: u32,
) {
    draw_metric_cell_tight(
        x,
        lbl_cap_y,
        val_cap_y,
        aspect,
        label,
        value,
        unit,
        value_rgba,
        UNIT_GAP_HU,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_speed_cell(
    x: f32,
    lbl_cap_y: f32,
    val_cap_y: f32,
    aspect: f32,
    virt_speed: f32,
    ingame_speed: Option<f32>,
    unit: &str,
) {
    draw_text_font(
        "SPEED",
        x,
        text_y_for_cap_top(lbl_cap_y, T_LABEL),
        T_LABEL,
        C_MUTED,
        ALIGN_LEFT,
        FONT_COND_SEMI,
    );
    let base_y = baseline_from_cap_top(val_cap_y, T_VAL);
    let val_str = format!("{virt_speed:.1}");
    let mut cx = x;
    draw_text_font(
        &val_str,
        cx,
        text_y_for_cap_top(val_cap_y, T_VAL),
        T_VAL,
        C_PRIMARY,
        ALIGN_LEFT,
        FONT_COND_BOLD,
    );
    cx += measure_text(&val_str, T_VAL, FONT_COND_BOLD, aspect) + hu_to_x(UNIT_GAP_HU, aspect);
    draw_text_font(
        unit,
        cx,
        text_y_for_baseline(base_y, T_UNIT),
        T_UNIT,
        C_MUTED,
        ALIGN_LEFT,
        FONT_COND_SEMI,
    );
    if let Some(actual) = ingame_speed {
        cx += measure_text(unit, T_UNIT, FONT_COND_SEMI, aspect)
            + hu_to_x(INLINE_SUB_GAP_HU, aspect);
        draw_value_with_muted_unit_baseline(
            &format!("{actual:.1}"),
            "IN-GAME",
            cx,
            base_y,
            aspect,
            C_PRIMARY,
            SUB_GAP_HU,
        );
    }
}

#[derive(Debug, Clone, PartialEq)]
struct RouteDistDisplay {
    header_text: &'static str,
    done_text: String,
    unit_text: &'static str,
    rem_text: String,
    progress: f32,
}

pub fn route_progress(rt: &RouteTarget) -> f32 {
    if !rt.total_distance_m.is_finite()
        || rt.total_distance_m <= 1.0
        || !rt.distance_done_m.is_finite()
    {
        return 0.0;
    }
    if rt.loop_route {
        let wrapped = rt.distance_done_m.max(0.0) % rt.total_distance_m;
        (wrapped / rt.total_distance_m).clamp(0.0, 1.0)
    } else {
        (rt.distance_done_m / rt.total_distance_m).clamp(0.0, 1.0)
    }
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
        format!("{rem_val:.1}")
    };
    let header_text = if rt.loop_route { "DIST · LP" } else { "DIST" };

    RouteDistDisplay {
        header_text,
        done_text: format!("{done_val:.1}"),
        unit_text,
        rem_text,
        progress: route_progress(rt),
    }
}

fn sparkline_bounds(layout: &HudLayout, cell_top: f32, cell_bot: f32) -> (f32, f32, f32, f32) {
    let x = layout.content_x;
    let right = layout.col_mid_x - hu_to_x(SPARK_RIGHT_PAD_HU, layout.aspect);
    let w = (right - x).max(0.0);
    let bot = cell_bot - SPARK_BOTTOM_PAD;
    let max_h = ((cell_bot - cell_top) * SPARK_MAX_HEIGHT_FRAC).max(0.004);
    let top = bot - max_h;
    (x, w, top, bot)
}

fn sample_route_profile(samples: &[u8], u: f32) -> f32 {
    let max_idx = samples.len() - 1;
    let pos = (u.clamp(0.0, 1.0)) * max_idx as f32;
    let lo = pos.floor() as usize;
    let hi = (lo + 1).min(max_idx);
    let t = pos - lo as f32;
    let s0 = f32::from(samples[lo]);
    let s1 = f32::from(samples[hi]);
    ((s0 + (s1 - s0) * t) / 255.0).clamp(0.0, 1.0)
}

fn draw_route_dist_sparkline(
    layout: &HudLayout,
    cell_top: f32,
    cell_bot: f32,
    rt: &RouteTarget,
    progress: f32,
) {
    let (spark_x, spark_w, spark_top, spark_bot) = sparkline_bounds(layout, cell_top, cell_bot);
    if spark_w <= 0.0 || spark_bot <= spark_top {
        return;
    }
    let span_h = spark_bot - spark_top;
    let split_x = spark_x + spark_w * progress.clamp(0.0, 1.0);
    let line_h: f32 = 0.0014;

    if rt.profile_samples.len() >= 2 {
        let col_w = spark_w / SPARK_COLS as f32;
        for i in 0..SPARK_COLS {
            let u = (i as f32 + 0.5) / SPARK_COLS as f32;
            let norm = sample_route_profile(&rt.profile_samples, u);
            let h = (span_h * (0.14 + 0.86 * norm)).min(span_h);
            let x = spark_x + i as f32 * col_w;
            let y = spark_bot - h;
            let (fill_col, cap_col) = if x + col_w * 0.5 <= split_x {
                (0x38BD_F838, 0x38BD_F8C8)
            } else {
                (0x6474_8B29, 0x94A3_B861)
            };
            draw_rect(x, y, col_w, h, fill_col);
            draw_rect(x, y, col_w, line_h.min(h), cap_col);
        }
    } else {
        let fill_w = (split_x - spark_x).max(0.0);
        if fill_w > 0.0 {
            draw_rect(spark_x, spark_top, fill_w, span_h, 0x38BD_F828);
        }
        draw_rect(spark_x, spark_bot - line_h, spark_w, line_h, 0x94A3_B844);
        if fill_w > 0.0 {
            draw_rect(spark_x, spark_bot - line_h, fill_w, line_h, 0x38BD_F8C8);
        }
    }

    // Thin vertical progress cursor aligned at current route progress.
    let cursor_w = hu_to_x(0.0010, layout.aspect);
    let cursor_x = (split_x - cursor_w * 0.5).clamp(spark_x, spark_x + spark_w - cursor_w);
    draw_rect(cursor_x, spark_top, cursor_w, span_h, 0x7DD3_FC99);
}

#[allow(clippy::too_many_arguments)]
fn draw_route_dist_cell(
    layout: &HudLayout,
    lbl_cap_y: f32,
    val_cap_y: f32,
    cell_top: f32,
    cell_bot: f32,
    rt: &RouteTarget,
    imperial: bool,
) {
    let display = format_route_dist(rt, imperial);
    draw_route_dist_sparkline(layout, cell_top, cell_bot, rt, display.progress);

    draw_text_font(
        display.header_text,
        layout.content_x,
        text_y_for_cap_top(lbl_cap_y, T_LABEL),
        T_LABEL,
        C_MUTED,
        ALIGN_LEFT,
        FONT_COND_SEMI,
    );

    let base_y = baseline_from_cap_top(val_cap_y, T_VAL);
    let mut cx = layout.content_x;
    draw_text_font(
        &display.done_text,
        cx,
        text_y_for_cap_top(val_cap_y, T_VAL),
        T_VAL,
        C_PRIMARY,
        ALIGN_LEFT,
        FONT_COND_BOLD,
    );
    cx += measure_text(&display.done_text, T_VAL, FONT_COND_BOLD, layout.aspect)
        + hu_to_x(UNIT_GAP_HU, layout.aspect);

    draw_text_font(
        display.unit_text,
        cx,
        text_y_for_baseline(base_y, T_UNIT),
        T_UNIT,
        C_MUTED,
        ALIGN_LEFT,
        FONT_COND_SEMI,
    );
    cx += measure_text(display.unit_text, T_UNIT, FONT_COND_SEMI, layout.aspect)
        + hu_to_x(INLINE_SUB_GAP_HU, layout.aspect);

    draw_value_with_muted_unit_baseline(
        &display.rem_text,
        "LEFT",
        cx,
        base_y,
        layout.aspect,
        C_PRIMARY,
        SUB_GAP_HU,
    );
}

#[inline]
fn draw_status_dot(x: f32, cy: f32, dot_h: f32, aspect: f32, col: u32) {
    let dot_w = hu_to_x(dot_h, aspect);
    draw_rounded(x, cy - dot_h * 0.5, dot_w, dot_h, col, col, dot_h * 0.5, 0.0);
}

fn draw_steer_bar(
    layout: &HudLayout,
    band_top: f32,
    band_h: f32,
    cmd: CommandPacket,
    autopilot: bool,
) {
    let braking = cmd.brake.is_finite() && cmd.brake > 0.05;
    let label_w = hu_to_x(STEER_LABEL_W_HU, layout.aspect);
    let right_reserve_w = hu_to_x(STEER_RIGHT_RESERVE_HU, layout.aspect);
    let track_x = layout.content_x + label_w;
    let track_w = (layout.content_w - label_w - right_reserve_w).max(0.0);
    let cap_top_y = band_top + (band_h - cap_h(T_LABEL)) * 0.5;
    let mid_y = cap_top_y + cap_h(T_LABEL) * 0.5;
    let track_h = 0.0056;
    let track_y = mid_y - track_h * 0.5;

    let (label, label_col) = if braking {
        ("BRAKE", C_BRAKE)
    } else {
        ("STEER", C_MUTED)
    };
    draw_text_font(
        label,
        layout.content_x,
        text_y_for_cap_top(cap_top_y, T_LABEL),
        T_LABEL,
        label_col,
        ALIGN_LEFT,
        FONT_COND_SEMI,
    );

    draw_rounded(
        track_x,
        track_y,
        track_w,
        track_h,
        0x1820_2CFF,
        0x1820_2CFF,
        track_h * 0.5,
        0.0,
    );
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
            track_h * 0.5,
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
            draw_rounded(
                bar_x,
                track_y,
                half_w,
                track_h,
                0x38BD_F8FF,
                0x0EA5_E9FF,
                0.002,
                0.0,
            );
        }
    }
    let tick_w = hu_to_x(0.0014, layout.aspect);
    draw_rect(
        center_x - tick_w * 0.5,
        track_y - 0.0015,
        tick_w,
        track_h + 0.003,
        0xFFFF_FF73,
    );

    let badge = steer_status_badge(cmd.flags, autopilot);
    let angle_right = if let Some(b) = badge {
        let badge_left = draw_status_badge_right(layout.right_x, cap_top_y, layout.aspect, b);
        badge_left - hu_to_x(STEER_ANGLE_MODE_GAP_HU, layout.aspect)
    } else {
        layout.right_x
    };

    let base_y = baseline_from_cap_top(cap_top_y, T_SUB);
    if braking {
        let pct_str = format!("{:.0}", (cmd.brake.clamp(0.0, 1.0) * 100.0).round());
        draw_value_unit_right_baseline(
            &pct_str,
            "%",
            angle_right,
            base_y,
            layout.aspect,
            T_SUB,
            FONT_COND_BOLD,
            C_BRAKE,
            PCT_GAP_HU,
        );
    } else {
        let deg_str = format!("{:+.1}°", clean_signed_tenth(cmd.steer_angle_deg));
        draw_text_font(
            &deg_str,
            angle_right,
            text_y_for_baseline(base_y, T_SUB),
            T_SUB,
            C_PRIMARY,
            ALIGN_RIGHT,
            FONT_COND_BOLD,
        );
    }
}

fn footer_badges(flags: u16, override_enabled: bool) -> (Option<StatusBadge>, Option<StatusBadge>) {
    let left = (!override_enabled).then_some(StatusBadge {
        label: "BIKE CTRL OFF",
        dot_rgba: C_ERR_DOT,
        txt_rgba: C_ERR_TXT,
    });
    let right = ((flags & cmd_flags::RECORDING) != 0).then_some(StatusBadge {
        label: "REC",
        dot_rgba: C_ERR_DOT,
        txt_rgba: C_ERR_TXT,
    });
    (left, right)
}

fn draw_status_footer(
    layout: &HudLayout,
    band_top: f32,
    band_h: f32,
    cmd: CommandPacket,
    override_enabled: bool,
) {
    let cap_top_y = band_top + (band_h - cap_h(T_TAG)) * 0.5;
    let (left, right) = footer_badges(cmd.flags, override_enabled);
    if let Some(badge) = left {
        draw_status_badge_left(layout.content_x, cap_top_y, layout.aspect, badge);
    }
    if let Some(badge) = right {
        draw_status_badge_right(layout.right_x, cap_top_y, layout.aspect, badge);
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hud_gfx::estimate_text_width_hu;

    #[test]
    fn typography_ratios_and_metric_alignment_match_v5_spec() {
        assert!((T_VAL - T_HERO * (22.0 / 32.0)).abs() < 1e-6);
        assert!((T_META - T_HERO * (11.0 / 32.0)).abs() < 1e-6);
        assert_eq!(T_SUB, T_META);
        assert_eq!(T_LABEL, T_META);
        assert_eq!(T_TAG, T_META);
        assert_eq!(T_UNIT, T_META);
        assert_eq!(C_MUTED, 0x7C8B_A1FF);
        assert_eq!(C_PRIMARY, 0xF8FA_FCFF);

        // Hero cap-top matches top sub-read cap-top; hero baseline matches bottom sub-read & unit baseline.
        let hero_cap = 0.0223;
        let hero_base = baseline_from_cap_top(hero_cap, T_HERO);
        let hero_y = text_y_for_cap_top(hero_cap, T_HERO);
        let top_sub_y = text_y_for_cap_top(hero_cap, T_SUB);
        let bot_sub_y = text_y_for_baseline(hero_base, T_SUB);
        let unit_y = text_y_for_baseline(hero_base, T_UNIT);

        assert!(((hero_y + FONT_CAP_TOP_FRAC * T_HERO) - (top_sub_y + FONT_CAP_TOP_FRAC * T_SUB)).abs() < 1e-6);
        assert!(((hero_y + FONT_BASELINE_FRAC * T_HERO) - (bot_sub_y + FONT_BASELINE_FRAC * T_SUB)).abs() < 1e-6);
        assert!(((hero_y + FONT_BASELINE_FRAC * T_HERO) - (unit_y + FONT_BASELINE_FRAC * T_UNIT)).abs() < 1e-6);
        assert!(top_sub_y + FONT_BASELINE_FRAC * T_SUB < bot_sub_y + FONT_CAP_TOP_FRAC * T_SUB);
    }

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
    fn per_sensor_flags_prevent_mock_bleed_and_select_autosteer_mode() {
        // FTMS MOCK_MODE alone must NOT paint blue MOCK onto HR or Steer.
        let ftms_mock_only = cmd_flags::MOCK_MODE;
        assert_eq!(power_status_badge(ftms_mock_only).map(|b| b.label), Some("MOCK"));
        assert_eq!(power_status_badge(ftms_mock_only).map(|b| b.dot_rgba), Some(C_MOCK_DOT));
        assert_eq!(hr_status_badge(ftms_mock_only, false), None);
        assert_eq!(steer_status_badge(ftms_mock_only, false), None);

        // FTMS live connected shows no badge; FTMS_SCANNING or !TRAINER_OK shows SCAN.
        assert_eq!(power_status_badge(cmd_flags::TRAINER_OK), None);
        assert_eq!(
            power_status_badge(cmd_flags::TRAINER_OK | cmd_flags::FTMS_SCANNING).map(|b| b.label),
            Some("SCAN")
        );
        assert_eq!(power_status_badge(0).map(|b| b.label), Some("SCAN"));

        // Per-sensor HRM flags.
        assert_eq!(hr_status_badge(cmd_flags::MOCK_HRM, false).map(|b| b.label), Some("MOCK"));
        assert_eq!(hr_status_badge(cmd_flags::HRM_SCANNING, false).map(|b| b.label), Some("SCAN"));
        assert_eq!(hr_status_badge(cmd_flags::HRM_SCANNING, true), None);

        // Per-sensor Sterzo & autosteer mode flags.
        assert_eq!(
            steer_status_badge(cmd_flags::AUTO_NATIVE_AI, true).map(|b| b.label),
            Some("AUTO · AI")
        );
        assert_eq!(steer_status_badge(0, true).map(|b| b.label), Some("AUTO · ROAD"));
        assert_eq!(
            steer_status_badge(cmd_flags::MOCK_STERZO, false).map(|b| b.label),
            Some("MOCK")
        );
        assert_eq!(
            steer_status_badge(cmd_flags::STERZO_SCANNING, false).map(|b| b.label),
            Some("SCAN")
        );
        assert_eq!(
            steer_status_badge(cmd_flags::STERZO_SCANNING | cmd_flags::STERZO_OK, false),
            None
        );
        assert_eq!(steer_status_badge(cmd_flags::STERZO_OK, false), None);
    }

    #[test]
    fn selective_trainer_grade_and_override_behave_per_spec() {
        let mut cmd = CommandPacket {
            trainer_grade_pct: 1.0,
            grade_override_pct: 4.5,
            ..CommandPacket::default()
        };
        // Normal grade from game smoothed_grade.
        let disp = effective_display_grade_pct(&cmd, 1.1);
        assert!((disp - 1.1).abs() < 1e-6);
        assert!(!should_show_trainer_grade(&cmd, disp)); // |1.0 - 1.1| = 0.1 < 0.25

        // Exact 0.25 threshold triggers inline TRAINER readout.
        cmd.trainer_grade_pct = 0.85;
        assert!(should_show_trainer_grade(&cmd, disp)); // |0.85 - 1.1| = 0.25
        cmd.trainer_grade_pct = 0.6;
        assert!(should_show_trainer_grade(&cmd, disp));

        // GRADE_OVERRIDE switches displayed grade to override value.
        cmd.flags |= cmd_flags::GRADE_OVERRIDE;
        let ov_disp = effective_display_grade_pct(&cmd, 1.1);
        assert!((ov_disp - 4.5).abs() < 1e-6);
        assert!(should_show_trainer_grade(&cmd, ov_disp));
        cmd.trainer_grade_pct = 4.4;
        assert!(!should_show_trainer_grade(&cmd, ov_disp));
    }

    #[test]
    fn speed_readout_uses_virtual_primary_and_selective_ingame_sub() {
        let cmd = CommandPacket {
            target_speed_mps: 1.609_344, // 3.6 mph / 5.79 km/h
            ..CommandPacket::default()
        };

        // Imperial diverging: |3.6 - 0.5| >= 0.3 mph -> shows IN-GAME.
        let (virt, ingame, unit) = resolve_speed_readout(&cmd, 0.223_52, true, true);
        assert!((virt - 3.6).abs() < 0.05);
        assert_eq!(unit, "mph");
        assert!(ingame.is_some_and(|v| (v - 0.5).abs() < 0.05));

        // Imperial synced: diff < 0.3 mph -> hidden.
        let (_, synced, _) = resolve_speed_readout(&cmd, 1.52, true, true);
        assert!(synced.is_none());

        // Off-bike never shows IN-GAME divergence even when actual == 0.
        let (_, off_bike, _) = resolve_speed_readout(&cmd, 0.0, false, true);
        assert!(off_bike.is_none());

        // Metric threshold is 0.5 km/h.
        let met_cmd = CommandPacket {
            target_speed_mps: 10.0, // 36.0 km/h
            ..CommandPacket::default()
        };
        assert!(resolve_speed_readout(&met_cmd, 9.9, true, false).1.is_none()); // diff 0.36 < 0.5
        assert!(resolve_speed_readout(&met_cmd, 9.8, true, false).1.is_some()); // diff 0.72 >= 0.5
        assert_eq!(resolve_speed_readout(&met_cmd, 9.8, true, false).2, "km/h");
    }

    #[test]
    fn aspect_locked_layout_preserves_proportions_and_bounds() {
        let a_16_9 = 16.0 / 9.0;
        let a_21_9 = 5120.0 / 2160.0;

        for mode in [hud_mode::FULL, hud_mode::COMPACT, hud_mode::MINIMAL] {
            let l1 = HudLayout::compute(a_16_9, mode);
            let l2 = HudLayout::compute(a_21_9, mode);

            assert!(
                (l1.physical_aspect() - l2.physical_aspect()).abs() < 1e-4,
                "mode {mode}: 16:9 ratio {} != 21:9 ratio {}",
                l1.physical_aspect(),
                l2.physical_aspect()
            );
            assert!((l1.h - l2.h).abs() < 1e-5);

            for l in [l1, l2] {
                assert!(l.x - l.nub_w >= 0.0, "left nub out of bounds for mode {mode}");
                assert!(l.x + l.w + l.nub_w <= 1.0, "right nub out of bounds for mode {mode}");
                assert!(l.y >= 0.0, "top out of bounds for mode {mode}");
                assert!(l.y + l.h <= 1.0, "bottom out of bounds for mode {mode}");
                assert!(l.lcd_x >= l.x && l.lcd_x + l.lcd_w <= l.x + l.w);
                assert!(l.lcd_y >= l.y && l.lcd_y + l.lcd_h <= l.y + l.h);
                if mode == hud_mode::FULL {
                    assert!(l.chart_x >= l.lcd_x && l.chart_x + l.chart_w <= l.lcd_x + l.lcd_w);
                    assert!(FULL_B1_LBL_CAP_Y + cap_h(T_LABEL) < FULL_B1_HERO_CAP_Y);
                    assert!(FULL_B1_HERO_CAP_Y + cap_h(T_HERO) < FULL_PWR_CHART_Y);
                    assert!(FULL_PWR_CHART_Y + l.chart_h < FULL_DIV_B1_B2);

                    assert!(FULL_DIV_B1_B2 < FULL_B2_LBL_CAP_Y);
                    assert!(FULL_B2_LBL_CAP_Y + cap_h(T_LABEL) < FULL_B2_HERO_CAP_Y);
                    assert!(FULL_B2_HERO_CAP_Y + cap_h(T_HERO) < FULL_ELEV_CHART_Y);
                    assert!(FULL_ELEV_CHART_Y + l.chart_h < FULL_DIV_B2_B3);

                    assert!(FULL_DIV_B2_B3 < FULL_R1_LBL_CAP_Y);
                    assert!(FULL_R1_LBL_CAP_Y + cap_h(T_LABEL) < FULL_R1_VAL_CAP_Y);
                    assert!(FULL_R1_VAL_CAP_Y + cap_h(T_VAL) < FULL_DIV_B3_MID_H);
                    assert!(FULL_DIV_B3_MID_H < FULL_R2_LBL_CAP_Y);
                    assert!(FULL_R2_LBL_CAP_Y + cap_h(T_LABEL) < FULL_R2_VAL_CAP_Y);
                    let r2_val_base = FULL_R2_VAL_CAP_Y + cap_h(T_VAL);
                    let (sx, sw, st, sb) =
                        sparkline_bounds(&l, l.lcd_y + FULL_DIV_B3_MID_H, l.lcd_y + FULL_DIV_B3_B4);
                    assert!((sx - l.content_x).abs() < 1e-6, "sparkline must not bleed left");
                    assert!(sx + sw <= l.col_mid_x, "sparkline must not cross divider");
                    assert!(
                        sb - st <= (FULL_DIV_B3_B4 - FULL_DIV_B3_MID_H) * (SPARK_MAX_HEIGHT_FRAC + 0.01)
                    );
                    assert!(
                        l.lcd_y + r2_val_base < st,
                        "DIST value baseline must sit strictly above route sparkline"
                    );

                    assert!((FULL_DIV_B3_B4 + FULL_STEER_BAND_H - FULL_DIV_B4_FOOT).abs() < 1e-5);
                    assert!((FULL_DIV_B4_FOOT + FULL_FOOT_BAND_H - l.lcd_h).abs() < 1e-5);
                    let chart_phys_aspect = (l.chart_w * l.aspect) / l.chart_h;
                    let tex_aspect = CHART_W as f32 / CHART_H as f32;
                    assert!((chart_phys_aspect - tex_aspect).abs() < 1e-3);
                } else if mode == hud_mode::COMPACT {
                    assert!(COMPACT_HDR_CAP_Y + cap_h(T_LABEL) < COMPACT_HERO_CAP_Y);
                    assert!(COMPACT_HERO_CAP_Y + cap_h(T_HERO) < COMPACT_SUB_CAP_Y);
                    assert!(COMPACT_SUB_CAP_Y + cap_h(T_SUB) < COMPACT_DIV_HERO);
                    assert!(COMPACT_DIV_HERO < COMPACT_R1_LBL_CAP_Y);
                    assert!(COMPACT_R1_VAL_CAP_Y + cap_h(T_VAL) < COMPACT_DIV_MID_H);
                    assert!(COMPACT_R2_VAL_CAP_Y + cap_h(T_VAL) < COMPACT_DIV_SEC);
                    let sec_base = COMPACT_SEC_VAL_CAP_Y + cap_h(T_VAL);
                    let (sx, sw, st, _) =
                        sparkline_bounds(&l, l.lcd_y + COMPACT_DIV_SEC, l.lcd_y + COMPACT_DIV_STEER);
                    assert!((sx - l.content_x).abs() < 1e-6);
                    assert!(sx + sw <= l.col_mid_x);
                    assert!(l.lcd_y + sec_base < st);
                    assert!((COMPACT_DIV_STEER + COMPACT_STEER_BAND_H - COMPACT_DIV_FOOT).abs() < 1e-5);
                    assert!((COMPACT_DIV_FOOT + COMPACT_FOOT_BAND_H - l.lcd_h).abs() < 1e-5);
                }
            }
        }
    }

    #[test]
    fn footer_steer_and_minimal_fit_within_bounds() {
        for aspect in [16.0 / 9.0, 5120.0 / 2160.0] {
            for mode in [hud_mode::FULL, hud_mode::COMPACT] {
                let layout = HudLayout::compute(aspect, mode);
                let dot_w = hu_to_x(TOKEN_DOT_H, layout.aspect);
                let gap = hu_to_x(TOKEN_DOT_GAP_HU, layout.aspect);
                let left_w = dot_w + gap + estimate_text_width_hu("BIKE CTRL OFF", T_TAG) / layout.aspect;
                let right_w = dot_w + gap + estimate_text_width_hu("REC", T_TAG) / layout.aspect;
                let min_clear = hu_to_x(0.016, layout.aspect);
                assert!(
                    left_w + min_clear + right_w <= layout.content_w,
                    "footer overflow for mode={mode} aspect={aspect:.3}"
                );

                // Steer bar row worst-case badge (`• AUTO · ROAD`) + angle (`-35.0°`).
                let mode_w_hu =
                    TOKEN_DOT_H + TOKEN_DOT_GAP_HU + estimate_text_width_hu("AUTO · ROAD", T_TAG);
                let angle_w_hu = estimate_text_width_hu("-35.0°", T_SUB);
                assert!(
                    mode_w_hu <= STEER_MODE_RESERVE_HU,
                    "AUTO · ROAD ({mode_w_hu:.4} HU) exceeds reserve ({STEER_MODE_RESERVE_HU:.4} HU)"
                );
                assert!(
                    angle_w_hu <= STEER_ANGLE_RESERVE_HU,
                    "-35.0° ({angle_w_hu:.4} HU) exceeds reserve ({STEER_ANGLE_RESERVE_HU:.4} HU)"
                );
                let track_w = layout.content_w
                    - hu_to_x(STEER_LABEL_W_HU, layout.aspect)
                    - hu_to_x(STEER_RIGHT_RESERVE_HU, layout.aspect);
                assert!(
                    track_w >= hu_to_x(0.100, layout.aspect),
                    "steer track too narrow: {track_w:.4}"
                );
            }

            // Minimal pill worst-case dynamic width with CTRL OFF.
            let min_layout = HudLayout::compute(aspect, hud_mode::MINIMAL);
            let worst_hu = MINIMAL_PAD_X_HU * 2.0
                + MINIMAL_DOT_H
                + 0.009
                + estimate_text_width_hu("1000", T_VAL)
                + UNIT_GAP_HU
                + estimate_text_width_hu("W", T_UNIT)
                + MINIMAL_ITEM_GAP_HU
                + estimate_text_width_hu("6.50", T_SUB)
                + SUB_GAP_HU
                + estimate_text_width_hu("W/kg", T_SUB)
                + MINIMAL_ITEM_GAP_HU
                + estimate_text_width_hu("100.0", T_SUB)
                + SUB_GAP_HU
                + estimate_text_width_hu("km/h", T_SUB)
                + MINIMAL_ITEM_GAP_HU
                + estimate_text_width_hu("+12.5", T_SUB)
                + PCT_GAP_HU
                + estimate_text_width_hu("%", T_SUB)
                + MINIMAL_ITEM_GAP_HU
                + estimate_text_width_hu("199", T_SUB)
                + SUB_GAP_HU
                + estimate_text_width_hu("bpm", T_SUB)
                + MINIMAL_ITEM_GAP_HU
                + TOKEN_DOT_H
                + TOKEN_DOT_GAP_HU
                + estimate_text_width_hu("CTRL OFF", T_TAG);
            assert!(
                hu_to_x(worst_hu, min_layout.aspect) <= min_layout.lcd_w,
                "MIN pill worst-case overflow: {worst_hu:.4} HU vs lcd_w_hu={:.4}",
                min_layout.lcd_w * min_layout.aspect
            );
        }
    }

    #[test]
    fn route_progress_wraps_loops_and_clamps_non_loops() {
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

        let looped = RouteTarget {
            loop_route: true,
            distance_done_m: 1250.0,
            ..base.clone()
        };
        assert!((route_progress(&looped) - 0.25).abs() < 1e-6);

        let looped_exact = RouteTarget {
            loop_route: true,
            distance_done_m: 2000.0,
            ..base.clone()
        };
        assert_eq!(route_progress(&looped_exact), 0.0);

        let looped_neg = RouteTarget {
            loop_route: true,
            distance_done_m: -50.0,
            ..base.clone()
        };
        assert_eq!(route_progress(&looped_neg), 0.0);

        let zero_total = RouteTarget {
            total_distance_m: 0.0,
            distance_done_m: 500.0,
            ..base.clone()
        };
        assert_eq!(route_progress(&zero_total), 0.0);

        let nan_done = RouteTarget {
            distance_done_m: f32::NAN,
            ..base
        };
        assert_eq!(route_progress(&nan_done), 0.0);
    }

    #[test]
    fn route_mode_dist_cell_formats_v5_and_fits_left_column() {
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
                distance_done_m: 36_853.9776, // 22.9 mi
                distance_remaining_m: 225_469.0944, // 140.1 mi
                total_distance_m: 262_323.072,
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

        let km_fmt = format_route_dist(&routes[0], false);
        assert_eq!(km_fmt.header_text, "DIST");
        assert_eq!(km_fmt.done_text, "4.2");
        assert_eq!(km_fmt.unit_text, "km");
        assert_eq!(km_fmt.rem_text, "11.8");

        let mi_fmt = format_route_dist(&routes[1], true);
        assert_eq!(mi_fmt.header_text, "DIST · LP");
        assert_eq!(mi_fmt.done_text, "22.9");
        assert_eq!(mi_fmt.unit_text, "mi");
        assert_eq!(mi_fmt.rem_text, "140.1");

        let finished = RouteTarget {
            active: true,
            distance_done_m: 16_000.0,
            distance_remaining_m: 10.0,
            total_distance_m: 16_000.0,
            ..RouteTarget::default()
        };
        assert_eq!(format_route_dist(&finished, false).rem_text, "0.0");

        for aspect in [16.0 / 9.0, 5120.0 / 2160.0] {
            for mode in [hud_mode::FULL, hud_mode::COMPACT] {
                let layout = HudLayout::compute(aspect, mode);
                let col_w = layout.col_mid_x - hu_to_x(CELL_MID_GAP_HU, layout.aspect) - layout.content_x;
                for rt in &routes {
                    for imperial in [false, true] {
                        let d = format_route_dist(rt, imperial);
                        let val_w = estimate_text_width_hu(&d.done_text, T_VAL) / layout.aspect
                            + hu_to_x(UNIT_GAP_HU, layout.aspect)
                            + estimate_text_width_hu(d.unit_text, T_UNIT) / layout.aspect
                            + hu_to_x(INLINE_SUB_GAP_HU, layout.aspect)
                            + estimate_text_width_hu(&d.rem_text, T_SUB) / layout.aspect
                            + hu_to_x(SUB_GAP_HU, layout.aspect)
                            + estimate_text_width_hu("LEFT", T_SUB) / layout.aspect;
                        assert!(
                            val_w <= col_w,
                            "DIST value overflow mode={mode} aspect={aspect:.3} imp={imperial} val='{} {} {} LEFT' val_w={val_w:.4} col_w={col_w:.4}",
                            d.done_text,
                            d.unit_text,
                            d.rem_text
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn upcoming_terrain_tag_formats_imperial_and_metric() {
        assert!(format_upcoming_terrain_tag(None, true).is_none());
        let rt = RouteTarget {
            active: true,
            upcoming_step_m: 50,
            upcoming_elev_dm: (0i16..41).map(|i| 100 + (i.min(20)) * 5 + (i - 20).max(0) * 0).collect(),
            ..RouteTarget::default()
        };
        let imp = format_upcoming_terrain_tag(Some(&rt), true).expect("imperial tag");
        assert!(imp.starts_with("NEXT 1.2 mi · Δ "), "unexpected: {imp}");
        assert!(imp.ends_with(" ft"), "unexpected: {imp}");

        let met = format_upcoming_terrain_tag(Some(&rt), false).expect("metric tag");
        assert_eq!(met, "NEXT 2.0 km · Δ 10 m");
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
    fn quiet_footer_state_matches_v5_rules() {
        assert_eq!(footer_badges(0, true), (None, None));
        assert_eq!(
            footer_badges(cmd_flags::RECORDING, true).0,
            None,
            "left footer must be empty when override_enabled = true"
        );
        assert_eq!(
            footer_badges(cmd_flags::RECORDING, true).1.map(|b| b.label),
            Some("REC")
        );
        let (off_l, off_r) = footer_badges(0, false);
        assert_eq!(off_l.map(|b| b.label), Some("BIKE CTRL OFF"));
        assert_eq!(off_r, None);
        let (both_l, both_r) = footer_badges(cmd_flags::RECORDING, false);
        assert_eq!(both_l.map(|b| b.label), Some("BIKE CTRL OFF"));
        assert_eq!(both_r.map(|b| b.label), Some("REC"));
    }
}
