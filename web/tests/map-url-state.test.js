import assert from 'node:assert/strict';
import test from 'node:test';
import { gtaHeadingToBearing, sampleRouteArrows } from '../src/map-common.js';
import {
  ROUTES_ZOOM_MAX,
  ROUTES_ZOOM_MIN,
  formatRoutesHash,
  mapCameraToSvgView,
  parseHashViewName,
  parseRoutesHashParams,
  svgViewToMapCamera,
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

test('parseRoutesHashParams parses valid state, ignores non-routes hashes, and resists invalid inputs', () => {
  assert.equal(parseRoutesHashParams('#ride'), null);
  assert.equal(parseRoutesHashParams('#ride?x=1&y=2&z=12'), null);
  assert.equal(parseRoutesHashParams('#settings'), null);
  assert.equal(parseRoutesHashParams(''), null);

  assert.deepEqual(parseRoutesHashParams('#routes'), {
    theme: 'night',
    roads: false,
    landmarks: false,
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

  // Zoom clamping and invalid theme/flag resilience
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

  assert.deepEqual(parseRoutesHashParams('#routes?x=10&y=20&z=2'), {
    x: 10,
    y: 20,
    z: ROUTES_ZOOM_MIN,
    theme: 'night',
    roads: false,
    landmarks: false,
  });

  // Incomplete or non-finite camera omits camera tuple cleanly
  assert.deepEqual(parseRoutesHashParams('#routes?x=100&y=NaN&z=11&roads=1'), {
    theme: 'night',
    roads: true,
    landmarks: false,
  });
  assert.deepEqual(parseRoutesHashParams('#routes?x=100&z=11'), {
    theme: 'night',
    roads: false,
    landmarks: false,
  });
});

test('formatRoutesHash rounds camera coordinates, avoids -0, and omits default values', () => {
  assert.equal(formatRoutesHash({ theme: 'night', roads: false, landmarks: false }), '#routes');
  assert.equal(formatRoutesHash({}), '#routes');

  assert.equal(
    formatRoutesHash({
      x: -1200.4,
      y: 450.6,
      z: 11.54,
      theme: 'day',
      roads: true,
      landmarks: true,
    }),
    '#routes?x=-1200&y=451&z=11.5&theme=day&roads=1&landmarks=1',
  );

  assert.equal(
    formatRoutesHash({
      x: -0.2,
      y: -0.1,
      z: 25,
      theme: 'night',
      roads: false,
      landmarks: false,
    }),
    '#routes?x=0&y=0&z=18',
  );

  // Partial camera tuple is omitted rather than emitting broken coords
  assert.equal(
    formatRoutesHash({ x: 100, y: 200, theme: 'day', roads: false, landmarks: false }),
    '#routes?theme=day',
  );
});

test('svgViewToMapCamera and mapCameraToSvgView round-trip cleanly and respect bounds', () => {
  const view = mapCameraToSvgView(-3300, 500, 10.5);
  assert.equal(Math.round(view.x + view.w * 0.5), -3300);
  assert.equal(Math.round(-(view.y + view.h * 0.5)), 500);

  const back = svgViewToMapCamera(view);
  assert.ok(Math.abs(back.x - -3300) < 1);
  assert.ok(Math.abs(back.y - 500) < 1);
  assert.ok(Math.abs(back.z - 10.5) < 0.05);

  const zoomedIn = mapCameraToSvgView(-1000, 200, 13);
  assert.ok(zoomedIn.w < view.w);
  const zoomedBack = svgViewToMapCamera(zoomedIn);
  assert.ok(Math.abs(zoomedBack.x - -1000) < 1);
  assert.ok(Math.abs(zoomedBack.y - 200) < 1);
  assert.ok(Math.abs(zoomedBack.z - 13) < 0.05);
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

test('sampleRouteArrows spaces chevrons along travel direction and flips on reverse', () => {
  const east = sampleRouteArrows(
    [
      { x: 0, y: 0 },
      { x: 300, y: 0 },
    ],
    100,
  );
  assert.equal(east.length, 3);
  assert.ok(Math.abs(east[0].angleDeg - 0) < 1e-6);

  const west = sampleRouteArrows(
    [
      { x: 300, y: 0 },
      { x: 0, y: 0 },
    ],
    100,
  );
  assert.equal(west.length, 3);
  assert.ok(Math.abs(Math.abs(west[0].angleDeg) - 180) < 1e-6);

  // Short segment still emits a single midpoint chevron.
  const short = sampleRouteArrows(
    [
      { x: 0, y: 0 },
      { x: 0, y: 40 },
    ],
    200,
  );
  assert.equal(short.length, 1);
  assert.equal(short[0].y, 20);
  assert.ok(Math.abs(short[0].angleDeg - -90) < 1e-6);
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
