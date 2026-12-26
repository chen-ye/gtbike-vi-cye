//! Integration tests that load the real local Leonida road graph from
//! `~/.config/gtbikevi/leonida-map` when present on disk.

use std::collections::{HashMap, HashSet};

use gtbikevi_physics::{
    RoadGraph, RouteAnchor, RouteDefinition, RouteWarningKind, RoutingOptions, ROAD_CLASS_HIGHWAY,
};

fn find_node_near(g: &RoadGraph, x: f32, y: f32, max_dist_m: f32) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    for i in 0..g.node_count() {
        let Some(p) = g.node_pos(i) else { continue };
        let d = (p[0] - x).hypot(p[1] - y);
        if d <= max_dist_m && best.is_none_or(|(_, bd)| d < bd) {
            best = Some((i, d));
        }
    }
    best.map(|(i, _)| i)
}

fn polyline_km(lines: &[Vec<[f32; 2]>]) -> f64 {
    let mut m = 0.0f64;
    for poly in lines {
        for w in poly.windows(2) {
            let dx = (w[1][0] - w[0][0]) as f64;
            let dy = (w[1][1] - w[0][1]) as f64;
            m += (dx * dx + dy * dy).sqrt();
        }
    }
    m / 1000.0
}

/// Count antiparallel nearby strictly one-way edge pairs (`dot < -0.95`, lateral `5..=45 m`,
/// `|along| < 30 m`, `|dz| <= 5 m`, length `>= 15 m`) in `(left_rhd, right_lhd)` order.
fn count_oneway_polarity(g: &RoadGraph, highway_only: bool) -> (usize, usize) {
    const CELL_M: f32 = 60.0;
    struct Seg {
        mx: f32,
        my: f32,
        mz: f32,
        dx: f32,
        dy: f32,
    }
    let mut segs: Vec<Seg> = Vec::new();
    let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    for (u, v) in g.oneway_edges() {
        if highway_only && g.edge_class(u, v) != ROAD_CLASS_HIGHWAY {
            continue;
        }
        let (Some(a), Some(b)) = (g.node_pos(u as usize), g.node_pos(v as usize)) else {
            continue;
        };
        let vx = b[0] - a[0];
        let vy = b[1] - a[1];
        let len = vx.hypot(vy);
        if !len.is_finite() || len < 15.0 {
            continue;
        }
        let mx = (a[0] + b[0]) * 0.5;
        let my = (a[1] + b[1]) * 0.5;
        let mz = (a[2] + b[2]) * 0.5;
        let idx = segs.len();
        segs.push(Seg {
            mx,
            my,
            mz,
            dx: vx / len,
            dy: vy / len,
        });
        grid.entry(((mx / CELL_M).floor() as i32, (my / CELL_M).floor() as i32))
            .or_default()
            .push(idx);
    }
    let mut left = 0usize;
    let mut right = 0usize;
    for (i, s) in segs.iter().enumerate() {
        let cx = (s.mx / CELL_M).floor() as i32;
        let cy = (s.my / CELL_M).floor() as i32;
        for oy in -1..=1 {
            for ox in -1..=1 {
                let Some(bucket) = grid.get(&(cx + ox, cy + oy)) else {
                    continue;
                };
                for &j in bucket {
                    if j <= i {
                        continue;
                    }
                    let o = &segs[j];
                    if (o.mz - s.mz).abs() > 5.0 || s.dx * o.dx + s.dy * o.dy >= -0.95 {
                        continue;
                    }
                    let rx = o.mx - s.mx;
                    let ry = o.my - s.my;
                    if (rx * s.dx + ry * s.dy).abs() >= 30.0 {
                        continue;
                    }
                    let cross = s.dx * ry - s.dy * rx;
                    if (5.0..=45.0).contains(&cross.abs()) {
                        if cross > 0.0 {
                            left += 1;
                        } else {
                            right += 1;
                        }
                    }
                }
            }
        }
    }
    (left, right)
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
    let g = RoadGraph::load_from_dir(&base).expect("real leonida road graph must load");
    let load_ms = t_load.elapsed().as_secs_f64() * 1000.0;
    let has_meta = g.has_meta();
    let has_bike_meta = g.has_bike_meta();
    if has_bike_meta {
        assert!(g.node_count() > 59_000, "unexpected local node count: {}", g.node_count());
        assert!(g.edge_count() > 105_000, "unexpected local edge count: {}", g.edge_count());
        assert!(g.shape_count() > 18_000, "unexpected local shape count: {}", g.shape_count());
    } else {
        assert_eq!(g.node_count(), 59_186);
        assert!(g.edge_count() >= 105_454);
        assert_eq!(g.shape_count(), 18_268);
        assert_eq!(has_meta, base.join("road-meta.json").is_file());
    }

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
        "overlay export+json took {export_ms:.1} ms: {} bytes (paved={}, highway={}, dirt={}, tunnel={}, rail={}, bike_lane={} [{:.2} km], paved_path={} [{:.2} km], unpaved_trail={} [{:.2} km], downhill={}, derelict_spans={}, drawbridges={}, stunt_jumps={})",
        overlay_json.len(),
        overlay.lines.paved.len(),
        overlay.lines.highway.len(),
        overlay.lines.dirt.len(),
        overlay.lines.tunnel.len(),
        overlay.lines.rail.len(),
        overlay.bike.bike_lane.len(),
        polyline_km(&overlay.bike.bike_lane),
        overlay.bike.paved_path.len(),
        polyline_km(&overlay.bike.paved_path),
        overlay.bike.unpaved_trail.len(),
        polyline_km(&overlay.bike.unpaved_trail),
        overlay.bike.downhill_routes.len(),
        overlay.hazards.derelict_spans.len(),
        overlay.hazards.drawbridges.len(),
        overlay.hazards.stunt_jumps.len(),
    );

    assert!(snapped.total_distance_m > 5_000.0);
    assert!(snapped.snapped_to_graph);
    assert!(snapped.unsnapped_legs.is_empty());
    assert_eq!(snapped.leg_geom_offsets.len(), 2);
    assert!(snapped.geometry.len() > snapped.waypoints.len());
    assert_eq!(snapped.profile_samples.len(), 24);
    assert!(!snapped.surface.is_empty());
    assert!((snapped.surface.total_m() - snapped.total_distance_m as f64).abs() < 1.0);
    assert_eq!(overlay.has_meta, has_meta);
    assert!(!overlay.lines.paved.is_empty());

    // Giant connected component check on Leonida.
    if has_bike_meta {
        assert!(
            g.main_component_size() > 58_000,
            "unexpected local main component size: {}",
            g.main_component_size()
        );
    } else {
        assert_eq!(g.main_component_size(), 58_239);
    }

    if has_bike_meta {
        assert!(!overlay.bike.bike_lane.is_empty());
        assert!(!overlay.bike.paved_path.is_empty());
        assert!(!overlay.bike.unpaved_trail.is_empty());
        assert_eq!(g.downhill_routes().len(), 5);
        assert_eq!(overlay.bike.downhill_routes.len(), 5);
        assert!(
            overlay.bike.downhill_routes[1].length_m > overlay.bike.downhill_routes[0].length_m,
            "expected DH 2 ({:.1} m) longer than DH 1 ({:.1} m)",
            overlay.bike.downhill_routes[1].length_m,
            overlay.bike.downhill_routes[0].length_m,
        );
        assert!(g.stunt_jumps().len() >= 128);
        assert!(overlay.hazards.stunt_jumps.len() >= 128);
        assert!(!overlay.hazards.derelict_spans.is_empty());
        assert!(!overlay.hazards.drawbridges.is_empty());

        eprintln!(
            "derelict span clusters ({}): {:?}",
            overlay.hazards.derelict_spans.len(),
            overlay.hazards.derelict_spans
        );
        eprintln!(
            "drawbridge clusters ({}): {:?}",
            overlay.hazards.drawbridges.len(),
            overlay.hazards.drawbridges
        );

        // Permit Keys and Abismo Key derelict bridge avoidance check.
        for (name, ax, ay, bx, by) in [
            ("Permit Keys", -6104.0f32, -6970.0f32, -5166.0f32, -7342.0f32),
            ("Abismo Key", -4087.0f32, -7214.0f32, -3361.0f32, -6791.0f32),
        ] {
            let anchors = [
                RouteAnchor { x: ax, y: ay, z: None, name: Some("A".into()) },
                RouteAnchor { x: bx, y: by, z: None, name: Some("B".into()) },
            ];
            let safe = g
                .snap_route_with_options(&anchors, false, RoutingOptions::default())
                .unwrap();
            let direct = g
                .snap_route_with_options(
                    &anchors,
                    false,
                    RoutingOptions {
                        avoid_stunt_jumps: false,
                        ..Default::default()
                    },
                )
                .unwrap();
            let safe_derelict = safe
                .warnings
                .iter()
                .filter(|w| w.kind == RouteWarningKind::DerelictBridgeGap)
                .count();
            let direct_derelict = direct
                .warnings
                .iter()
                .filter(|w| w.kind == RouteWarningKind::DerelictBridgeGap)
                .count();
            eprintln!(
                "{name}: safe dist={:.1}m derelict={safe_derelict} warnings={:?} | direct dist={:.1}m derelict={direct_derelict} warnings={:?}",
                safe.total_distance_m,
                safe.warnings,
                direct.total_distance_m,
                direct.warnings
            );
            assert_eq!(safe_derelict, 0, "{name}: default snap must avoid derelict span");
            assert!(
                direct_derelict >= 1,
                "{name}: avoid_stunt_jumps=false should allow crossing derelict span"
            );
        }
    }

    if has_meta {
        assert!(g.has_node_flags());

        // Metrorail trap: (-600.5, 374.4) -> (-514.6, -46.9) must snap to street (0 rail_m).
        let t_metro = std::time::Instant::now();
        let metro = g
            .snap_route(
                &[
                    RouteAnchor { x: -600.5, y: 374.4, z: None, name: Some("Metro".into()) },
                    RouteAnchor { x: -514.6, y: -46.9, z: None, name: Some("Downtown".into()) },
                ],
                false,
            )
            .unwrap();
        let metro_ms = t_metro.elapsed().as_secs_f64() * 1000.0;
        eprintln!(
            "metrorail trap snap took {metro_ms:.2} ms (snapped={}, geom={}, dist={:.1}m, rail={:.1}m)",
            metro.snapped_to_graph,
            metro.geometry.len(),
            metro.total_distance_m,
            metro.surface.rail_m,
        );
        assert!(metro.snapped_to_graph);
        assert!(metro.unsnapped_legs.is_empty());
        assert!(metro.geometry.len() > 2);
        assert_eq!(metro.surface.rail_m, 0.0);
    }

    // Open ocean click returns snapped_to_graph = false with no fake paved_m.
    let ocean = g
        .snap_route(
            &[
                RouteAnchor { x: 4000.0, y: -5000.0, z: None, name: Some("Ocean1".into()) },
                RouteAnchor { x: 4500.0, y: -5000.0, z: None, name: Some("Ocean2".into()) },
            ],
            false,
        )
        .unwrap();
    assert!(!ocean.snapped_to_graph);
    assert_eq!(ocean.unsnapped_legs, vec![0]);
    assert!(ocean.surface.is_empty());
    assert!(ocean.surface_spans.is_empty());

    // Verify US RHD one-way polarity on the loaded Leonida graph via coordinate lookup.
    let n_sw_end = find_node_near(&g, -1533.75, -455.17, 2.0).expect("SW end node");
    let n_sw_start = find_node_near(&g, -1924.75, -134.76, 2.0).expect("SW start node");
    let n_ne_0 = find_node_near(&g, -1534.25, -430.58, 2.0).expect("NE 0 node");
    let n_ne_1 = find_node_near(&g, -1899.01, -132.05, 2.0).expect("NE 1 node");
    let n_ne_2 = find_node_near(&g, -1911.25, -125.35, 2.0).expect("NE 2 node");
    let n_ne_3 = find_node_near(&g, -1920.50, -122.00, 2.0).expect("NE 3 node");

    let oneway_set: HashSet<(u32, u32)> = g.oneway_edges().into_iter().collect();
    assert!(
        oneway_set.contains(&(n_sw_start as u32, n_sw_end as u32)),
        "SW carriageway {n_sw_start}->{n_sw_end} must be SE-bound legal one-way"
    );
    assert!(
        !oneway_set.contains(&(n_sw_end as u32, n_sw_start as u32)),
        "wrong-way edge {n_sw_end}->{n_sw_start} must NOT be legal one-way"
    );
    assert!(oneway_set.contains(&(n_ne_0 as u32, n_ne_1 as u32)));
    assert!(oneway_set.contains(&(n_ne_1 as u32, n_ne_2 as u32)));
    assert!(oneway_set.contains(&(n_ne_2 as u32, n_ne_3 as u32)));

    let (all_left, all_right) = count_oneway_polarity(&g, false);
    eprintln!(
        "leonida one-way polarity (all edges): left(RHD)={all_left}, right(LHD)={all_right}, RHD%={:.2}%",
        100.0 * all_left as f64 / (all_left + all_right).max(1) as f64
    );
    if has_meta {
        let (hwy_left, hwy_right) = count_oneway_polarity(&g, true);
        let hwy_pct = 100.0 * hwy_left as f64 / (hwy_left + hwy_right).max(1) as f64;
        eprintln!(
            "leonida one-way polarity (highway): left(RHD)={hwy_left}, right(LHD)={hwy_right}, RHD%={hwy_pct:.2}%"
        );
        assert!(
            hwy_left > hwy_right * 10 && hwy_pct > 95.0,
            "expected US RHD highway polarity (>95% LEFT, >10x): left={hwy_left}, right={hwy_right}, pct={hwy_pct:.2}%"
        );
    }

    // Divided-highway twin snaps onto the legal NW-bound NE carriageway instead of wrong-way SW.
    let p_start = g.node_pos(n_sw_end).unwrap();
    let p_end = g.node_pos(n_ne_3).unwrap();
    let direct_m = ((p_end[0] - p_start[0]).powi(2) + (p_end[1] - p_start[1]).powi(2)).sqrt();
    let t_twin = std::time::Instant::now();
    let twin = g
        .snap_route(
            &[
                RouteAnchor { x: p_start[0], y: p_start[1], z: None, name: None },
                RouteAnchor { x: p_end[0], y: p_end[1], z: None, name: None },
            ],
            false,
        )
        .unwrap();
    let twin_ms = t_twin.elapsed().as_secs_f64() * 1000.0;
    let ratio = twin.total_distance_m / direct_m.max(1.0);
    let dist2d = |a: [f32; 3], b: [f32; 3]| (a[0] - b[0]).hypot(a[1] - b[1]);
    let matched_nodes: Vec<usize> = twin
        .geometry
        .iter()
        .filter_map(|pt| {
            let n = g.nearest_node(pt.x, pt.y)?;
            let np = g.node_pos(n)?;
            (dist2d([pt.x, pt.y, pt.z], np) < 1.0).then_some(n)
        })
        .collect();
    eprintln!(
        "divided-highway twin {n_sw_end}->{n_ne_3} took {twin_ms:.2} ms (dist={:.1}m, direct={:.1}m, ratio={ratio:.2}x, geom={}, nodes={matched_nodes:?})",
        twin.total_distance_m,
        direct_m,
        twin.geometry.len()
    );
    assert!(twin.snapped_to_graph);
    assert!(
        ratio < 1.4,
        "divided-highway twin ratio {ratio:.2}x >= 1.4x (dist={:.1}m, direct={:.1}m)",
        twin.total_distance_m,
        direct_m
    );
    assert!(
        !matched_nodes.windows(2).any(|w| w == [n_sw_end, n_sw_start]),
        "route used wrong-way SW carriageway {n_sw_end}->{n_sw_start}: {matched_nodes:?}"
    );
    assert!(
        !matched_nodes.contains(&n_sw_start),
        "route touched wrong-way SW carriageway node {n_sw_start}: {matched_nodes:?}"
    );
    for legal_node in [n_ne_0, n_ne_1, n_ne_2, n_ne_3] {
        assert!(
            matched_nodes.contains(&legal_node),
            "expected legal NE carriageway node {legal_node} in route: {matched_nodes:?}"
        );
    }

    // Multi-anchor timing check (5 anchors across Vice City).
    let multi_anchors = vec![
        RouteAnchor { x: -514.6, y: -46.9, z: None, name: None },
        RouteAnchor { x: 100.0, y: 200.0, z: None, name: None },
        RouteAnchor { x: 750.0, y: 400.0, z: None, name: None },
        RouteAnchor { x: 1353.6, y: 888.8, z: None, name: None },
        RouteAnchor { x: 950.0, y: -500.0, z: None, name: None },
    ];
    let t_multi = std::time::Instant::now();
    let multi = g.snap_route(&multi_anchors, false).unwrap();
    let multi_ms = t_multi.elapsed().as_secs_f64() * 1000.0;
    eprintln!(
        "5-anchor Vice City snap took {multi_ms:.2} ms (snapped={}, geom={}, wps={}, dist={:.1}m)",
        multi.snapped_to_graph,
        multi.geometry.len(),
        multi.waypoints.len(),
        multi.total_distance_m,
    );
    assert!(multi.snapped_to_graph);
    assert_eq!(multi.leg_geom_offsets.len(), multi_anchors.len());
}

