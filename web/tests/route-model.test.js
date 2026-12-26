import assert from 'node:assert/strict';
import test from 'node:test';
import { formatRoutesHash, parseRoutesHashParams } from '../src/map-url-state.js';
import {
  BIKE_COLORS,
  DEFAULT_ROUTING_OPTIONS,
  DRAFT_COALESCE_WINDOW_MS,
  DRAFT_HISTORY_LIMIT,
  EMPTY_DRAFT,
  EMPTY_DRAFT_HISTORY,
  SURFACE_CLASSES,
  anchorGeomIndices,
  appendControlPoint,
  buildBikeGeoJson,
  buildHazardsGeoJson,
  buildRoadsGeoJson,
  clampZoomWindow,
  deriveRouteView,
  derivedSnapFromSavedRoute,
  deserializeDraft,
  downsampleTrail,
  draftFromSavedRoute,
  draftSnapKey,
  effectiveRoutePoints,
  enterEditMode,
  exitEditMode,
  initialViewMode,
  insertControlPoint,
  isDefaultRoutingOptions,
  moveControlPoint,
  normalizeRoutingOptions,
  orientSurfaceSpans,
  panZoomWindow,
  projectPointOntoRoute,
  recordDraftEdit,
  redoDraft,
  removeControlPoint,
  reorderControlPoint,
  resolveBikeLayerDefault,
  routingSnapKey,
  sampleRouteAtDistance,
  serializeDraft,
  setDraftLoop,
  setDraftName,
  setDraftReverse,
  setDraftRouting,
  sliceRouteByDistance,
  summarizeRoutingOptions,
  summarizeSurface,
  undoControlPoint,
  undoDraft,
} from '../src/route-model.js';
import { GRADE_BANDS, gradeColor } from '../src/telemetry-format.js';

/**
 * @param {import('../src/route-model.js').RouteDraft} draft
 * @param {Partial<import('../src/client.js').SnappedRoute>} [overrides]
 * @returns {import('../src/route-model.js').DerivedSnap}
 */
function makeSnapFor(draft, overrides = {}) {
  return {
    key: draftSnapKey(draft),
    data: {
      anchors: draft.controlPoints.map((cp, i) => ({
        x: cp.x + 10,
        y: cp.y + 5,
        z: 100 + i * 25,
      })),
      waypoints: [
        { x: 10, y: 5, z: 100, radius_m: 18 },
        { x: 110, y: 5, z: 125, radius_m: 18 },
      ],
      geometry: [
        { x: 10, y: 5, z: 100 },
        { x: 60, y: 5, z: 115 },
        { x: 110, y: 5, z: 125 },
      ],
      total_distance_m: 105.5,
      elev_gain_m: 25,
      profile_samples: [20, 128, 220],
      snapped_to_graph: true,
      ...overrides,
    },
  };
}

test('pure RouteDraft reducers are immutable and preserve stable control point IDs', () => {
  const d0 = EMPTY_DRAFT;
  assert.equal(d0.controlPoints.length, 0);

  const d1 = appendControlPoint(d0, 10.126, 20.554, 'cp-a');
  const d2 = appendControlPoint(d1, 100, 20, 'cp-b');
  const d3 = insertControlPoint(d2, 1, 50, 40, 'cp-mid');

  assert.equal(d0.controlPoints.length, 0);
  assert.equal(d1.controlPoints.length, 1);
  assert.equal(d2.controlPoints.length, 2);
  assert.deepEqual(d3.controlPoints, [
    { id: 'cp-a', x: 10.13, y: 20.55 },
    { id: 'cp-mid', x: 50, y: 40 },
    { id: 'cp-b', x: 100, y: 20 },
  ]);

  // Move preserves id and does not mutate previous draft.
  const d4 = moveControlPoint(d3, 1, 55.2, 44.8);
  assert.deepEqual(d3.controlPoints[1], { id: 'cp-mid', x: 50, y: 40 });
  assert.deepEqual(d4.controlPoints[1], { id: 'cp-mid', x: 55.2, y: 44.8 });
  assert.equal(moveControlPoint(d4, 1, 55.2, 44.8), d4);
  assert.equal(moveControlPoint(d4, 9, 0, 0), d4);
  assert.equal(moveControlPoint(d4, 0, Number.NaN, 0), d4);

  // Reorder moves item and preserves IDs.
  const d5 = reorderControlPoint(d4, 2, -1);
  assert.deepEqual(
    d5.controlPoints.map((p) => p.id),
    ['cp-a', 'cp-b', 'cp-mid'],
  );
  assert.deepEqual(
    d4.controlPoints.map((p) => p.id),
    ['cp-a', 'cp-mid', 'cp-b'],
  );
  assert.equal(reorderControlPoint(d5, 0, -1), d5);
  assert.equal(reorderControlPoint(d5, 2, 1), d5);

  // Remove and undo leave previous snapshots untouched.
  const d6 = removeControlPoint(d5, 1);
  assert.deepEqual(
    d6.controlPoints.map((p) => p.id),
    ['cp-a', 'cp-mid'],
  );
  assert.equal(removeControlPoint(d6, 5), d6);

  const d7 = undoControlPoint(d6);
  assert.deepEqual(
    d7.controlPoints.map((p) => p.id),
    ['cp-a'],
  );
  const d8 = undoControlPoint(d7);
  assert.equal(d8.controlPoints.length, 0);
  assert.equal(undoControlPoint(d8), d8);

  // Invalid inputs are no-ops returning the exact same reference.
  assert.equal(appendControlPoint(d0, Number.POSITIVE_INFINITY, 0), d0);
  assert.equal(insertControlPoint(d0, 0, 0, Number.NaN), d0);
});

test('draftSnapKey reacts only to coordinates and loopRoute, ignoring name and reverseRoute', () => {
  let draft = appendControlPoint(EMPTY_DRAFT, 0, 0, 'p1');
  draft = appendControlPoint(draft, 100, 0, 'p2');
  const baseKey = draftSnapKey(draft);

  // Non-geometry metadata changes must not alter the snap key.
  const renamed = setDraftName(draft, 'Ocean Drive Cruise');
  const reversed = setDraftReverse(renamed, true);
  const withEditingId = { ...reversed, editingRouteId: 'route-42' };
  assert.equal(draftSnapKey(renamed), baseKey);
  assert.equal(draftSnapKey(reversed), baseKey);
  assert.equal(draftSnapKey(withEditingId), baseKey);

  // Loop and coordinate changes MUST change the snap key.
  assert.ok(draftSnapKey(setDraftLoop(draft, true)) !== baseKey);
  assert.ok(draftSnapKey(moveControlPoint(draft, 1, 105, 0)) !== baseKey);
  assert.ok(draftSnapKey(appendControlPoint(draft, 200, 10, 'p3')) !== baseKey);
  assert.ok(draftSnapKey(reorderControlPoint(draft, 1, -1)) !== baseKey);
});

