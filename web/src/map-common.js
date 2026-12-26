import * as maplibregl from 'maplibre-gl';
import { Protocol } from 'pmtiles';
import { highwayShieldIconId, landmarkIconId } from './map-icons.js';
import { gradeColor } from './telemetry-format.js';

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
 * Strip route prefix (`I-`, `US-`, `SR-`, `CR-`) for rendering inside a shield sprite.
 * @param {string} ref
 * @returns {string}
 */
export function shieldDisplayNumber(ref) {
  const trimmed = ref.trim();
  const stripped = trimmed.replace(/^(?:I|US|SR|CR)-/i, '');
  return stripped || trimmed;
}

/**
 * Shared MapLibre symbol layer for highway shields (`I-97`, `US-35`, `SR-1A`, `CR-62`, toll `SR-1A`).
 * Pairs 2× Canvas2D sprites from `registerHighwayShieldIcons` with `icon-text-fit: 'both'`.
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
    minzoom: 9.5,
    maxzoom: 15.5,
    layout: {
      'icon-image': [
        'match',
        ['get', 'kind'],
        'interstate',
        highwayShieldIconId('interstate', theme),
        'us',
        highwayShieldIconId('us', theme),
        'state',
        highwayShieldIconId('state', theme),
        'county',
        highwayShieldIconId('county', theme),
        'toll',
        highwayShieldIconId('toll', theme),
        highwayShieldIconId('state', theme),
      ],
      'icon-text-fit': 'both',
      'icon-text-fit-padding': subtle ? [0.5, 1.5, 0.5, 1.5] : [1, 2, 1, 2],
      'icon-padding': 4,
      'icon-allow-overlap': false,
      'text-field': ['get', 'shieldNum'],
      'text-font': [MAP_FONT_BOLD],
      'text-size': subtle ? 8.5 : 9.5,
      'text-letter-spacing': 0.01,
      'text-anchor': 'center',
      'text-allow-overlap': false,
      'symbol-sort-key': [
        'match',
        ['get', 'kind'],
        'interstate',
        0,
        'us',
        1,
        'toll',
        2,
        'state',
        3,
        4,
      ],
    },
    paint: {
      'icon-opacity': subtle ? 0.78 : 0.94,
      'text-opacity': subtle ? 0.78 : 0.96,
      'text-color': isDay
        ? ['match', ['get', 'kind'], 'us', '#0f172a', 'state', '#0f172a', '#f8fafc']
        : ['match', ['get', 'kind'], 'us', '#0f172a', '#f8fafc'],
    },
  };
}

/**
 * Shared MapLibre layers for curated scenic landmarks (`scenic-landmarks` source).
 * Reused by both `#routes` and `#ride` minimap so styling stays in one place.
 * @param {'night' | 'day'} theme
 * @param {{ subtle?: boolean; visible?: boolean; includeSelection?: boolean }} [opts]
 * @returns {Array<import('maplibre-gl').CircleLayerSpecification | import('maplibre-gl').SymbolLayerSpecification>}
 */
