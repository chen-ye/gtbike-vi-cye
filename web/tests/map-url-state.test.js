import assert from 'node:assert/strict';
import test from 'node:test';
import {
  gtaHeadingToBearing,
  pointsToGradeLineFc,
  shieldDisplayNumber,
} from '../src/map-common.js';
import {
  ROUTES_ZOOM_MAX,
  ROUTES_ZOOM_MIN,
  formatRoutesHash,
  parseHashViewName,
  parseRoutesHashParams,
} from '../src/map-url-state.js';
import { normalizeTrailPoints } from '../src/ride-store.js';

test('parseHashViewName strips leading #/ and query string cleanly', () => {
  assert.equal(parseHashViewName('#routes'), 'routes');
  assert.equal(parseHashViewName('#/routes?x=-1200&y=450&z=11.5&theme=day'), 'routes');
  assert.equal(parseHashViewName('#ROUTES?roads=1'), 'routes');
  assert.equal(parseHashViewName('#ride'), 'ride');
  assert.equal(parseHashViewName('#settings'), 'settings');
  assert.equal(parseHashViewName(''), '');
  assert.equal(parseHashViewName(null), '');
});

test('parseRoutesHashParams parses valid state, defaults landmarks ON, ignores non-routes hashes, and resists invalid inputs', () => {
  assert.equal(parseRoutesHashParams('#ride'), null);
  assert.equal(parseRoutesHashParams('#ride?x=1&y=2&z=12'), null);
  assert.equal(parseRoutesHashParams('#settings'), null);
  assert.equal(parseRoutesHashParams(''), null);

  assert.deepEqual(parseRoutesHashParams('#routes'), {
    theme: 'night',
    roads: false,
    landmarks: true,
  });

  assert.deepEqual(
    parseRoutesHashParams('#routes?x=-1200.4&y=450.8&z=11.5&theme=day&roads=1&landmarks=true'),
    {
      x: -1200.4,
      y: 450.8,
      z: 11.5,
      theme: 'day',
      roads: true,
      landmarks: true,
    },
  );

  // Zoom clamping, explicit landmarks=0, and invalid theme/flag resilience
  assert.deepEqual(
    parseRoutesHashParams('#routes?x=0&y=0&z=99&theme=sepia&roads=yes&landmarks=0'),
    {
      x: 0,
      y: 0,
      z: ROUTES_ZOOM_MAX,
      theme: 'night',
      roads: false,
      landmarks: false,
    },
  );

  assert.deepEqual(parseRoutesHashParams('#routes?landmarks=false'), {
    theme: 'night',
    roads: false,
    landmarks: false,
  });

  assert.deepEqual(parseRoutesHashParams('#routes?x=10&y=20&z=2'), {
    x: 10,
    y: 20,
    z: ROUTES_ZOOM_MIN,
    theme: 'night',
    roads: false,
    landmarks: true,
  });

  // Incomplete or non-finite camera omits camera tuple cleanly
  assert.deepEqual(parseRoutesHashParams('#routes?x=100&y=NaN&z=11&roads=1'), {
    theme: 'night',
    roads: true,
    landmarks: true,
  });
  assert.deepEqual(parseRoutesHashParams('#routes?x=100&z=11'), {
    theme: 'night',
    roads: false,
    landmarks: true,
  });
});