test('deriveRouteView projects snapped coordinates, reverses cleanly, flags staleness, and never mutates draft', () => {
  let draft = appendControlPoint(EMPTY_DRAFT, 0, 0, 'p1');
  draft = appendControlPoint(draft, 100, 0, 'p2');
  const originalPointsSnapshot = structuredClone(draft.controlPoints);

  // Without a snap: isStale is true, falls back to raw control points and straight chord.
  const unsnappedView = deriveRouteView(draft, null);
  assert.equal(unsnappedView.isStale, true);
  assert.equal(unsnappedView.displayPoints[0].x, 0);
  assert.equal(unsnappedView.displayPoints[0].z, null);
  assert.deepEqual(unsnappedView.geometry, [
    { x: 0, y: 0, z: 0 },
    { x: 100, y: 0, z: 0 },
  ]);
  assert.equal(unsnappedView.totalDistanceM, 100);
  assert.equal(unsnappedView.elevGainM, 0);
  assert.equal(unsnappedView.waypointCount, 0);
  assert.deepEqual(unsnappedView.profileSamples, []);
  assert.equal(unsnappedView.legMetrics[0].elevM, null);
  assert.equal(unsnappedView.legMetrics[1].legM, 100);

  // With matching snap: displayPoints show snapped coords + z, while draft.controlPoints is untouched!
  const snap = makeSnapFor(draft);
  const view = deriveRouteView(draft, snap);
  assert.equal(view.isStale, false);
  assert.deepEqual(draft.controlPoints, originalPointsSnapshot);
  assert.deepEqual(view.displayPoints[0], { id: 'p1', x: 10, y: 5, z: 100, name: null });
  assert.deepEqual(view.displayPoints[1], { id: 'p2', x: 110, y: 5, z: 125, name: null });
  assert.equal(view.totalDistanceM, 105.5);
  assert.equal(view.elevGainM, 25);
  assert.equal(view.waypointCount, 2);
  assert.deepEqual(view.profileSamples, [20, 128, 220]);
  assert.equal(view.legMetrics[0].cumM, 0);
  assert.equal(view.legMetrics[0].elevM, 100);
  assert.ok(view.legMetrics[1].legM > 100);
  assert.equal(view.legMetrics[1].elevM, 125);

  // Reversing flips geometry and profileSamples without altering snap key or mutating snap.
  const revDraft = setDraftReverse(draft, true);
  const revView = deriveRouteView(revDraft, snap);
  assert.equal(revView.isStale, false);
  assert.deepEqual(revView.geometry[0], { x: 110, y: 5, z: 125 });
  assert.deepEqual(revView.geometry[2], { x: 10, y: 5, z: 100 });
  assert.deepEqual(revView.profileSamples, [220, 128, 20]);
  assert.deepEqual(snap.data.profile_samples, [20, 128, 220]);
  assert.deepEqual(snap.data.geometry[0], { x: 10, y: 5, z: 100 });

  // Modifying draft invalidates the old snap cleanly (isStale = true, straight chord fallback).
  const movedDraft = moveControlPoint(draft, 1, 200, 0);
  const staleView = deriveRouteView(movedDraft, snap);
  assert.equal(staleView.isStale, true);
  assert.equal(staleView.displayPoints[1].x, 200);
  assert.equal(staleView.displayPoints[1].z, null);
  assert.equal(staleView.totalDistanceM, 200);
  assert.equal(staleView.waypointCount, 0);
});

test('draftFromSavedRoute and derivedSnapFromSavedRoute separate sources from derived data', () => {
  /** @type {import('../src/client.js').RouteDefinition} */
  const savedDef = {
    id: 'rt-1',
    name: 'Key West Loop',
    description: '',
    loop_route: true,
    reverse: true,
    anchors: [
      { x: 10, y: 20, z: 33, name: 'Harbor' },
      { x: 50, y: 60, z: 44 },
    ],
    waypoints: [{ x: 10, y: 20, z: 33, radius_m: 18 }],
    geometry: [
      { x: 10, y: 20, z: 33 },
      { x: 50, y: 60, z: 44 },
      { x: 10, y: 20, z: 33 },
    ],
    total_distance_m: 113.1,
    elev_gain_m: 11,
    profile_samples: [40, 200, 40],
    created_at_unix_s: 1000,
    updated_at_unix_s: 2000,
  };

  const draft = draftFromSavedRoute(savedDef);
  assert.equal(draft.editingRouteId, 'rt-1');
  assert.equal(draft.name, 'Key West Loop');
  assert.equal(draft.loopRoute, true);
  assert.equal(draft.reverseRoute, true);
  assert.equal(draft.controlPoints.length, 2);
  assert.equal('z' in draft.controlPoints[0], false);
  assert.equal('geometry' in draft, false);
  assert.equal('waypoints' in draft, false);

  const seeded = derivedSnapFromSavedRoute(draft, savedDef);
  assert.ok(seeded);
  assert.equal(seeded.key, draftSnapKey(draft));
  const view = deriveRouteView(draft, seeded);
  assert.equal(view.isStale, false);
  assert.equal(view.displayPoints[0].name, 'Harbor');
  assert.equal(view.displayPoints[0].z, 33);

  const noGeomDef = { ...savedDef, geometry: [] };
  assert.equal(derivedSnapFromSavedRoute(draft, noGeomDef), null);
});

test('serializeDraft and deserializeDraft strip derived state, round-trip, and migrate legacy payloads', () => {
  assert.equal(serializeDraft(EMPTY_DRAFT), null);

  let draft = appendControlPoint(EMPTY_DRAFT, 12.34, 56.78, 'cp-1');
  draft = appendControlPoint(draft, 90, 10, 'cp-2');
  draft = setDraftName(draft, 'Sunset Strip');
  draft = setDraftLoop(draft, true);
  draft = setDraftReverse(draft, true);
  draft = { ...draft, editingRouteId: 'abc-123' };

  const json = serializeDraft(draft);
  assert.ok(json);
  const rawObj = JSON.parse(json);
  assert.equal('snapped' in rawObj, false);
  assert.equal('geometry' in rawObj, false);
  assert.equal('waypoints' in rawObj, false);
  assert.equal('total_distance_m' in rawObj, false);
  assert.equal('elev_gain_m' in rawObj, false);
  assert.equal('profile_samples' in rawObj, false);

  const roundTripped = deserializeDraft(json);
  assert.deepEqual(roundTripped, draft);

  // Legacy format with editingId, reverse, anchors, z, and snapped is migrated cleanly with derived fields stripped.
  const legacy = JSON.stringify({
    editingId: 'legacy-7',
    name: 'Old Draft',
    loopRoute: false,
    reverse: true,
    anchors: [
      { x: 1, y: 2, z: 99, name: 'Origin' },
      { x: 3, y: 4, z: 120 },
      { x: 'bad', y: 5 },
    ],
    snapped: {
      geometry: [{ x: 1, y: 2, z: 99 }],
      waypoints: [{ x: 1, y: 2, z: 99, radius_m: 18 }],
      total_distance_m: 999,
    },
  });
  const migrated = deserializeDraft(legacy);
  assert.equal(migrated.editingRouteId, 'legacy-7');
  assert.equal(migrated.name, 'Old Draft');
  assert.equal(migrated.loopRoute, false);
  assert.equal(migrated.reverseRoute, true);
  assert.equal(migrated.controlPoints.length, 2);
  assert.equal(migrated.controlPoints[0].name, 'Origin');
  assert.equal(migrated.controlPoints[0].x, 1);
  assert.equal(migrated.controlPoints[0].y, 2);
  assert.equal('z' in migrated.controlPoints[0], false);
  assert.equal('snapped' in migrated, false);
  assert.ok(migrated.controlPoints[0].id);
  assert.ok(migrated.controlPoints[1].id);
  assert.ok(migrated.controlPoints[0].id !== migrated.controlPoints[1].id);

  // Corrupt JSON safely falls back to EMPTY_DRAFT.
  assert.equal(deserializeDraft('{not valid json'), EMPTY_DRAFT);
  assert.equal(deserializeDraft(null), EMPTY_DRAFT);
});

