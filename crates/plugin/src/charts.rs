//! Pure-Rust cycling zone classification, 5-minute ring buffer, and premultiplied BGRA
//! rasterizer for the WAHUU physical bike computer charts.

pub const DEFAULT_FTP_W: f32 = 250.0;
pub const HISTORY_CAPACITY: usize = 300;
pub const CHART_W: usize = 240;
pub const CHART_H: usize = 56;
pub const CHART_PIXELS: usize = CHART_W * CHART_H;
pub const UPCOMING_NOW_X: usize = 96;
pub const UPCOMING_WINDOW_M: f32 = 2000.0;
pub const PWR_PAD_TOP: f32 = 14.0;
pub const ELEV_PAD_TOP: f32 = 14.0;
const ELEV_MIN_SPAN_M: f32 = 20.0;
const ELEV_SNAP_M: f32 = 5.0;
const ELEV_INIT_HEADROOM: f32 = 1.35;
const ELEV_EXPAND_HEADROOM: f32 = 1.20;
const ELEV_EXPAND_MARGIN_FRAC: f32 = 0.08;
const ELEV_SHRINK_RATIO: f32 = 0.45;
const ELEV_SHRINK_MIN_SPAN_M: f32 = 25.0;
const ELEV_SHRINK_SLEW: f32 = 0.12;
const ELEV_GAIN_DEADBAND_M: f32 = 0.25;
const ELEV_GAIN_MAX_STEP_M: f32 = 25.0;
const PAST_FILL_TOP_ALPHA: u8 = 42;
const PAST_FILL_BOT_ALPHA: u8 = 6;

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
        tag: "Z1 RCV",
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

#[inline]
fn mute_grade_rgb(rgb: (u8, u8, u8)) -> (u8, u8, u8) {
    (
        ((u16::from(rgb.0) + 0x94) / 2) as u8,
        ((u16::from(rgb.1) + 0xA3) / 2) as u8,
        ((u16::from(rgb.2) + 0xB8) / 2) as u8,
    )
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
    pub distance_m: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct UpcomingTerrain<'a> {
    pub elev_dm: &'a [i16],
    pub step_m: u16,
    pub origin_m: f32,
    pub distance_remaining_m: f32,
    pub loop_route: bool,
    pub window_m: f32,
}

#[inline]
fn snap_outward_range(min_e: f32, max_e: f32, headroom: f32) -> (f32, f32) {
    let raw_span = (max_e - min_e).max(0.0);
    let target_span = (raw_span * headroom).max(ELEV_MIN_SPAN_M);
    let mid = (min_e + max_e) * 0.5;
    let lo = ((mid - target_span * 0.5) / ELEV_SNAP_M + 1e-4).floor() * ELEV_SNAP_M;
    let hi = ((mid + target_span * 0.5) / ELEV_SNAP_M - 1e-4).ceil() * ELEV_SNAP_M;
    if hi - lo < ELEV_MIN_SPAN_M {
        (lo, lo + ELEV_MIN_SPAN_M)
    } else {
        (lo, hi)
    }
}

/// Stateful hysteretic Y-axis elevation range tracker that eliminates vertical breathing
/// while world-anchored terrain translates horizontally.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ElevRangeTracker {
    pub lo: f32,
    pub hi: f32,
    pub initialized: bool,
}

impl ElevRangeTracker {
    pub const fn new() -> Self {
        Self {
            lo: 0.0,
            hi: ELEV_MIN_SPAN_M,
            initialized: false,
        }
    }

    pub fn reset(&mut self) {
        self.lo = 0.0;
        self.hi = ELEV_MIN_SPAN_M;
        self.initialized = false;
    }

    pub fn update(&mut self, values: impl Iterator<Item = f32>) -> Option<(f32, f32)> {
        let mut min_e = f32::INFINITY;
        let mut max_e = f32::NEG_INFINITY;
        for e in values {
            if e.is_finite() {
                min_e = min_e.min(e);
                max_e = max_e.max(e);
            }
        }
        if !min_e.is_finite() || !max_e.is_finite() {
            return None;
        }

        if !self.initialized {
            let (lo, hi) = snap_outward_range(min_e, max_e, ELEV_INIT_HEADROOM);
            self.lo = lo;
            self.hi = hi;
            self.initialized = true;
            return Some((self.lo, (self.hi - self.lo).max(ELEV_MIN_SPAN_M)));
        }

        let cur_span = (self.hi - self.lo).max(ELEV_MIN_SPAN_M);
        let margin = cur_span * ELEV_EXPAND_MARGIN_FRAC;
        if min_e < self.lo + margin || max_e > self.hi - margin {
            let (cand_lo, cand_hi) = snap_outward_range(min_e, max_e, ELEV_EXPAND_HEADROOM);
            self.lo = self.lo.min(cand_lo);
            self.hi = self.hi.max(cand_hi);
        } else if (max_e - min_e) < ELEV_SHRINK_RATIO * cur_span
            && cur_span > ELEV_SHRINK_MIN_SPAN_M
        {
            let (ideal_lo, ideal_hi) = snap_outward_range(min_e, max_e, ELEV_INIT_HEADROOM);
            self.lo += (ideal_lo - self.lo) * ELEV_SHRINK_SLEW;
            self.hi += (ideal_hi - self.hi) * ELEV_SHRINK_SLEW;
            if self.hi - self.lo < ELEV_MIN_SPAN_M {
                let mid = (self.lo + self.hi) * 0.5;
                self.lo = mid - ELEV_MIN_SPAN_M * 0.5;
                self.hi = mid + ELEV_MIN_SPAN_M * 0.5;
            }
        }

        Some((self.lo, (self.hi - self.lo).max(ELEV_MIN_SPAN_M)))
    }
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
            distance_m: sanitize_nonneg(sample.distance_m),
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