export function buildLandmarkLayers(theme, opts = {}) {
  const isDay = theme === 'day';
  const subtle = Boolean(opts.subtle);
  const visibility = opts.visible ? 'visible' : 'none';
  const includeSelection = opts.includeSelection !== false;
  /** @type {Array<import('maplibre-gl').CircleLayerSpecification | import('maplibre-gl').SymbolLayerSpecification>} */
  const layers = [];
  if (includeSelection) {
    layers.push({
      id: 'landmarks-selected',
      type: 'circle',
      source: 'scenic-landmarks',
      minzoom: 9.5,
      filter: ['==', ['get', 'id'], ''],
      layout: { visibility },
      paint: {
        'circle-radius': ['interpolate', ['linear'], ['zoom'], 9.5, 14, 12, 17, 14.5, 19.5],
        'circle-color': isDay ? 'rgba(248, 250, 252, 0.32)' : 'rgba(56, 189, 248, 0.2)',
        'circle-stroke-width': 2.5,
        'circle-stroke-color': isDay ? '#0f172a' : '#f8fafc',
      },
    });
  }
  layers.push(
    {
      id: 'landmarks-layer',
      type: 'symbol',
      source: 'scenic-landmarks',
      minzoom: 9.5,
      layout: {
        visibility,
        'icon-image': ['get', 'icon'],
        'icon-size': subtle
          ? ['interpolate', ['linear'], ['zoom'], 9.5, 0.58, 12, 0.72, 14.5, 0.82]
          : ['interpolate', ['linear'], ['zoom'], 9.5, 0.72, 12, 0.92, 14.5, 1.05],
        'icon-padding': 2,
        'icon-allow-overlap': false,
        'symbol-sort-key': [
          'match',
          ['get', 'category'],
          'native_waink_landmarks',
          0,
          'challenge_skyscrapers',
          1,
          'native_waink_curiosities',
          2,
          'native_golf_courses',
          3,
          'native_meditations',
          4,
          'native_waink_sculptures',
          5,
          'native_1010_murals',
          6,
          'native_book_swaps',
          7,
          'native_minigolf_venues',
          8,
          9,
        ],
      },
      paint: {
        'icon-opacity': subtle ? 0.78 : 1,
      },
    },
    {
      id: 'landmarks-labels',
      type: 'symbol',
      source: 'scenic-landmarks',
      minzoom: 13,
      layout: {
        visibility,
        'text-field': ['get', 'mapLabel'],
        'text-font': [MAP_FONT_REGULAR],
        'text-size': subtle ? 10.5 : 11,
        'text-optional': true,
        'text-anchor': 'top',
        'text-offset': [0, subtle ? 1.2 : 1.35],
        'text-padding': 4,
        'text-max-width': 10,
      },
      paint: {
        'text-color': isDay ? '#1e293b' : subtle ? '#cbd5e1' : '#e2e8f0',
        'text-opacity': subtle ? 0.78 : 1,
        'text-halo-color': isDay ? 'rgba(244, 241, 234, 0.92)' : 'rgba(10, 14, 20, 0.92)',
        'text-halo-width': 1.4,
      },
    },
  );
  return layers;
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
        shieldNum: shieldDisplayNumber(s.ref),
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

export function isWebGLAvailable() {
  try {
    const canvas = document.createElement('canvas');
    const gl = canvas.getContext('webgl2') || canvas.getContext('webgl');
    if (!gl) return false;
    gl.getExtension('WEBGL_lose_context')?.loseContext();
    return true;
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

/**
 * Build a GeoJSON FeatureCollection of contiguous grade-colored LineString runs.
 * Consecutive segments with the same `gradeColor(gradePct)` share a single feature.
 * @param {Array<{ x: number; y: number; z?: number | null }>} points
 * @returns {GeoJSON.FeatureCollection<GeoJSON.LineString>}
 */
export function pointsToGradeLineFc(points) {
  if (!Array.isArray(points) || points.length < 2) {
    return EMPTY_LINE_FC;
  }
  const lngLatPts = points.map((p) => gameToLngLat(p.x, p.y));
  /** @param {number} i */
  const segColor = (i) => {
    const a = points[i];
    const b = points[i + 1];
    const dd = Math.hypot(b.x - a.x, b.y - a.y);
    const za = typeof a.z === 'number' && Number.isFinite(a.z) ? a.z : 0;
    const zb = typeof b.z === 'number' && Number.isFinite(b.z) ? b.z : 0;
    const gradePct = dd > 1e-3 ? ((zb - za) / dd) * 100 : 0;
    return gradeColor(gradePct);
  };

  /** @type {Array<GeoJSON.Feature<GeoJSON.LineString>>} */
  const features = [];
  let runColor = segColor(0);
  /** @type {Array<[number, number]>} */
  let runCoords = [lngLatPts[0], lngLatPts[1]];

  for (let i = 1; i < points.length - 1; i += 1) {
    const nextColor = segColor(i);
    if (nextColor === runColor) {
      runCoords.push(lngLatPts[i + 1]);
    } else {
      features.push({
        type: 'Feature',
        properties: { color: runColor },
        geometry: { type: 'LineString', coordinates: runCoords },
      });
      runColor = nextColor;
      runCoords = [lngLatPts[i], lngLatPts[i + 1]];
    }
  }
  features.push({
    type: 'Feature',
    properties: { color: runColor },
    geometry: { type: 'LineString', coordinates: runCoords },
  });
  return { type: 'FeatureCollection', features };
}