test('summarizeSurface sorts descending, omits zeros, and sums to 100% with largest remainder', () => {
  assert.deepEqual(summarizeSurface(null), []);
  assert.deepEqual(summarizeSurface(undefined), []);
  assert.deepEqual(
    summarizeSurface({ paved_m: 0, highway_m: 0, dirt_m: 0, tunnel_m: 0, rail_m: 0 }),
    [],
  );
  assert.deepEqual(
    summarizeSurface({ paved_m: -10, highway_m: Number.NaN, dirt_m: 0, tunnel_m: 0, rail_m: 0 }),
    [],
  );

  // Equal thirds: 33.33% each -> largest remainder assigns extra 1% so total is strictly 100.
  const thirds = summarizeSurface({
    paved_m: 100,
    highway_m: 100,
    dirt_m: 100,
    tunnel_m: 0,
    rail_m: 0,
  });
  assert.equal(thirds.length, 3);
  assert.equal(
    thirds.reduce((sum, item) => sum + item.pct, 0),
    100,
  );
  assert.deepEqual(
    thirds.map((item) => item.pct),
    [34, 33, 33],
  );

  // Realistic mixed route: sorted by meters descending, zero classes omitted.
  const mixed = summarizeSurface({
    paved_m: 681,
    highway_m: 81,
    dirt_m: 238,
    tunnel_m: 0,
    rail_m: 0,
  });
  assert.deepEqual(
    mixed.map((item) => ({ key: item.key, label: item.label, pct: item.pct, color: item.color })),
    [
      { key: 'paved', label: 'Paved', pct: 68, color: '#8da4be' },
      { key: 'dirt', label: 'Dirt', pct: 24, color: '#c48b6c' },
      { key: 'highway', label: 'Highway', pct: 8, color: '#e0635a' },
    ],
  );
  assert.equal(
    mixed.reduce((sum, item) => sum + item.pct, 0),
    100,
  );
});

test('buildRoadsGeoJson emits 5 MultiLineString features and converts flattened world coordinates', () => {
  /** @param {number} x @param {number} y @returns {[number, number]} */
  const proj = (x, y) => [x / 100, y / 100];

  const empty = buildRoadsGeoJson(null, proj);
  assert.equal(empty.type, 'FeatureCollection');
  assert.equal(empty.features.length, SURFACE_CLASSES.length);
  for (const f of empty.features) {
    assert.equal(f.geometry.type, 'MultiLineString');
    assert.deepEqual(f.geometry.coordinates, []);
  }

  const fc = buildRoadsGeoJson(
    {
      has_meta: true,
      classes: ['paved', 'highway', 'dirt', 'tunnel', 'rail'],
      lines: {
        paved: [
          [0, 0, 100, 200, 300, 400],
          [10, 20], // too short -> skipped
        ],
        highway: [[500, -500, 600, -400]],
        dirt: [[0, 0, Number.NaN, 100, 200, 300]],
        tunnel: [],
        rail: [[1000, 0, 2000, 0]],
      },
    },
    proj,
  );

  assert.equal(fc.features.length, 5);
  const byClass = Object.fromEntries(fc.features.map((f) => [f.properties?.class, f]));
  assert.deepEqual(byClass.paved.geometry.coordinates, [
    [
      [0, 0],
      [1, 2],
      [3, 4],
    ],
  ]);
  assert.deepEqual(byClass.highway.geometry.coordinates, [
    [
      [5, -5],
      [6, -4],
    ],
  ]);
  assert.deepEqual(byClass.dirt.geometry.coordinates, [
    [
      [0, 0],
      [2, 3],
    ],
  ]);
  assert.deepEqual(byClass.tunnel.geometry.coordinates, []);
  assert.deepEqual(byClass.rail.geometry.coordinates, [
    [
      [10, 0],
      [20, 0],
    ],
  ]);
});

test('deriveRouteView and derivedSnapFromSavedRoute preserve and reverse surface spans cleanly', () => {
  let draft = appendControlPoint(EMPTY_DRAFT, 0, 0, 'p1');
  draft = appendControlPoint(draft, 100, 0, 'p2');
  const surface = { paved_m: 60, highway_m: 15.5, dirt_m: 30, tunnel_m: 0, rail_m: 0 };
  const spans = [
    { start_m: 0, end_m: 60, class: 0 },
    { start_m: 60, end_m: 90, class: 2 },
    { start_m: 90, end_m: 105.5, class: 1 },
  ];

  const snap = makeSnapFor(draft, { surface, surface_spans: spans });
  const fwdView = deriveRouteView(draft, snap);
  assert.deepEqual(fwdView.surface, surface);
  assert.deepEqual(fwdView.surfaceSpans, spans);

  const revView = deriveRouteView(setDraftReverse(draft, true), snap);
  assert.deepEqual(revView.surface, surface);
  assert.deepEqual(revView.surfaceSpans, orientSurfaceSpans(spans, 105.5, true));
  assert.equal(revView.surfaceSpans[0].class, 1);
  assert.equal(revView.surfaceSpans[0].start_m, 0);
  assert.equal(revView.surfaceSpans[0].end_m, 15.5);
  assert.equal(revView.surfaceSpans[2].class, 0);
  assert.equal(revView.surfaceSpans[2].end_m, 105.5);

  const staleView = deriveRouteView(moveControlPoint(draft, 1, 200, 0), snap);
  assert.equal(staleView.surface, null);
  assert.deepEqual(staleView.surfaceSpans, []);

  /** @type {import('../src/client.js').RouteDefinition} */
  const savedDef = {
    id: 'rt-surf',
    name: 'Mixed Surface',
    description: '',
    loop_route: false,
    reverse: false,
    anchors: [
      { x: 0, y: 0, z: 100 },
      { x: 100, y: 0, z: 125 },
    ],
    waypoints: [],
    geometry: [
      { x: 0, y: 0, z: 100 },
      { x: 100, y: 0, z: 125 },
    ],
    total_distance_m: 105.5,
    elev_gain_m: 25,
    profile_samples: [20, 220],
    surface,
    surface_spans: spans,
    created_at_unix_s: 1000,
    updated_at_unix_s: 2000,
  };
  const seeded = derivedSnapFromSavedRoute(draftFromSavedRoute(savedDef), savedDef);
  assert.ok(seeded);
  assert.deepEqual(seeded.data.surface, surface);
  assert.deepEqual(seeded.data.surface_spans, spans);
});

