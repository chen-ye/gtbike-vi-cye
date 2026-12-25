//! Integration tests that load the real local Leonida road graph from
//! `~/.config/gtbikevi/leonida-map` when present on disk.

use gtbikevi_physics::{RoadGraph, RouteAnchor};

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
    assert_eq!(g.main_component_size(), 58_239);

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

    // Divided-highway twin 19486 -> 21725 routes cleanly (< 1.4x direct distance instead of 5.87x).
    let p_start = g.node_pos(19_486).unwrap();
    let p_end = g.node_pos(21_725).unwrap();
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
    eprintln!(
        "divided-highway twin 19486->21725 took {twin_ms:.2} ms (dist={:.1}m, direct={:.1}m, ratio={ratio:.2}x)",
        twin.total_distance_m, direct_m
    );
    assert!(twin.snapped_to_graph);
    assert!(
        ratio < 1.4,
        "divided-highway twin ratio {ratio:.2}x >= 1.4x (dist={:.1}m, direct={:.1}m)",
        twin.total_distance_m,
        direct_m
    );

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
