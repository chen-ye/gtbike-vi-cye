import assert from 'node:assert/strict';
import test from 'node:test';
import {
  EMPTY_DRAFT,
  SURFACE_CLASSES,
  appendControlPoint,
  buildRoadsGeoJson,
  deriveRouteView,
  derivedSnapFromSavedRoute,
  deserializeDraft,
  draftFromSavedRoute,
  draftSnapKey,
  insertControlPoint,
  moveControlPoint,
  orientSurfaceSpans,
  removeControlPoint,
  reorderControlPoint,
  serializeDraft,
  setDraftLoop,
  setDraftName,
  setDraftReverse,
  summarizeSurface,
  undoControlPoint,
} from '../src/route-model.js';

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
      { key: 'paved', label: 'Paved', pct: 68, color: '#60a5fa' },
      { key: 'dirt', label: 'Dirt', pct: 24, color: '#d97706' },
      { key: 'highway', label: 'Highway', pct: 8, color: '#f59e0b' },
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