test('formatRoutesHash rounds camera coordinates, avoids -0, omits default values (landmarks ON), and emits landmarks=0 when OFF', () => {
  assert.equal(formatRoutesHash({ theme: 'night', roads: false, landmarks: true }), '#routes');
  assert.equal(formatRoutesHash({}), '#routes');
  assert.equal(
    formatRoutesHash({ theme: 'night', roads: false, landmarks: false }),
    '#routes?landmarks=0',
  );

  assert.equal(
    formatRoutesHash({
      x: -1200.4,
      y: 450.6,
      z: 11.54,
      theme: 'day',
      roads: true,
      landmarks: true,
    }),
    '#routes?x=-1200&y=451&z=11.5&theme=day&roads=1',
  );

  assert.equal(
    formatRoutesHash({
      x: -1200.4,
      y: 450.6,
      z: 11.54,
      theme: 'day',
      roads: true,
      landmarks: false,
    }),
    '#routes?x=-1200&y=451&z=11.5&theme=day&roads=1&landmarks=0',
  );

  assert.equal(
    formatRoutesHash({
      x: -0.2,
      y: -0.1,
      z: 25,
      theme: 'night',
      roads: false,
      landmarks: true,
    }),
    '#routes?x=0&y=0&z=18',
  );

  // Partial camera tuple is omitted rather than emitting broken coords
  assert.equal(
    formatRoutesHash({ x: 100, y: 200, theme: 'day', roads: false, landmarks: true }),
    '#routes?theme=day',
  );
});

test('shieldDisplayNumber strips highway family prefixes cleanly', () => {
  assert.equal(shieldDisplayNumber('I-97'), '97');
  assert.equal(shieldDisplayNumber('I-404'), '404');
  assert.equal(shieldDisplayNumber('US-35'), '35');
  assert.equal(shieldDisplayNumber('US-628'), '628');
  assert.equal(shieldDisplayNumber('SR-1A'), '1A');
  assert.equal(shieldDisplayNumber('CR-62'), '62');
  assert.equal(shieldDisplayNumber('99'), '99');
});

test('pointsToGradeLineFc merges contiguous same-grade segments into grade-colored runs', () => {
  const fc = pointsToGradeLineFc([
    { x: 0, y: 0, z: 0 },
    { x: 100, y: 0, z: 0 },
    { x: 200, y: 0, z: 1 },
    { x: 300, y: 0, z: 6 },
    { x: 400, y: 0, z: 16 },
    { x: 500, y: 0, z: 12 },
  ]);
  assert.deepEqual(
    fc.features.map((f) => ({
      color: f.properties?.color,
      len: f.geometry.coordinates.length,
    })),
    [
      { color: '#cbd5e1', len: 3 },
      { color: '#f59e0b', len: 2 },
      { color: '#ef4444', len: 2 },
      { color: '#22c55e', len: 2 },
    ],
  );
  assert.equal(pointsToGradeLineFc([]).features.length, 0);
});

test('gtaHeadingToBearing converts GTA VI radians CCW from North to CW degrees bearing', () => {
  assert.equal(gtaHeadingToBearing(0), 0);
  assert.ok(Math.abs(gtaHeadingToBearing(Math.PI / 2) - 270) < 1e-6);
  assert.ok(Math.abs(gtaHeadingToBearing(Math.PI) - 180) < 1e-6);
  assert.ok(Math.abs(gtaHeadingToBearing((3 * Math.PI) / 2) - 90) < 1e-6);
  assert.ok(Math.abs(gtaHeadingToBearing(1.4) - 279.7859) < 0.01);
  assert.ok(Math.abs(gtaHeadingToBearing(-Math.PI / 2) - 90) < 1e-6);
  assert.equal(gtaHeadingToBearing(Number.NaN), 0);
  assert.equal(gtaHeadingToBearing(Number.POSITIVE_INFINITY), 0);
});

test('normalizeTrailPoints handles Rust [x, y] tuples, { x, y, z } objects, and filters non-finite entries', () => {
  const out = normalizeTrailPoints([
    [100, 200],
    [-50, 75, 12],
    { x: 10, y: 20, z: 3 },
    { x: 30, y: 40 },
    [Number.NaN, 10],
    { x: 5, y: Number.POSITIVE_INFINITY },
    null,
  ]);
  assert.deepEqual(out, [
    { x: 100, y: 200, z: 0 },
    { x: -50, y: 75, z: 12 },
    { x: 10, y: 20, z: 3 },
    { x: 30, y: 40, z: 0 },
  ]);
  assert.deepEqual(normalizeTrailPoints(null), []);
});
