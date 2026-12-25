//! Cycling power-to-speed physics solver modeled after GTBikeV's `VirtualTrainer`.
//!
//! Fixes GTBikeV's constructor initialization bug (which used `0.0006885` instead of
//! `0.5 * CdA * rho` ≈ `0.245–0.255`) while keeping the exact Cardano cubic equilibrium
//! solver and kinetic-energy / force-based inertia smoothing.

pub const G_CONST: f64 = 9.806;
pub const AUTO_BRAKE_CRR: f64 = 0.5;
pub const BRAKING_CRR_SCALE: f64 = 0.05;
pub const MIN_SPEED_EPS: f64 = 0.05;

#[derive(Debug, Clone, Copy)]
pub struct TrainerConfig {
    pub rider_weight_kg: f32,
    pub bike_weight_kg: f32,
    /// Combined drag area CdA in m² (default 0.40, matching GTBikeV road preset).
    pub cda: f32,
    /// Air density in kg/m³ (default 1.225 sea-level ISA; Leonida/Miami is near sea level).
    pub air_density: f32,
    /// Rolling resistance coefficient Crr (default 0.004 tarmac).
    pub crr: f32,
    /// Multiplier applied to in-game slope (GTBikeV uses 0.5 because GTA hills are steep).
    pub slope_scale: f32,
    /// Trainer difficulty multiplier (0.0..=1.0) applied to positive (uphill) grade only.
    pub trainer_difficulty: f32,
    /// Virtual speed clamp in m/s (default 25.0 m/s = 90 km/h).
    pub max_speed_mps: f32,
    /// Seconds at zero power and zero cadence before auto-brake stops the bike.
    pub auto_brake_timeout_s: f32,
}

impl Default for TrainerConfig {
    fn default() -> Self {
        Self {
            rider_weight_kg: 75.0,
            bike_weight_kg: 7.5,
            cda: 0.40,
            air_density: 1.225,
            crr: 0.004,
            slope_scale: 0.5,
            trainer_difficulty: 1.0,
            max_speed_mps: 25.0,
            auto_brake_timeout_s: 3.0,
        }
    }
}

impl TrainerConfig {
    pub fn total_mass_kg(&self) -> f64 {
        (self.rider_weight_kg + self.bike_weight_kg).max(1.0) as f64
    }

    /// Aero constant K_a = 0.5 * CdA * rho (N / (m/s)²).
    pub fn aero_coeff(&self) -> f64 {
        0.5 * (self.cda as f64) * (self.air_density as f64)
    }

    /// Scaled virtual slope fraction (e.g. 0.05 for 5%).
    pub fn scaled_slope(&self, raw_grade_pct: f32) -> f64 {
        ((raw_grade_pct * self.slope_scale) / 100.0).clamp(-0.40, 0.40) as f64
    }

    /// Grade percentage to send to an FTMS smart trainer (scales uphill only by difficulty).
    pub fn trainer_grade_pct(&self, raw_grade_pct: f32) -> f32 {
        let scaled = raw_grade_pct * self.slope_scale;
        let diff = if scaled > 0.0 {
            self.trainer_difficulty.clamp(0.0, 1.0)
        } else {
            1.0
        };
        (scaled * diff).clamp(-15.0, 20.0)
    }
}

#[derive(Debug, Clone)]
pub struct VirtualTrainer {
    pub cfg: TrainerConfig,
    current_speed_mps: f64,
    zero_effort_elapsed_s: f64,
}

impl VirtualTrainer {
    pub fn new(cfg: TrainerConfig) -> Self {
        Self {
            cfg,
            current_speed_mps: 0.0,
            zero_effort_elapsed_s: 0.0,
        }
    }

    pub fn current_speed_mps(&self) -> f32 {
        self.current_speed_mps as f32
    }

    pub fn reset(&mut self) {
        self.current_speed_mps = 0.0;
        self.zero_effort_elapsed_s = 0.0;
    }