    #[cfg_attr(not(test), allow(dead_code))]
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

    pub fn iter_chronological(&self) -> impl DoubleEndedIterator<Item = &HistorySample> {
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

    /// Renders a split 240×56 premultiplied BGRA elevation chart: left 40% (`0..NOW_X`) shows
    /// softer recent ridden history plotted by distance behind `NOW` at the exact same `px/m`
    /// scale as the right 60% (`NOW_X..CHART_W`), which shows crisp world-anchored upcoming
    /// route terrain across `window_m` using a hysteretic shared Y elevation scale.
    ///
    /// Falls back to [`render_elevation_grade_chart`] unchanged when fewer than 2 upcoming
    /// samples are available or `step_m == 0`.
    pub fn render_elevation_with_upcoming(
        &self,
        out: &mut [u32],
        upcoming: UpcomingTerrain<'_>,
        current_distance_m: f32,
        range_tracker: &mut ElevRangeTracker,
    ) {
        if upcoming.elev_dm.len() < 2
            || upcoming.step_m == 0
            || !upcoming.window_m.is_finite()
            || upcoming.window_m <= 0.0
        {
            render_elevation_grade_chart(self, out);
            return;
        }
        assert!(out.len() >= CHART_PIXELS, "chart buffer too small");
        let buf = &mut out[..CHART_PIXELS];
        clear_chart_bg(buf);

        let window_m = upcoming.window_m;
        let step_m = f32::from(upcoming.step_m);
        let origin_m = if upcoming.origin_m.is_finite() {
            upcoming.origin_m.clamp(-step_m, 0.0)
        } else {
            0.0
        };
        let up_len = upcoming.elev_dm.len();
        let rem_clamp = (!upcoming.loop_route
            && upcoming.distance_remaining_m.is_finite()
            && upcoming.distance_remaining_m >= 0.0)
            .then_some(upcoming.distance_remaining_m);
        let up_d = |i: usize| -> f32 {
            let d = origin_m + i as f32 * step_m;
            if i + 1 == up_len {
                if let Some(rem) = rem_clamp {
                    return d.min(rem);
                }
            }
            d
        };
        let up_e = |i: usize| -> f32 { f32::from(upcoming.elev_dm[i]) * 0.1 };
        let d_last = up_d(up_len - 1);

        // Exact interpolated elevation at NOW (d = 0.0): lerps (e0, e1) by -origin_m / step_m
        // when sample 0..1 straddles NOW, or the crossing segment near the very end.
        let rider_e = {
            let mut found = up_e(0);
            let mut matched = false;
            for i in 0..(up_len - 1) {
                let d0 = up_d(i);
                let d1 = up_d(i + 1);
                if d0 <= 0.0 && d1 >= 0.0 && d1 > d0 {
                    let t = (-d0 / (d1 - d0)).clamp(0.0, 1.0);
                    found = up_e(i) + (up_e(i + 1) - up_e(i)) * t;
                    matched = true;
                    break;
                }
            }
            if !matched && d_last < 0.0 {
                found = up_e(up_len - 1);
            }
            found
        };

        let now_x_f = UPCOMING_NOW_X as f32;
        let right_span_px = (CHART_W - 1 - UPCOMING_NOW_X) as f32;
        let px_per_m = right_span_px / window_m;
        let past_window_m = window_m * (now_x_f / right_span_px);

        let cur_dist = if current_distance_m.is_finite() && current_distance_m >= 0.0 {
            current_distance_m
        } else {
            self.iter_chronological()
                .next_back()
                .map(|s| s.distance_m)
                .unwrap_or(0.0)
        };

        // Gather monotonic recent history backward from NOW up to one sample past `past_window_m`.
        let mut past = [HistorySample::default(); HISTORY_CAPACITY];
        let mut past_db = [0.0f32; HISTORY_CAPACITY];
        let mut p_n = 0usize;
        let mut older_dist: Option<f32> = None;
        for s in self.iter_chronological().rev() {
            if let Some(prev_d) = older_dist {
                if s.distance_m > prev_d + 1e-3 {
                    break;
                }
            }
            let d_b = (cur_dist - s.distance_m).max(0.0);
            if p_n < HISTORY_CAPACITY {
                past[p_n] = *s;
                past_db[p_n] = d_b;
                p_n += 1;
            }
            older_dist = Some(s.distance_m);
            if d_b > past_window_m {
                break;
            }
        }
        past[..p_n].reverse();
        past_db[..p_n].reverse();

        // Collect strictly visible elevations across [-past_window_m, min(window_m, d_last)].
        let mut vis_elevs = Vec::with_capacity(p_n + up_len + 4);
        for i in 0..p_n {
            if past_db[i] <= past_window_m {
                vis_elevs.push(past[i].elev_m);
            }
            if i + 1 < p_n && past_db[i] > past_window_m && past_db[i + 1] < past_window_m {
                let span = past_db[i] - past_db[i + 1];
                if span > 1e-6 {
                    let t = ((past_db[i] - past_window_m) / span).clamp(0.0, 1.0);
                    vis_elevs.push(past[i].elev_m + (past[i + 1].elev_m - past[i].elev_m) * t);
                }
            }
        }
        vis_elevs.push(rider_e);
        for i in 0..(up_len - 1) {
            let orig_d0 = up_d(i);
            let orig_d1 = up_d(i + 1);
            if orig_d1 <= 0.0 || orig_d0 >= window_m || orig_d1 <= orig_d0 {
                continue;
            }
            let orig_e0 = up_e(i);
            let orig_e1 = up_e(i + 1);
            let span = orig_d1 - orig_d0;
            let ce0 = if orig_d0 < 0.0 {
                orig_e0 + (orig_e1 - orig_e0) * ((-orig_d0 / span).clamp(0.0, 1.0))
            } else {
                orig_e0
            };
            let ce1 = if orig_d1 > window_m {
                orig_e0 + (orig_e1 - orig_e0) * (((window_m - orig_d0) / span).clamp(0.0, 1.0))
            } else {
                orig_e1
            };
            vis_elevs.push(ce0);
            vis_elevs.push(ce1);
        }

        let Some((e_lo, e_span)) = range_tracker.update(vis_elevs.into_iter()) else {
            return;
        };

        let pad_top = ELEV_PAD_TOP;
        let pad_bot = 2.0f32;
        let plot_h = CHART_H as f32 - pad_top - pad_bot;
        let y_base = CHART_H - 1 - pad_bot as usize;
        let y_for_elev =
            |e: f32| -> f32 { pad_top + plot_h * (1.0 - ((e - e_lo) / e_span).clamp(0.0, 1.0)) };

        // Left side (0..NOW_X): recent ridden history plotted by distance behind NOW at exact px/m parity.
        let past_style = AreaStyle {
            y_base,
            top_alpha: PAST_FILL_TOP_ALPHA,
            bot_alpha: PAST_FILL_BOT_ALPHA,
            ridge_width: 1.3,
            ridge_alpha: 155,
        };
        let x_for_past_db = |d_b: f32| -> f32 { now_x_f - d_b * px_per_m };

        if p_n == 1 || (p_n >= 2 && past_db[0] - past_db[p_n - 1] <= 1e-3) {
            let last_i = p_n - 1;
            if past_db[last_i] <= past_window_m {
                let y = y_for_elev(past[last_i].elev_m);
                let muted = mute_grade_rgb(grade_color_rgb(past[last_i].grade_pct));
                let end_x = x_for_past_db(past_db[last_i]).round().clamp(1.0, now_x_f) as usize;
                let start_x = end_x.saturating_sub(4);
                draw_area_and_ridge(
                    buf,
                    start_x..end_x.min(UPCOMING_NOW_X),
                    past_style,
                    |_| Some((y, muted)),
                    core::iter::once((start_x as f32, y, end_x as f32, y, muted)),
                );
            }
        } else if p_n >= 2 {
            let px_start = x_for_past_db(past_db[0].min(past_window_m))
                .floor()
                .clamp(0.0, (UPCOMING_NOW_X - 1) as f32) as usize;
            let px_end = x_for_past_db(past_db[p_n - 1])
                .ceil()
                .clamp(0.0, UPCOMING_NOW_X as f32) as usize;
            let segs = (0..(p_n - 1)).filter_map(|i| {
                let d0 = past_db[i];
                let d1 = past_db[i + 1];
                if d1 >= past_window_m || d0 <= d1 {
                    return None;
                }
                let e0_raw = past[i].elev_m;
                let e1 = past[i + 1].elev_m;
                let (cd0, e0) = if d0 > past_window_m {
                    let t = ((d0 - past_window_m) / (d0 - d1)).clamp(0.0, 1.0);
                    (past_window_m, e0_raw + (e1 - e0_raw) * t)
                } else {
                    (d0, e0_raw)
                };
                let g_mid = (past[i].grade_pct + past[i + 1].grade_pct) * 0.5;
                let muted = mute_grade_rgb(grade_color_rgb(g_mid));
                Some((
                    x_for_past_db(cd0),
                    y_for_elev(e0),
                    x_for_past_db(d1),
                    y_for_elev(e1),
                    muted,
                ))
            });
            draw_area_and_ridge(
                buf,
                px_start..px_end,
                past_style,
                |px| {
                    let d_target = (now_x_f - px as f32) / px_per_m;
                    if d_target > past_db[0] || d_target < past_db[p_n - 1] {
                        return None;
                    }
                    for i in 0..(p_n - 1) {
                        let d0 = past_db[i];
                        let d1 = past_db[i + 1];
                        if d0 >= d_target && d_target >= d1 && d0 > d1 {
                            let t = ((d0 - d_target) / (d0 - d1)).clamp(0.0, 1.0);
                            let e = past[i].elev_m + (past[i + 1].elev_m - past[i].elev_m) * t;
                            let g = past[i].grade_pct
                                + (past[i + 1].grade_pct - past[i].grade_pct) * t;
                            return Some((y_for_elev(e), mute_grade_rgb(grade_color_rgb(g))));
                        }
                    }
                    None
                },
                segs,
            );
        }

        // Right side (NOW_X..CHART_W): single-pass column fill + crisp AA ridge on continuous world X.
        let up_style = AreaStyle {
            y_base,
            top_alpha: 96,
            bot_alpha: 16,
            ridge_width: 1.6,
            ridge_alpha: 245,
        };
        let up_segs = (0..(up_len - 1)).filter_map(|i| {
            let orig_d0 = up_d(i);
            let orig_d1 = up_d(i + 1);
            if orig_d1 <= 0.0 || orig_d0 >= window_m || orig_d1 <= orig_d0 {
                return None;
            }
            let orig_e0 = up_e(i);
            let orig_e1 = up_e(i + 1);
            let seg_span = orig_d1 - orig_d0;
            let grade_pct = ((orig_e1 - orig_e0) / seg_span) * 100.0;
            let (cd0, ce0) = if orig_d0 < 0.0 {
                let t = (-orig_d0 / seg_span).clamp(0.0, 1.0);
                (0.0, orig_e0 + (orig_e1 - orig_e0) * t)
            } else {
                (orig_d0, orig_e0)
            };
            let (cd1, ce1) = if orig_d1 > window_m {
                let t = ((window_m - orig_d0) / seg_span).clamp(0.0, 1.0);
                (window_m, orig_e0 + (orig_e1 - orig_e0) * t)
            } else {
                (orig_d1, orig_e1)
            };
            let x0 = now_x_f + (cd0 / window_m) * right_span_px;
            let x1 = now_x_f + (cd1 / window_m) * right_span_px;
            Some((
                x0,
                y_for_elev(ce0),
                x1,
                y_for_elev(ce1),
                grade_color_rgb(grade_pct),
            ))
        });
        draw_area_and_ridge(
            buf,
            UPCOMING_NOW_X..CHART_W,
            up_style,
            |px| {
                let d = ((px - UPCOMING_NOW_X) as f32 / right_span_px) * window_m;
                if d < 0.0 || d > d_last {
                    return None;
                }
                for i in 0..(up_len - 1) {
                    let d0 = up_d(i);
                    let d1 = up_d(i + 1);
                    if d0 <= d && d <= d1 && d1 > d0 {
                        let span = d1 - d0;
                        let t = ((d - d0) / span).clamp(0.0, 1.0);
                        let e0 = up_e(i);
                        let e1 = up_e(i + 1);
                        let e = e0 + (e1 - e0) * t;
                        let grade_pct = ((e1 - e0) / span) * 100.0;
                        return Some((y_for_elev(e), grade_color_rgb(grade_pct)));
                    }
                }
                None
            },
            up_segs,
        );

        // Subtle finish tick when remaining non-loop route ends before the edge of the window.
        if !upcoming.loop_route && (0.0..window_m - 1.0).contains(&d_last) {
            let end_x = (now_x_f + (d_last / window_m) * right_span_px)
                .round()
                .clamp(now_x_f, (CHART_W - 1) as f32) as usize;
            for py in (pad_top as usize)..=y_base {
                if (py / 2) % 2 == 0 {
                    blend_pixel(buf, end_x, py, 0xE2, 0xE8, 0xF0, 150);
                }
            }
        }

        // Crisp 1px vertical light-slate cursor line at NOW_X + rounded dark-ringed live dot.
        for py in (pad_top as usize - 2)..=y_base {
            blend_pixel(buf, UPCOMING_NOW_X, py, 0xCB, 0xD5, 0xE1, 155);
        }
        let dot_y = y_for_elev(rider_e).round().clamp(2.0, (CHART_H - 3) as f32) as usize;
        // Rounded dark halo (5x5 minus corners) cleanly separates the live dot from curves and cursor.
        for dy in -2isize..=2 {
            for dx in -2isize..=2 {
                if dx.abs() == 2 && dy.abs() == 2 {
                    continue;
                }
                let px = (UPCOMING_NOW_X as isize + dx) as usize;
                let py = (dot_y as isize + dy) as usize;
                blend_pixel(buf, px, py, BG_R, BG_G, BG_B, 240);
            }
        }
        // Crisp 3x3 bright core.
        fill_rect(
            buf,
            UPCOMING_NOW_X - 1,
            dot_y - 1,
            3,
            3,
            0xF8,
            0xFA,
            0xFC,
            255,
        );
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

#[derive(Clone, Copy)]
struct AreaStyle {
    y_base: usize,
    top_alpha: u8,
    bot_alpha: u8,
    ridge_width: f32,
    ridge_alpha: u8,
}

type RidgeSeg = (f32, f32, f32, f32, (u8, u8, u8));

fn compute_elev_range(values: impl Iterator<Item = f32>) -> Option<(f32, f32)> {
    let mut min_e = f32::INFINITY;
    let mut max_e = f32::NEG_INFINITY;
    for e in values {
        if e.is_finite() {
            min_e = min_e.min(e);
            max_e = max_e.max(e);
        }
    }
    if !min_e.is_finite() || !max_e.is_finite() {
        return None;
    }
    let raw_span = max_e - min_e;
    let (e_lo, e_hi) = if raw_span < 10.0 {
        let mid = (min_e + max_e) * 0.5;
        (mid - 5.0, mid + 5.0)
    } else {
        let pad = raw_span * 0.12;
        (min_e - pad, max_e + pad)
    };
    Some((e_lo, (e_hi - e_lo).max(10.0)))
}

/// Shared single-pass column fill + anti-aliased ridge renderer used by all chart variants.
fn draw_area_and_ridge(
    buf: &mut [u32],
    px_range: core::ops::Range<usize>,
    style: AreaStyle,
    sample_px: impl Fn(usize) -> Option<(f32, (u8, u8, u8))>,
    ridge_segs: impl Iterator<Item = RidgeSeg>,
) {
    for px in px_range {
        if let Some((y_top, (r, g, b))) = sample_px(px) {
            fill_vertical_gradient_column(
                buf,
                px,
                y_top,
                style.y_base,
                r,
                g,
                b,
                style.top_alpha,
                style.bot_alpha,
            );
        }
    }
    for (x0, y0, x1, y1, (r, g, b)) in ridge_segs {
        draw_aa_line(buf, x0, y0, x1, y1, style.ridge_width, r, g, b, style.ridge_alpha);
    }
}

/// Renders the 5-minute Power + HR chart into `buf` (`CHART_W * CHART_H` premultiplied BGRA u32).
pub fn render_power_hr_chart(history: &RideHistory, ftp_w: f32, buf: &mut [u32]) {
    assert!(buf.len() >= CHART_PIXELS, "chart buffer too small");
    let buf = &mut buf[..CHART_PIXELS];
    clear_chart_bg(buf);

    let ftp = effective_ftp(ftp_w);
    let pad_top = PWR_PAD_TOP;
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
        let start_x = CHART_W.saturating_sub(7);
        draw_area_and_ridge(
            buf,
            start_x..CHART_W,
            AreaStyle {
                y_base,
                top_alpha: 92,
                bot_alpha: 16,
                ridge_width: 1.6,
                ridge_alpha: 245,
            },
            |_| Some((y, (z.r, z.g, z.b))),
            core::iter::once((start_x as f32, y, (CHART_W - 1) as f32, y, (z.r, z.g, z.b))),
        );
    } else {
        // Single pass over integer pixel columns to avoid translucent overdraw striping
        // when HISTORY_CAPACITY (300) > CHART_W (240).
        let px_start = x_for_idx(0).round().clamp(0.0, (CHART_W - 1) as f32) as usize;
        let right_edge = (CHART_W - 1) as f32;
        let segs = (0..(n - 1)).map(|i| {
            let z = classify_zone((samples[i].power_w + samples[i + 1].power_w) * 0.5, ftp);
            (
                x_for_idx(i),
                y_for_power(samples[i].power_w),
                x_for_idx(i + 1),
                y_for_power(samples[i + 1].power_w),
                (z.r, z.g, z.b),
            )
        });
        draw_area_and_ridge(
            buf,
            px_start..CHART_W,
            AreaStyle {
                y_base,
                top_alpha: 92,
                bot_alpha: 14,
                ridge_width: 1.6,
                ridge_alpha: 245,
            },
            |px| {
                let u = ((n - 1) as f32 - (right_edge - px as f32) / x_step)
                    .clamp(0.0, (n - 1) as f32);
                let lo = u.floor() as usize;
                let hi = (lo + 1).min(n - 1);
                let t = u - lo as f32;
                let p = samples[lo].power_w + (samples[hi].power_w - samples[lo].power_w) * t;
                let z = classify_zone(p, ftp);
                Some((y_for_power(p), (z.r, z.g, z.b)))
            },
            segs,
        );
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
    for s in history.iter_chronological() {
        samples[n] = *s;
        n += 1;
    }
    if n == 0 {
        return;
    }
    let Some((e_lo, e_span)) = compute_elev_range(samples[..n].iter().map(|s| s.elev_m)) else {
        return;
    };

    let pad_top = ELEV_PAD_TOP;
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
        let rgb = grade_color_rgb(samples[0].grade_pct);
        let start_x = CHART_W.saturating_sub(7);
        draw_area_and_ridge(
            buf,
            start_x..CHART_W,
            AreaStyle {
                y_base,
                top_alpha: 96,
                bot_alpha: 18,
                ridge_width: 1.6,
                ridge_alpha: 245,
            },
            |_| Some((y, rgb)),
            core::iter::once((start_x as f32, y, (CHART_W - 1) as f32, y, rgb)),
        );
        return;
    }

    // Single pass over integer pixel columns to avoid translucent overdraw striping
    // when HISTORY_CAPACITY (300) > CHART_W (240).
    let px_start = x_for_idx(0).round().clamp(0.0, (CHART_W - 1) as f32) as usize;
    let right_edge = (CHART_W - 1) as f32;
    let segs = (0..(n - 1)).map(|i| {
        let g_mid = (samples[i].grade_pct + samples[i + 1].grade_pct) * 0.5;
        (
            x_for_idx(i),
            y_for_elev(samples[i].elev_m),
            x_for_idx(i + 1),
            y_for_elev(samples[i + 1].elev_m),
            grade_color_rgb(g_mid),
        )
    });
    draw_area_and_ridge(
        buf,
        px_start..CHART_W,
        AreaStyle {
            y_base,
            top_alpha: 96,
            bot_alpha: 16,
            ridge_width: 1.6,
            ridge_alpha: 245,
        },
        |px| {
            let u = ((n - 1) as f32 - (right_edge - px as f32) / x_step).clamp(0.0, (n - 1) as f32);
            let lo = u.floor() as usize;
            let hi = (lo + 1).min(n - 1);
            let t = u - lo as f32;
            let e = samples[lo].elev_m + (samples[hi].elev_m - samples[lo].elev_m) * t;
            let g = samples[lo].grade_pct + (samples[hi].grade_pct - samples[lo].grade_pct) * t;
            Some((y_for_elev(e), grade_color_rgb(g)))
        },
        segs,
    );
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
        assert_eq!(palette[0].tag, "Z1 RCV");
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
                    ..HistorySample::default()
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
                    ..HistorySample::default()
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
                    ..HistorySample::default()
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
            let pad_top = PWR_PAD_TOP;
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
                ..HistorySample::default()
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
                    ..HistorySample::default()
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
                    ..HistorySample::default()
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
        // Interior rows strictly below the flat ridge line at 50% height (avoiding gridlines).
        for y in [39usize, 44, 48, 52] {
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

    #[test]
    fn render_elevation_with_upcoming_fallback_climb_finish_and_no_striping() {
        let mut h = RideHistory::new();
        for i in 0..80 {
            h.push(
                HistorySample {
                    power_w: 220.0,
                    hr_bpm: 145.0,
                    elev_m: 10.0 + i as f32 * 0.1,
                    grade_pct: 1.0,
                    distance_m: i as f32 * 18.0,
                },
                true,
            );
        }
        let cur_dist = 79.0 * 18.0;

        // Empty / 1-sample / zero-step fall back to render_elevation_grade_chart identically.
        let mut base = vec![0u32; CHART_PIXELS];
        let mut out = vec![0u32; CHART_PIXELS];
        render_elevation_grade_chart(&h, &mut base);
        for (samples, step) in [
            (&[][..], 25u16),
            (&[180i16][..], 25u16),
            (&[180i16, 190, 200][..], 0u16),
        ] {
            let mut tracker = ElevRangeTracker::new();
            h.render_elevation_with_upcoming(
                &mut out,
                UpcomingTerrain {
                    elev_dm: samples,
                    step_m: step,
                    origin_m: 0.0,
                    distance_remaining_m: 2000.0,
                    loop_route: false,
                    window_m: UPCOMING_WINDOW_M,
                },
                cur_dist,
                &mut tracker,
            );
            assert_eq!(out, base, "fallback must match render_elevation_grade_chart byte-for-byte");
        }

        // Steep upcoming climb (10% grade: +5.0 m per 50 m step -> +200 m over 2 km).
        let climb_dm: Vec<i16> = (0i16..41).map(|i| 180 + i * 50).collect();
        let mut climb_tracker = ElevRangeTracker::new();
        h.render_elevation_with_upcoming(
            &mut out,
            UpcomingTerrain {
                elev_dm: &climb_dm,
                step_m: 50,
                origin_m: 0.0,
                distance_remaining_m: 2000.0,
                loop_route: false,
                window_m: UPCOMING_WINDOW_M,
            },
            cur_dist,
            &mut climb_tracker,
        );
        let bg = pack_premul_bgra(BG_R, BG_G, BG_B, BG_A);
        // Live dot at NOW_X near bottom of plot.
        let dot_col_count = (0..CHART_H)
            .filter(|&y| out[y * CHART_W + UPCOMING_NOW_X] == pack_premul_bgra(0xF8, 0xFA, 0xFC, 255))
            .count();
        assert_eq!(dot_col_count, 3, "expected crisp 3px tall live dot at NOW_X");
        // Steep red fill pixels should appear on the right half (grade >= 8%).
        let mut red_dom_right = 0usize;
        for y in 4..(CHART_H - 3) {
            for x in (UPCOMING_NOW_X + 10)..CHART_W {
                let p = out[y * CHART_W + x];
                if p != bg {
                    let r = (p >> 16) & 0xFF;
                    let g = (p >> 8) & 0xFF;
                    if r > g + 25 {
                        red_dom_right += 1;
                    }
                }
            }
        }
        assert!(red_dom_right > 100, "expected steep red climb fill on right half, got {red_dom_right}");

        // Short remaining finish (600 m left -> ends well before CHART_W - 1).
        let short_dm: Vec<i16> = (0i16..13).map(|i| 180 + i * 10).collect();
        let mut short_buf = vec![0u32; CHART_PIXELS];
        let mut short_tracker = ElevRangeTracker::new();
        h.render_elevation_with_upcoming(
            &mut short_buf,
            UpcomingTerrain {
                elev_dm: &short_dm,
                step_m: 50,
                origin_m: 0.0,
                distance_remaining_m: 600.0,
                loop_route: false,
                window_m: UPCOMING_WINDOW_M,
            },
            cur_dist,
            &mut short_tracker,
        );
        // Columns far past finish (e.g. x=200) must stay untouched background (excluding gridlines).
        let end_x = (UPCOMING_NOW_X as f32 + (600.0 / UPCOMING_WINDOW_M) * (CHART_W - 1 - UPCOMING_NOW_X) as f32)
            .round() as usize;
        assert!(end_x < 160);
        let tick_pixels = (4..(CHART_H - 2))
            .filter(|&y| short_buf[y * CHART_W + end_x] != bg)
            .count();
        assert!(tick_pixels > 10, "expected finish tick at x={end_x}, got {tick_pixels} pixels");
        for y in [30usize, 36, 46, 50] {
            assert_eq!(short_buf[y * CHART_W + 200], bg, "expected blank bg past finish at (200, {y})");
        }

        // Flat constant history + flat constant upcoming span -> zero vertical striping on interior rows.
        let mut flat_h = RideHistory::new();
        for i in 0..120 {
            flat_h.push(
                HistorySample {
                    power_w: 200.0,
                    hr_bpm: 130.0,
                    elev_m: 100.0,
                    grade_pct: 0.0,
                    distance_m: i as f32 * 15.0,
                },
                true,
            );
        }
        let flat_dm = vec![1000i16; 81];
        let mut flat_buf = vec![0u32; CHART_PIXELS];
        let mut flat_tracker = ElevRangeTracker::new();
        flat_h.render_elevation_with_upcoming(
            &mut flat_buf,
            UpcomingTerrain {
                elev_dm: &flat_dm,
                step_m: 25,
                origin_m: 0.0,
                distance_remaining_m: 2000.0,
                loop_route: false,
                window_m: UPCOMING_WINDOW_M,
            },
            119.0 * 15.0,
            &mut flat_tracker,
        );
        for y in [39usize, 44, 48, 52] {
            let left_expected = flat_buf[y * CHART_W + 10];
            for x in 1..(UPCOMING_NOW_X - 2) {
                assert_eq!(
                    flat_buf[y * CHART_W + x],
                    left_expected,
                    "past vertical banding at ({x}, {y})"
                );
            }
            let right_expected = flat_buf[y * CHART_W + UPCOMING_NOW_X + 10];
            for x in (UPCOMING_NOW_X + 2)..(CHART_W - 1) {
                assert_eq!(
                    flat_buf[y * CHART_W + x],
                    right_expected,
                    "upcoming vertical banding at ({x}, {y})"
                );
            }
        }
    }

    #[test]
    fn elevation_upcoming_preserves_truthful_absolute_elevations() {
        let dot_px = pack_premul_bgra(0xF8, 0xFA, 0xFC, 255);
        let find_dot_y = |buf: &[u32]| -> usize {
            let ys: Vec<usize> = (0..CHART_H)
                .filter(|&y| buf[y * CHART_W + UPCOMING_NOW_X] == dot_px)
                .collect();
            assert_eq!(ys.len(), 3, "expected 3px tall bright dot core at NOW_X");
            ys[1]
        };

        let mut h = RideHistory::new();
        for i in 0..120 {
            h.push(
                HistorySample {
                    power_w: 200.0,
                    hr_bpm: 130.0,
                    elev_m: 20.0,
                    grade_pct: 0.0,
                    distance_m: i as f32 * 15.0,
                },
                true,
            );
        }
        let cur_dist = 119.0 * 15.0;

        // Truthful absolute elevations: an 8 m offset MUST remain visible at NOW (no band-aid shift).
        let mut exact = vec![0u32; CHART_PIXELS];
        let up_20m = vec![200i16; 81]; // 20.0 m
        h.render_elevation_with_upcoming(
            &mut exact,
            UpcomingTerrain {
                elev_dm: &up_20m,
                step_m: 25,
                origin_m: 0.0,
                distance_remaining_m: 2000.0,
                loop_route: false,
                window_m: UPCOMING_WINDOW_M,
            },
            cur_dist,
            &mut ElevRangeTracker::new(),
        );

        let mut offset_8m = vec![0u32; CHART_PIXELS];
        let up_12m = vec![120i16; 81]; // 12.0 m
        h.render_elevation_with_upcoming(
            &mut offset_8m,
            UpcomingTerrain {
                elev_dm: &up_12m,
                step_m: 25,
                origin_m: 0.0,
                distance_remaining_m: 2000.0,
                loop_route: false,
                window_m: UPCOMING_WINDOW_M,
            },
            cur_dist,
            &mut ElevRangeTracker::new(),
        );
        assert_ne!(offset_8m, exact, "8 m discontinuity must NOT be silently shifted away");
        let dot_exact = find_dot_y(&exact);
        let dot_8m = find_dot_y(&offset_8m);
        assert!(
            dot_8m >= dot_exact + 8,
            "upcoming 12 m dot must sit truthfully below 20 m past line (exact={dot_exact}, offset_8m={dot_8m})"
        );
    }

    #[test]
    fn elevation_upcoming_mutes_past_column_fills_consistently() {
        let mut h = RideHistory::new();
        for i in 0..120 {
            h.push(
                HistorySample {
                    power_w: 180.0,
                    hr_bpm: 135.0,
                    elev_m: 100.0,
                    grade_pct: -4.0,
                    distance_m: i as f32 * 15.0,
                },
                true,
            );
        }
        let up_dm = vec![1000i16; 81];
        let mut buf = vec![0u32; CHART_PIXELS];
        h.render_elevation_with_upcoming(
            &mut buf,
            UpcomingTerrain {
                elev_dm: &up_dm,
                step_m: 25,
                origin_m: 0.0,
                distance_remaining_m: 2000.0,
                loop_route: false,
                window_m: UPCOMING_WINDOW_M,
            },
            119.0 * 15.0,
            &mut ElevRangeTracker::new(),
        );

        let y = 44usize;
        let past_px = buf[y * CHART_W + 20];
        let (mr, mg, mb) = mute_grade_rgb(grade_color_rgb(-4.0));
        let mut expected_muted = [pack_premul_bgra(BG_R, BG_G, BG_B, BG_A); CHART_PIXELS];
        let y_base = CHART_H - 1 - 2;
        let top_idx = (ELEV_PAD_TOP + (CHART_H as f32 - ELEV_PAD_TOP - 2.0) * 0.5).floor() as usize;
        let span = (y_base - top_idx) as f32;
        let t = (y as f32 - top_idx as f32) / span;
        let alpha = (f32::from(PAST_FILL_TOP_ALPHA) * (1.0 - t)
            + f32::from(PAST_FILL_BOT_ALPHA) * t)
            .round() as u8;
        blend_pixel(&mut expected_muted, 20, y, mr, mg, mb, alpha);
        assert_eq!(past_px, expected_muted[y * CHART_W + 20]);

        // Zero striping across all past columns on interior row.
        for x in 1..(UPCOMING_NOW_X - 2) {
            assert_eq!(buf[y * CHART_W + x], past_px, "striping at past column x={x}");
        }
        // Past green channel dominance is strictly calmer than unmuted green would produce.
        let mut unmuted_ref = [pack_premul_bgra(BG_R, BG_G, BG_B, BG_A); CHART_PIXELS];
        let (ur, ug, ub) = grade_color_rgb(-4.0);
        blend_pixel(&mut unmuted_ref, 20, y, ur, ug, ub, alpha);
        let past_g_dom = ((past_px >> 8) & 0xFF) as i32 - ((past_px >> 16) & 0xFF) as i32;
        let unmuted_g_dom = ((unmuted_ref[y * CHART_W + 20] >> 8) & 0xFF) as i32
            - ((unmuted_ref[y * CHART_W + 20] >> 16) & 0xFF) as i32;
        assert!(
            past_g_dom < unmuted_g_dom,
            "muted past fill chroma ({past_g_dom}) must be calmer than unmuted green ({unmuted_g_dom})"
        );
    }

    #[test]
    fn elev_range_tracker_deadband_expand_and_smooth_shrink() {
        let mut tr = ElevRangeTracker::new();
        assert!(!tr.initialized);

        // Initial snap to 5 m multiples with 1.35x headroom and MIN_SPAN_M = 20.0.
        let (lo0, span0) = tr.update([10.0, 20.0].into_iter()).unwrap();
        assert!(tr.initialized);
        assert_eq!(lo0, 5.0);
        assert_eq!(span0, 20.0);
        assert_eq!(tr.hi, 25.0);

        // Zero breathing inside the 8% deadband [6.6, 23.4].
        for pair in [[8.0, 22.0], [7.0, 23.0], [11.0, 19.0], [6.7, 23.3]] {
            let (lo, span) = tr.update(pair.into_iter()).unwrap();
            assert_eq!(lo, lo0, "unexpected lo breathing on {pair:?}");
            assert_eq!(span, span0, "unexpected span breathing on {pair:?}");
        }

        // Breach top margin (> 25.0 - 1.6 = 23.4) -> expands immediately outward to 5 m multiple (20% headroom).
        let (lo1, span1) = tr.update([10.0, 110.0].into_iter()).unwrap();
        assert_eq!(lo1, 0.0);
        assert_eq!(tr.hi, 120.0);
        assert_eq!(span1, 120.0);

        // Stay inside deadband [9.6, 110.4] with >= 45% span -> zero breathing.
        let (lo2, span2) = tr.update([11.0, 108.0].into_iter()).unwrap();
        assert_eq!(lo2, lo1);
        assert_eq!(span2, span1);

        // Slack (< 45% of 120 = 54 m and span > 25 m) -> smooth slew toward ideal 1.35x range (5..35), NOT instant jump.
        let (lo3, span3) = tr.update([10.0, 30.0].into_iter()).unwrap();
        assert!(lo3 > 0.0 && lo3 < 5.0, "expected smooth lo slew, got {lo3}");
        assert!(tr.hi < 120.0 && tr.hi > 35.0, "expected smooth hi slew, got {}", tr.hi);
        assert!(span3 < span1 && span3 > 30.0);

        let mut last_span = span3;
        for _ in 0..40 {
            let (_, s) = tr.update([10.0, 30.0].into_iter()).unwrap();
            assert!(s <= last_span + 1e-4, "shrink must be monotonic");
            last_span = s;
        }
        // Shrink halts cleanly once (max - min) = 20 m is no longer < 0.45 * cur_span (~44.4 m).
        assert!(
            last_span <= 45.0 && last_span >= 40.0,
            "expected hysteresis equilibrium near 44.4 m, got span={last_span} (lo={}, hi={})",
            tr.lo,
            tr.hi
        );
        assert!(tr.lo > 3.5 && tr.lo < 5.0, "lo={}", tr.lo);
        assert!(tr.hi > 42.0 && tr.hi < 52.0, "hi={}", tr.hi);

        // Reset restores uninitialized state.
        tr.reset();
        assert!(!tr.initialized);
    }

    #[test]
    fn render_elevation_with_upcoming_world_anchored_translates_without_morphing() {
        // Place a sharp 60 m peak around world distance d = 1000 m so we can measure exact X shift.
        let mut h = RideHistory::new();
        for i in 0..60 {
            h.push(
                HistorySample {
                    power_w: 200.0,
                    hr_bpm: 140.0,
                    elev_m: 10.0,
                    grade_pct: 0.0,
                    distance_m: i as f32 * 25.0,
                },
                true,
            );
        }
        let samples_at_0: Vec<i16> = (0..82)
            .map(|i| {
                let world_d = i as f32 * 25.0;
                if (world_d - 1000.0).abs() <= 25.0 {
                    700 // 70.0 m sharp peak at 1000 m
                } else {
                    100 // 10.0 m flat
                }
            })
            .collect();

        // Advance 200 m (multiple of 25 m? Let's test 14.0 m sub-station shift AND 140 m shift at identical scale).
        let find_brightest_peak_x = |buf: &[u32], x_lo: usize, x_hi: usize| -> usize {
            let mut best_y = CHART_H;
            let mut best_x = x_lo;
            let bg = pack_premul_bgra(BG_R, BG_G, BG_B, BG_A);
            for x in x_lo..x_hi {
                for y in 4..(CHART_H - 4) {
                    let p = buf[y * CHART_W + x];
                    if p != bg {
                        let r = (p >> 16) & 0xFF;
                        let g = (p >> 8) & 0xFF;
                        if r > g + 25 && y < best_y {
                            best_y = y;
                            best_x = x;
                        }
                    }
                }
            }
            best_x
        };

        let mut tr = ElevRangeTracker::new();
        let mut buf0 = vec![0u32; CHART_PIXELS];
        h.render_elevation_with_upcoming(
            &mut buf0,
            UpcomingTerrain {
                elev_dm: &samples_at_0,
                step_m: 25,
                origin_m: 0.0,
                distance_remaining_m: 3000.0,
                loop_route: false,
                window_m: UPCOMING_WINDOW_M,
            },
            59.0 * 25.0,
            &mut tr,
        );
        let locked_range = (tr.lo, tr.hi);

        // Advance by 210 m: station shifts 8 steps + origin_m = -10.0 m -> peak moves left by 210 * px_per_m = 15.0 px!
        let samples_at_210: Vec<i16> = (0..82)
            .map(|i| {
                let world_d = (8 + i) as f32 * 25.0;
                if (world_d - 1000.0).abs() <= 25.0 {
                    700
                } else {
                    100
                }
            })
            .collect();
        let mut buf1 = vec![0u32; CHART_PIXELS];
        h.render_elevation_with_upcoming(
            &mut buf1,
            UpcomingTerrain {
                elev_dm: &samples_at_210,
                step_m: 25,
                origin_m: -10.0,
                distance_remaining_m: 2790.0,
                loop_route: false,
                window_m: UPCOMING_WINDOW_M,
            },
            59.0 * 25.0 + 210.0,
            &mut tr,
        );
        assert_eq!((tr.lo, tr.hi), locked_range, "range must remain locked while peak stays visible");

        let px_per_m = (CHART_W - 1 - UPCOMING_NOW_X) as f32 / UPCOMING_WINDOW_M;
        let x0 = find_brightest_peak_x(&buf0, UPCOMING_NOW_X + 10, CHART_W);
        let x1 = find_brightest_peak_x(&buf1, UPCOMING_NOW_X + 10, CHART_W);
        let expected_shift = (210.0 * px_per_m).round() as isize;
        let actual_shift = x0 as isize - x1 as isize;
        assert!(
            (actual_shift - expected_shift).abs() <= 2,
            "expected peak left shift ~{expected_shift} px, got {actual_shift} (x0={x0}, x1={x1})"
        );
    }
}
