//! Elite Sterzo Smart challenge-response math and steering normalization.
//!
//! Ported directly from GTBikeV's decompiled `Ble.Devices.Services.SterzoService`.

/// Compute the 16-bit response to a Sterzo Smart handshake challenge (`[0x03, 0x10, lo, hi]`).
pub fn sterzo_challenge_reply(challenge: u16) -> u16 {
    let added = challenge.wrapping_add(38_550);
    let shift = (challenge % 11) as u32;
    let rotated = challenge.rotate_left(shift);
    (added ^ rotated) % 65_336
}

#[derive(Debug, Clone, Copy)]
pub struct SterzoCalibration {
    pub center_deg: f32,
    pub max_angle_deg: f32,
    pub deadzone_deg: f32,
    pub scale: f32,
    pub invert: bool,
}

impl Default for SterzoCalibration {
    fn default() -> Self {
        Self {
            center_deg: 0.0,
            max_angle_deg: 34.0,
            deadzone_deg: 1.5,
            scale: 1.0,
            invert: false,
        }
    }
}

impl SterzoCalibration {
    /// Normalize raw Sterzo angle (degrees) to `[-1.0, 1.0]` with deadzone and high-speed damping.
    pub fn normalize(&self, angle_deg: f32, speed_mps: f32) -> f32 {
        if !angle_deg.is_finite() {
            return 0.0;
        }
        let mut delta = angle_deg - self.center_deg;
        if self.invert {
            delta = -delta;
        }
        let abs = delta.abs();
        if abs <= self.deadzone_deg {
            return 0.0;
        }
        let span = (self.max_angle_deg - self.deadzone_deg).max(1.0);
        let mag = ((abs - self.deadzone_deg) / span).clamp(0.0, 1.0);

        // Mild speed-sensitive damping above 5 m/s (18 km/h) so fast riding stays smooth.
        let damping = if speed_mps > 5.0 {
            (1.0 - ((speed_mps - 5.0) / 30.0).clamp(0.0, 0.35)).max(0.65)
        } else {
            1.0
        };
        let scaled = (mag * damping * self.scale.max(0.0)).clamp(0.0, 1.0);
        scaled.copysign(delta)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sterzo_challenge_matches_gtbikev_formula() {
        // Explicit check including challenge % 11 == 0 edge case.
        assert_eq!(sterzo_challenge_reply(0), 38_550);
        assert_eq!(sterzo_challenge_reply(11), (11u16.wrapping_add(38_550) ^ 11) % 65_336);
        let c: u16 = 0x1234;
        let shift = (c % 11) as u32;
        let expected = ((c.wrapping_add(38_550)) ^ ((c << shift) | (c >> (16 - shift)))) % 65_336;
        assert_eq!(sterzo_challenge_reply(c), expected);
    }

    #[test]
    fn sterzo_normalization_deadzone_and_damping() {
        let cal = SterzoCalibration::default();
        assert_eq!(cal.normalize(0.0, 10.0), 0.0);
        assert_eq!(cal.normalize(1.4, 10.0), 0.0);
        assert_eq!(cal.normalize(-1.4, 10.0), 0.0);
        assert_eq!(cal.normalize(34.0, 0.0), 1.0);
        assert_eq!(cal.normalize(-50.0, 0.0), -1.0);
        let slow = cal.normalize(20.0, 2.0);
        let fast = cal.normalize(20.0, 18.0);
        assert!(fast > 0.0 && fast < slow);
    }

    #[test]
    fn sterzo_configurable_deadband_and_scale() {
        let mut cal = SterzoCalibration {
            deadzone_deg: 5.0,
            scale: 1.0,
            ..Default::default()
        };
        assert_eq!(cal.normalize(4.9, 0.0), 0.0);
        assert_eq!(cal.normalize(-4.9, 0.0), 0.0);
        let base = cal.normalize(15.0, 0.0);
        assert!(base > 0.0 && base < 1.0);

        cal.scale = 0.5;
        assert!((cal.normalize(15.0, 0.0) - base * 0.5).abs() < 1e-5);

        cal.scale = 2.0;
        assert!((cal.normalize(15.0, 0.0) - (base * 2.0).min(1.0)).abs() < 1e-5);
        assert_eq!(cal.normalize(25.0, 0.0), 1.0);
        assert_eq!(cal.normalize(-25.0, 0.0), -1.0);
    }
}