    /// Blend virtual speed downward toward `actual_speed_mps + 0.5` when the native AI
    /// driver slows for a corner, traffic, or obstacle. Never pulls speed upward; the
    /// +0.5 m/s headroom lets the AI begin accelerating out of an apex without hitting
    /// `VH_HANDLING_SPEED_CAP` prematurely.
    pub fn sync_external_decel(&mut self, dt_s: f32, actual_speed_mps: f32, active: bool) -> f32 {
        if active {
            let dt = (dt_s as f64).clamp(0.0, 0.5);
            let floor = (actual_speed_mps.max(0.0) as f64) + 0.5;
            if floor < self.current_speed_mps && dt > 0.0 {
                let alpha = 1.0 - (-dt / 0.35).exp();
                self.current_speed_mps += (floor - self.current_speed_mps) * alpha;
                if self.current_speed_mps < MIN_SPEED_EPS {
                    self.current_speed_mps = 0.0;
                }
            }
        }
        self.current_speed_mps as f32
    }

    /// Steady-state resistive force at `speed_mps` (positive opposes forward motion).
    pub fn resistive_force(&self, speed_mps: f64, slope: f64, crr: f64, wind_mps: f64) -> f64 {
        let mass = self.cfg.total_mass_kg();
        let inv_hyp = 1.0 / (slope * slope + 1.0).sqrt();
        let sin_theta = slope * inv_hyp;
        let cos_theta = inv_hyp;
        let v_air = speed_mps + wind_mps;
        let f_grav = mass * G_CONST * sin_theta;
        let f_roll = mass * G_CONST * crr * cos_theta;
        let f_aero = self.cfg.aero_coeff() * v_air * v_air * v_air.signum();
        f_grav + f_roll + f_aero
    }

    /// Solve equilibrium forward speed (m/s) for:
    ///   K_a * (v + v_w)^2 * v + m * g * (sin(theta) + crr * cos(theta)) * v - P = 0
    pub fn solve_equilibrium_speed(
        &self,
        power_w: f64,
        slope: f64,
        crr: f64,
        wind_mps: f64,
    ) -> f64 {
        let mass = self.cfg.total_mass_kg();
        let ka = self.cfg.aero_coeff();
        let inv_hyp = 1.0 / (slope * slope + 1.0).sqrt();
        let sin_theta = slope * inv_hyp;
        let cos_theta = inv_hyp;

        let a = ka;
        let b = 2.0 * ka * wind_mps;
        let c = mass * G_CONST * (sin_theta + crr * cos_theta) + ka * wind_mps * wind_mps;
        let d = -power_w.max(0.0);

        let roots = solve_cubic(a, b, c, d);
        let max_v = self.cfg.max_speed_mps as f64;

        let mut best: Option<f64> = None;
        for r in roots {
            if !r.is_finite() {
                continue;
            }
            best = match best {
                None => Some(r),
                Some(cur) if cur > 0.0 => {
                    if r > 0.0 && r < cur {
                        Some(r)
                    } else {
                        Some(cur)
                    }
                }
                Some(cur) => {
                    if r > cur {
                        Some(r)
                    } else {
                        Some(cur)
                    }
                }
            };
        }

        let v = best.unwrap_or(0.0);
        if v < MIN_SPEED_EPS {
            0.0
        } else {
            v.min(max_v)
        }
    }

    /// Advance the virtual bike state by `dt_s` seconds using `self.cfg.crr` and return the new speed (m/s).
    pub fn step(
        &mut self,
        dt_s: f32,
        power_w: f32,
        cadence_rpm: f32,
        raw_grade_pct: f32,
        wind_mps: f32,
        brake: f32,
    ) -> f32 {
        self.step_with_crr(
            dt_s,
            power_w,
            cadence_rpm,
            raw_grade_pct,
            wind_mps,
            self.cfg.crr,
            brake,
        )
    }