test('deriveRouteView consumes exact backend leg_geom_offsets and unsnapped_legs', () => {
  let draft = appendControlPoint(EMPTY_DRAFT, 0, 0, 'p1');
  draft = appendControlPoint(draft, 50, 0, 'p2');
  draft = appendControlPoint(draft, 100, 0, 'p3');

  // Deliberate hairpin/switchback geometry where naive proximity matching would pick wrong vertex.
  const geom = [
    { x: 0, y: 0, z: 10 },
    { x: 50, y: 0, z: 12 }, // idx 1: near p2, but NOT the true offset (idx 3)
    { x: 50, y: 100, z: 15 },
    { x: 50, y: 0, z: 20 }, // idx 3: true anchor offset for p2
    { x: 100, y: 0, z: 25 }, // idx 4: p3
  ];
  const snap = makeSnapFor(draft, {
    anchors: [
      { x: 0, y: 0, z: 10 },
      { x: 50, y: 0, z: 20 },
      { x: 100, y: 0, z: 25 },
    ],
    geometry: geom,
    leg_geom_offsets: [0, 3, 4],
    unsnapped_legs: [1],
    snapped_to_graph: false,
  });

  const view = deriveRouteView(draft, snap);
  assert.deepEqual(view.anchorGeomOffsets, [0, 3, 4]);
  assert.deepEqual(view.unsnappedLegs, [1]);
  assert.ok(view.legMetrics[1].legM > 200, 'leg 1 distance follows exact offset 3 (with detour)');
  assert.equal(Math.round(view.legMetrics[2].legM), 50);

  // Mismatched leg_geom_offsets length safely falls back to heuristic anchorGeomIndices.
  const badOffsetsSnap = makeSnapFor(draft, {
    anchors: [
      { x: 0, y: 0, z: 10 },
      { x: 50, y: 0, z: 20 },
      { x: 100, y: 0, z: 25 },
    ],
    geometry: geom,
    leg_geom_offsets: [0, 4],
  });
  const fallbackView = deriveRouteView(draft, badOffsetsSnap);
  assert.equal(fallbackView.anchorGeomOffsets.length, 3);
  assert.equal(fallbackView.anchorGeomOffsets[0], 0);
  assert.equal(fallbackView.anchorGeomOffsets[2], 4);
});

test('anchorGeomIndices handles closed-loop routes where last anchor equals start', () => {
  const geom = [
    { x: 0, y: 0, z: 0 },
    { x: 50, y: 0, z: 0 },
    { x: 100, y: 0, z: 0 },
    { x: 100, y: 100, z: 0 },
    { x: 0, y: 0, z: 0 },
  ];

  // Loop [A, B, A]: last anchor equals start -> must resolve to geom.length - 1 (4), not 3!
  const closedDup = anchorGeomIndices(
    [
      { x: 0, y: 0 },
      { x: 100, y: 0 },
      { x: 0, y: 0 },
    ],
    geom,
    true,
  );
  assert.deepEqual(closedDup, [0, 2, 4]);

  // Normal loop [A, B, C]: C is distinct from A -> resolves to 3 (not closing vertex 4).
  const normalLoop = anchorGeomIndices(
    [
      { x: 0, y: 0 },
      { x: 100, y: 0 },
      { x: 100, y: 100 },
    ],
    geom,
    true,
  );
  assert.deepEqual(normalLoop, [0, 2, 3]);
});

test('deriveRouteView retains prior snapped geometry while snapping is in flight', () => {
  let draft = appendControlPoint(EMPTY_DRAFT, 0, 0, 'p1');
  draft = appendControlPoint(draft, 100, 0, 'p2');
  const snap = makeSnapFor(draft, {
    surface: { paved_m: 105.5, highway_m: 0, dirt_m: 0, tunnel_m: 0, rail_m: 0 },
  });

  // Move second anchor -> key no longer matches snap.
  const movedDraft = moveControlPoint(draft, 1, 200, 0);

  // Without snapping: collapses to straight chord immediately.
  const chordView = deriveRouteView(movedDraft, snap);
  assert.equal(chordView.isStale, true);
  assert.equal(chordView.retainedPriorSnap, false);
  assert.deepEqual(chordView.geometry, [
    { x: 0, y: 0, z: 0 },
    { x: 200, y: 0, z: 0 },
  ]);

  // With snapping: true -> retains previous snapped geometry softly dimmed while keeping new displayPoints.
  const pendingView = deriveRouteView(movedDraft, snap, { snapping: true });
  assert.equal(pendingView.isStale, true);
  assert.equal(pendingView.retainedPriorSnap, true);
  assert.deepEqual(pendingView.canonicalGeometry, snap.data.geometry);
  assert.deepEqual(pendingView.geometry, snap.data.geometry);
  assert.equal(pendingView.displayPoints[1].x, 200);
  assert.equal(pendingView.displayPoints[1].z, null);
  assert.deepEqual(pendingView.anchorGeomOffsets, []);
  assert.deepEqual(pendingView.unsnappedLegs, []);
  assert.equal(pendingView.legMetrics[1].legM, 200);

  // Honors reverseRoute on retained geometry.
  const pendingRev = deriveRouteView(setDraftReverse(movedDraft, true), snap, { snapping: true });
  assert.equal(pendingRev.retainedPriorSnap, true);
  assert.deepEqual(pendingRev.geometry[0], snap.data.geometry[2]);
  assert.deepEqual(pendingRev.geometry[2], snap.data.geometry[0]);
});

test('effectiveRoutePoints flips Start/Finish order and matches ridden leg distances when reversed', () => {
  let draft = appendControlPoint(EMPTY_DRAFT, 0, 0, 'p1');
  draft = appendControlPoint(draft, 300, 0, 'p2');
  draft = appendControlPoint(draft, 1000, 0, 'p3');

  const snap = makeSnapFor(draft, {
    anchors: [
      { x: 0, y: 0, z: 10 },
      { x: 300, y: 0, z: 25 },
      { x: 1000, y: 0, z: 50 },
    ],
    geometry: [
      { x: 0, y: 0, z: 10 },
      { x: 300, y: 0, z: 25 },
      { x: 1000, y: 0, z: 50 },
    ],
    leg_geom_offsets: [0, 1, 2],
    total_distance_m: 1001,
  });

  const fwdView = deriveRouteView(draft, snap);
  const fwdPoints = effectiveRoutePoints(fwdView, false);
  assert.deepEqual(
    fwdPoints.map((r) => ({
      canonical: r.canonicalIndex,
      display: r.displayIndex,
      start: r.isStart,
      end: r.isEnd,
      legM: Math.round(r.legM),
      elevM: r.elevM,
    })),
    [
      { canonical: 0, display: 0, start: true, end: false, legM: 0, elevM: 10 },
      { canonical: 1, display: 1, start: false, end: false, legM: 300, elevM: 25 },
      { canonical: 2, display: 2, start: false, end: true, legM: 700, elevM: 50 },
    ],
  );

  const revPoints = effectiveRoutePoints(deriveRouteView(setDraftReverse(draft, true), snap), true);
  assert.deepEqual(
    revPoints.map((r) => ({
      canonical: r.canonicalIndex,
      display: r.displayIndex,
      start: r.isStart,
      end: r.isEnd,
      legM: Math.round(r.legM),
      elevM: r.elevM,
    })),
    [
      { canonical: 2, display: 0, start: true, end: false, legM: 0, elevM: 50 },
      { canonical: 1, display: 1, start: false, end: false, legM: 700, elevM: 25 },
      { canonical: 0, display: 2, start: false, end: true, legM: 300, elevM: 10 },
    ],
  );
});

