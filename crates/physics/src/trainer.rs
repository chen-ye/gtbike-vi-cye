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