#[test]
fn real_leonida_mid_edge_long_road_snap() {
    let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) else {
        return;
    };
    let graph_path = std::path::PathBuf::from(home)
        .join(".config")
        .join("gtbikevi")
        .join("leonida-map");
    if !graph_path.join("road-graph.json").exists() {
        eprintln!(
            "skipping real_leonida_mid_edge_long_road_snap: {} not found",
            graph_path.display()
        );
        return;
    }
    let g = RoadGraph::load_from_dir(&graph_path).expect("leonida road graph must load");

    // Find a real main-component non-rail Leonida edge longer than 300 m.
    let mut found_pair: Option<(usize, usize, f64)> = None;
    'outer: for u in 0..g.node_count() {
        if !g.is_main_component_node(u) || g.is_rail_node(u) {
            continue;
        }
        let Some(pu) = g.node_pos(u) else { continue };
        for off_x in [-200.0f32, 200.0, 0.0] {
            let cands = g.snap_edge_candidates(pu[0] + off_x, pu[1], 100.0, 4);
            for c in cands {
                let len = c.dist_from_u + c.dist_to_v;
                if len > 350.0 {
                    found_pair = Some((c.u, c.v, len));
                    break 'outer;
                }
            }
        }
    }
    let (u, v, edge_len) = found_pair.expect("expected at least one >350 m Leonida road edge");
    let mid_a = edge_len * 0.5 - 75.0;
    let mid_b = edge_len * 0.5 + 75.0;
    let pa = g.slice_edge_polyline(u, v, mid_a, mid_a)[0];
    let pb = g.slice_edge_polyline(u, v, mid_b, mid_b)[0];

    let t0 = std::time::Instant::now();
    let snapped = g
        .snap_route(
            &[
                RouteAnchor { x: pa[0], y: pa[1], z: None, name: Some("MidA".into()) },
                RouteAnchor { x: pb[0], y: pb[1], z: None, name: Some("MidB".into()) },
            ],
            false,
        )
        .expect("mid-edge Leonida snap must succeed");
    let ms = t0.elapsed().as_secs_f64() * 1000.0;

    let err_a = ((snapped.anchors[0].x - pa[0]).powi(2) + (snapped.anchors[0].y - pa[1]).powi(2)).sqrt();
    let err_b = ((snapped.anchors[1].x - pb[0]).powi(2) + (snapped.anchors[1].y - pb[1]).powi(2)).sqrt();
    eprintln!(
        "leonida mid-edge snap on ({u}, {v}, len={edge_len:.1}m) took {ms:.2} ms: err_a={err_a:.2}m, err_b={err_b:.2}m, dist={:.1}m, geom={}",
        snapped.total_distance_m,
        snapped.geometry.len()
    );
    assert!(snapped.snapped_to_graph);
    assert!(snapped.unsnapped_legs.is_empty());
    assert!(err_a < 5.0, "anchor A snapped {err_a:.2} m away from click on {edge_len:.1} m edge");
    assert!(err_b < 5.0, "anchor B snapped {err_b:.2} m away from click on {edge_len:.1} m edge");
    assert!(
        snapped.total_distance_m >= 120.0 && snapped.total_distance_m <= 200.0,
        "expected ~150 m along edge, got {:.1} m",
        snapped.total_distance_m
    );
    assert_eq!(snapped.leg_geom_offsets.len(), 2);
    assert_eq!(snapped.leg_geom_offsets[0], 0);
    assert_eq!(snapped.leg_geom_offsets[1], snapped.geometry.len() - 1);
}

