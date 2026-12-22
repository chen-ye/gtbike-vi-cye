pub mod gpx;
pub mod sterzo;
pub mod trainer;

pub use gpx::{project_to_wgs84, GpxRecorder, TrackPoint};
pub use sterzo::{sterzo_challenge_reply, SterzoCalibration};
pub use trainer::{solve_cubic, TrainerConfig, VirtualTrainer};

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone, Utc};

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
        for _ in 0..1200 {
            t.step(0.05, 250.0, 90.0, 0.0, 0.0, 0.0);
        }
        let cruising = t.current_speed_mps();
        assert!(cruising > 9.0, "cruising = {cruising:.2}");

        // Coast briefly: speed decays smoothly, not instantaneously.
        let after_1s = t.step(0.05, 0.0, 0.0, 0.0, 0.0, 0.0);
        assert!(after_1s > 8.5 && after_1s < cruising);

        // After > 10 s at zero power/cadence, auto-brake brings speed to 0.
        for _ in 0..350 {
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

    #[test]
    fn gpx_recorder_emits_valid_extensions() {
        let mut rec = GpxRecorder::default();
        let t0 = Utc.with_ymd_and_hms(2026, 12, 21, 18, 0, 0).unwrap();
        assert!(rec.record_sample(t0, [0.0, 0.0, 5.0], 8.0, 210.0, 86.0, 145.0));
        // Throttled under 1 s:
        assert!(!rec.record_sample(
            t0 + Duration::milliseconds(500),
            [4.0, 0.0, 5.0],
            8.0,
            215.0,
            87.0,
            146.0
        ));
        assert!(rec.record_sample(
            t0 + Duration::seconds(1),
            [8.0, 0.0, 5.5],
            8.0,
            220.0,
            88.0,
            0.0
        ));
        assert_eq!(rec.point_count(), 2);
        assert!((rec.total_distance_m - 8.0156).abs() < 0.05);

        let xml = rec.render_xml("Vice City Cruise & Climb");
        assert!(xml.contains("<name>Vice City Cruise &amp; Climb</name>"));
        assert!(xml.contains("<power>210</power>"));
        assert!(xml.contains("<gpxtpx:hr>145</gpxtpx:hr>"));
        assert!(xml.contains("<gpxtpx:cad>86</gpxtpx:cad>"));
        assert!(xml.contains("<power>220</power>"));
        assert!(!xml.contains("<gpxtpx:hr>0</gpxtpx:hr>"));
    }
}