test('RouteViewMode transitions default to view for empty drafts and edit when draft exists', () => {
  assert.equal(initialViewMode(EMPTY_DRAFT), 'view');
  assert.equal(initialViewMode(appendControlPoint(EMPTY_DRAFT, 10, 20, 'cp-1')), 'edit');
  assert.equal(initialViewMode({ ...EMPTY_DRAFT, editingRouteId: 'saved-1' }), 'edit');
  assert.equal(enterEditMode(), 'edit');
  assert.equal(exitEditMode(), 'view');
});

test('downsampleTrail uses phase-locked dyadic stride and always preserves start and end points', () => {
  assert.deepEqual(downsampleTrail([]), []);
  assert.deepEqual(downsampleTrail([1, 2, 3], 0), []);
  assert.deepEqual(downsampleTrail([1, 2, 3], 5), [1, 2, 3]);
  assert.deepEqual(downsampleTrail([10, 20, 30, 40], 1), [10]);
  assert.deepEqual(downsampleTrail([10, 20, 30, 40], 2), [10, 40]);

  const pts = Array.from({ length: 1200 }, (_, i) => ({ x: i, y: i * 2, z: 0 }));
  const res = downsampleTrail(pts, 600);
  assert.ok(res.length <= 600);
  assert.equal(res.length, 301);
  assert.deepEqual(res[0], pts[0]);
  assert.deepEqual(res[res.length - 1], pts[pts.length - 1]);
  // Verify exact power-of-2 stride across interior vertices.
  for (let i = 1; i < res.length - 1; i += 1) {
    assert.equal(res[i].x - res[i - 1].x, 4);
  }
  assert.ok(res[res.length - 1].x - res[res.length - 2].x <= 4);
  // Does not mutate input array.
  assert.equal(pts.length, 1200);

  // Phase stability: appending points within a dyadic band keeps ALL prior interior vertices identical.
  const base = Array.from({ length: 1201 }, (_, i) => ({ x: i, y: i, z: 0 }));
  const d0 = downsampleTrail(base, 1200);
  const d1 = downsampleTrail([...base, { x: 1201, y: 1201, z: 0 }], 1200);
  const d2 = downsampleTrail(
    [...base, { x: 1201, y: 1201, z: 0 }, { x: 1202, y: 1202, z: 0 }],
    1200,
  );
  const interiorLen = d0.length - 1;
  for (let i = 0; i < interiorLen; i += 1) {
    assert.equal(d1[i].x, d0[i].x, `phase shifted at index ${i} on N+1`);
    assert.equal(d2[i].x, d0[i].x, `phase shifted at index ${i} on N+2`);
  }
});

test('normalizeRoutingOptions, summarizeRoutingOptions, setDraftRouting, and snap key reactivity', () => {
  assert.equal(isDefaultRoutingOptions(DEFAULT_ROUTING_OPTIONS), true);
  assert.equal(isDefaultRoutingOptions(normalizeRoutingOptions(null)), true);
  assert.equal(summarizeRoutingOptions(DEFAULT_ROUTING_OPTIONS), 'Default');

  // Clamping and non-finite sanitation match Rust admissible bounds.
  const clamped = normalizeRoutingOptions({
    surface_preference: 'prefer_paved',
    highway_penalty: 99,
    oneway_penalty: 0.2,
    alley_penalty: Number.NaN,
    backtrack_penalty: 2.2,
    uturn_penalty_m: -50,
  });
  assert.deepEqual(clamped, {
    surface_preference: 'prefer_paved',
    highway_penalty: 10,
    oneway_penalty: 1,
    alley_penalty: DEFAULT_ROUTING_OPTIONS.alley_penalty,
    backtrack_penalty: 2.2,
    uturn_penalty_m: 0,
    avoid_stunt_jumps: true,
  });

  // Preset summaries stay concise.
  assert.equal(
    summarizeRoutingOptions({ surface_preference: 'prefer_paved', highway_penalty: 3.5 }),
    'Paved · Avoid Hwys',
  );
  assert.equal(summarizeRoutingOptions({ surface_preference: 'prefer_dirt' }), 'Dirt');
  assert.equal(summarizeRoutingOptions({ highway_penalty: 8.0 }), 'No Hwys');
  assert.equal(
    summarizeRoutingOptions({ surface_preference: 'prefer_dirt', oneway_penalty: 7.0 }),
    'Dirt · Custom',
  );

  // setDraftRouting is immutable, no-ops on identical values, and updates draftSnapKey + localStorage payload.
  let draft = appendControlPoint(EMPTY_DRAFT, 0, 0, 'a');
  draft = appendControlPoint(draft, 500, 0, 'b');
  const baseKey = draftSnapKey(draft);
  assert.equal(setDraftRouting(draft, { surface_preference: 'balanced' }), draft);

  const custom = setDraftRouting(draft, {
    surface_preference: 'prefer_paved',
    highway_penalty: 3.5,
  });
  assert.ok(custom !== draft);
  assert.equal(draft.routing.surface_preference, 'balanced');
  assert.ok(draftSnapKey(custom) !== baseKey);

  const serialized = serializeDraft(custom);
  assert.ok(serialized);
  const restored = deserializeDraft(serialized);
  assert.deepEqual(restored.routing, custom.routing);
});

