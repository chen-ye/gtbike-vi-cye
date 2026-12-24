pub mod gpx;
pub mod routes;
pub mod sterzo;
pub mod trainer;

pub use gpx::{
    export_route_gpx, parse_gpx_points, project_to_wgs84, wgs84_to_world, GpxRecorder,
    RecorderSnapshot, TrackPoint,
};
pub use routes::{
    build_profile_samples, compute_path_stats, decimate_to_waypoints, simplify_rdp, RoadGraph,
    RoadOverlayByClass, RoadOverlayLines, RouteAnchor, RouteDefinition, RoutePoint, RouteWaypoint,
    SnappedRoute, SurfaceBreakdown, SurfaceSpan, DEFAULT_PROFILE_SAMPLES, ROAD_CLASS_DIRT,
    ROAD_CLASS_HIGHWAY, ROAD_CLASS_PAVED, ROAD_CLASS_RAIL, ROAD_CLASS_TUNNEL, ROAD_CLASS_WATER,
    ROAD_OVERLAY_CLASS_NAMES,
};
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

    #[test]
    fn gpx_recorder_snapshot_roundtrip_resumes_cleanly() {
        let mut rec = GpxRecorder::default();
        let t0 = Utc.with_ymd_and_hms(2026, 12, 24, 12, 0, 0).unwrap();
        assert!(rec.record_sample_with_grade(t0, [0.0, 0.0, 10.0], 8.0, 200.0, 85.0, 140.0, 3.5));
        assert!(rec.record_sample_with_grade(
            t0 + Duration::seconds(2),
            [16.0, 0.0, 10.5],
            8.0,
            230.0,
            88.0,
            150.0,
            4.2
        ));
        let orig_dist = rec.total_distance_m;
        let orig_time = rec.moving_time_s;

        let snap = rec.snapshot();
        assert_eq!(snap.points.len(), 2);
        assert_eq!(snap.last_pos, Some((16.0, 0.0, 10.5)));
        assert!((snap.points[1].grade_pct - 4.2).abs() < 1e-4);

        // Resume hours later: moving_time_s must NOT jump because last_sample_time resets to None.
        let mut resumed = GpxRecorder::from_snapshot(snap);
        assert_eq!(resumed.point_count(), 2);
        assert_eq!(resumed.total_distance_m, orig_dist);
        assert_eq!(resumed.moving_time_s, orig_time);

        let t_later = t0 + Duration::hours(3);
        assert!(resumed.record_sample_with_grade(
            t_later,
            [24.0, 0.0, 11.0],
            8.0,
            240.0,
            90.0,
            155.0,
            5.0
        ));
        assert_eq!(resumed.point_count(), 3);
        assert_eq!(resumed.moving_time_s, orig_time);
        assert!(resumed.total_distance_m > orig_dist);
        assert!((resumed.points()[2].grade_pct - 5.0).abs() < 1e-4);

        // Subsequent sample after resume increments moving_time_s normally.
        assert!(resumed.record_sample_with_grade(
            t_later + Duration::seconds(1),
            [32.0, 0.0, 11.2],
            8.0,
            245.0,
            91.0,
            156.0,
            2.0
        ));
        assert!((resumed.moving_time_s - (orig_time + 1.0)).abs() < 1e-4);

        // grade_pct does not leak into GPX XML output.
        let xml = resumed.render_xml("Resume Test");
        assert!(!xml.contains("grade_pct"));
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

    #[test]
    fn wgs84_world_roundtrip_across_leonida() {
        use crate::gpx::{DEFAULT_ORIGIN_LAT, DEFAULT_ORIGIN_LON};

        let cases = [
            ("Origin", 0.0f32, 0.0f32),
            ("Vice City", 1500.0, -500.0),
            ("Leonida Keys", -4500.0, -7000.0),
            ("Port Gellhorn", -8000.0, 1200.0),
            ("Mt Kalaga", -2500.0, 8000.0),
        ];

        for (label, x, y) in cases {
            let (lat, lon) = project_to_wgs84(DEFAULT_ORIGIN_LAT, DEFAULT_ORIGIN_LON, x, y);
            let (rx, ry) = wgs84_to_world(DEFAULT_ORIGIN_LAT, DEFAULT_ORIGIN_LON, lat, lon);
            let err = ((rx - x).powi(2) + (ry - y).powi(2)).sqrt();
            assert!(
                err < 0.05,
                "{label}: round-trip error {err:.5} m (got ({rx}, {ry}), want ({x}, {y}))"
            );
        }
    }

    #[test]
    fn gpx_route_export_and_parse_roundtrip() {
        let pts = vec![
            (0.0f32, 0.0f32, 2.5f32),
            (350.0, 120.0, 4.2),
            (-1200.0, 840.0, 18.75),
            (1800.0, -600.0, 1.1),
        ];
        let xml = export_route_gpx("Ocean & Beach Loop", &pts);
        assert!(xml.contains("<name>Ocean &amp; Beach Loop</name>"));
        assert!(xml.contains("<rte>"));
        assert!(xml.contains("<trk>"));

        let parsed = parse_gpx_points(&xml).expect("exported GPX must parse");
        assert_eq!(parsed.len(), pts.len());
        for (idx, (&(wx, wy, wz), &(px, py, pz))) in pts.iter().zip(parsed.iter()).enumerate() {
            let err = ((px - wx).powi(2) + (py - wy).powi(2)).sqrt();
            assert!(err < 0.05, "pt {idx}: xy error {err:.4} m");
            assert!((pz.unwrap() - wz).abs() < 0.02, "pt {idx}: z mismatch {pz:?} vs {wz}");
        }

        // Route points (<rtept>) when no <trkpt> exists.
        let (lat1, lon1) = project_to_wgs84(gpx::DEFAULT_ORIGIN_LAT, gpx::DEFAULT_ORIGIN_LON, 500.0, -250.0);
        let rte_xml = format!(
            r#"<?xml version="1.0"?><gpx version="1.1"><rte><rtept lat="{lat1:.7}" lon="{lon1:.7}"><ele>9.5</ele></rtept><rtept lat="{lat1:.7}" lon="{lon1:.7}"/></rte></gpx>"#
        );
        let rte_pts = parse_gpx_points(&rte_xml).expect("rtept GPX must parse");
        assert_eq!(rte_pts.len(), 2);
        assert!((rte_pts[0].0 - 500.0).abs() < 0.05);
        assert!((rte_pts[0].1 + 250.0).abs() < 0.05);
        assert_eq!(rte_pts[0].2, Some(9.5));
        assert_eq!(rte_pts[1].2, None);

        // Waypoints (<wpt>) when neither <trkpt> nor <rtept> exists.
        let wpt_xml = format!(
            r#"<?xml version="1.0"?><gpx version="1.1"><wpt lat="{lat1:.7}" lon="{lon1:.7}"><ele>3.0</ele></wpt></gpx>"#
        );
        let wpt_pts = parse_gpx_points(&wpt_xml).expect("wpt GPX must parse");
        assert_eq!(wpt_pts.len(), 1);
        assert_eq!(wpt_pts[0].2, Some(3.0));

        // Preference order: <trkpt> over <wpt>.
        let mixed_xml = format!(
            r#"<?xml version="1.0"?><gpx version="1.1"><wpt lat="25.0" lon="-80.0"/><trk><trkseg><trkpt lat="{lat1:.7}" lon="{lon1:.7}"><ele>7.0</ele></trkpt></trkseg></trk></gpx>"#
        );
        let mixed_pts = parse_gpx_points(&mixed_xml).expect("mixed GPX must parse");
        assert_eq!(mixed_pts.len(), 1);
        assert_eq!(mixed_pts[0].2, Some(7.0));

        // Namespace-prefixed tag support and empty rejection.
        let ns_xml = format!(
            r#"<?xml version="1.0"?><gpx:gpx xmlns:gpx="http://www.topografix.com/GPX/1/1"><gpx:trk><gpx:trkseg><gpx:trkpt lat="{lat1:.7}" lon="{lon1:.7}"/></gpx:trkseg></gpx:trk></gpx:gpx>"#
        );
        assert_eq!(parse_gpx_points(&ns_xml).unwrap().len(), 1);
        assert!(parse_gpx_points("<gpx version=\"1.1\"></gpx>").is_err());
    }

    #[test]
    fn route_helpers_profile_stats_decimate_rdp_and_serde() {
        let climb = vec![
            RoutePoint { x: 0.0, y: 0.0, z: 10.0 },
            RoutePoint { x: 100.0, y: 0.0, z: 20.0 },
            RoutePoint { x: 200.0, y: 0.0, z: 15.0 },
            RoutePoint { x: 300.0, y: 0.0, z: 30.0 },
        ];
        let (dist, gain) = compute_path_stats(&climb);
        assert!(dist > 300.0 && dist < 305.0, "dist = {dist}");
        assert!((gain - 25.0).abs() < 1e-4, "gain = {gain}");

        let profile = build_profile_samples(&climb, 24);
        assert_eq!(profile.len(), 24);
        assert_eq!(*profile.first().unwrap(), 0);
        assert_eq!(*profile.last().unwrap(), 255);

        let flat = vec![
            RoutePoint { x: 0.0, y: 0.0, z: 5.0 },
            RoutePoint { x: 200.0, y: 0.0, z: 5.0 },
        ];
        assert!(build_profile_samples(&flat, 24).iter().all(|&b| b == 128));

        // Decimation on straight + sharp 90° turn.
        let mut path = Vec::new();
        for i in 0..=10 {
            path.push(RoutePoint {
                x: i as f32 * 50.0,
                y: 0.0,
                z: 0.0,
            });
        }
        // Turn 90° north at x = 500
        for j in 1..=6 {
            path.push(RoutePoint {
                x: 500.0,
                y: j as f32 * 50.0,
                z: 0.0,
            });
        }
        let wps = decimate_to_waypoints(&path, 120.0, 180.0, 22.0);
        assert!(wps.len() >= 4, "wps = {:?}", wps);
        assert!(
            wps.iter().any(|w| (w.x - 500.0).abs() < 1.0 && w.y.abs() < 1.0),
            "sharp corner waypoint must be preserved: {wps:?}"
        );

        // RDP simplification drops collinear interior points, keeps sharp bend & hill crest.
        let raw = vec![
            (0.0, 0.0, 0.0),
            (50.0, 0.0, 0.0),
            (100.0, 0.0, 0.0),
            (150.0, 40.0, 0.0),
            (200.0, 0.0, 0.0),
            (250.0, 0.0, 15.0),
            (300.0, 0.0, 0.0),
        ];
        let simp = simplify_rdp(&raw, 1.0);
        assert_eq!(simp.len(), 6, "simp = {simp:?}");
        assert!((simp[1].x - 100.0).abs() < 1e-4);
        assert!((simp[2].y - 40.0).abs() < 1e-4);
        assert!((simp[3].x - 200.0).abs() < 1e-4);
        assert!((simp[4].z - 15.0).abs() < 1e-4);

        // RouteDefinition JSON serde round-trip.
        let def = RouteDefinition {
            id: "r1".into(),
            name: "Bayfront".into(),
            description: "Fast flat loop".into(),
            loop_route: true,
            reverse: false,
            anchors: vec![RouteAnchor {
                x: 0.0,
                y: 0.0,
                z: Some(2.0),
                name: Some("Start".into()),
            }],
            waypoints: wps,
            geometry: climb,
            total_distance_m: dist,
            elev_gain_m: gain,
            profile_samples: profile,
            surface: SurfaceBreakdown {
                paved_m: 120.0,
                highway_m: 80.0,
                dirt_m: 100.0,
                tunnel_m: 0.0,
                rail_m: 0.0,
            },
            surface_spans: vec![
                SurfaceSpan { start_m: 0.0, end_m: 120.0, class: ROAD_CLASS_PAVED },
                SurfaceSpan { start_m: 120.0, end_m: 200.0, class: ROAD_CLASS_HIGHWAY },
                SurfaceSpan { start_m: 200.0, end_m: 300.0, class: ROAD_CLASS_DIRT },
            ],
            created_at_unix_s: 1700000000,
            updated_at_unix_s: 1700000001,
        };
        let json = serde_json::to_string(&def).unwrap();
        let back: RouteDefinition = serde_json::from_str(&json).unwrap();
        assert_eq!(back, def);

        // Legacy JSON without `surface` / `surface_spans` deserializes cleanly with defaults.
        let mut legacy_val: serde_json::Value = serde_json::to_value(&def).unwrap();
        legacy_val.as_object_mut().unwrap().remove("surface");
        legacy_val.as_object_mut().unwrap().remove("surface_spans");
        let legacy: RouteDefinition = serde_json::from_value(legacy_val).unwrap();
        assert!(legacy.surface.is_empty());
        assert!(legacy.surface_spans.is_empty());
    }

    #[test]
    fn road_graph_astar_shapes_penalties_and_loop() {
        // Nodes:
        // 0: (0, 0, 1)    -- normal --> 1 (100, 0, 2) via curve
        // 0: (0, 0, 1)    -- no_gps --> 2 (150, -5, 1) -- no_gps --> 3 (300, 0, 3)  (shorter, penalized)
        // 1: (100, 0, 2)  -- normal --> 4 (200, 80, 5) -- normal --> 3 (300, 0, 3)  (longer, preferred over no_gps)
        // Wait: length of 0->2->3 is ~300 m; with 3x no_gps penalty = 900 m.
        //       length of 0->1->4->3 is ~100 + 128 + 128 = ~356 m < 900 m!
        // Also node 3 only has outgoing one-way back? No, leave 0->1 one-way so loop must use reverse 1->0!
        let nodes = vec![
            (0.0, 0.0, 1.0, vec![(1 << 1), (2 << 1) | 1]),
            (100.0, 0.0, 2.0, vec![(4 << 1)]),
            (150.0, -5.0, 1.0, vec![(3 << 1) | 1]),
            (300.0, 0.0, 3.0, vec![]),
            (200.0, 80.0, 5.0, vec![(3 << 1)]),
        ];
        // Shape stored in forward order for (0 -> 1) and reverse order for (3 -> 4) to test both directions!
        let shapes = vec![
            (0, 1, vec![[33.0, 10.0, 1.3], [66.0, 12.0, 1.7]]),
            (3, 4, vec![[265.0, 30.0, 3.8], [235.0, 60.0, 4.5]]),
        ];
        let g = RoadGraph::from_raw_nodes(nodes, shapes).unwrap();
        assert_eq!(g.node_count(), 5);
        assert_eq!(g.shape_count(), 2);

        // Shortest penalized path avoids no_gps branch (node 2).
        let path = g.astar(0, 3).expect("path must exist");
        assert_eq!(path, vec![0, 1, 4, 3]);

        // Snap route expands both forward (0->1) and reversed (4->3 using 3->4) curved points.
        let snapped = g
            .snap_route(
                &[
                    RouteAnchor { x: 2.0, y: -1.0, z: None, name: Some("A".into()) },
                    RouteAnchor { x: 298.0, y: 1.0, z: None, name: Some("B".into()) },
                ],
                false,
            )
            .unwrap();
        assert_eq!(snapped.geometry.len(), 8, "geom = {:?}", snapped.geometry);
        assert!((snapped.geometry[1].y - 10.0).abs() < 1e-4, "forward curve point missing");
        assert!((snapped.geometry[5].x - 235.0).abs() < 1e-4, "reversed curve point order wrong");
        assert!((snapped.geometry[6].x - 265.0).abs() < 1e-4, "reversed curve point order wrong");
        assert_eq!(snapped.profile_samples.len(), 24);
        assert!(snapped.elev_gain_m > 3.5);

        // Loop route returns to node 0 via the unvisited reverse no_gps branch (3 -> 2 -> 0)
        // because backtracking 3 -> 4 -> 1 -> 0 incurs both reverse-oneway (4.5x) and backtrack (3.5x).
        let looped = g
            .snap_route(
                &[
                    RouteAnchor { x: 0.0, y: 0.0, z: None, name: None },
                    RouteAnchor { x: 300.0, y: 0.0, z: None, name: None },
                ],
                true,
            )
            .unwrap();
        assert!(
            looped.total_distance_m > snapped.total_distance_m * 1.8,
            "looped {:.2} m vs outbound {:.2} m",
            looped.total_distance_m,
            snapped.total_distance_m
        );
        assert!(
            looped.geometry.iter().any(|p| (p.x - 150.0).abs() < 1e-3 && (p.y + 5.0).abs() < 1e-3),
            "expected loop return via node 2 (150, -5): {:?}",
            looped.geometry
        );
        let first = looped.geometry.first().unwrap();
        let last = looped.geometry.last().unwrap();
        assert!((first.x - last.x).abs() < 1e-3 && (first.y - last.y).abs() < 1e-3);

        // Off-road anchor (> 500 m) falls back to direct chord cleanly.
        let offroad = g
            .snap_route(
                &[
                    RouteAnchor { x: 0.0, y: 0.0, z: None, name: None },
                    RouteAnchor { x: 2000.0, y: 2000.0, z: Some(42.0), name: None },
                ],
                false,
            )
            .unwrap();
        assert_eq!(offroad.geometry.len(), 2);
        assert!((offroad.geometry[1].z - 42.0).abs() < 1e-4);

        // Spatial grid nearest_node agrees across cell boundaries.
        let grid_graph = RoadGraph::from_raw_nodes(
            vec![
                (199.0, 199.0, 0.0, vec![]),
                (205.0, 200.0, 0.0, vec![]),
                (1000.0, 1000.0, 0.0, vec![]),
            ],
            vec![],
        )
        .unwrap();
        assert_eq!(grid_graph.nearest_node(201.0, 200.0), Some(0));
        assert_eq!(grid_graph.nearest_node(203.0, 200.0), Some(1));
        assert_eq!(grid_graph.nearest_node(5000.0, 5000.0), None);
    }

    #[test]
    fn real_leonida_road_graph_load_and_snap() {
        let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) else {
            return;
        };
        let base = std::path::PathBuf::from(home)
            .join(".config")
            .join("gtbikevi")
            .join("leonida-map");
        let graph_path = base.join("road-graph.json");
        if !graph_path.exists() {
            eprintln!(
                "skipping real_leonida_road_graph_load_and_snap: {} not found",
                graph_path.display()
            );
            return;
        }

        let t_load = std::time::Instant::now();
        let g = RoadGraph::load_from_dir(&base)
            .expect("real leonida road graph must load");
        let load_ms = t_load.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(g.node_count(), 59_186);
        assert!(g.edge_count() >= 105_454);
        assert_eq!(g.shape_count(), 18_268);
        let has_meta = base.join("road-meta.json").is_file();
        assert_eq!(g.has_meta(), has_meta);

        let a = g.node_pos(0).unwrap();
        // Pick a distant node across Vice City (~several km away from node 0).
        let b_idx = g.nearest_node(1000.0, 500.0).unwrap();
        let b = g.node_pos(b_idx).unwrap();

        let t_snap = std::time::Instant::now();
        let snapped = g
            .snap_route(
                &[
                    RouteAnchor { x: a[0], y: a[1], z: None, name: Some("South".into()) },
                    RouteAnchor { x: b[0], y: b[1], z: None, name: Some("Vice City".into()) },
                ],
                false,
            )
            .expect("cross-map snap must succeed");
        let snap_ms = t_snap.elapsed().as_secs_f64() * 1000.0;

        let t_export = std::time::Instant::now();
        let overlay = g.export_road_lines();
        let overlay_json = serde_json::to_string(&overlay).unwrap();
        let export_ms = t_export.elapsed().as_secs_f64() * 1000.0;

        eprintln!(
            "leonida graph loaded in {load_ms:.1} ms ({} nodes, {} edges, {} shapes, meta={}); snap took {snap_ms:.2} ms ({} geom pts, {} wps, {:.0} m, +{:.1} m, surface paved={:.0} hwy={:.0} dirt={:.0} tun={:.0} rail={:.0}, {} spans)",
            g.node_count(),
            g.edge_count(),
            g.shape_count(),
            g.has_meta(),
            snapped.geometry.len(),
            snapped.waypoints.len(),
            snapped.total_distance_m,
            snapped.elev_gain_m,
            snapped.surface.paved_m,
            snapped.surface.highway_m,
            snapped.surface.dirt_m,
            snapped.surface.tunnel_m,
            snapped.surface.rail_m,
            snapped.surface_spans.len(),
        );
        eprintln!(
            "overlay export+json took {export_ms:.1} ms: {} bytes (paved={}, highway={}, dirt={}, tunnel={}, rail={})",
            overlay_json.len(),
            overlay.lines.paved.len(),
            overlay.lines.highway.len(),
            overlay.lines.dirt.len(),
            overlay.lines.tunnel.len(),
            overlay.lines.rail.len(),
        );

        assert!(snapped.total_distance_m > 5_000.0);
        assert!(snapped.geometry.len() > snapped.waypoints.len());
        assert_eq!(snapped.profile_samples.len(), 24);
        assert!(!snapped.surface.is_empty());
        assert!((snapped.surface.total_m() - snapped.total_distance_m as f64).abs() < 1.0);
        assert_eq!(overlay.has_meta, has_meta);
        assert!(!overlay.lines.paved.is_empty());
    }

    #[test]
    fn road_graph_loop_avoids_backtracking_and_allows_cul_de_sac() {
        // Diamond graph (all bidirectional):
        //   0 (0, 0) <-> 1 (100, 0) <-> 2 (200, 0)          top: 200 m
        //   0 (0, 0) <-> 3 (100, -66.33) <-> 2 (200, 0)     bottom: ~240 m
        let nodes = vec![
            (0.0, 0.0, 0.0, vec![1 << 1, 3 << 1]),
            (100.0, 0.0, 0.0, vec![0 << 1, 2 << 1]),
            (200.0, 0.0, 0.0, vec![1 << 1, 3 << 1]),
            (100.0, -66.33, 0.0, vec![0 << 1, 2 << 1]),
        ];
        let g = RoadGraph::from_raw_nodes(nodes, vec![]).unwrap();

        let looped = g
            .snap_route(
                &[
                    RouteAnchor { x: 0.0, y: 0.0, z: None, name: Some("A".into()) },
                    RouteAnchor { x: 200.0, y: 0.0, z: None, name: Some("B".into()) },
                ],
                true,
            )
            .unwrap();

        // Outbound takes shorter top road (node 1); return avoids backtracking and takes bottom road (node 3).
        let visited_top = looped
            .geometry
            .iter()
            .any(|p| (p.x - 100.0).abs() < 1e-3 && p.y.abs() < 1e-3);
        let visited_bottom = looped
            .geometry
            .iter()
            .any(|p| (p.x - 100.0).abs() < 1e-3 && p.y < -60.0);
        assert!(visited_top, "outbound should take top road: {:?}", looped.geometry);
        assert!(visited_bottom, "return should take bottom road (no backtrack): {:?}", looped.geometry);
        assert!(
            looped.total_distance_m > 430.0 && looped.total_distance_m < 450.0,
            "expected ~440 m true loop, got {:.2} m",
            looped.total_distance_m
        );

        // Pure cul-de-sac still cleanly backtracks when no alternative exists.
        let cul_de_sac = RoadGraph::from_raw_nodes(
            vec![
                (0.0, 0.0, 0.0, vec![1 << 1]),
                (100.0, 0.0, 0.0, vec![0 << 1]),
            ],
            vec![],
        )
        .unwrap();
        let out_and_back = cul_de_sac
            .snap_route(
                &[
                    RouteAnchor { x: 0.0, y: 0.0, z: None, name: None },
                    RouteAnchor { x: 100.0, y: 0.0, z: None, name: None },
                ],
                true,
            )
            .unwrap();
        assert_eq!(out_and_back.geometry.len(), 3);
        assert!((out_and_back.total_distance_m - 200.0).abs() < 1e-2);
    }

    #[test]
    fn road_graph_three_anchor_avoids_immediate_uturn() {
        // 0: (0, 0) [A] <-> 1: (100, 0) [B] <-> 2: (200, 0) <-> 3: (200, 100) <-> 4: (50, 100) [C]
        // 0: (0, 0) <-> 5: (0, 100) <-> 4: (50, 100) [C]
        // From B (1) to C (4):
        //   U-turn path 1->0->5->4 is 250 m (shorter raw distance, immediate 180° reversal).
        //   Forward path 1->2->3->4 is 350 m (no U-turn; beats 250 + 250 = 500 m penalized U-turn).
        let nodes = vec![
            (0.0, 0.0, 0.0, vec![1 << 1, 5 << 1]),
            (100.0, 0.0, 0.0, vec![0 << 1, 2 << 1]),
            (200.0, 0.0, 0.0, vec![1 << 1, 3 << 1]),
            (200.0, 100.0, 0.0, vec![2 << 1, 4 << 1]),
            (50.0, 100.0, 0.0, vec![3 << 1, 5 << 1]),
            (0.0, 100.0, 0.0, vec![0 << 1, 4 << 1]),
        ];
        let g = RoadGraph::from_raw_nodes(nodes, vec![]).unwrap();

        // Unpenalized A* prefers the shorter 1->0->5->4 path.
        assert_eq!(g.astar(1, 4), Some(vec![1, 0, 5, 4]));

        // U-turn penalty alone (even with no visited set) continues forward through 1->2->3->4.
        assert_eq!(
            g.astar_with_penalties(1, 4, None, Some((1.0, 0.0))),
            Some(vec![1, 2, 3, 4])
        );

        // Full 3-anchor snap_route A->B->C continues forward past B without U-turning back to A.
        let snapped = g
            .snap_route(
                &[
                    RouteAnchor { x: 0.0, y: 0.0, z: None, name: Some("A".into()) },
                    RouteAnchor { x: 100.0, y: 0.0, z: None, name: Some("B".into()) },
                    RouteAnchor { x: 50.0, y: 100.0, z: None, name: Some("C".into()) },
                ],
                false,
            )
            .unwrap();
        let visited_forward = snapped
            .geometry
            .iter()
            .any(|p| (p.x - 200.0).abs() < 1e-3 && p.y.abs() < 1e-3);
        let revisited_west = snapped
            .geometry
            .iter()
            .any(|p| p.x.abs() < 1e-3 && (p.y - 100.0).abs() < 1e-3);
        assert!(visited_forward, "route should continue forward through (200,0): {:?}", snapped.geometry);
        assert!(!revisited_west, "route should not U-turn back through (0,100): {:?}", snapped.geometry);
        assert!((snapped.total_distance_m - 450.0).abs() < 1e-2);
    }

    #[test]
    fn road_meta_edge_class_precedence_and_graceful_fallback() {
        let g_no_meta = RoadGraph::from_raw_nodes(
            vec![
                (0.0, 0.0, 0.0, vec![1 << 1]),
                (10.0, 0.0, 0.0, vec![]),
            ],
            vec![],
        )
        .unwrap();
        assert!(!g_no_meta.has_meta());
        assert_eq!(g_no_meta.edge_class(0, 1), ROAD_CLASS_PAVED);

        // Precedence: rail (5) > tunnel (3&&3) > dirt (2||2) > highway (1&&1) > paved (0).
        let g = RoadGraph::from_raw_nodes(
            vec![
                (0.0, 0.0, 0.0, vec![]), // 0: paved
                (1.0, 0.0, 0.0, vec![]), // 1: highway
                (2.0, 0.0, 0.0, vec![]), // 2: highway
                (3.0, 0.0, 0.0, vec![]), // 3: dirt
                (4.0, 0.0, 0.0, vec![]), // 4: tunnel
                (5.0, 0.0, 0.0, vec![]), // 5: tunnel
                (6.0, 0.0, 0.0, vec![]), // 6: rail
            ],
            vec![],
        )
        .unwrap()
        .with_node_classes(vec![
            ROAD_CLASS_PAVED,
            ROAD_CLASS_HIGHWAY,
            ROAD_CLASS_HIGHWAY,
            ROAD_CLASS_DIRT,
            ROAD_CLASS_TUNNEL,
            ROAD_CLASS_TUNNEL,
            ROAD_CLASS_RAIL,
        ]);
        assert!(g.has_meta());
        assert_eq!(g.edge_class(6, 0), ROAD_CLASS_RAIL);
        assert_eq!(g.edge_class(6, 4), ROAD_CLASS_RAIL);
        assert_eq!(g.edge_class(6, 3), ROAD_CLASS_RAIL);
        assert_eq!(g.edge_class(6, 1), ROAD_CLASS_RAIL);
        assert_eq!(g.edge_class(4, 5), ROAD_CLASS_TUNNEL);
        assert_eq!(g.edge_class(4, 3), ROAD_CLASS_DIRT); // tunnel + dirt -> dirt (not both tunnel)
        assert_eq!(g.edge_class(4, 0), ROAD_CLASS_PAVED); // tunnel + paved -> paved
        assert_eq!(g.edge_class(3, 1), ROAD_CLASS_DIRT);
        assert_eq!(g.edge_class(3, 0), ROAD_CLASS_DIRT);
        assert_eq!(g.edge_class(1, 2), ROAD_CLASS_HIGHWAY);
        assert_eq!(g.edge_class(1, 0), ROAD_CLASS_PAVED);

        // Graceful fallback on invalid JSON or mismatched node_class length.
        let graph_json = r#"{"regions":{"main":{"nodes":[[0,0,0,[2]],[10,0,0,[]]]}}}"#;
        let bad_len = RoadGraph::load_from_json_with_meta(
            graph_json,
            None,
            Some(r#"{"version":1,"node_count":2,"node_class":[1]}"#),
        )
        .unwrap();
        assert!(!bad_len.has_meta());

        let bad_json = RoadGraph::load_from_json_with_meta(graph_json, None, Some("{bad")).unwrap();
        assert!(!bad_json.has_meta());

        let good = RoadGraph::load_from_json_with_meta(
            graph_json,
            None,
            Some(r#"{"version":1,"node_count":2,"node_class":[1,1]}"#),
        )
        .unwrap();
        assert!(good.has_meta());
        assert_eq!(good.edge_class(0, 1), ROAD_CLASS_HIGHWAY);
    }

    #[test]
    fn road_meta_astar_avoids_rail_and_computes_surface_spans() {
        // Direct rail shortcut: 0 -> 1 -> 2 is 200 m (penalized 10x = 2000 m).
        // Longer road detour: 0 -> 3 -> 4 -> 5 -> 2 is 400 m (paved, paved, dirt, dirt? Let's test coalescing!).
        // 0 (0,0) paved
        // 1 (100,0) rail
        // 2 (200,0) paved
        // 3 (0,100) paved      -> 0-3 paved (100m)
        // 4 (100,100) paved    -> 3-4 paved (100m) -> coalesced with 0-3 = 200m paved
        // 5 (200,100) dirt     -> 4-5 dirt (100m), 5-2 dirt (100m) -> coalesced = 200m dirt
        let nodes = vec![
            (0.0, 0.0, 0.0, vec![1 << 1, 3 << 1]),
            (100.0, 0.0, 0.0, vec![0 << 1, 2 << 1]),
            (200.0, 0.0, 0.0, vec![1 << 1, 5 << 1]),
            (0.0, 100.0, 0.0, vec![0 << 1, 4 << 1]),
            (100.0, 100.0, 0.0, vec![3 << 1, 5 << 1]),
            (200.0, 100.0, 0.0, vec![4 << 1, 2 << 1]),
        ];
        let classes = vec![
            ROAD_CLASS_PAVED,
            ROAD_CLASS_RAIL,
            ROAD_CLASS_PAVED,
            ROAD_CLASS_PAVED,
            ROAD_CLASS_PAVED,
            ROAD_CLASS_DIRT,
        ];
        let g = RoadGraph::from_raw_nodes(nodes, vec![])
            .unwrap()
            .with_node_classes(classes);

        // Without rail penalty, path would be [0, 1, 2]; with 10x penalty, it takes [0, 3, 4, 5, 2].
        assert_eq!(g.astar(0, 2), Some(vec![0, 3, 4, 5, 2]));

        let snapped = g
            .snap_route(
                &[
                    RouteAnchor { x: 0.0, y: 0.0, z: None, name: None },
                    RouteAnchor { x: 200.0, y: 0.0, z: None, name: None },
                ],
                false,
            )
            .unwrap();
        assert!((snapped.surface.paved_m - 200.0).abs() < 1e-3);
        assert!((snapped.surface.dirt_m - 200.0).abs() < 1e-3);
        assert_eq!(snapped.surface.rail_m, 0.0);
        assert_eq!(snapped.surface.highway_m, 0.0);
        assert_eq!(snapped.surface.tunnel_m, 0.0);
        assert!((snapped.surface.total_m() - 400.0).abs() < 1e-3);
        assert_eq!(snapped.surface_spans.len(), 2);
        assert_eq!(snapped.surface_spans[0].class, ROAD_CLASS_PAVED);
        assert!((snapped.surface_spans[0].start_m - 0.0).abs() < 1e-3);
        assert!((snapped.surface_spans[0].end_m - 200.0).abs() < 1e-3);
        assert_eq!(snapped.surface_spans[1].class, ROAD_CLASS_DIRT);
        assert!((snapped.surface_spans[1].start_m - 200.0).abs() < 1e-3);
        assert!((snapped.surface_spans[1].end_m - 400.0).abs() < 1e-3);

        // When explicitly anchored on a rail node, rail distance is still tracked accurately.
        let rail_snap = g
            .snap_route(
                &[
                    RouteAnchor { x: 0.0, y: 0.0, z: None, name: None },
                    RouteAnchor { x: 100.0, y: 0.0, z: None, name: None },
                ],
                false,
            )
            .unwrap();
        assert!((rail_snap.surface.rail_m - 100.0).abs() < 1e-3);
        assert_eq!(rail_snap.surface_spans.len(), 1);
        assert_eq!(rail_snap.surface_spans[0].class, ROAD_CLASS_RAIL);
    }

    #[test]
    fn export_road_lines_dedups_merges_chains_expands_shapes_and_cycles() {
        // Open chain: 0 (0,0) <-> 1 (100,0) <-> 2 (200,0) [all highway -> merges to 1 polyline]
        // Connected class change at 2 -> 3 (300,0) dirt [separate dirt polyline]
        // Shape on (1 -> 0) reversed relative to chain traversal (0 -> 1 -> 2)!
        // Isolated triangle cycle: 4 (0,100) <-> 5 (50,150) <-> 6 (100,100) <-> 4 [all paved -> 1 closed polyline]
        let nodes = vec![
            (0.4, 0.2, 0.0, vec![1 << 1]),
            (100.0, 0.0, 0.0, vec![0 << 1, 2 << 1]),
            (200.0, 0.0, 0.0, vec![1 << 1, 3 << 1]),
            (300.0, 0.0, 0.0, vec![2 << 1]),
            (0.0, 100.0, 0.0, vec![5 << 1, 6 << 1]),
            (50.0, 150.0, 0.0, vec![4 << 1, 6 << 1]),
            (100.0, 100.0, 0.0, vec![4 << 1, 5 << 1]),
        ];
        let shapes = vec![(1, 0, vec![[66.2, 12.6, 0.0], [33.1, 8.4, 0.0]])];
        let classes = vec![
            ROAD_CLASS_HIGHWAY,
            ROAD_CLASS_HIGHWAY,
            ROAD_CLASS_HIGHWAY,
            ROAD_CLASS_DIRT,
            ROAD_CLASS_PAVED,
            ROAD_CLASS_PAVED,
            ROAD_CLASS_PAVED,
        ];
        let g = RoadGraph::from_raw_nodes(nodes, shapes)
            .unwrap()
            .with_node_classes(classes);

        let out = g.export_road_lines();
        assert!(out.has_meta);
        assert_eq!(out.classes, vec!["paved", "highway", "dirt", "tunnel", "rail"]);
        assert_eq!(out.lines.highway.len(), 1, "highway chain must merge: {:?}", out.lines.highway);
        // Should be [0,0, 33,8, 66,13, 100,0, 200,0] (or exact reverse if started at node 2).
        let h = &out.lines.highway[0];
        let fwd = vec![0, 0, 33, 8, 66, 13, 100, 0, 200, 0];
        let rev = vec![200, 0, 100, 0, 66, 13, 33, 8, 0, 0];
        assert!(h == &fwd || h == &rev, "unexpected highway polyline: {h:?}");

        assert_eq!(out.lines.dirt.len(), 1);
        assert_eq!(out.lines.dirt[0], vec![200, 0, 300, 0]);

        assert_eq!(out.lines.paved.len(), 1, "isolated cycle must emit 1 closed polyline: {:?}", out.lines.paved);
        let p = &out.lines.paved[0];
        assert_eq!(p.len(), 8);
        assert_eq!(p[0], p[6]);
        assert_eq!(p[1], p[7]);
        assert!(out.lines.tunnel.is_empty());
        assert!(out.lines.rail.is_empty());
    }
}
