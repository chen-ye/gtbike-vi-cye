//! Pure-Rust cycling zone classification, 5-minute ring buffer, and premultiplied BGRA
//! rasterizer for the WAHUU physical bike computer charts.

pub const DEFAULT_FTP_W: f32 = 250.0;
pub const HISTORY_CAPACITY: usize = 300;
pub const CHART_W: usize = 240;
pub const CHART_H: usize = 56;
pub const CHART_PIXELS: usize = CHART_W * CHART_H;
const ELEV_GAIN_DEADBAND_M: f32 = 0.25;
const ELEV_GAIN_MAX_STEP_M: f32 = 25.0;

const BG_R: u8 = 0x0E;
const BG_G: u8 = 0x14;
const BG_B: u8 = 0x1D;
const BG_A: u8 = 235; // ~92% alpha

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZoneInfo {
    pub idx: usize,
    pub short: &'static str,
    pub tag: &'static str,
    pub rgba: u32,
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

const ZONES: [ZoneInfo; 7] = [
    ZoneInfo {
        idx: 0,
        short: "Z1",
        tag: "Z1 REC",
        rgba: 0x94A3_B8FF,
        r: 0x94,
        g: 0xA3,
        b: 0xB8,
    },
    ZoneInfo {
        idx: 1,
        short: "Z2",
        tag: "Z2 END",
        rgba: 0x38BD_F8FF,
        r: 0x38,
        g: 0xBD,
        b: 0xF8,
    },
    ZoneInfo {
        idx: 2,
        short: "Z3",
        tag: "Z3 TMP",
        rgba: 0x22C5_5EFF,
        r: 0x22,
        g: 0xC5,
        b: 0x5E,
    },
    ZoneInfo {
        idx: 3,
        short: "Z4",
        tag: "Z4 THR",
        rgba: 0xFACC_15FF,
        r: 0xFA,
        g: 0xCC,
        b: 0x15,
    },
    ZoneInfo {
        idx: 4,
        short: "Z5",
        tag: "Z5 VO2",
        rgba: 0xFB92_3CFF,
        r: 0xFB,
        g: 0x92,
        b: 0x3C,
    },
    ZoneInfo {
        idx: 5,
        short: "Z6",
        tag: "Z6 ANA",
        rgba: 0xF43F_5EFF,
        r: 0xF4,
        g: 0x3F,
        b: 0x5E,
    },
    ZoneInfo {
        idx: 6,
        short: "Z7",
        tag: "Z7 NEU",
        rgba: 0xC084_FCFF,
        r: 0xC0,
        g: 0x84,
        b: 0xFC,
    },
];

pub const fn zone_palette() -> [ZoneInfo; 7] {
    ZONES
}

pub fn effective_ftp(ftp_w: f32) -> f32 {
    if ftp_w.is_finite() && ftp_w > 0.0 {
        ftp_w
    } else {
        DEFAULT_FTP_W
    }
}

pub fn classify_zone(power_w: f32, ftp_w: f32) -> ZoneInfo {
    let ftp = effective_ftp(ftp_w);
    let p = if power_w.is_finite() {
        power_w.max(0.0)
    } else {
        0.0
    };
    let ratio = p / ftp;
    if ratio <= 0.55 {
        ZONES[0]
    } else if ratio <= 0.75 {
        ZONES[1]
    } else if ratio <= 0.90 {
        ZONES[2]
    } else if ratio <= 1.05 {
        ZONES[3]
    } else if ratio <= 1.20 {
        ZONES[4]
    } else if ratio <= 1.50 {
        ZONES[5]
    } else {
        ZONES[6]
    }
}

pub fn grade_color_rgb(grade_pct: f32) -> (u8, u8, u8) {
    if !grade_pct.is_finite() {
        return (0xCB, 0xD5, 0xE1);
    }
    if grade_pct >= 8.0 {
        (0xEF, 0x44, 0x44)
    } else if grade_pct >= 3.0 {
        (0xF5, 0x9E, 0x0B)
    } else if grade_pct <= -1.0 {
        (0x22, 0xC5, 0x5E)
    } else {
        (0xCB, 0xD5, 0xE1)
    }
}

pub fn grade_color_rgba(grade_pct: f32) -> u32 {
    let (r, g, b) = grade_color_rgb(grade_pct);
    (u32::from(r) << 24) | (u32::from(g) << 16) | (u32::from(b) << 8) | 0xFF
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HistorySample {
    pub power_w: f32,
    pub hr_bpm: f32,
    pub elev_m: f32,
    pub grade_pct: f32,
}

pub struct RideHistory {
    samples: [HistorySample; HISTORY_CAPACITY],
    head: usize,
    count: usize,
    last_elapsed_s: Option<u32>,
    elev_gain_m: f32,
    last_elev_m: Option<f32>,
}

impl Default for RideHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl RideHistory {
    pub fn new() -> Self {
        Self {
            samples: [HistorySample::default(); HISTORY_CAPACITY],
            head: 0,
            count: 0,
            last_elapsed_s: None,
            elev_gain_m: 0.0,
            last_elev_m: None,
        }
    }

    pub fn push(&mut self, sample: HistorySample, on_bike: bool) {
        if sample.elev_m.is_finite() {
            if !on_bike {
                // Re-anchor while off-bike so walking/cars/helicopters do not inflate cycling climb.
                self.last_elev_m = Some(sample.elev_m);
            } else {
                match self.last_elev_m {
                    None => self.last_elev_m = Some(sample.elev_m),
                    Some(prev) => {
                        let delta = sample.elev_m - prev;
                        if delta > ELEV_GAIN_MAX_STEP_M {
                            // Map teleport / spawn snap: re-anchor without inflating climb.
                            self.last_elev_m = Some(sample.elev_m);
                        } else if delta > ELEV_GAIN_DEADBAND_M {
                            self.elev_gain_m += delta;
                            self.last_elev_m = Some(sample.elev_m);
                        } else if delta < -ELEV_GAIN_DEADBAND_M {
                            self.last_elev_m = Some(sample.elev_m);
                        }
                    }
                }
            }
        }
        self.samples[self.head] = HistorySample {
            power_w: sanitize_nonneg(sample.power_w),
            hr_bpm: sanitize_nonneg(sample.hr_bpm),
            elev_m: sanitize_finite(sample.elev_m),
            grade_pct: sanitize_finite(sample.grade_pct),
        };
        self.head = (self.head + 1) % HISTORY_CAPACITY;
        if self.count < HISTORY_CAPACITY {
            self.count += 1;
        }
    }

    pub fn clear(&mut self) {
        self.head = 0;
        self.count = 0;
        self.last_elapsed_s = None;
        self.elev_gain_m = 0.0;
        self.last_elev_m = None;
    }

    pub fn elev_gain_m(&self) -> f32 {
        self.elev_gain_m
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn len(&self) -> usize {
        self.count
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn iter_chronological(&self) -> impl Iterator<Item = &HistorySample> {
        let start = if self.count < HISTORY_CAPACITY {
            0
        } else {
            self.head
        };
        (0..self.count).map(move |i| &self.samples[(start + i) % HISTORY_CAPACITY])
    }

    /// Clears history if the ride timer resets back near zero. Returns `true` if cleared.
    pub fn maybe_reset_for_elapsed(&mut self, elapsed_s: u32) -> bool {
        let reset = self
            .last_elapsed_s
            .is_some_and(|prev| elapsed_s.saturating_add(5) < prev && elapsed_s <= 5);
        if reset {
            self.clear();
        }
        self.last_elapsed_s = Some(elapsed_s);
        reset
    }
}

fn sanitize_finite(v: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

fn sanitize_nonneg(v: f32) -> f32 {
    if v.is_finite() {
        v.max(0.0)
    } else {
        0.0
    }
}

/// Packs straight RGBA into little-endian premultiplied BGRA `0xAARRGGBB` (`[B, G, R, A]` bytes).
#[inline]
pub fn pack_premul_bgra(r: u8, g: u8, b: u8, a: u8) -> u32 {
    let a32 = u32::from(a);
    let pr = (u32::from(r) * a32 + 127) / 255;
    let pg = (u32::from(g) * a32 + 127) / 255;
    let pb = (u32::from(b) * a32 + 127) / 255;
    (a32 << 24) | (pr << 16) | (pg << 8) | pb
}

/// Premultiplied Porter-Duff alpha-over blend onto `buf` at `(x, y)`.
#[inline]
pub fn blend_pixel(buf: &mut [u32], x: usize, y: usize, r: u8, g: u8, b: u8, a: u8) {
    if a == 0 || x >= CHART_W || y >= CHART_H {
        return;
    }
    let idx = y * CHART_W + x;
    if idx >= buf.len() {
        return;
    }
    if a == 255 {
        buf[idx] = pack_premul_bgra(r, g, b, 255);
        return;
    }
    let src_a = u32::from(a);
    let src_r = (u32::from(r) * src_a + 127) / 255;
    let src_g = (u32::from(g) * src_a + 127) / 255;
    let src_b = (u32::from(b) * src_a + 127) / 255;
    let inv_a = 255 - src_a;

    let dst = buf[idx];
    let dst_a = (dst >> 24) & 0xFF;
    let dst_r = (dst >> 16) & 0xFF;
    let dst_g = (dst >> 8) & 0xFF;
    let dst_b = dst & 0xFF;

    let out_a = (src_a + (dst_a * inv_a + 127) / 255).min(255);
    let out_r = (src_r + (dst_r * inv_a + 127) / 255).min(255);
    let out_g = (src_g + (dst_g * inv_a + 127) / 255).min(255);
    let out_b = (src_b + (dst_b * inv_a + 127) / 255).min(255);

    buf[idx] = (out_a << 24) | (out_r << 16) | (out_g << 8) | out_b;
}

pub fn fill_rect(
    buf: &mut [u32],
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    if a == 0 || w == 0 || h == 0 {
        return;
    }
    let x_end = x.saturating_add(w).min(CHART_W);
    let y_end = y.saturating_add(h).min(CHART_H);
    for py in y..y_end {
        for px in x..x_end {
            blend_pixel(buf, px, py, r, g, b, a);
        }
    }
}

pub fn draw_dashed_hline(
    buf: &mut [u32],
    y: usize,
    dash_len: usize,
    gap_len: usize,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    if y >= CHART_H || dash_len == 0 || a == 0 {
        return;
    }
    let period = dash_len.saturating_add(gap_len);
    for x in 0..CHART_W {
        if period == 0 || (x % period) < dash_len {
            blend_pixel(buf, x, y, r, g, b, a);
        }
    }
}

/// Anti-aliased line segment using exact distance-to-capsule coverage.
#[allow(clippy::too_many_arguments)]
pub fn draw_aa_line(
    buf: &mut [u32],
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    thickness: f32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    if a == 0 || thickness <= 0.0 {
        return;
    }
    let half = thickness * 0.5;
    let margin = half + 1.0;

    let min_x = (x0.min(x1) - margin).floor().max(0.0) as usize;
    let max_x = (x0.max(x1) + margin).ceil().min((CHART_W - 1) as f32) as usize;
    let min_y = (y0.min(y1) - margin).floor().max(0.0) as usize;
    let max_y = (y0.max(y1) + margin).ceil().min((CHART_H - 1) as f32) as usize;

    let dx = x1 - x0;
    let dy = y1 - y0;
    let len_sq = dx * dx + dy * dy;

    for py in min_y..=max_y {
        let cy = py as f32 + 0.5;
        for px in min_x..=max_x {
            let cx = px as f32 + 0.5;
            let dist = if len_sq <= 1e-6 {
                (cx - x0).hypot(cy - y0)
            } else {
                let t = (((cx - x0) * dx + (cy - y0) * dy) / len_sq).clamp(0.0, 1.0);
                let proj_x = x0 + t * dx;
                let proj_y = y0 + t * dy;
                (cx - proj_x).hypot(cy - proj_y)
            };
            let coverage = ((half + 0.5) - dist).clamp(0.0, 1.0);
            if coverage > 0.0 {
                let alpha = (f32::from(a) * coverage).round().clamp(0.0, 255.0) as u8;
                blend_pixel(buf, px, py, r, g, b, alpha);
            }
        }
    }
}

fn clear_chart_bg(buf: &mut [u32]) {
    let bg = pack_premul_bgra(BG_R, BG_G, BG_B, BG_A);
    let len = buf.len().min(CHART_PIXELS);
    buf[..len].fill(bg);

    // Subtle 25% / 50% / 75% horizontal LCD gridlines
    for frac in [0.25f32, 0.50f32, 0.75f32] {
        let y = ((CHART_H as f32 - 1.0) * frac).round() as usize;
        fill_rect(buf, 0, y, CHART_W, 1, 0xFF, 0xFF, 0xFF, 18);
    }
}

fn fill_vertical_gradient_column(
    buf: &mut [u32],
    x: usize,
    y_top: f32,
    y_bot: usize,
    r: u8,
    g: u8,
    b: u8,
    top_alpha: u8,
    bot_alpha: u8,
) {
    if x >= CHART_W || y_bot >= CHART_H {
        return;
    }
    let top_idx = y_top.floor().clamp(0.0, y_bot as f32) as usize;
    let span = (y_bot.saturating_sub(top_idx)).max(1) as f32;
    for py in top_idx..=y_bot {
        let t = ((py as f32 - top_idx as f32) / span).clamp(0.0, 1.0);
        let a = (f32::from(top_alpha) * (1.0 - t) + f32::from(bot_alpha) * t)
            .round()
            .clamp(0.0, 255.0) as u8;
        blend_pixel(buf, x, py, r, g, b, a);
    }
}

/// Renders the 5-minute Power + HR chart into `buf` (`CHART_W * CHART_H` premultiplied BGRA u32).
pub fn render_power_hr_chart(history: &RideHistory, ftp_w: f32, buf: &mut [u32]) {
    assert!(buf.len() >= CHART_PIXELS, "chart buffer too small");
    let buf = &mut buf[..CHART_PIXELS];
    clear_chart_bg(buf);

    let ftp = effective_ftp(ftp_w);
    let pad_top = 3.0f32;
    let pad_bot = 2.0f32;
    let plot_h = CHART_H as f32 - pad_top - pad_bot;
    let y_base = CHART_H - 1 - pad_bot as usize;

    let mut samples = [HistorySample::default(); HISTORY_CAPACITY];
    let mut n = 0usize;
    let mut max_p = ftp * 1.30;
    let mut min_hr = f32::INFINITY;
    let mut max_hr = f32::NEG_INFINITY;
    for s in history.iter_chronological() {
        samples[n] = *s;
        n += 1;
        if s.power_w * 1.08 > max_p {
            max_p = s.power_w * 1.08;
        }
        if s.hr_bpm > 0.0 {
            if s.hr_bpm < min_hr {
                min_hr = s.hr_bpm;
            }
            if s.hr_bpm > max_hr {
                max_hr = s.hr_bpm;
            }
        }
    }
    max_p = max_p.max(ftp * 1.25).max(50.0);

    let y_for_power = |p: f32| -> f32 { pad_top + plot_h * (1.0 - (p / max_p).clamp(0.0, 1.0)) };

    // Dashed horizontal FTP reference line (#FFFFFF at ~35% alpha)
    let ftp_y = y_for_power(ftp).round().clamp(0.0, (CHART_H - 1) as f32) as usize;
    draw_dashed_hline(buf, ftp_y, 4, 3, 0xFF, 0xFF, 0xFF, 90);

    if n == 0 {
        return;
    }

    let x_step = (CHART_W - 1) as f32 / (HISTORY_CAPACITY - 1) as f32;
    let x_for_idx =
        |i: usize| -> f32 { (CHART_W - 1) as f32 - (n - 1 - i) as f32 * x_step };

    if n == 1 {
        let p = samples[0].power_w;
        let z = classify_zone(p, ftp);
        let y = y_for_power(p);
        let x0 = (CHART_W.saturating_sub(7)) as f32;
        let x1 = (CHART_W - 1) as f32;
        for px in (CHART_W.saturating_sub(7))..CHART_W {
            fill_vertical_gradient_column(buf, px, y, y_base, z.r, z.g, z.b, 92, 16);
        }
        draw_aa_line(buf, x0, y, x1, y, 1.6, z.r, z.g, z.b, 245);
    } else {
        // Single pass over integer pixel columns to avoid translucent overdraw striping
        // when HISTORY_CAPACITY (300) > CHART_W (240).
        let x_first = x_for_idx(0);
        let px_start = x_first.round().clamp(0.0, (CHART_W - 1) as f32) as usize;
        let right_edge = (CHART_W - 1) as f32;
        for px in px_start..CHART_W {
            let u =
                ((n - 1) as f32 - (right_edge - px as f32) / x_step).clamp(0.0, (n - 1) as f32);
            let lo = u.floor() as usize;
            let hi = (lo + 1).min(n - 1);
            let t = u - lo as f32;
            let p = samples[lo].power_w + (samples[hi].power_w - samples[lo].power_w) * t;
            let z = classify_zone(p, ftp);
            fill_vertical_gradient_column(
                buf,
                px,
                y_for_power(p),
                y_base,
                z.r,
                z.g,
                z.b,
                92,
                14,
            );
        }

        // Crisp zone-colored top power trace
        for i in 0..(n - 1) {
            let x0 = x_for_idx(i);
            let x1 = x_for_idx(i + 1);
            let y0 = y_for_power(samples[i].power_w);
            let y1 = y_for_power(samples[i + 1].power_w);
            let z = classify_zone((samples[i].power_w + samples[i + 1].power_w) * 0.5, ftp);
            draw_aa_line(buf, x0, y0, x1, y1, 1.6, z.r, z.g, z.b, 245);
        }
    }

    // Coral HR trace overlay (#FB7185, ~90% alpha)
    if min_hr.is_finite() && max_hr.is_finite() {
        let hr_lo = (min_hr - 10.0).min(100.0).max(30.0);
        let hr_hi = (max_hr + 10.0).max(185.0).max(hr_lo + 10.0);
        let hr_span = hr_hi - hr_lo;
        let y_for_hr =
            |hr: f32| -> f32 { pad_top + plot_h * (1.0 - ((hr - hr_lo) / hr_span).clamp(0.0, 1.0)) };

        if n == 1 && samples[0].hr_bpm > 0.0 {
            let y = y_for_hr(samples[0].hr_bpm);
            let x0 = (CHART_W.saturating_sub(7)) as f32;
            let x1 = (CHART_W - 1) as f32;
            draw_aa_line(buf, x0, y, x1, y, 1.4, 0xFB, 0x71, 0x85, 230);
        } else {
            for i in 0..(n - 1) {
                let h0 = samples[i].hr_bpm;
                let h1 = samples[i + 1].hr_bpm;
                if h0 > 0.0 && h1 > 0.0 {
                    draw_aa_line(
                        buf,
                        x_for_idx(i),
                        y_for_hr(h0),
                        x_for_idx(i + 1),
                        y_for_hr(h1),
                        1.4,
                        0xFB,
                        0x71,
                        0x85,
                        230,
                    );
                }
            }
        }
    }
}

/// Renders the 5-minute Elevation + Grade chart into `buf` (`CHART_W * CHART_H` premultiplied BGRA u32).
pub fn render_elevation_grade_chart(history: &RideHistory, buf: &mut [u32]) {
    assert!(buf.len() >= CHART_PIXELS, "chart buffer too small");
    let buf = &mut buf[..CHART_PIXELS];
    clear_chart_bg(buf);

    let mut samples = [HistorySample::default(); HISTORY_CAPACITY];
    let mut n = 0usize;
    let mut min_e = f32::INFINITY;
    let mut max_e = f32::NEG_INFINITY;
    for s in history.iter_chronological() {
        samples[n] = *s;
        n += 1;
        if s.elev_m < min_e {
            min_e = s.elev_m;
        }
        if s.elev_m > max_e {
            max_e = s.elev_m;
        }
    }
    if n == 0 || !min_e.is_finite() || !max_e.is_finite() {
        return;
    }

    let raw_span = max_e - min_e;
    let (e_lo, e_hi) = if raw_span < 10.0 {
        let mid = (min_e + max_e) * 0.5;
        (mid - 5.0, mid + 5.0)
    } else {
        let pad = raw_span * 0.12;
        (min_e - pad, max_e + pad)
    };
    let e_span = (e_hi - e_lo).max(10.0);

    let pad_top = 4.0f32;
    let pad_bot = 2.0f32;
    let plot_h = CHART_H as f32 - pad_top - pad_bot;
    let y_base = CHART_H - 1 - pad_bot as usize;
    let y_for_elev =
        |e: f32| -> f32 { pad_top + plot_h * (1.0 - ((e - e_lo) / e_span).clamp(0.0, 1.0)) };

    let x_step = (CHART_W - 1) as f32 / (HISTORY_CAPACITY - 1) as f32;
    let x_for_idx =
        |i: usize| -> f32 { (CHART_W - 1) as f32 - (n - 1 - i) as f32 * x_step };

    if n == 1 {
        let y = y_for_elev(samples[0].elev_m);
        let (r, g, b) = grade_color_rgb(samples[0].grade_pct);
        let x0 = (CHART_W.saturating_sub(7)) as f32;
        let x1 = (CHART_W - 1) as f32;
        for px in (CHART_W.saturating_sub(7))..CHART_W {
            fill_vertical_gradient_column(buf, px, y, y_base, r, g, b, 96, 18);
        }
        draw_aa_line(buf, x0, y, x1, y, 1.6, r, g, b, 245);
        return;
    }

    // Single pass over integer pixel columns to avoid translucent overdraw striping
    // when HISTORY_CAPACITY (300) > CHART_W (240).
    let x_first = x_for_idx(0);
    let px_start = x_first.round().clamp(0.0, (CHART_W - 1) as f32) as usize;
    let right_edge = (CHART_W - 1) as f32;
    for px in px_start..CHART_W {
        let u = ((n - 1) as f32 - (right_edge - px as f32) / x_step).clamp(0.0, (n - 1) as f32);
        let lo = u.floor() as usize;
        let hi = (lo + 1).min(n - 1);
        let t = u - lo as f32;
        let e = samples[lo].elev_m + (samples[hi].elev_m - samples[lo].elev_m) * t;
        let g = samples[lo].grade_pct + (samples[hi].grade_pct - samples[lo].grade_pct) * t;
        let (r, gg, b) = grade_color_rgb(g);
        fill_vertical_gradient_column(buf, px, y_for_elev(e), y_base, r, gg, b, 96, 16);
    }

    // Crisp slope-colored ridge line
    for i in 0..(n - 1) {
        let x0 = x_for_idx(i);
        let x1 = x_for_idx(i + 1);
        let y0 = y_for_elev(samples[i].elev_m);
        let y1 = y_for_elev(samples[i + 1].elev_m);
        let g_mid = (samples[i].grade_pct + samples[i + 1].grade_pct) * 0.5;
        let (r, g, b) = grade_color_rgb(g_mid);
        draw_aa_line(buf, x0, y0, x1, y1, 1.6, r, g, b, 245);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn premul_bgra_packing_matches_spec() {
        let p = pack_premul_bgra(0xFF, 0x80, 0x00, 0x80);
        // On little-endian x86_64: u32 0xAARRGGBB -> bytes [B, G, R, A]
        assert_eq!(p, 0x8080_4000);
        assert_eq!(p.to_le_bytes(), [0x00, 0x40, 0x80, 0x80]);

        assert_eq!(pack_premul_bgra(0x12, 0x34, 0x56, 0xFF), 0xFF12_3456);
        assert_eq!(pack_premul_bgra(0xFF, 0xFF, 0xFF, 0x00), 0x0000_0000);
    }

    #[test]
    fn ftp_zone_boundaries_and_fallback() {
        let palette = zone_palette();
        assert_eq!(palette.len(), 7);
        assert_eq!(palette[0].rgba, 0x94A3_B8FF);
        assert_eq!(palette[1].rgba, 0x38BD_F8FF);
        assert_eq!(palette[2].rgba, 0x22C5_5EFF);
        assert_eq!(palette[3].rgba, 0xFACC_15FF);
        assert_eq!(palette[4].rgba, 0xFB92_3CFF);
        assert_eq!(palette[5].rgba, 0xF43F_5EFF);
        assert_eq!(palette[6].rgba, 0xC084_FCFF);

        // Exact boundaries at FTP = 200 W
        assert_eq!(classify_zone(0.0, 200.0).idx, 0);
        assert_eq!(classify_zone(110.0, 200.0).idx, 0); // 55%
        assert_eq!(classify_zone(110.1, 200.0).idx, 1);
        assert_eq!(classify_zone(150.0, 200.0).idx, 1); // 75%
        assert_eq!(classify_zone(150.1, 200.0).idx, 2);
        assert_eq!(classify_zone(180.0, 200.0).idx, 2); // 90%
        assert_eq!(classify_zone(180.1, 200.0).idx, 3);
        assert_eq!(classify_zone(210.0, 200.0).idx, 3); // 105%
        assert_eq!(classify_zone(210.1, 200.0).idx, 4);
        assert_eq!(classify_zone(240.0, 200.0).idx, 4); // 120%
        assert_eq!(classify_zone(240.1, 200.0).idx, 5);
        assert_eq!(classify_zone(300.0, 200.0).idx, 5); // 150%
        assert_eq!(classify_zone(300.1, 200.0).idx, 6);

        // Invalid / zero / negative FTP falls back to 250 W
        assert_eq!(effective_ftp(0.0), 250.0);
        assert_eq!(effective_ftp(-100.0), 250.0);
        assert_eq!(effective_ftp(f32::NAN), 250.0);
        assert_eq!(effective_ftp(f32::INFINITY), 250.0);
        // 250 W * 0.75 = 187.5 W -> Z2
        assert_eq!(classify_zone(187.5, 0.0).idx, 1);
        assert_eq!(classify_zone(188.0, f32::NAN).idx, 2);

        // Grade colors
        assert_eq!(grade_color_rgba(8.0), 0xEF44_44FF);
        assert_eq!(grade_color_rgba(12.3), 0xEF44_44FF);
        assert_eq!(grade_color_rgba(3.0), 0xF59E_0BFF);
        assert_eq!(grade_color_rgba(7.9), 0xF59E_0BFF);
        assert_eq!(grade_color_rgba(0.0), 0xCBD5_E1FF);
        assert_eq!(grade_color_rgba(-0.9), 0xCBD5_E1FF);
        assert_eq!(grade_color_rgba(-1.0), 0x22C5_5EFF);
        assert_eq!(grade_color_rgba(-6.5), 0x22C5_5EFF);
    }

    #[test]
    fn ring_buffer_wraparound_and_reset() {
        let mut h = RideHistory::new();
        assert!(h.is_empty());
        assert_eq!(h.len(), 0);

        for i in 0..350 {
            h.push(
                HistorySample {
                    power_w: i as f32,
                    hr_bpm: 120.0,
                    elev_m: 10.0,
                    grade_pct: 1.0,
                },
                true,
            );
        }
        assert_eq!(h.len(), HISTORY_CAPACITY);
        let vals: Vec<f32> = h.iter_chronological().map(|s| s.power_w).collect();
        assert_eq!(vals.len(), 300);
        assert_eq!(vals[0], 50.0);
        assert_eq!(vals[299], 349.0);

        // Normal advancing elapsed time does not reset
        assert!(!h.maybe_reset_for_elapsed(120));
        assert!(!h.maybe_reset_for_elapsed(121));
        assert_eq!(h.len(), 300);

        // Small jitter backwards does not reset
        assert!(!h.maybe_reset_for_elapsed(118));
        assert_eq!(h.len(), 300);

        // Ride restart back near 0 clears history
        assert!(h.maybe_reset_for_elapsed(2));
        assert!(h.is_empty());
        assert_eq!(h.len(), 0);
    }

    #[test]
    fn elev_gain_tracks_positive_climbs_filters_noise_and_resets() {
        let mut h = RideHistory::new();
        assert_eq!(h.elev_gain_m(), 0.0);

        let push_elev = |hist: &mut RideHistory, elev_m: f32| {
            hist.push(
                HistorySample {
                    power_w: 200.0,
                    hr_bpm: 140.0,
                    elev_m,
                    grade_pct: 3.0,
                },
                true,
            );
        };

        // Baseline sample sets initial elevation without adding gain.
        push_elev(&mut h, 100.0);
        assert_eq!(h.elev_gain_m(), 0.0);

        // Small jitter within +/- 0.25 m deadband is ignored.
        push_elev(&mut h, 100.20);
        push_elev(&mut h, 99.85);
        push_elev(&mut h, 100.25);
        assert_eq!(h.elev_gain_m(), 0.0);

        // Non-finite elevation samples do not corrupt the anchor or add gain.
        push_elev(&mut h, f32::NAN);
        push_elev(&mut h, f32::INFINITY);
        assert_eq!(h.elev_gain_m(), 0.0);

        // Climb above deadband accumulates.
        push_elev(&mut h, 105.0);
        assert!((h.elev_gain_m() - 5.0).abs() < 1e-4);

        // Descent moves anchor down without subtracting gain.
        push_elev(&mut h, 102.0);
        assert!((h.elev_gain_m() - 5.0).abs() < 1e-4);

        // Subsequent climb accumulates from new anchor.
        push_elev(&mut h, 109.5);
        assert!((h.elev_gain_m() - 12.5).abs() < 1e-4);

        // Steady shallow climb accumulates once cumulative delta exceeds deadband.
        push_elev(&mut h, 109.65);
        push_elev(&mut h, 109.85);
        assert!((h.elev_gain_m() - 12.85).abs() < 1e-4);

        // Reset via clear() zeroes gain and anchor.
        h.clear();
        assert_eq!(h.elev_gain_m(), 0.0);
        push_elev(&mut h, 50.0);
        assert_eq!(h.elev_gain_m(), 0.0);
        push_elev(&mut h, 52.0);
        assert!((h.elev_gain_m() - 2.0).abs() < 1e-4);

        // Reset via elapsed timer restart clears gain as well.
        assert!(!h.maybe_reset_for_elapsed(120));
        assert!(h.maybe_reset_for_elapsed(1));
        assert_eq!(h.elev_gain_m(), 0.0);
    }

    #[test]
    fn elev_gain_ignores_off_bike_and_teleport_spikes() {
        let mut h = RideHistory::new();
        let push_sample = |hist: &mut RideHistory, elev_m: f32, on_bike: bool| {
            hist.push(
                HistorySample {
                    power_w: 220.0,
                    hr_bpm: 145.0,
                    elev_m,
                    grade_pct: 2.0,
                },
                on_bike,
            );
        };

        // Start on bike and climb normally.
        push_sample(&mut h, 10.0, true);
        push_sample(&mut h, 14.0, true);
        assert!((h.elev_gain_m() - 4.0).abs() < 1e-4);

        // Off-bike climb (walking/car/helicopter) re-anchors without inflating gain.
        push_sample(&mut h, 40.0, false);
        push_sample(&mut h, 120.0, false);
        push_sample(&mut h, f32::NAN, false);
        assert!((h.elev_gain_m() - 4.0).abs() < 1e-4);

        // Returning on bike at the new elevation resumes cleanly from 120.0 m.
        push_sample(&mut h, 120.0, true);
        push_sample(&mut h, 123.5, true);
        assert!((h.elev_gain_m() - 7.5).abs() < 1e-4);

        // Single-tick on-bike teleport spike (> 25.0 m) re-anchors without adding gain.
        push_sample(&mut h, 150.0, true); // +26.5 m -> ignored & re-anchored
        assert!((h.elev_gain_m() - 7.5).abs() < 1e-4);

        // Subsequent normal climb after teleport accumulates from 150.0 m.
        push_sample(&mut h, 152.5, true);
        assert!((h.elev_gain_m() - 10.0).abs() < 1e-4);

        // Exact 25.0 m boundary step is still counted.
        push_sample(&mut h, 177.5, true);
        assert!((h.elev_gain_m() - 35.0).abs() < 1e-4);

        // Large downward teleport re-anchors down without subtracting gain.
        push_sample(&mut h, 50.0, true);
        assert!((h.elev_gain_m() - 35.0).abs() < 1e-4);
        push_sample(&mut h, 53.0, true);
        assert!((h.elev_gain_m() - 38.0).abs() < 1e-4);
    }

    #[test]
    fn render_power_hr_and_elevation_on_0_1_300_samples() {
        let bg = pack_premul_bgra(BG_R, BG_G, BG_B, BG_A);
        let mut buf = vec![0u32; CHART_PIXELS];

        // 0 samples
        let mut h = RideHistory::new();
        render_power_hr_chart(&h, 250.0, &mut buf);
        assert_eq!(buf.len(), CHART_PIXELS);
        let ftp_line_diff = buf.iter().filter(|&&p| p != bg).count();
        assert!(ftp_line_diff > 0, "FTP dashed line + gridlines should render on empty chart");

        // Verify the FTP line row specifically contains brighter dashed pixels
        let ftp_y = {
            let max_p = 250.0 * 1.30;
            let pad_top = 3.0f32;
            let plot_h = CHART_H as f32 - pad_top - 2.0;
            (pad_top + plot_h * (1.0 - (250.0 / max_p))).round() as usize
        };
        let row_slice = &buf[ftp_y * CHART_W..(ftp_y + 1) * CHART_W];
        let bright_dashes = row_slice.iter().filter(|&&p| (p & 0xFF) > (bg & 0xFF) + 30).count();
        assert!(
            bright_dashes > 50,
            "expected dashed FTP line at row {ftp_y}, got {bright_dashes} bright pixels"
        );

        render_elevation_grade_chart(&h, &mut buf);
        assert!(buf.iter().any(|&p| p != bg));

        // 1 sample
        h.push(
            HistorySample {
                power_w: 240.0,
                hr_bpm: 148.0,
                elev_m: 15.0,
                grade_pct: 4.5,
            },
            true,
        );
        render_power_hr_chart(&h, 250.0, &mut buf);
        let after_1_pwr = buf.iter().filter(|&&p| p != bg).count();
        assert!(after_1_pwr > ftp_line_diff);

        render_elevation_grade_chart(&h, &mut buf);
        assert!(buf.iter().filter(|&&p| p != bg).count() > CHART_W * 3);

        // 300 samples
        h.clear();
        for i in 0..HISTORY_CAPACITY {
            let t = i as f32 / HISTORY_CAPACITY as f32;
            let power_w = 140.0 + (t * 6.28).sin() * 140.0 + t * 80.0;
            let hr_bpm = 132.0 + t * 42.0;
            let elev_m = 20.0 + (t * 4.0).sin() * 18.0 + t * 12.0;
            let grade_pct = (t * 4.0).cos() * 10.0;
            h.push(
                HistorySample {
                    power_w,
                    hr_bpm,
                    elev_m,
                    grade_pct,
                },
                true,
            );
        }
        render_power_hr_chart(&h, 250.0, &mut buf);
        let non_bg_pwr = buf.iter().filter(|&&p| p != bg).count();
        assert!(non_bg_pwr > CHART_PIXELS / 4);

        render_elevation_grade_chart(&h, &mut buf);
        let non_bg_elev = buf.iter().filter(|&&p| p != bg).count();
        assert!(non_bg_elev > CHART_PIXELS / 4);
    }

    #[test]
    fn constant_series_has_uniform_fill_without_vertical_striping() {
        let mut h = RideHistory::new();
        for _ in 0..HISTORY_CAPACITY {
            h.push(
                HistorySample {
                    power_w: 250.0,
                    hr_bpm: 0.0,
                    elev_m: 100.0,
                    grade_pct: 5.0,
                },
                true,
            );
        }

        let mut pwr_buf = vec![0u32; CHART_PIXELS];
        render_power_hr_chart(&h, 250.0, &mut pwr_buf);
        // Interior rows strictly below the FTP line & top trace, avoiding horizontal gridlines.
        for y in [30usize, 36, 46, 50] {
            let row = &pwr_buf[y * CHART_W..(y + 1) * CHART_W];
            let expected = row[1];
            for (x, &px) in row.iter().enumerate().take(CHART_W - 1).skip(1) {
                assert_eq!(
                    px, expected,
                    "power chart vertical banding at ({x}, {y}): got {px:#010x}, expected {expected:#010x}"
                );
            }
        }

        let mut elev_buf = vec![0u32; CHART_PIXELS];
        render_elevation_grade_chart(&h, &mut elev_buf);
        // Interior rows strictly below the flat ridge line at 50% height.
        for y in [35usize, 44, 48, 52] {
            let row = &elev_buf[y * CHART_W..(y + 1) * CHART_W];
            let expected = row[1];
            for (x, &px) in row.iter().enumerate().take(CHART_W - 1).skip(1) {
                assert_eq!(
                    px, expected,
                    "elevation chart vertical banding at ({x}, {y}): got {px:#010x}, expected {expected:#010x}"
                );
            }
        }
    }
}
