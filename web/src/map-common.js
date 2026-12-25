import * as maplibregl from 'maplibre-gl';
import { Protocol } from 'pmtiles';
import { landmarkIconId } from './map-icons.js';

export { landmarkIconId };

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

export const MAP_GLYPHS_URL = '/assets/glyphs/{fontstack}/{range}.pbf';
export const MAP_FONT_REGULAR = 'Noto Sans Regular';
export const MAP_FONT_BOLD = 'Noto Sans Bold';
export const MAP_ATTRIBUTION_TEXT = 'Map data: GTAVIMap · Open GTA 6 Map (CC BY 4.0)';
export const MAP_ATTRIBUTION_COMPACT = 'GTAVIMap · Open GTA 6 Map (CC BY 4.0)';
export const MAP_CDN_BASE = 'https://map-tiles.b-cdn.net/';

/**
 * Normalize relative `media/gtavi/*.webp` landmark screenshot paths to the verified CDN host.
 * @param {string | undefined | null} raw
 * @returns {string}
 */
export function normalizeLandmarkScreenshotUrl(raw) {
  if (typeof raw !== 'string') return '';
  const trimmed = raw.trim();
  if (!trimmed) return '';
  if (/^https?:\/\//i.test(trimmed)) return trimmed;
  return `${MAP_CDN_BASE}${trimmed.replace(/^\/+/, '')}`;
}

/**
 * Shared MapLibre symbol layers for `regions.json`, respecting per-marker `minZoom`/`maxZoom`
 * without using invalid `['zoom']` filter expressions.
 * @param {'night' | 'day'} theme
 * @param {{ subtle?: boolean }} [opts]
 * @returns {import('maplibre-gl').SymbolLayerSpecification[]}
 */
export function buildRegionSymbolLayers(theme, opts = {}) {
  const isDay = theme === 'day';
  const subtle = Boolean(opts.subtle);
  const textColor = isDay ? '#0f172a' : subtle ? '#94a3b8' : '#cbd5e1';
  const haloColor = isDay ? 'rgba(248, 246, 240, 0.96)' : 'rgba(10, 14, 20, 0.92)';
  const haloWidth = isDay ? 2.0 : 1.5;
  const majorOpacity = isDay ? 0.95 : subtle ? 0.72 : 0.92;
  const regionalOpacity = isDay ? 0.95 : subtle ? 0.65 : 0.86;
  const localOpacity = isDay ? 0.9 : subtle ? 0.58 : 0.78;

  /** @type {Array<{ id: string; filter: import('maplibre-gl').FilterSpecification; minzoom: number; maxzoom: number; size: number; bold: boolean; transform: 'none' | 'uppercase'; spacing: number; opacity: number }>} */
  const bands = [
    {
      id: 'region-labels-t0',
      filter: ['==', ['get', 'tier'], 0],
      minzoom: 8,
      maxzoom: 9.5,
      size: subtle ? 14 : 17,
      bold: true,
      transform: 'uppercase',
      spacing: 0.14,
      opacity: majorOpacity,
    },
    {
      id: 'region-labels-t1-z8',
      filter: ['all', ['==', ['get', 'tier'], 1], ['<=', ['get', 'minZoom'], 8]],
      minzoom: 8,
      maxzoom: 16,
      size: subtle ? 12 : 14,
      bold: true,
      transform: 'none',
      spacing: 0.04,
      opacity: majorOpacity,
    },
    {
      id: 'region-labels-t1-z9',
      filter: ['all', ['==', ['get', 'tier'], 1], ['>=', ['get', 'minZoom'], 9]],
      minzoom: 9,
      maxzoom: 16,
      size: subtle ? 11.5 : 13.5,
      bold: true,
      transform: 'none',
      spacing: 0.03,
      opacity: majorOpacity,
    },
    {
      id: 'region-labels-t2-z9',
      filter: ['all', ['==', ['get', 'tier'], 2], ['<=', ['get', 'minZoom'], 9]],
      minzoom: 9,
      maxzoom: 11.5,
      size: 12,
      bold: false,
      transform: 'none',
      spacing: 0.02,
      opacity: regionalOpacity,
    },
    {
      id: 'region-labels-t2-z10',
      filter: ['all', ['==', ['get', 'tier'], 2], ['==', ['get', 'minZoom'], 10]],
      minzoom: 10,
      maxzoom: 16,
      size: 12,
      bold: false,
      transform: 'none',
      spacing: 0.02,
      opacity: regionalOpacity,
    },
    {
      id: 'region-labels-t2-z11',
      filter: ['all', ['==', ['get', 'tier'], 2], ['>=', ['get', 'minZoom'], 11]],
      minzoom: 11,
      maxzoom: 16,
      size: 12,
      bold: false,
      transform: 'none',
      spacing: 0.02,
      opacity: regionalOpacity,
    },
    {
      id: 'region-labels-t3-z10',
      filter: ['all', ['==', ['get', 'tier'], 3], ['<=', ['get', 'minZoom'], 11]],
      minzoom: 10,
      maxzoom: 16,
      size: 11,
      bold: false,
      transform: 'none',
      spacing: 0.01,
      opacity: localOpacity,
    },
    {
      id: 'region-labels-t3-z12',
      filter: ['all', ['==', ['get', 'tier'], 3], ['==', ['get', 'minZoom'], 12]],
      minzoom: 12,
      maxzoom: 16,
      size: 11,
      bold: false,
      transform: 'none',
      spacing: 0.01,
      opacity: localOpacity,
    },
    {
      id: 'region-labels-t3-z13',
      filter: ['all', ['==', ['get', 'tier'], 3], ['>=', ['get', 'minZoom'], 13]],
      minzoom: 13,
      maxzoom: 16,
      size: 11,
      bold: false,
      transform: 'none',
      spacing: 0.01,
      opacity: localOpacity,
    },
  ];

  return bands.map((b) => ({
    id: b.id,
    type: 'symbol',
    source: 'region-labels',
    filter: b.filter,
    minzoom: b.minzoom,
    maxzoom: b.maxzoom,
    layout: {
      'text-field': ['get', 'title'],
      'text-font': [b.bold ? MAP_FONT_BOLD : MAP_FONT_REGULAR],
      'text-size': b.size,
      'text-transform': b.transform,
      'text-letter-spacing': b.spacing,
      'text-padding': 6,
      'text-max-width': 9,
      'symbol-sort-key': ['get', 'tier'],
    },
    paint: {
      'text-color': textColor,
      'text-opacity': b.opacity,
      'text-halo-color': haloColor,
      'text-halo-width': haloWidth,
      'text-halo-blur': 0.5,
    },
  }));
}

/**
 * Shared MapLibre symbol layer for highway shields (`I-97`, `US-1`, etc.).
 * @param {'night' | 'day'} theme
 * @param {{ subtle?: boolean }} [opts]
 * @returns {import('maplibre-gl').SymbolLayerSpecification}
 */
export function buildShieldSymbolLayer(theme, opts = {}) {
  const isDay = theme === 'day';
  const subtle = Boolean(opts.subtle);
  return {
    id: 'highway-shields-labels',
    type: 'symbol',
    source: 'highway-shields',
    minzoom: 10,
    maxzoom: 15,
    layout: {
      'text-field': ['get', 'ref'],
      'text-font': [MAP_FONT_BOLD],
      'text-size': ['interpolate', ['linear'], ['zoom'], 10, 10.5, 13, 12],
      'text-padding': 6,
      'text-letter-spacing': 0.03,
      'symbol-sort-key': ['match', ['get', 'kind'], 'interstate', 0, 'us', 1, 2],
    },
    paint: {
      'text-color': '#f8fafc',
      'text-opacity': subtle ? 0.78 : 0.94,
      'text-halo-color': isDay
        ? ['match', ['get', 'kind'], 'interstate', '#1e40af', 'us', '#1e293b', '#334155']
        : ['match', ['get', 'kind'], 'interstate', '#1d4ed8', 'us', '#334155', '#475569'],
      'text-halo-width': 2.4,
      'text-halo-blur': 0.25,
    },
  };
}

/** @type {Readonly<Record<string, string>>} */
export const LANDMARK_CATEGORY_LABELS = Object.freeze({
  native_waink_landmarks: 'Landmark',
  native_waink_curiosities: 'Curiosity',
  native_waink_sculptures: 'Sculpture',
  native_1010_murals: 'Mural',
  native_book_swaps: 'Book Swap',
  challenge_skyscrapers: 'Skyscraper',
  native_meditations: 'Meditation',
  native_golf_courses: 'Golf',
  native_minigolf_venues: 'Minigolf',
});

/** 4 consolidated visual color & icon buckets for curated scenic landmarks. */
export const LANDMARK_COLOR_KEY = Object.freeze([
  {
    key: 'scenic',
    label: 'Scenic',
    color: '#38bdf8',
    icon: /** @type {import('./map-icons.js').PoiIconId} */ ('poi-landmark'),
  },
  {
    key: 'curiosity',
    label: 'Curiosities',
    color: '#34d399',
    icon: /** @type {import('./map-icons.js').PoiIconId} */ ('poi-curiosity'),
  },
  {
    key: 'culture',
    label: 'Arts & Culture',
    color: '#c084fc',
    icon: /** @type {import('./map-icons.js').PoiIconId} */ ('poi-mural'),
  },
  {
    key: 'recreation',
    label: 'Recreation',
    color: '#f59e0b',
    icon: /** @type {import('./map-icons.js').PoiIconId} */ ('poi-golf'),
  },
]);

/** @type {Readonly<Record<string, string>>} */
export const LANDMARK_CATEGORY_COLORS = Object.freeze({
  native_waink_landmarks: '#38bdf8',
  challenge_skyscrapers: '#38bdf8',
  native_waink_curiosities: '#34d399',
  native_meditations: '#34d399',
  native_waink_sculptures: '#c084fc',
  native_1010_murals: '#c084fc',
  native_book_swaps: '#c084fc',
  native_golf_courses: '#f59e0b',
  native_minigolf_venues: '#f59e0b',
});

/**
 * @param {string | undefined | null} category
 * @returns {string}
 */
export function landmarkCategoryLabel(category) {
  if (!category) return 'Landmark';
  return LANDMARK_CATEGORY_LABELS[category] ?? 'Landmark';
}

/**
 * @param {string | undefined | null} category
 * @returns {string}
 */
export function landmarkCategoryColor(category) {
  if (!category) return '#38bdf8';
  return LANDMARK_CATEGORY_COLORS[category] ?? '#38bdf8';
}

/**
 * Classify a region marker into display tier:
 * 0 = Leonida state, 1 = major, 2 = regional, 3 = neighborhood.
 * @param {import('./client.js').MapRegionMarker} marker
 * @returns {0 | 1 | 2 | 3}
 */
export function regionTier(marker) {
  if (
    marker.title === 'Leonida' ||
    (!marker.importance &&
      marker.minZoom <= 8 &&
      typeof marker.maxZoom === 'number' &&
      marker.maxZoom <= 9.5)
  ) {
    return 0;
  }
  if (marker.importance === 'major') return 1;
  if (marker.importance === 'regional') return 2;
  return 3;
}

/**
 * Flatten `regions.json` groups into a clean GeoJSON FeatureCollection for MapLibre symbols.
 * @param {Array<import('./client.js').MapRegionGroup> | null | undefined} groups
 * @returns {GeoJSON.FeatureCollection<GeoJSON.Point>}
 */
export function buildRegionsGeoJson(groups) {
  if (!Array.isArray(groups) || groups.length === 0) return EMPTY_POINT_FC;
  /** @type {Array<GeoJSON.Feature<GeoJSON.Point>>} */
  const features = [];
  for (const g of groups) {
    if (!g || !Array.isArray(g.markers)) continue;
    for (const m of g.markers) {
      if (!m || typeof m.title !== 'string' || !Number.isFinite(m.x) || !Number.isFinite(m.y)) {
        continue;
      }
      const tier = regionTier(m);
      const minZoom = Number.isFinite(m.minZoom)
        ? m.minZoom
        : tier === 0
          ? 8
          : tier === 1
            ? 8
            : tier === 2
              ? 10
              : 12;
      const maxZoom = typeof m.maxZoom === 'number' && Number.isFinite(m.maxZoom) ? m.maxZoom : 18;
      features.push({
        type: 'Feature',
        properties: {
          title: m.title,
          tier,
          minZoom,
          maxZoom,
        },
        geometry: {
          type: 'Point',
          coordinates: gameToLngLat(m.x, m.y),
        },
      });
    }
  }
  return features.length > 0 ? { type: 'FeatureCollection', features } : EMPTY_POINT_FC;
}

/**
 * Convert highway shields into a GeoJSON FeatureCollection for MapLibre symbols.
 * @param {Array<import('./client.js').MapHighwayShield> | null | undefined} shields
 * @returns {GeoJSON.FeatureCollection<GeoJSON.Point>}
 */
export function buildShieldsGeoJson(shields) {
  if (!Array.isArray(shields) || shields.length === 0) return EMPTY_POINT_FC;
  /** @type {Array<GeoJSON.Feature<GeoJSON.Point>>} */
  const features = [];
  for (const s of shields) {
    if (!s || typeof s.ref !== 'string' || !Number.isFinite(s.x) || !Number.isFinite(s.y)) continue;
    features.push({
      type: 'Feature',
      properties: {
        ref: s.ref,
        kind: typeof s.kind === 'string' ? s.kind : 'state',
      },
      geometry: {
        type: 'Point',
        coordinates: gameToLngLat(s.x, s.y),
      },
    });
  }
  return features.length > 0 ? { type: 'FeatureCollection', features } : EMPTY_POINT_FC;
}

/**
 * Convert curated scenic landmarks into a GeoJSON FeatureCollection.
 * @param {Array<import('./client.js').MapLandmark> | null | undefined} landmarks
 * @returns {GeoJSON.FeatureCollection<GeoJSON.Point>}
 */
export function buildLandmarksGeoJson(landmarks) {
  if (!Array.isArray(landmarks) || landmarks.length === 0) return EMPTY_POINT_FC;
  /** @type {Array<GeoJSON.Feature<GeoJSON.Point>>} */
  const features = [];
  for (const lm of landmarks) {
    if (!lm || typeof lm.name !== 'string' || !Number.isFinite(lm.x) || !Number.isFinite(lm.y)) {
      continue;
    }
    features.push({
      type: 'Feature',
      properties: {
        id: lm.id,
        name: lm.name,
        mapLabel: lm.name.length > 36 ? '' : lm.name,
        category: lm.category,
        icon: landmarkIconId(lm.category),
        x: lm.x,
        y: lm.y,
        z: Number.isFinite(lm.z) ? lm.z : 0,
        screenshot: typeof lm.screenshot === 'string' ? lm.screenshot : '',
      },
      geometry: {
        type: 'Point',
        coordinates: gameToLngLat(lm.x, lm.y),
      },
    });
  }
  return features.length > 0 ? { type: 'FeatureCollection', features } : EMPTY_POINT_FC;
}

/**
 * Flatten `regions.json` groups to `tier <= 2` markers for SVG fallback labels.
 * @param {Array<import('./client.js').MapRegionGroup> | null | undefined} groups
 * @returns {Array<{ title: string; x: number; y: number; tier: 0 | 1 | 2 }>}
 */
export function extractSvgRegionLabels(groups) {
  if (!Array.isArray(groups) || groups.length === 0) return [];
  /** @type {Array<{ title: string; x: number; y: number; tier: 0 | 1 | 2 }>} */
  const out = [];
  for (const g of groups) {
    if (!g || !Array.isArray(g.markers)) continue;
    for (const m of g.markers) {
      if (!m || typeof m.title !== 'string' || !Number.isFinite(m.x) || !Number.isFinite(m.y)) {
        continue;
      }
      const tier = regionTier(m);
      if (tier <= 2) {
        out.push({ title: m.title, x: m.x, y: m.y, tier: /** @type {0 | 1 | 2} */ (tier) });
      }
    }
  }
  return out;
}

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
 * Convert GTA VI `GET_ENTITY_HEADING` (radians CCW from North: 0=N, π/2=W, π=S, 3π/2=E)
 * to MapLibre GL JS camera `bearing` (degrees CW from North so player's forward faces UP).
 * @param {number} gtaHeadingRad
 * @returns {number}
 */
export function gtaHeadingToBearing(gtaHeadingRad) {
  if (!Number.isFinite(gtaHeadingRad)) return 0;
  const deg = (gtaHeadingRad * 180) / Math.PI;
  return ((-deg % 360) + 360) % 360;
}

/**
 * Shared MapLibre symbol layer for unobtrusive directional chevrons along a route line.
 * Coordinates must be ordered in effective travel direction (reversed when `reverse` is true).
 * @param {string} id
 * @param {string} source
 * @param {'night' | 'day'} theme
 * @returns {import('maplibre-gl').SymbolLayerSpecification}
 */
export function buildRouteArrowLayer(id, source, theme) {
  return {
    id,
    type: 'symbol',
    source,
    layout: {
      'symbol-placement': 'line',
      'symbol-spacing': 120,
      'icon-image': theme === 'day' ? 'route-dir-arrow-day' : 'route-dir-arrow-dark',
      'icon-size': ['interpolate', ['linear'], ['zoom'], 9, 0.55, 12, 0.72, 15, 0.85],
      'icon-rotation-alignment': 'map',
      'icon-pitch-alignment': 'map',
      'icon-keep-upright': false,
      'icon-allow-overlap': false,
      'icon-ignore-placement': true,
    },
    paint: {
      'icon-opacity': 0.75,
    },
  };
}

/**
 * Sample evenly-spaced directional arrow markers along a route polyline in SVG Y-inverted space.
 * Angles are in degrees CW from `+x` (right) matching a `>` chevron glyph.
 * @param {Array<{ x: number; y: number }>} points
 * @param {number} spacingWorld
 * @param {number} [maxCount]
 * @returns {Array<{ x: number; y: number; angleDeg: number }>}
 */
export function sampleRouteArrows(points, spacingWorld, maxCount = 60) {
  if (!Array.isArray(points) || points.length < 2 || !Number.isFinite(spacingWorld)) {
    return [];
  }
  const step = Math.max(1e-3, spacingWorld);
  let totalLen = 0;
  for (let i = 0; i < points.length - 1; i += 1) {
    totalLen += Math.hypot(points[i + 1].x - points[i].x, points[i + 1].y - points[i].y);
  }
  if (!(totalLen > 1e-3)) return [];

  /** @type {Array<{ x: number; y: number; angleDeg: number }>} */
  const out = [];
  const effectiveStep = Math.max(step, totalLen / Math.max(1, maxCount));
  let nextDist = totalLen < step * 1.1 ? totalLen * 0.5 : effectiveStep * 0.5;
  let accum = 0;

  for (let i = 0; i < points.length - 1 && out.length < maxCount; i += 1) {
    const a = points[i];
    const b = points[i + 1];
    const dx = b.x - a.x;
    const dy = b.y - a.y;
    const segLen = Math.hypot(dx, dy);
    if (segLen <= 1e-6) continue;
    const angleDeg = (Math.atan2(-dy, dx) * 180) / Math.PI;
    while (nextDist <= accum + segLen && out.length < maxCount) {
      const t = (nextDist - accum) / segLen;
      out.push({
        x: a.x + dx * t,
        y: a.y + dy * t,
        angleDeg,
      });
      nextDist += effectiveStep;
    }
    accum += segLen;
  }
  return out;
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