test('sampleRouteAtDistance and projectPointOntoRoute handle forward, reversed, clamping, and maxDistM', () => {
  const pts = [
    { x: 0, y: 0, z: 10 },
    { x: 100, y: 0, z: 15 }, // 5% up
    { x: 200, y: 0, z: 10 }, // 5% down
  ];

  // Start, mid, end (forward)
  const s0 = sampleRouteAtDistance(pts, -25, false);
  assert.ok(s0);
  assert.equal(s0.distanceM, 0);
  assert.equal(s0.x, 0);
  assert.equal(s0.elevM, 10);
  assert.ok(Math.abs(s0.gradePct - 5) < 0.05);

  const sMid = sampleRouteAtDistance(pts, 50, false);
  assert.ok(sMid);
  assert.equal(sMid.distanceM, 50);
  assert.equal(sMid.x, 50);
  assert.equal(sMid.elevM, 12.5);
  assert.ok(Math.abs(sMid.gradePct - 5) < 0.05);

  // Peak (centered 40m window straddles +5% and -5% symmetrically -> ~0% grade)
  const sPeak = sampleRouteAtDistance(pts, 100, false);
  assert.ok(sPeak);
  assert.equal(sPeak.elevM, 15);
  assert.ok(Math.abs(sPeak.gradePct) < 0.05);

  const sDown = sampleRouteAtDistance(pts, 150, false);
  assert.ok(sDown);
  assert.ok(Math.abs(sDown.gradePct - -5) < 0.05);

  const sEnd = sampleRouteAtDistance(pts, 999, false);
  assert.ok(sEnd);
  assert.equal(sEnd.distanceM, 200);
  assert.equal(sEnd.x, 200);

  // Reversed direction flips distance and grade sign
  const sRev = sampleRouteAtDistance(pts, 50, true);
  assert.ok(sRev);
  assert.equal(sRev.x, 150);
  assert.equal(sRev.elevM, 12.5);
  assert.ok(Math.abs(sRev.gradePct - 5) < 0.05);

  // Projection (forward + reversed + maxDistM)
  const pFwd = projectPointOntoRoute(pts, 50, 12, false, 20);
  assert.ok(pFwd);
  assert.equal(Math.round(pFwd.distanceM), 50);
  assert.equal(Math.round(pFwd.x), 50);
  assert.equal(Math.round(pFwd.y), 0);
  assert.ok(Math.abs(pFwd.distToLineM - 12) < 0.01);

  assert.equal(projectPointOntoRoute(pts, 50, 25, false, 20), null);

  const pRev = projectPointOntoRoute(pts, 50, 5, true, 20);
  assert.ok(pRev);
  assert.equal(Math.round(pRev.distanceM), 150);
  assert.equal(Math.round(pRev.x), 50);

  // Invalid inputs return null cleanly
  assert.equal(sampleRouteAtDistance([], 10), null);
  assert.equal(sampleRouteAtDistance([pts[0]], 0), null);
  assert.equal(projectPointOntoRoute(pts, Number.NaN, 0), null);
});

test('clampZoomWindow, panZoomWindow, sliceRouteByDistance, and GRADE_BANDS stay exact', () => {
  // clampZoomWindow normal, minSpan enforcement, full-range null, and invalid inputs
  assert.deepEqual(clampZoomWindow(1000, 3000, 10000), [1000, 3000]);
  assert.deepEqual(clampZoomWindow(3000, 1000, 10000), [1000, 3000]);
  assert.equal(clampZoomWindow(0, 10000, 10000), null);
  assert.equal(clampZoomWindow(-50, 10050, 10000), null);
  assert.equal(clampZoomWindow(100, 500, 0), null);

  // Min span on 10,000 m is max(200, 100) = 200 m
  const tiny = clampZoomWindow(500, 520, 10000);
  assert.ok(tiny);
  assert.ok(Math.abs(tiny[1] - tiny[0] - 200) < 1e-6);
  const tinyLeft = clampZoomWindow(0, 10, 10000);
  assert.deepEqual(tinyLeft, [0, 200]);
  const tinyRight = clampZoomWindow(9990, 10000, 10000);
  assert.deepEqual(tinyRight, [9800, 10000]);

  // Min span on 50,000 m is max(200, 500) = 500 m
  const bigTiny = clampZoomWindow(2000, 2100, 50000);
  assert.ok(bigTiny);
  assert.ok(Math.abs(bigTiny[1] - bigTiny[0] - 500) < 1e-6);

  // panZoomWindow shifts and clamps without shrinking span
  assert.deepEqual(panZoomWindow([1000, 3000], 500, 10000), [1500, 3500]);
  assert.deepEqual(panZoomWindow([1000, 3000], -5000, 10000), [0, 2000]);
  assert.deepEqual(panZoomWindow([1000, 3000], 9000, 10000), [8000, 10000]);
  assert.equal(panZoomWindow([0, 10000], 100, 10000), null);

  // sliceRouteByDistance interpolates exact endpoints and computes stats
  const profile = [
    { x: 0, y: 0, z: 10 },
    { x: 1000, y: 0, z: 60 }, // +50 m over 1000 m = +5%
    { x: 2000, y: 0, z: 40 }, // -20 m over 1000 m = -2%
    { x: 3000, y: 0, z: 120 }, // +80 m over 1000 m = +8%
  ];
  const slice = sliceRouteByDistance(profile, 500, 2500);
  assert.ok(slice);
  assert.equal(slice.startM, 500);
  assert.equal(slice.endM, 2500);
  assert.equal(slice.totalDistanceM, 2000);
  assert.equal(slice.points.length, 4);
  assert.equal(slice.points[0].x, 500);
  assert.equal(slice.points[0].z, 35);
  assert.equal(slice.points[3].x, 2500);
  assert.equal(slice.points[3].z, 80);
  // Gain: (60 - 35) + (80 - 40) = 25 + 40 = 65 m
  assert.ok(Math.abs(slice.elevGainM - 65) < 1e-6);
  // Avg grade: (80 - 35) / 2000 = 2.25%
  assert.ok(Math.abs(slice.avgGradePct - 2.25) < 1e-6);
  assert.equal(slice.minElevM, 35);
  assert.equal(slice.maxElevM, 80);

  // GRADE_BANDS matches gradeColor() verbatim across all boundaries
  assert.equal(GRADE_BANDS.length, 4);
  const byId = Object.fromEntries(GRADE_BANDS.map((b) => [b.id, b.color]));
  assert.equal(gradeColor(-4), byId.descent);
  assert.equal(gradeColor(-1), byId.descent);
  assert.equal(gradeColor(-0.99), byId.flat);
  assert.equal(gradeColor(0), byId.flat);
  assert.equal(gradeColor(2.99), byId.flat);
  assert.equal(gradeColor(3), byId.moderate);
  assert.equal(gradeColor(7.99), byId.moderate);
  assert.equal(gradeColor(8), byId.steep);
  assert.equal(gradeColor(14), byId.steep);
  assert.equal(gradeColor(Number.NaN), byId.flat);
});

