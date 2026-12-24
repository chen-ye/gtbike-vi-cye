import * as maplibregl from 'maplibre-gl';
import { Protocol } from 'pmtiles';

export const MAP_BASE_ZOOM = 8;
export const MAP_ORIGIN = [127, 127];
export const MAP_LEFT = -15872;
export const MAP_TOP = 13312;
export const MAP_SIZE = 24576;

/** @type {[number, number]} */
export const INITIAL_CENTER = [-0.6614, 0.4164];
export const INITIAL_ZOOM = 10.5;
/** @type {[[number, number], [number, number]]} */
export const MAP_MAX_BOUNDS = [
  [-1.40625, 0],
  [0, 1.4061088],
];

export const SVG_WORLD_DEFAULT = { minX: -9400, maxX: 2800, minY: -7800, maxY: 8800 };

/** @type {GeoJSON.FeatureCollection<GeoJSON.LineString>} */
export const EMPTY_LINE_FC = { type: 'FeatureCollection', features: [] };

/** @type {GeoJSON.FeatureCollection<GeoJSON.Point>} */
export const EMPTY_POINT_FC = { type: 'FeatureCollection', features: [] };

let pmtilesProtocolRegistered = false;

export function ensurePmtilesProtocol() {
  if (pmtilesProtocolRegistered) return;
  const protocol = new Protocol();
  maplibregl.addProtocol(
    'pmtiles',
    /** @type {import('maplibre-gl').AddProtocolAction} */ (protocol.tile),
  );
  pmtilesProtocolRegistered = true;
}

/**
 * Project GTA VI Leonida world coordinates `(x, y)` to GTAVIMap PMTiles `(lng, lat)`.
 * @param {number} x
 * @param {number} y
 * @returns {[number, number]}
 */
export function gameToLngLat(x, y) {
  const n = 2 ** MAP_BASE_ZOOM;
  const rx = (MAP_ORIGIN[0] + (x - MAP_LEFT) / MAP_SIZE) / n;
  const ry = (MAP_ORIGIN[1] + (MAP_TOP - y) / MAP_SIZE) / n;
  const lng = rx * 360 - 180;
  const lat = (Math.atan(Math.sinh(Math.PI * (1 - 2 * ry))) * 180) / Math.PI;
  return [lng, lat];
}

/**
 * Project GTAVIMap PMTiles `(lng, lat)` back to GTA VI Leonida world coordinates `(x, y)`.
 * @param {number} lng
 * @param {number} lat
 * @returns {[number, number]}
 */
export function lngLatToGame(lng, lat) {
  const n = 2 ** MAP_BASE_ZOOM;
  const ry = (1 - Math.asinh(Math.tan((lat * Math.PI) / 180)) / Math.PI) / 2;
  const x = MAP_LEFT + (((lng + 180) / 360) * n - MAP_ORIGIN[0]) * MAP_SIZE;
  const y = MAP_TOP - (ry * n - MAP_ORIGIN[1]) * MAP_SIZE;
  return [x, y];
}

/**
 * Convert GTA VI `GET_ENTITY_HEADING` (degrees CCW from North: 0=N, 90=W, 180=S, 270=E)
 * to MapLibre GL JS camera `bearing` (degrees CW from North so player's forward faces UP).
 * @param {number} gtaHeadingDeg
 * @returns {number}
 */
export function gtaHeadingToBearing(gtaHeadingDeg) {
  if (!Number.isFinite(gtaHeadingDeg)) return 0;
  return ((-gtaHeadingDeg % 360) + 360) % 360;
}

export function canUseWebGL() {
  try {
    const win = /** @type {{ __forceSvgMap?: boolean }} */ (/** @type {unknown} */ (window));
    if (win.__forceSvgMap) return false;
    const canvas = document.createElement('canvas');
    const gl = canvas.getContext('webgl2') || canvas.getContext('webgl');
    return Boolean(gl);
  } catch {
    return false;
  }
}

export function prefersReducedMotion() {
  try {
    return Boolean(window.matchMedia?.('(prefers-reduced-motion: reduce)').matches);
  } catch {
    return false;
  }
}

/**
 * Convert a GeoJSON ring array `[[x, y], ...]` to an SVG path string in world coordinates (Y inverted).
 * @param {Array<Array<[number, number]>>} rings
 */
export function ringsToSvgPath(rings) {
  let d = '';
  for (const ring of rings) {
    if (!Array.isArray(ring) || ring.length < 3) continue;
    for (let i = 0; i < ring.length; i += 1) {
      const pt = ring[i];
      const cmd = i === 0 ? 'M' : 'L';
      d += `${cmd}${pt[0].toFixed(0)} ${(-pt[1]).toFixed(0)} `;
    }
    d += 'Z ';
  }
  return d.trim();
}

/**
 * Build a GeoJSON FeatureCollection with a single LineString from world points.
 * @param {Array<{ x: number; y: number }>} points
 * @returns {GeoJSON.FeatureCollection<GeoJSON.LineString>}
 */
export function pointsToLineFc(points) {
  if (!Array.isArray(points) || points.length < 2) {
    return EMPTY_LINE_FC;
  }
  return {
    type: 'FeatureCollection',
    features: [
      {
        type: 'Feature',
        properties: {},
        geometry: {
          type: 'LineString',
          coordinates: points.map((p) => gameToLngLat(p.x, p.y)),
        },
      },
    ],
  };
}
