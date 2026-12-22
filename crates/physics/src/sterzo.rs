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