test('recordDraftEdit, undoDraft, and redoDraft support full immutable history, coalescing, and 50-step cap', () => {
  let history = EMPTY_DRAFT_HISTORY;
  let draft = EMPTY_DRAFT;

  const apply = (
    /** @type {typeof EMPTY_DRAFT} */ next,
    /** @type {{ coalesceKey?: string; nowMs?: number }} */ opts = {},
  ) => {
    history = recordDraftEdit(history, draft, next, opts);
    draft = next;
  };

  // Append 3 points, move intermediate point #1, toggle Reverse, change Routing
  apply(appendControlPoint(draft, 0, 0, 'a'), { nowMs: 100 });
  apply(appendControlPoint(draft, 100, 0, 'b'), { nowMs: 200 });
  apply(appendControlPoint(draft, 200, 0, 'c'), { nowMs: 300 });
  apply(moveControlPoint(draft, 1, 100, 50), { nowMs: 400 });
  apply(setDraftReverse(draft, true), { nowMs: 500 });

  // Consecutive routing slider drags within 600ms coalesce into ONE undo step
  apply(setDraftRouting(draft, { highway_penalty: 2.0 }), {
    coalesceKey: 'routing:highway_penalty',
    nowMs: 1000,
  });
  apply(setDraftRouting(draft, { highway_penalty: 3.5 }), {
    coalesceKey: 'routing:highway_penalty',
    nowMs: 1000 + DRAFT_COALESCE_WINDOW_MS - 100,
  });
  apply(setDraftRouting(draft, { highway_penalty: 5.0 }), {
    coalesceKey: 'routing:highway_penalty',
    nowMs: 1000 + DRAFT_COALESCE_WINDOW_MS - 50,
  });
  assert.equal(history.undoStack.length, 6);

  // Undo reverts ALL coalesced slider drags back to default 1.0 in one step!
  const u1 = undoDraft(history, draft);
  assert.ok(u1);
  assert.equal(u1.draft.routing.highway_penalty, 1.0);
  history = u1.history;
  draft = u1.draft;

  // Redo restores 5.0
  const r1 = redoDraft(history, draft);
  assert.ok(r1);
  assert.equal(r1.draft.routing.highway_penalty, 5.0);

  // Undo back to before intermediate move (skipping routing + reverse)
  const uRev = undoDraft(history, draft);
  assert.ok(uRev);
  assert.equal(uRev.draft.reverseRoute, false);
  const uMove = undoDraft(uRev.history, uRev.draft);
  assert.ok(uMove);
  assert.equal(uMove.draft.controlPoints.length, 3);
  assert.equal(uMove.draft.controlPoints[1].y, 0);
  assert.equal(uMove.draft.controlPoints[2].id, 'c');

  // New mutation clears redoStack
  const clearedRedo = recordDraftEdit(uMove.history, uMove.draft, setDraftLoop(uMove.draft, true), {
    nowMs: 5000,
  });
  assert.equal(clearedRedo.redoStack.length, 0);

  // Cap at DRAFT_HISTORY_LIMIT (50)
  let capHist = EMPTY_DRAFT_HISTORY;
  let capDraft = EMPTY_DRAFT;
  for (let i = 0; i < DRAFT_HISTORY_LIMIT + 15; i += 1) {
    const next = appendControlPoint(capDraft, i * 10, 0, `p_${i}`);
    capHist = recordDraftEdit(capHist, capDraft, next, { nowMs: 10_000 + i * 1000 });
    capDraft = next;
  }
  assert.equal(capHist.undoStack.length, DRAFT_HISTORY_LIMIT);
  assert.equal(undoDraft(EMPTY_DRAFT_HISTORY, EMPTY_DRAFT), null);
  assert.equal(redoDraft(EMPTY_DRAFT_HISTORY, EMPTY_DRAFT), null);
});

test('BIKE_COLORS, buildBikeGeoJson, buildHazardsGeoJson, and resolveBikeLayerDefault handle Wave 2A overlays', () => {
  assert.deepEqual(BIKE_COLORS, {
    night: { primary: '#22c55e', downhill: '#4ade80' },
    day: { primary: '#15803d', downhill: '#047857' },
  });

  // Missing / null overlay returns clean empty FeatureCollections.
  const emptyBike = buildBikeGeoJson(null);
  assert.equal(emptyBike.lines.type, 'FeatureCollection');
  assert.deepEqual(emptyBike.lines.features, []);
  assert.equal(emptyBike.downhill.type, 'FeatureCollection');
  assert.deepEqual(emptyBike.downhill.features, []);

  const emptyHaz = buildHazardsGeoJson(undefined);
  assert.equal(emptyHaz.type, 'FeatureCollection');
  assert.deepEqual(emptyHaz.features, []);

  /** @param {number} x @param {number} y @returns {[number, number]} */
  const proj = (x, y) => [x / 10, y / 10];

  /** @type {import('../src/client.js').MapRoadsPayload} */
  const payload = {
    has_meta: true,
    classes: ['paved', 'highway', 'dirt', 'tunnel', 'rail'],
    lines: {},
    bike: {
      bike_lane: [
        [
          [0, 0],
          [10, 20],
        ],
        [[5, 5]], // too short -> skipped
      ],
      paved_path: [
        [
          [20, 0],
          [Number.NaN, 10],
          [40, 0],
        ],
      ],
      unpaved_trail: [
        [
          [100, 100],
          [150, 120],
        ],
      ],
      downhill_routes: [
        {
          id: 'dh-kalaga',
          label: 'Kalaga Descent',
          drop_m: -140,
          length_m: 1200,
          avg_grade_pct: -11.7,
          points: [
            [10, 20, 200],
            [30, 40, 60],
          ],
        },
      ],
    },
    hazards: {
      derelict_spans: [
        { x: 100, y: 0, z: 5, length_m: 8 },
        { x: 200, y: 0, z: 5, length_m: 49.9 },
        { x: 300, y: 0, z: 5, length_m: 50 },
        { x: 400, y: 0, z: 5, length_m: 120 },
      ],
      drawbridges: [
        { x: 50, y: 50, z: 4, length_m: 14.9 },
        { x: 60, y: 60, z: 4, length_m: 15 },
      ],
      stunt_jumps: [
        [70, 80, 12],
        [Number.NaN, 80, 12],
      ],
    },
  };

  // Default 1-arg form projects into MapLibre lng/lat bounds cleanly.
  const projectedBike = buildBikeGeoJson(payload);
  assert.equal(projectedBike.lines.features.length, 3);
  const firstLngLat = projectedBike.lines.features[0].geometry.coordinates[0];
  assert.ok(firstLngLat[0] >= -1.40625 && firstLngLat[0] <= 0);
  assert.ok(firstLngLat[1] >= 0 && firstLngLat[1] <= 1.4061088);

  const bikeFc = buildBikeGeoJson(payload, proj);
  assert.deepEqual(
    bikeFc.lines.features.map((f) => ({
      kind: f.properties?.kind,
      coords: f.geometry.coordinates,
    })),
    [
      {
        kind: 'bike_lane',
        coords: [
          [0, 0],
          [1, 2],
        ],
      },
      {
        kind: 'paved_path',
        coords: [
          [2, 0],
          [4, 0],
        ],
      },
      {
        kind: 'unpaved_trail',
        coords: [
          [10, 10],
          [15, 12],
        ],
      },
    ],
  );
  assert.equal(bikeFc.downhill.features.length, 1);
  assert.deepEqual(bikeFc.downhill.features[0].properties, {
    id: 'dh-kalaga',
    label: 'Kalaga Descent',
    drop_m: -140,
    length_m: 1200,
    avg_grade_pct: -11.7,
  });
  assert.deepEqual(bikeFc.downhill.features[0].geometry.coordinates, [
    [1, 2],
    [3, 4],
  ]);

  const hazFc = buildHazardsGeoJson(payload, proj);
  assert.equal(hazFc.features.length, 7);
  const derelicts = hazFc.features.filter((f) => f.properties?.kind === 'derelict_span');
  assert.deepEqual(
    derelicts.map((f) => ({ len: f.properties?.length_m, major: f.properties?.major })),
    [
      { len: 8, major: false },
      { len: 49.9, major: false },
      { len: 50, major: true },
      { len: 120, major: true },
    ],
  );
  const drawbridges = hazFc.features.filter((f) => f.properties?.kind === 'drawbridge');
  assert.deepEqual(
    drawbridges.map((f) => ({ len: f.properties?.length_m, major: f.properties?.major })),
    [
      { len: 14.9, major: false },
      { len: 15, major: true },
    ],
  );
  const jumps = hazFc.features.filter((f) => f.properties?.kind === 'stunt_jump');
  assert.equal(jumps.length, 1);
  assert.equal(jumps[0].properties?.major, true);
  assert.equal(jumps[0].properties?.label, 'Stunt jump');
  assert.deepEqual(jumps[0].geometry.coordinates, [7, 8]);

  // resolveBikeLayerDefault prioritizes explicit URL override, otherwise follows has_bike_meta.
  const withBikeMeta = {
    graph_loaded: true,
    graph_nodes: 100,
    has_basemap: true,
    has_bike_meta: true,
  };
  const withoutBikeMeta = {
    graph_loaded: true,
    graph_nodes: 100,
    has_basemap: true,
    has_bike_meta: false,
  };
  assert.equal(resolveBikeLayerDefault(withBikeMeta, undefined), true);
  assert.equal(resolveBikeLayerDefault(withoutBikeMeta, undefined), false);
  assert.equal(resolveBikeLayerDefault(null, undefined), false);
  assert.equal(resolveBikeLayerDefault(withBikeMeta, false), false);
  assert.equal(resolveBikeLayerDefault(withoutBikeMeta, true), true);
});