#[test]
fn real_leonida_audit_saved_routes_read_only() {
    let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) else {
        return;
    };
    let cfg_dir = std::path::PathBuf::from(home)
        .join(".config")
        .join("gtbikevi");
    let map_dir = cfg_dir.join("leonida-map");
    if !map_dir.join("road-graph.json").exists() {
        return;
    }
    let g = RoadGraph::load_from_dir(&map_dir).expect("leonida road graph must load");
    if !g.has_bike_meta() {
        return;
    }
    for name in ["leo-loop.json", "leonida-route-6.json", "round-and-round.json"] {
        let path = cfg_dir.join("routes").join(name);
        if !path.is_file() {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("read saved route");
        let route: RouteDefinition = serde_json::from_str(&text).expect("parse saved route");
        let warnings = g.compute_route_warnings(&route.geometry);
        let derelict = warnings
            .iter()
            .filter(|w| w.kind == RouteWarningKind::DerelictBridgeGap)
            .count();
        let drawbridges = warnings
            .iter()
            .filter(|w| w.kind == RouteWarningKind::Drawbridge)
            .count();
        let jumps = warnings
            .iter()
            .filter(|w| w.kind == RouteWarningKind::StuntJump)
            .count();
        eprintln!(
            "saved route audit {name} ({}, {:.1} km, {} geom pts): total={} (derelict={derelict}, drawbridge={drawbridges}, stunt_jump={jumps})",
            route.name,
            route.total_distance_m / 1000.0,
            route.geometry.len(),
            warnings.len()
        );
        for w in &warnings {
            eprintln!(
                "  [{:?}] {:.1}-{:.1} m @ ({:.1}, {:.1}) '{}'",
                w.kind, w.start_m, w.end_m, w.x, w.y, w.label
            );
        }
    }
}