    /// Advance the virtual bike state by `dt_s` seconds with an explicit surface `Crr`.
    ///
    /// Positive `wind_mps` is a headwind opposing forward travel; negative is a tailwind.
    /// `surface_crr` is clamped to `0.001..=0.050` (falling back to `self.cfg.crr` if non-finite).
    #[allow(clippy::too_many_arguments)]
    pub fn step_with_crr(
        &mut self,
        dt_s: f32,
        power_w: f32,
        cadence_rpm: f32,
        raw_grade_pct: f32,
        wind_mps: f32,
        surface_crr: f32,
        brake: f32,
    ) -> f32 {
        let dt = (dt_s as f64).clamp(0.0, 0.5);
        let power = (power_w.max(0.0)) as f64;
        let cadence = (cadence_rpm.max(0.0)) as f64;
        let wind = if wind_mps.is_finite() {
            wind_mps as f64
        } else {
            0.0
        };
        let base_crr = if surface_crr.is_finite() {
            surface_crr.clamp(0.001, 0.050) as f64
        } else {
            (self.cfg.crr as f64).clamp(0.001, 0.050)
        };
        let slope = self.cfg.scaled_slope(raw_grade_pct);
        let brake = brake.clamp(0.0, 1.0) as f64;

        if power <= 0.0 && cadence <= 0.0 {
            self.zero_effort_elapsed_s += dt;
        } else {
            self.zero_effort_elapsed_s = 0.0;
        }

        let auto_brake = self.zero_effort_elapsed_s >= self.cfg.auto_brake_timeout_s as f64;
        let crr = if brake > 0.0 {
            base_crr + BRAKING_CRR_SCALE * 10.0 * brake
        } else if auto_brake {
            AUTO_BRAKE_CRR
        } else {
            base_crr
        };

        let target = self.solve_equilibrium_speed(power, slope, crr, wind);
        let mass = self.cfg.total_mass_kg();
        let max_v = self.cfg.max_speed_mps as f64;

        if dt > 0.0 {
            let v = self.current_speed_mps;
            let f_resist = self.resistive_force(v, slope, crr, wind);
            let f_drive = if power > 0.0 {
                // Smooth low-speed drive force cap so starting from 0 feels natural.
                (power / v.max(1.5)).min(mass * 4.5)
            } else {
                0.0
            };
            let accel = (f_drive - f_resist) / mass;
            let mut next = v + accel * dt;

            // Never overshoot equilibrium when pure coasting or accelerating into steady state.
            if (accel > 0.0 && v < target && next > target)
                || (accel < 0.0 && v > target && next < target)
            {
                next = target;
            }
            if next < MIN_SPEED_EPS && power <= 0.0 && target == 0.0 {
                next = 0.0;
            }
            self.current_speed_mps = next.clamp(0.0, max_v);
        }

        self.current_speed_mps as f32
    }
}