test('avoid_stunt_jumps normalizes, affects snapKey/summary, round-trips draft, and derives route warnings', () => {
  assert.equal(DEFAULT_ROUTING_OPTIONS.avoid_stunt_jumps, true);
  assert.equal(normalizeRoutingOptions(null).avoid_stunt_jumps, true);
  assert.equal(normalizeRoutingOptions({ avoid_stunt_jumps: false }).avoid_stunt_jumps, false);
  assert.equal(
    normalizeRoutingOptions({
      avoid_stunt_jumps: /** @type {boolean} */ (/** @type {unknown} */ ('no')),
    }).avoid_stunt_jumps,
    true,
  );
  assert.ok(
    routingSnapKey({ avoid_stunt_jumps: true }) !== routingSnapKey({ avoid_stunt_jumps: false }),
  );
  assert.equal(isDefaultRoutingOptions({ avoid_stunt_jumps: false }), false);
  assert.equal(summarizeRoutingOptions({ avoid_stunt_jumps: false }), 'Allow Jumps');
  assert.equal(
    summarizeRoutingOptions({ surface_preference: 'prefer_dirt', avoid_stunt_jumps: false }),
    'Dirt · Allow Jumps',
  );

  let draft = appendControlPoint(EMPTY_DRAFT, 0, 0, 'p1');
  draft = appendControlPoint(draft, 100, 0, 'p2');
  const allowJumps = setDraftRouting(draft, { avoid_stunt_jumps: false });
  assert.ok(allowJumps !== draft);
  assert.ok(draftSnapKey(allowJumps) !== draftSnapKey(draft));
  const json = serializeDraft(allowJumps);
  assert.ok(json);
  assert.equal(deserializeDraft(json).routing.avoid_stunt_jumps, false);

  /** @type {import('../src/client.js').RouteWarning[]} */
  const warnings = [
    {
      kind: 'derelict_bridge_gap',
      start_m: 10,
      end_m: 60,
      x: 50,
      y: 5,
      label: 'Derelict bridge gap',
    },
    {
      kind: 'stunt_jump',
      start_m: 80,
      end_m: 80,
      x: 80,
      y: 5,
      label: 'Stunt jump nearby',
    },
  ];
  const snap = makeSnapFor(draft, { warnings });
  assert.deepEqual(deriveRouteView(draft, snap).warnings, warnings);
  assert.deepEqual(deriveRouteView(draft, makeSnapFor(draft)).warnings, []);
  assert.deepEqual(deriveRouteView(moveControlPoint(draft, 1, 200, 0), snap).warnings, []);
  assert.deepEqual(
    deriveRouteView(moveControlPoint(draft, 1, 200, 0), snap, { snapping: true }).warnings,
    [],
  );

  /** @type {import('../src/client.js').RouteDetailResponse} */
  const detail = {
    id: 'rt-warn',
    name: 'Bridge Route',
    description: '',
    loop_route: false,
    reverse: false,
    anchors: [
      { x: 0, y: 0, z: 0 },
      { x: 100, y: 0, z: 0 },
    ],
    waypoints: [],
    geometry: [
      { x: 0, y: 0, z: 0 },
      { x: 100, y: 0, z: 0 },
    ],
    total_distance_m: 100,
    elev_gain_m: 0,
    profile_samples: [0, 0],
    warnings,
    created_at_unix_s: 1000,
    updated_at_unix_s: 2000,
  };
  const seeded = derivedSnapFromSavedRoute(draftFromSavedRoute(detail), detail);
  assert.ok(seeded);
  assert.deepEqual(seeded.data.warnings, warnings);
});

test('map-url-state bike=1|0 round-trips symmetrically while preserving other params', () => {
  assert.equal(parseRoutesHashParams('#routes')?.bike, undefined);
  assert.equal(parseRoutesHashParams('#routes?bike=1')?.bike, true);
  assert.equal(parseRoutesHashParams('#routes?bike=true')?.bike, true);
  assert.equal(parseRoutesHashParams('#routes?bike=0')?.bike, false);
  assert.equal(parseRoutesHashParams('#routes?bike=false')?.bike, false);
  assert.equal(parseRoutesHashParams('#routes?bike=maybe')?.bike, undefined);

  const onHash = '#routes?x=120&y=-40&z=12.5&theme=day&roads=1&landmarks=0&bike=1';
  const parsedOn = parseRoutesHashParams(onHash);
  assert.ok(parsedOn);
  assert.equal(parsedOn.bike, true);
  assert.equal(formatRoutesHash(parsedOn), onHash);

  const offHash = '#routes?bike=0';
  const parsedOff = parseRoutesHashParams(offHash);
  assert.ok(parsedOff);
  assert.equal(parsedOff.bike, false);
  assert.equal(formatRoutesHash(parsedOff), offHash);

  assert.equal(formatRoutesHash({ theme: 'night', roads: false, landmarks: true }), '#routes');
});