/// Real roots of `a*x^3 + b*x^2 + c*x + d = 0` via Cardano / trigonometric formula.
pub fn solve_cubic(a: f64, b: f64, c: f64, d: f64) -> Vec<f64> {
    if a.abs() < 1e-8 {
        if b.abs() < 1e-8 {
            return if c.abs() < 1e-8 {
                Vec::new()
            } else {
                vec![-d / c]
            };
        }
        let disc = c * c - 4.0 * b * d;
        if disc.abs() < 1e-8 {
            return vec![-c / (2.0 * b)];
        } else if disc > 0.0 {
            let s = disc.sqrt();
            return vec![(-c + s) / (2.0 * b), (-c - s) / (2.0 * b)];
        }
        return Vec::new();
    }

    let p = (3.0 * a * c - b * b) / (3.0 * a * a);
    let q = (2.0 * b * b * b - 9.0 * a * b * c + 27.0 * a * a * d) / (27.0 * a * a * a);
    let shift = b / (3.0 * a);

    let mut roots = Vec::with_capacity(3);
    if p.abs() < 1e-8 {
        roots.push((-q).cbrt());
    } else if q.abs() < 1e-8 {
        roots.push(0.0);
        if p < 0.0 {
            let s = (-p).sqrt();
            roots.push(s);
            roots.push(-s);
        }
    } else {
        let disc = (q * q) / 4.0 + (p * p * p) / 27.0;
        if disc.abs() < 1e-8 {
            roots.push(-1.5 * q / p);
            roots.push(3.0 * q / p);
        } else if disc > 0.0 {
            let s = disc.sqrt();
            let u = (-q / 2.0 - s).cbrt();
            roots.push(u - p / (3.0 * u));
        } else {
            let r = 2.0 * (-p / 3.0).sqrt();
            let arg = (3.0 * q / (p * r)).clamp(-1.0, 1.0);
            let phi = arg.acos() / 3.0;
            let two_pi_3 = std::f64::consts::TAU / 3.0;
            roots.push(r * phi.cos());
            roots.push(r * (phi - two_pi_3).cos());
            roots.push(r * (phi - 2.0 * two_pi_3).cos());
        }
    }

    for r in &mut roots {
        *r -= shift;
    }
    roots
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_and_climbing_equilibrium_speeds() {
        let t = VirtualTrainer::new(TrainerConfig::default());
        let flat = t.solve_equilibrium_speed(250.0, 0.0, 0.004, 0.0);
        assert!(flat > 9.0 && flat < 11.5, "250W flat = {flat:.2} m/s");

        let climb = t.solve_equilibrium_speed(250.0, 0.08, 0.004, 0.0);
        assert!(climb > 2.8 && climb < 4.3, "250W @ 8% = {climb:.2} m/s");

        let descent = t.solve_equilibrium_speed(0.0, -0.06, 0.004, 0.0);
        assert!(descent > 10.0, "0W @ -6% coast = {descent:.2} m/s");
    }

    #[test]
    fn inertia_and_auto_brake() {
        let mut t = VirtualTrainer::new(TrainerConfig::default());
        assert_eq!(t.cfg.auto_brake_timeout_s, 3.0);
        for _ in 0..1200 {
            t.step(0.05, 250.0, 90.0, 0.0, 0.0, 0.0);
        }
        let cruising = t.current_speed_mps();
        assert!(cruising > 9.0, "cruising = {cruising:.2}");

        // Coast briefly: speed decays smoothly, not instantaneously.
        let after_1_tick = t.step(0.05, 0.0, 0.0, 0.0, 0.0, 0.0);
        assert!(after_1_tick > 8.5 && after_1_tick < cruising);

        // Remain in freewheel during the first < 3 s at 0 W / 0 RPM (2.5 s total).
        for _ in 0..49 {
            t.step(0.05, 0.0, 0.0, 0.0, 0.0, 0.0);
        }
        let after_2_5s = t.current_speed_mps();
        assert!(
            after_2_5s > 7.5 && after_2_5s < after_1_tick,
            "after_2_5s = {after_2_5s:.2}"
        );

        // Spinning at 0 W / 80 RPM must NOT engage auto-brake even after 5 s.
        for _ in 0..100 {
            t.step(0.05, 0.0, 80.0, 0.0, 0.0, 0.0);
        }
        let after_spin_5s = t.current_speed_mps();
        assert!(
            after_spin_5s > 6.5 && after_spin_5s < after_2_5s,
            "after_spin_5s = {after_spin_5s:.2}"
        );

        // After >= 3 s at 0 W / 0 RPM, auto-brake brings speed smoothly to 0.
        for _ in 0..120 {
            t.step(0.05, 0.0, 0.0, 0.0, 0.0, 0.0);
        }
        assert_eq!(t.current_speed_mps(), 0.0);
    }

    #[test]
    fn external_decel_bleeds_down_only_when_active() {
        let mut t = VirtualTrainer::new(TrainerConfig::default());
        for _ in 0..1200 {
            t.step(0.05, 250.0, 90.0, 0.0, 0.0, 0.0);
        }
        let initial = t.current_speed_mps();
        assert!(initial > 9.0, "initial = {initial:.2}");

        // Inactive: speed does not change.
        assert_eq!(t.sync_external_decel(0.05, 4.0, false), initial);

        // Active with higher actual speed: never pulls speed upward.
        assert_eq!(t.sync_external_decel(0.05, 18.0, true), initial);

        // Active with lower actual speed (4 m/s): blends smoothly toward 4.5 m/s.
        let mut after = initial;
        for _ in 0..20 {
            after = t.sync_external_decel(0.05, 4.0, true);
        }
        assert!(
            after < 5.5 && after >= 4.5,
            "after 1s external decel = {after:.2}"
        );

        // Normal pedaling accelerates smoothly back up from the post-corner speed.
        let after_resume = t.step(0.05, 250.0, 90.0, 0.0, 0.0, 0.0);
        assert!(after_resume > after, "resume {after_resume:.2} <= {after:.2}");
    }

    #[test]
    fn trainer_grade_scales_uphill_only() {
        let cfg = TrainerConfig {
            slope_scale: 0.5,
            trainer_difficulty: 0.5,
            ..Default::default()
        };
        assert!((cfg.trainer_grade_pct(10.0) - 2.5).abs() < 1e-4);
        assert!((cfg.trainer_grade_pct(-10.0) - (-5.0)).abs() < 1e-4);
        assert_eq!(cfg.trainer_grade_pct(100.0), 20.0);
        assert_eq!(cfg.trainer_grade_pct(-100.0), -15.0);
    }

    #[test]
    fn step_with_crr_and_signed_wind_affect_equilibrium_speed() {
        let steady = |crr: f32, wind_mps: f32| {
            let mut t = VirtualTrainer::new(TrainerConfig::default());
            for _ in 0..1600 {
                t.step_with_crr(0.05, 200.0, 88.0, 0.0, wind_mps, crr, 0.0);
            }
            t.current_speed_mps()
        };

        let concrete = steady(0.003, 0.0);
        let tarmac = steady(0.004, 0.0);
        let gravel = steady(0.012, 0.0);
        let sand = steady(0.020, 0.0);
        assert!(concrete > tarmac, "concrete {concrete:.2} <= tarmac {tarmac:.2}");
        assert!(tarmac > gravel, "tarmac {tarmac:.2} <= gravel {gravel:.2}");
        assert!(gravel > sand, "gravel {gravel:.2} <= sand {sand:.2}");
        assert!(
            tarmac - sand > 1.5,
            "sand should be meaningfully slower than tarmac: {tarmac:.2} vs {sand:.2}"
        );

        let tailwind = steady(0.004, -5.0);
        let headwind = steady(0.004, 5.0);
        assert!(tailwind > tarmac, "tailwind {tailwind:.2} <= still {tarmac:.2}");
        assert!(tarmac > headwind, "still {tarmac:.2} <= headwind {headwind:.2}");
        assert!(
            tailwind - headwind > 3.0,
            "tailwind vs headwind delta too small: {tailwind:.2} vs {headwind:.2}"
        );

        // Non-finite Crr falls back to cfg.crr; out-of-range values clamp to 0.001..=0.050.
        let nan_crr = steady(f32::NAN, 0.0);
        assert!((nan_crr - tarmac).abs() < 1e-3);
        let clamped_low = steady(-1.0, 0.0);
        assert!((clamped_low - steady(0.001, 0.0)).abs() < 1e-3);
        let clamped_high = steady(2.0, 0.0);
        assert!((clamped_high - steady(0.050, 0.0)).abs() < 1e-3);
    }
}
