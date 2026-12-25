/**
 * MapLibre GL JS host controller for `#routes`:
 * - Style builder dynamically consuming `mapConfig.tile_versions` with `v4` fallback.
 * - In-place DOM marker diffing keyed by control-point id (no destroy/recreate churn).
 * - Cached 5-class roads overlay GeoJSON layer.
 * - Explicit `MapEngineState` (`'maplibre' | 'svg-fallback'`) and
 *   `RoadsOverlayState` (`'hidden' | 'loading' | 'ready' | 'error'`).
 *
 * Invariant: never call `ev.stopPropagation()` on `mousedown` or `touchstart` for
 * `.map-anchor-pin` (only on `click`), or MapLibre's draggable Marker listeners break.
 */

import * as maplibregl from 'maplibre-gl';
import {
  EMPTY_LINE_FC,
  EMPTY_POINT_FC,
  INITIAL_CENTER,
  INITIAL_ZOOM,
  MAP_FONT_REGULAR,
  MAP_GLYPHS_URL,
  MAP_MAX_BOUNDS,
  buildLandmarksGeoJson,
  buildRegionSymbolLayers,
  buildRegionsGeoJson,
  buildRouteArrowLayer,
  buildShieldSymbolLayer,
  buildShieldsGeoJson,
  ensurePmtilesProtocol,
  gameToLngLat,
  gtaHeadingToBearing,
  lngLatToGame,
  pointsToLineFc,
  prefersReducedMotion,
} from './map-common.js';
import { registerMapPoiIcons, registerRouteArrowIcons } from './map-icons.js';
import {
  SHAPE_DRAG_THRESHOLD_PX,
  canAppendOnClick,
  canShowLineHover,
  commitInteraction,
  expireCooldown,
  moveAnchorDrag,
  moveLegShape,
  startAnchorDrag,
  startLegShape,
} from './route-interaction.js';
import { buildRoadsGeoJson, surfaceClassByKey } from './route-model.js';

/**
 * @typedef {'maplibre' | 'svg-fallback'} MapEngineState
 * @typedef {'hidden' | 'loading' | 'ready' | 'error'} RoadsOverlayState
 * @typedef {import('./client.js').MapHighwayShield} MapHighwayShield
 * @typedef {import('./client.js').MapLandmark} MapLandmark
 * @typedef {import('./client.js').MapRegionGroup} MapRegionGroup
 * @typedef {import('./client.js').MapRoadsPayload} MapRoadsPayload
 * @typedef {import('./client.js').MapTileVersions} MapTileVersions
 * @typedef {import('./client.js').RoutePoint} RoutePoint
 * @typedef {import('./client.js').UiSnapshot} UiSnapshot
 * @typedef {import('./route-interaction.js').MapInteraction} MapInteraction
 * @typedef {import('./route-model.js').DisplayControlPoint} DisplayControlPoint
 * @typedef {import('./route-model.js').RouteView} RouteView
 * @typedef {import('./route-model.js').RouteViewMode} RouteViewMode
 * @typedef {import('./route-model.js').SurfaceClassKey} SurfaceClassKey
 */

/**
 * @typedef {{
 *   key: SurfaceClassKey;
 *   label: string;
 *   colorNight: string;
 *   colorDay: string;
 *   opacityNight: number;
 *   opacityDay: number;
 *   opacityNightZoomed?: number;
 *   opacityDayZoomed?: number;
 *   widthMin: number;
 *   widthMax: number;
 *   dash: number[] | null;
 *   svgDash: string | null;
 * }} RoadLayerSpec
 */

/**
 * @typedef {{
 *   id: string;
 *   index: number;
 *   marker: import('maplibre-gl').Marker;
 *   el: HTMLElement;
 *   inner: HTMLElement;
 * }} AnchorMarkerEntry
 */

/**
 * @typedef {{
 *   getTheme: () => 'night' | 'day';
 *   getTileVersions: () => MapTileVersions | undefined;
 *   getViewMode: () => RouteViewMode;
 *   getRouteView: () => RouteView;
 *   getControlPointCount: () => number;
 *   getReverseRoute: () => boolean;
 *   getFocusedAnchorIdx: () => number | null;
 *   getHoveredAnchorIdx: () => number | null;
 *   getInteraction: () => MapInteraction;
 *   setInteraction: (next: MapInteraction) => void;
 *   transitionInteraction: (next: MapInteraction) => void;
 *   cancelInteraction: () => void;
 *   findClosestLeg: (gx: number, gy: number) => { insertIndex: number; prev: DisplayControlPoint; next: DisplayControlPoint | null; closestX: number; closestY: number; distSq: number } | null;
 *   neighborAnchors: (index: number) => { prev: DisplayControlPoint | null; next: DisplayControlPoint | null };
 *   rubberBandPts: (prev: { x: number; y: number; z?: number | null } | null, x: number, y: number, next: { x: number; y: number; z?: number | null } | null) => RoutePoint[];
 *   onAppendAnchor: (x: number, y: number) => void;
 *   onInsertAnchor: (index: number, x: number, y: number) => boolean;
 *   onMoveAnchor: (index: number, x: number, y: number) => boolean;
 *   onFocusAnchor: (idx: number) => void;
 *   onHoverAnchor: (idx: number | null) => void;
 *   onSelectLandmark: (landmark: MapLandmark, point: { x: number; y: number }) => void;
 *   onDismissLandmark: () => void;
 *   onClearMarkersDirty: () => void;
 *   onAutoFrameLock: () => void;
 *   onUserPan?: () => void;
 *   getInitialCamera?: () => { x: number; y: number; z: number } | null;
 *   onCameraSettled?: (cam: { x: number; y: number; z: number }) => void;
 *   onRouteHoverPoint?: (gx: number | null, gy: number | null) => void;
 *   onStyleLoaded: () => void;
 *   onFallbackToSvg: () => void;
 * }} RoutesMapLibreCallbacks
 */

export const ANCHOR_CLUSTER_THRESHOLD = 12;
const DOT_DRAG_THRESHOLD_PX = 4;

/** @type {GeoJSON.FeatureCollection<GeoJSON.MultiLineString>} */
const EMPTY_MULTI_LINE_FC = { type: 'FeatureCollection', features: [] };

/** @param {SurfaceClassKey} key @param {Omit<RoadLayerSpec, 'key' | 'label' | 'colorNight' | 'colorDay'>} spec @returns {RoadLayerSpec} */
function roadSpec(key, spec) {
  const meta = surfaceClassByKey(key);
  return {
    key,
    label: meta.label,
    colorNight: meta.color,
    colorDay: meta.colorDay,
    ...spec,
  };
}

/**
 * @param {RoadLayerSpec} spec
 * @param {'night' | 'day'} theme
 * @returns {string}
 */
export function roadColorForTheme(spec, theme) {
  return theme === 'day' ? spec.colorDay : spec.colorNight;
}

/** Draw order (bottom to top) so prominent road classes sit above base paved roads. @type {readonly RoadLayerSpec[]} */
export const ROAD_LAYER_SPECS = Object.freeze([
  roadSpec('rail', {
    opacityNight: 0.5,
    opacityDay: 0.65,
    widthMin: 0.9,
    widthMax: 1.6,
    dash: [1, 2],
    svgDash: '4 7',
  }),
  roadSpec('paved', {
    opacityNight: 0.35,
    opacityDay: 0.58,
    opacityNightZoomed: 0.45,
    opacityDayZoomed: 0.7,
    widthMin: 1.0,
    widthMax: 2.2,
    dash: null,
    svgDash: null,
  }),
  roadSpec('dirt', {
    opacityNight: 0.84,
    opacityDay: 0.92,
    widthMin: 1.3,
    widthMax: 2.6,
    dash: [3, 2],
    svgDash: '10 6',
  }),
  roadSpec('tunnel', {
    opacityNight: 0.82,
    opacityDay: 0.88,
    widthMin: 1.5,
    widthMax: 2.8,
    dash: [2, 2],
    svgDash: '6 6',
  }),
  roadSpec('highway', {
    opacityNight: 0.85,
    opacityDay: 0.92,
    widthMin: 1.8,
    widthMax: 3.4,
    dash: null,
    svgDash: null,
  }),
]);

/** Legend display order: Highway, Paved, Dirt, Tunnel, Rail. @type {readonly RoadLayerSpec[]} */
export const ROAD_LEGEND_ITEMS = Object.freeze(
  ['highway', 'paved', 'dirt', 'tunnel', 'rail']
    .map((key) => ROAD_LAYER_SPECS.find((s) => s.key === key))
    .filter((s) => s !== undefined),
);

/**
 * @param {RoadLayerSpec} spec
 * @param {'night' | 'day'} theme
 * @returns {import('maplibre-gl').DataDrivenPropertyValueSpecification<number>}
 */
export function roadOpacityPaint(spec, theme) {
  const low = theme === 'day' ? spec.opacityDay : spec.opacityNight;
  const high = theme === 'day' ? spec.opacityDayZoomed : spec.opacityNightZoomed;
  if (typeof high === 'number') {
    return ['interpolate', ['linear'], ['zoom'], 10, low, 13, high];
  }
  return low;
}

/**
 * Resolve the PMTiles URL for `theme` from `mapConfig.tile_versions`, falling back to `v4`.
 * @param {'night' | 'day'} theme
 * @param {MapTileVersions | undefined} tileVersions
 * @returns {string}
 */
export function resolveTileUrl(theme, tileVersions) {
  const latest =
    typeof tileVersions?.latest === 'string' && tileVersions.latest.trim()
      ? tileVersions.latest.trim()
      : 'v4';
  const versions = tileVersions?.versions;
  const raw = versions && typeof versions === 'object' ? versions[latest]?.[theme] : undefined;
  if (typeof raw === 'string' && raw.trim()) {
    const trimmed = raw.trim();
    return trimmed.startsWith('pmtiles://') ? trimmed : `pmtiles://${trimmed}`;
  }
  const file = theme === 'day' ? `day_${latest}.pmtiles` : `night_${latest}.pmtiles`;
  return `pmtiles://https://map-tiles.b-cdn.net/assets/gtavi/${file}`;
}

/**
 * @param {'night' | 'day'} theme
 * @param {MapTileVersions | undefined} [tileVersions]
 * @returns {import('maplibre-gl').StyleSpecification}
 */
export function buildMapStyle(theme, tileVersions) {
  const isDay = theme === 'day';
  return {
    version: 8,
    glyphs: MAP_GLYPHS_URL,
    sources: {
      leonida: {
        type: 'raster',
        url: resolveTileUrl(theme, tileVersions),
        tileSize: 256,
        minzoom: 8,
        maxzoom: 16,
      },
      'road-graph-overlay': {
        type: 'geojson',
        data: EMPTY_MULTI_LINE_FC,
      },
      'region-labels': {
        type: 'geojson',
        data: EMPTY_POINT_FC,
      },
      'highway-shields': {
        type: 'geojson',
        data: EMPTY_POINT_FC,
      },
      'scenic-landmarks': {
        type: 'geojson',
        data: EMPTY_POINT_FC,
      },
      'ride-trail': {
        type: 'geojson',
        data: EMPTY_LINE_FC,
      },
      'active-route-line': {
        type: 'geojson',
        data: EMPTY_LINE_FC,
      },
      'route-line': {
        type: 'geojson',
        data: EMPTY_LINE_FC,
      },
      'route-rubberband': {
        type: 'geojson',
        data: EMPTY_LINE_FC,
      },
      'route-zoom-highlight': {
        type: 'geojson',
        data: EMPTY_LINE_FC,
      },
      'route-anchors-dots': {
        type: 'geojson',
        data: EMPTY_POINT_FC,
      },
      'route-hover-cursor': {
        type: 'geojson',
        data: EMPTY_POINT_FC,
      },
    },
    layers: [
      {
        id: 'bg',
        type: 'background',
        paint: { 'background-color': theme === 'day' ? '#122030' : '#0a0e14' },
      },
      {
        id: 'leonida-tiles',
        type: 'raster',
        source: 'leonida',
        paint: { 'raster-fade-duration': 150 },
      },
      ...ROAD_LAYER_SPECS.map((spec) => ({
        id: `road-graph-${spec.key}`,
        type: /** @type {'line'} */ ('line'),
        source: 'road-graph-overlay',
        filter: /** @type {import('maplibre-gl').FilterSpecification} */ ([
          '==',
          ['get', 'class'],
          spec.key,
        ]),
        layout: /** @type {import('maplibre-gl').LineLayerSpecification['layout']} */ ({
          visibility: 'none',
          'line-cap': 'round',
          'line-join': 'round',
        }),
        paint: /** @type {import('maplibre-gl').LineLayerSpecification['paint']} */ ({
          'line-color': roadColorForTheme(spec, theme),
          'line-opacity': roadOpacityPaint(spec, theme),
          'line-width': ['interpolate', ['linear'], ['zoom'], 8, spec.widthMin, 15, spec.widthMax],
          ...(spec.dash ? { 'line-dasharray': spec.dash } : {}),
        }),
      })),
      ...buildRegionSymbolLayers(theme),
      buildShieldSymbolLayer(theme),
      {
        id: 'landmarks-selected',
        type: 'circle',
        source: 'scenic-landmarks',
        minzoom: 9.5,
        filter: ['==', ['get', 'id'], ''],
        layout: {
          visibility: 'none',
        },
        paint: {
          'circle-radius': ['interpolate', ['linear'], ['zoom'], 9.5, 14, 12, 17, 14.5, 19.5],
          'circle-color': isDay ? 'rgba(248, 250, 252, 0.32)' : 'rgba(56, 189, 248, 0.2)',
          'circle-stroke-width': 2.5,
          'circle-stroke-color': isDay ? '#0f172a' : '#f8fafc',
        },
      },
      {
        id: 'landmarks-layer',
        type: 'symbol',
        source: 'scenic-landmarks',
        minzoom: 9.5,
        layout: {
          visibility: 'none',
          'icon-image': ['get', 'icon'],
          'icon-size': ['interpolate', ['linear'], ['zoom'], 9.5, 0.72, 12, 0.92, 14.5, 1.05],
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
      },
      {
        id: 'landmarks-labels',
        type: 'symbol',
        source: 'scenic-landmarks',
        minzoom: 13,
        layout: {
          visibility: 'none',
          'text-field': ['get', 'mapLabel'],
          'text-font': [MAP_FONT_REGULAR],
          'text-size': 11,
          'text-optional': true,
          'text-anchor': 'top',
          'text-offset': [0, 1.35],
          'text-padding': 4,
          'text-max-width': 10,
        },
        paint: {
          'text-color': isDay ? '#1e293b' : '#e2e8f0',
          'text-halo-color': isDay ? 'rgba(244, 241, 234, 0.92)' : 'rgba(10, 14, 20, 0.92)',
          'text-halo-width': 1.4,
        },
      },
      {
        id: 'active-route-casing',
        type: 'line',
        source: 'active-route-line',
        layout: { 'line-cap': 'round', 'line-join': 'round' },
        paint: {
          'line-color': '#0a0e14',
          'line-width': 7,
          'line-opacity': 0.85,
        },
      },
      {
        id: 'active-route-stroke',
        type: 'line',
        source: 'active-route-line',
        layout: { 'line-cap': 'round', 'line-join': 'round' },
        paint: {
          'line-color': isDay ? '#0284c7' : '#38bdf8',
          'line-width': 3.5,
          'line-opacity': 0.94,
        },
      },
      {
        id: 'ride-trail-casing',
        type: 'line',
        source: 'ride-trail',
        layout: { 'line-cap': 'round', 'line-join': 'round' },
        paint: {
          'line-color': '#0b0f16',
          'line-width': 5,
          'line-opacity': 0.65,
        },
      },
      {
        id: 'ride-trail-stroke',
        type: 'line',
        source: 'ride-trail',
        layout: { 'line-cap': 'round', 'line-join': 'round' },
        paint: {
          'line-color': isDay ? '#c026d3' : '#e879f9',
          'line-width': 3,
          'line-opacity': 0.92,
        },
      },
      buildRouteArrowLayer('active-route-dir-arrows', 'active-route-line', theme),
      {
        id: 'active-route-hit',
        type: 'line',
        source: 'active-route-line',
        layout: { 'line-cap': 'round', 'line-join': 'round' },
        paint: {
          'line-color': isDay ? '#0284c7' : '#38bdf8',
          'line-width': 18,
          'line-opacity': 0.01,
        },
      },
      {
        id: 'route-casing',
        type: 'line',
        source: 'route-line',
        layout: { 'line-cap': 'round', 'line-join': 'round' },
        paint: {
          'line-color': isDay ? '#f8fafc' : '#0b0f16',
          'line-width': 7,
          'line-opacity': 0.86,
        },
      },
      {
        id: 'route-stroke',
        type: 'line',
        source: 'route-line',
        layout: { 'line-cap': 'round', 'line-join': 'round' },
        paint: {
          'line-color': isDay ? '#0f172a' : '#f8fafc',
          'line-width': 3.5,
          'line-opacity': 0.96,
        },
      },
      {
        id: 'route-zoom-highlight-casing',
        type: 'line',
        source: 'route-zoom-highlight',
        layout: { 'line-cap': 'round', 'line-join': 'round' },
        paint: {
          'line-color': isDay ? '#0f172a' : '#f8fafc',
          'line-width': 10,
          'line-opacity': 0.45,
        },
      },
      {
        id: 'route-zoom-highlight-stroke',
        type: 'line',
        source: 'route-zoom-highlight',
        layout: { 'line-cap': 'round', 'line-join': 'round' },
        paint: {
          'line-color': isDay ? '#0284c7' : '#38bdf8',
          'line-width': 5,
          'line-opacity': 0.96,
        },
      },
      buildRouteArrowLayer('route-dir-arrows', 'route-line', theme),
      {
        id: 'route-hit',
        type: 'line',
        source: 'route-line',
        layout: { 'line-cap': 'round', 'line-join': 'round' },
        paint: {
          'line-color': isDay ? '#0f172a' : '#f8fafc',
          'line-width': 18,
          'line-opacity': 0.01,
        },
      },
      {
        id: 'route-rubberband-line',
        type: 'line',
        source: 'route-rubberband',
        layout: { 'line-cap': 'round', 'line-join': 'round' },
        paint: {
          'line-color': '#f8fafc',
          'line-width': 2.5,
          'line-dasharray': [3, 3],
          'line-opacity': 0.92,
        },
      },
      {
        id: 'route-anchors-dots-layer',
        type: 'circle',
        source: 'route-anchors-dots',
        paint: {
          'circle-radius': [
            'interpolate',
            ['linear'],
            ['zoom'],
            8.5,
            2,
            10.5,
            3.2,
            12.5,
            4.5,
            14.5,
            6,
          ],
          'circle-color': isDay ? '#0f172a' : '#f8fafc',
          'circle-opacity': ['interpolate', ['linear'], ['zoom'], 8.5, 0.48, 11, 0.92],
          'circle-stroke-width': ['interpolate', ['linear'], ['zoom'], 9, 0.75, 13, 1.8],
          'circle-stroke-color': isDay ? '#f8fafc' : '#0b0f16',
          'circle-stroke-opacity': ['interpolate', ['linear'], ['zoom'], 8.5, 0.5, 11, 0.92],
        },
      },
      {
        id: 'route-anchors-dot-hover',
        type: 'circle',
        source: 'route-anchors-dots',
        filter: ['==', ['get', 'index'], -1],
        paint: {
          'circle-radius': ['interpolate', ['linear'], ['zoom'], 8.5, 4.5, 11.5, 6.5, 14.5, 8],
          'circle-color': isDay ? '#334155' : '#e2e8f0',
          'circle-opacity': 0.95,
          'circle-stroke-width': 2,
          'circle-stroke-color': isDay ? '#0f172a' : '#f8fafc',
        },
      },
      {
        id: 'route-hover-cursor-halo',
        type: 'circle',
        source: 'route-hover-cursor',
        paint: {
          'circle-radius': 10,
          'circle-color': isDay ? 'rgba(2, 132, 199, 0.24)' : 'rgba(56, 189, 248, 0.26)',
        },
      },
      {
        id: 'route-hover-cursor-dot',
        type: 'circle',
        source: 'route-hover-cursor',
        paint: {
          'circle-radius': 5,
          'circle-color': isDay ? '#0284c7' : '#38bdf8',
          'circle-stroke-width': 2,
          'circle-stroke-color': isDay ? '#0f172a' : '#f8fafc',
        },
      },
    ],
  };
}

export class RoutesMapLibreController {
  /** @type {RoutesMapLibreCallbacks} */
  #cb;
  /** @type {import('maplibre-gl').Map | null} */
  #map = null;
  /** @type {ResizeObserver | null} */
  #resizeObserver = null;
  /** @type {Map<string, AnchorMarkerEntry>} */
  #markerMap = new Map();
  /** @type {import('maplibre-gl').Marker | null} */
  #riderMarker = null;
  /** @type {'live' | 'last-known' | null} */
  #riderMarkerMode = null;
  /** @type {HTMLElement | null} */
  #riderChevronEl = null;
  /** @type {import('maplibre-gl').Marker | null} */
  #lineHoverMarker = null;
  /** @type {GeoJSON.FeatureCollection<GeoJSON.MultiLineString> | null} */
  #roadsGeoJson = null;
  /** @type {MapRoadsPayload | null} */
  #roadsGeoJsonSource = null;
  /** @type {GeoJSON.FeatureCollection<GeoJSON.Point>} */
  #regionsGeoJson = EMPTY_POINT_FC;
  /** @type {MapRegionGroup[] | null} */
  #regionsGeoJsonSource = null;
  /** @type {GeoJSON.FeatureCollection<GeoJSON.Point>} */
  #shieldsGeoJson = EMPTY_POINT_FC;
  /** @type {MapHighwayShield[] | null} */
  #shieldsGeoJsonSource = null;
  /** @type {GeoJSON.FeatureCollection<GeoJSON.Point>} */
  #landmarksGeoJson = EMPTY_POINT_FC;
  /** @type {MapLandmark[] | null} */
  #landmarksGeoJsonSource = null;
  /** @type {string | null} */
  #appliedTileUrl = null;
  /** @type {((ev: import('maplibre-gl').MapMouseEvent) => void) | null} */
  #onMapLineMove = null;
  /** @type {(() => void) | null} */
  #onMapLineUp = null;
  /** @type {((ev: import('maplibre-gl').MapTouchEvent) => void) | null} */
  #onMapLineTouchMove = null;
  /** @type {(() => void) | null} */
  #onMapLineTouchEnd = null;
  /** @type {(() => void) | null} */
  #onMapLineTouchCancel = null;
  /** @type {((ev: MouseEvent) => void) | null} */
  #onDotDragMove = null;
  /** @type {((ev: MouseEvent) => void) | null} */
  #onDotDragUp = null;
  /** @type {Array<GeoJSON.Feature<GeoJSON.Point>>} */
  #currentDotFeatures = [];
  #suppressNextDotClick = false;
  #styleReady = false;
  #tileLoaded = false;
  #landmarksAllowOverlap = false;
  #programmaticMove = false;

  /** @param {RoutesMapLibreCallbacks} callbacks */
  constructor(callbacks) {
    this.#cb = callbacks;
  }

  get mounted() {
    return this.#map !== null;
  }

  get styleReady() {
    return this.#styleReady;
  }

  /** @param {HTMLElement} container */
  init(container) {
    if (this.#map) return;
    try {
      ensurePmtilesProtocol();
      const theme = this.#cb.getTheme();
      const tileVersions = this.#cb.getTileVersions();
      this.#appliedTileUrl = resolveTileUrl(theme, tileVersions);
      const initialCam = this.#cb.getInitialCamera?.() ?? null;
      const map = new maplibregl.Map({
        container,
        style: buildMapStyle(theme, tileVersions),
        center: initialCam ? gameToLngLat(initialCam.x, initialCam.y) : INITIAL_CENTER,
        zoom: initialCam ? initialCam.z : INITIAL_ZOOM,
        minZoom: 8,
        maxZoom: 16,
        maxBounds: MAP_MAX_BOUNDS,
        attributionControl: false,
        dragRotate: false,
        pitchWithRotate: false,
      });

      map.on('style.load', () => {
        this.#styleReady = true;
        this.#landmarksAllowOverlap = false;
        registerMapPoiIcons(map);
        registerRouteArrowIcons(map);
        this.#syncLandmarksOverlap(map);
        this.#cb.onStyleLoaded();
      });

      map.on('zoom', () => {
        this.#syncLandmarksOverlap(map);
      });

      map.on('dragstart', (ev) => {
        this.#cb.onAutoFrameLock();
        this.#cb.onDismissLandmark();
        if (ev?.originalEvent && !this.#programmaticMove) {
          this.#cb.onUserPan?.();
        }
      });

      map.on('zoomstart', (ev) => {
        if (ev?.originalEvent) {
          this.#cb.onAutoFrameLock();
          this.#cb.onDismissLandmark();
        }
      });

      map.on('moveend', () => {
        if (!this.#cb.onCameraSettled) return;
        const center = map.getCenter();
        const [gx, gy] = lngLatToGame(center.lng, center.lat);
        this.#cb.onCameraSettled({ x: gx, y: gy, z: map.getZoom() });
      });

      map.on('load', () => {
        map.resize();
      });

      map.on('sourcedata', (ev) => {
        if (ev.sourceId === 'leonida' && ev.isSourceLoaded) {
          this.#tileLoaded = true;
        }
      });

      map.on('error', (ev) => {
        const errMsg = String(ev?.error?.message ?? '');
        const isTileOrGlErr =
          !this.#tileLoaded || /webgl|gpu|context|pmtiles|failed to fetch|network/i.test(errMsg);
        if (isTileOrGlErr) {
          this.#cb.onFallbackToSvg();
        }
      });

      this.#bindRouteInteractionHandlers(map);
      this.#map = map;

      if (typeof ResizeObserver !== 'undefined') {
        this.#resizeObserver?.disconnect();
        this.#resizeObserver = new ResizeObserver(() => {
          this.#map?.resize();
        });
        this.#resizeObserver.observe(container);
      }
    } catch {
      this.#cb.onFallbackToSvg();
    }
  }

  /** @param {import('maplibre-gl').Map} map */
  #syncLandmarksOverlap(map) {
    if (!map.getLayer('landmarks-layer')) return;
    const allow = map.getZoom() >= 12.5;
    if (allow !== this.#landmarksAllowOverlap) {
      this.#landmarksAllowOverlap = allow;
      map.setLayoutProperty('landmarks-layer', 'icon-allow-overlap', allow);
    }
  }

  /**
   * @param {import('maplibre-gl').Map} map
   * @param {import('maplibre-gl').PointLike} point
   */
  #hasLandmarkHit(map, point) {
    return (
      Boolean(map.getLayer('landmarks-layer')) &&
      map.queryRenderedFeatures(point, { layers: ['landmarks-layer'] }).length > 0
    );
  }

  /** @param {import('maplibre-gl').Map} map */
  #bindRouteInteractionHandlers(map) {
    map.on('mouseenter', 'landmarks-layer', () => {
      if (this.#cb.getInteraction().kind !== 'shaping-leg') {
        map.getCanvas().style.cursor = 'pointer';
      }
    });

    map.on('mouseleave', 'landmarks-layer', () => {
      if (this.#cb.getInteraction().kind !== 'shaping-leg') {
        map.getCanvas().style.cursor = '';
      }
    });

    map.on('click', 'landmarks-layer', (ev) => {
      const feat = ev.features?.[0];
      const props = feat?.properties;
      if (!props || typeof props.name !== 'string') return;
      ev.originalEvent?.stopPropagation();
      /** @type {MapLandmark} */
      const landmark = {
        id: String(props.id ?? ''),
        name: String(props.name),
        category: String(props.category ?? 'native_waink_landmarks'),
        x: Number(props.x ?? 0),
        y: Number(props.y ?? 0),
        z: Number(props.z ?? 0),
        ...(typeof props.screenshot === 'string' && props.screenshot
          ? { screenshot: props.screenshot }
          : {}),
      };
      this.#cb.onSelectLandmark(landmark, { x: ev.point.x, y: ev.point.y });
    });

    map.on('mousemove', 'route-hit', (ev) => {
      if (
        this.#cb.getViewMode() !== 'edit' ||
        !canShowLineHover(this.#cb.getInteraction()) ||
        this.#cb.getControlPointCount() < 2 ||
        (ev.originalEvent?.target instanceof Element &&
          ev.originalEvent.target.closest('.map-anchor-pin')) ||
        this.#hasLandmarkHit(map, ev.point) ||
        (map.getLayer('route-anchors-dots-layer') &&
          map.queryRenderedFeatures(ev.point, { layers: ['route-anchors-dots-layer'] }).length > 0)
      ) {
        this.updateLineHoverMarker(null, false);
        this.#cb.onRouteHoverPoint?.(null, null);
        return;
      }
      const [gx, gy] = lngLatToGame(ev.lngLat.lng, ev.lngLat.lat);
      const leg = this.#cb.findClosestLeg(gx, gy);
      if (!leg) return;
      map.getCanvas().style.cursor = 'pointer';
      this.updateLineHoverMarker({ x: leg.closestX, y: leg.closestY }, false);
      this.#cb.onRouteHoverPoint?.(gx, gy);
    });

    map.on('mouseleave', 'route-hit', () => {
      if (this.#cb.getInteraction().kind === 'shaping-leg') return;
      map.getCanvas().style.cursor = '';
      this.updateLineHoverMarker(null, false);
      this.#cb.onRouteHoverPoint?.(null, null);
    });

    map.on('mousemove', 'active-route-hit', (ev) => {
      if (
        this.#cb.getViewMode() !== 'view' ||
        !canShowLineHover(this.#cb.getInteraction()) ||
        this.#hasLandmarkHit(map, ev.point)
      ) {
        this.#cb.onRouteHoverPoint?.(null, null);
        return;
      }
      const [gx, gy] = lngLatToGame(ev.lngLat.lng, ev.lngLat.lat);
      this.#cb.onRouteHoverPoint?.(gx, gy);
    });

    map.on('mouseleave', 'active-route-hit', () => {
      if (this.#cb.getViewMode() !== 'view') return;
      this.#cb.onRouteHoverPoint?.(null, null);
    });

    map.on('mousedown', 'route-hit', (ev) => {
      if (
        this.#cb.getViewMode() !== 'edit' ||
        ev.originalEvent.button !== 0 ||
        this.#cb.getControlPointCount() < 2 ||
        (ev.originalEvent.target instanceof Element &&
          ev.originalEvent.target.closest('.map-anchor-pin')) ||
        this.#hasLandmarkHit(map, ev.point) ||
        (map.getLayer('route-anchors-dots-layer') &&
          map.queryRenderedFeatures(ev.point, { layers: ['route-anchors-dots-layer'] }).length > 0)
      ) {
        return;
      }
      const [gx, gy] = lngLatToGame(ev.lngLat.lng, ev.lngLat.lat);
      const leg = this.#cb.findClosestLeg(gx, gy);
      if (!leg) return;

      const cur = this.#cb.getInteraction();
      const next = startLegShape(cur, {
        insertIndex: leg.insertIndex,
        prev: leg.prev,
        next: leg.next,
        startX: ev.originalEvent.clientX,
        startY: ev.originalEvent.clientY,
        x: leg.closestX,
        y: leg.closestY,
      });
      if (next === cur) return;

      ev.preventDefault();
      this.#cb.transitionInteraction(next);
      map.dragPan.disable();
      this.updateLineHoverMarker({ x: leg.closestX, y: leg.closestY }, false);

      this.#onMapLineMove = (moveEv) => {
        const active = this.#cb.getInteraction();
        if (active.kind !== 'shaping-leg') return;
        const moved =
          active.moved ||
          Math.hypot(
            moveEv.originalEvent.clientX - active.startX,
            moveEv.originalEvent.clientY - active.startY,
          ) >= SHAPE_DRAG_THRESHOLD_PX;
        if (!moved) return;
        const [mx, my] = lngLatToGame(moveEv.lngLat.lng, moveEv.lngLat.lat);
        const nextState = moveLegShape(active, { x: mx, y: my, moved: true });
        this.#cb.transitionInteraction(nextState);
        if (nextState.kind !== 'shaping-leg') return;
        map.getCanvas().style.cursor = 'grabbing';
        this.updateLineHoverMarker({ x: mx, y: my }, true);
        this.syncRubberBand(this.#cb.rubberBandPts(nextState.prev, mx, my, nextState.next));
      };

      this.#onMapLineUp = () => {
        const { state: committed, effect } = commitInteraction(
          this.#cb.getInteraction(),
          Date.now(),
        );
        if (effect.type === 'insert-anchor') {
          if (this.#cb.onInsertAnchor(effect.insertIndex, effect.x, effect.y)) {
            this.#cb.onClearMarkersDirty();
          }
        }
        this.#cb.transitionInteraction(committed);
      };

      map.on('mousemove', this.#onMapLineMove);
      window.addEventListener('mouseup', this.#onMapLineUp, { once: true });
    });

    map.on('mouseenter', 'route-anchors-dots-layer', (ev) => {
      if (this.#cb.getViewMode() !== 'edit') return;
      const idx = ev.features?.[0]?.properties?.index;
      if (typeof idx === 'number' && Number.isFinite(idx)) {
        const curKind = this.#cb.getInteraction().kind;
        if (curKind !== 'dragging-anchor' && curKind !== 'shaping-leg') {
          map.getCanvas().style.cursor = 'grab';
        }
        this.#cb.onHoverAnchor(idx);
      }
    });

    map.on('mouseleave', 'route-anchors-dots-layer', () => {
      const curKind = this.#cb.getInteraction().kind;
      if (curKind !== 'shaping-leg' && curKind !== 'dragging-anchor') {
        map.getCanvas().style.cursor = '';
      }
      if (curKind !== 'dragging-anchor') {
        this.#cb.onHoverAnchor(null);
      }
    });

    map.on('mousedown', 'route-anchors-dots-layer', (ev) => {
      if (
        this.#cb.getViewMode() !== 'edit' ||
        ev.originalEvent.button !== 0 ||
        (ev.originalEvent.target instanceof Element &&
          ev.originalEvent.target.closest('.map-anchor-pin'))
      ) {
        return;
      }
      const idx = ev.features?.[0]?.properties?.index;
      if (typeof idx !== 'number' || !Number.isFinite(idx)) return;

      const cur = expireCooldown(this.#cb.getInteraction(), Date.now());
      this.#cb.setInteraction(cur);
      const [startGx, startGy] = lngLatToGame(ev.lngLat.lng, ev.lngLat.lat);
      const { prev, next: nextAnchor } = this.#cb.neighborAnchors(idx);
      const next = startAnchorDrag(cur, {
        index: idx,
        startX: ev.originalEvent.clientX,
        startY: ev.originalEvent.clientY,
        x: startGx,
        y: startGy,
        prev,
        next: nextAnchor,
      });
      if (next === cur) return;

      ev.preventDefault();
      ev.originalEvent.stopPropagation();
      this.#suppressNextDotClick = false;
      this.#cb.transitionInteraction(next);
      map.dragPan.disable();
      this.updateLineHoverMarker(null, false);
      this.#cb.onRouteHoverPoint?.(null, null);
      let focusedDuringDrag = false;

      this.#onDotDragMove = (moveEv) => {
        const active = this.#cb.getInteraction();
        if (active.kind !== 'dragging-anchor' || active.index !== idx) return;
        const distPx = Math.hypot(moveEv.clientX - active.startX, moveEv.clientY - active.startY);
        if (!active.moved && distPx < DOT_DRAG_THRESHOLD_PX) return;

        const rect = map.getCanvas().getBoundingClientRect();
        const ll = map.unproject([moveEv.clientX - rect.left, moveEv.clientY - rect.top]);
        const [mx, my] = lngLatToGame(ll.lng, ll.lat);
        const nextState = moveAnchorDrag(active, { x: mx, y: my, moved: true });
        this.#cb.transitionInteraction(nextState);
        if (nextState.kind !== 'dragging-anchor') return;

        map.getCanvas().style.cursor = 'grabbing';
        if (!focusedDuringDrag) {
          focusedDuringDrag = true;
          this.#cb.onFocusAnchor(idx);
        }
        this.#updateDotFeaturePosition(idx, mx, my);
        this.syncRubberBand(this.#cb.rubberBandPts(nextState.prev, mx, my, nextState.next));
      };

      this.#onDotDragUp = () => {
        const active = this.#cb.getInteraction();
        if (active.kind !== 'dragging-anchor' || active.index !== idx) {
          this.cleanupLegShapeListeners();
          return;
        }
        const wasMoved = active.moved;
        if (wasMoved) {
          this.#suppressNextDotClick = true;
          const { state: committed, effect } = commitInteraction(active, Date.now());
          if (effect.type === 'move-anchor') {
            if (this.#cb.onMoveAnchor(effect.index, effect.x, effect.y)) {
              this.#cb.onClearMarkersDirty();
            }
          }
          this.#cb.onHoverAnchor(null);
          this.#cb.transitionInteraction(committed);
        } else {
          this.#suppressNextDotClick = true;
          this.#cb.cancelInteraction();
          this.#cb.onFocusAnchor(idx);
          this.#cb.onHoverAnchor(null);
        }
        this.cleanupLegShapeListeners();
      };

      window.addEventListener('mousemove', this.#onDotDragMove);
      window.addEventListener('mouseup', this.#onDotDragUp, { once: true });
    });

    map.on('click', 'route-anchors-dots-layer', (ev) => {
      if (this.#cb.getViewMode() !== 'edit') return;
      ev.originalEvent?.stopPropagation();
      if (this.#suppressNextDotClick) {
        this.#suppressNextDotClick = false;
        return;
      }
      const cooled = expireCooldown(this.#cb.getInteraction(), Date.now());
      this.#cb.setInteraction(cooled);
      if (!canAppendOnClick(cooled, Date.now())) return;
      const idx = ev.features?.[0]?.properties?.index;
      if (typeof idx === 'number' && Number.isFinite(idx)) {
        this.#cb.onFocusAnchor(idx);
        this.#cb.onHoverAnchor(null);
      }
    });

    map.on('touchstart', 'route-hit', (ev) => {
      const orig = ev.originalEvent;
      if (
        this.#cb.getViewMode() !== 'edit' ||
        orig.touches.length !== 1 ||
        this.#cb.getControlPointCount() < 2 ||
        (orig.target instanceof Element && orig.target.closest('.map-anchor-pin')) ||
        this.#hasLandmarkHit(map, ev.point) ||
        (map.getLayer('route-anchors-dots-layer') &&
          map.queryRenderedFeatures(ev.point, { layers: ['route-anchors-dots-layer'] }).length > 0)
      ) {
        return;
      }
      const [gx, gy] = lngLatToGame(ev.lngLat.lng, ev.lngLat.lat);
      const leg = this.#cb.findClosestLeg(gx, gy);
      if (!leg) return;

      const touch = orig.touches[0];
      const cur = this.#cb.getInteraction();
      const next = startLegShape(cur, {
        insertIndex: leg.insertIndex,
        prev: leg.prev,
        next: leg.next,
        startX: touch.clientX,
        startY: touch.clientY,
        x: leg.closestX,
        y: leg.closestY,
      });
      if (next === cur) return;

      ev.preventDefault();
      this.#cb.transitionInteraction(next);
      map.dragPan.disable();
      this.updateLineHoverMarker({ x: leg.closestX, y: leg.closestY }, false);

      this.#onMapLineTouchMove = (moveEv) => {
        const active = this.#cb.getInteraction();
        if (active.kind !== 'shaping-leg') return;
        if (moveEv.originalEvent.touches.length !== 1) {
          this.#cb.cancelInteraction();
          return;
        }
        const t = moveEv.originalEvent.touches[0];
        const moved =
          active.moved ||
          Math.hypot(t.clientX - active.startX, t.clientY - active.startY) >=
            SHAPE_DRAG_THRESHOLD_PX;
        if (!moved) return;
        const [mx, my] = lngLatToGame(moveEv.lngLat.lng, moveEv.lngLat.lat);
        const nextState = moveLegShape(active, { x: mx, y: my, moved: true });
        this.#cb.transitionInteraction(nextState);
        if (nextState.kind !== 'shaping-leg') return;
        this.updateLineHoverMarker({ x: mx, y: my }, true);
        this.syncRubberBand(this.#cb.rubberBandPts(nextState.prev, mx, my, nextState.next));
      };

      this.#onMapLineTouchEnd = () => {
        const { state: committed, effect } = commitInteraction(
          this.#cb.getInteraction(),
          Date.now(),
        );
        if (effect.type === 'insert-anchor') {
          if (this.#cb.onInsertAnchor(effect.insertIndex, effect.x, effect.y)) {
            this.#cb.onClearMarkersDirty();
          }
        }
        this.#cb.transitionInteraction(committed);
      };

      this.#onMapLineTouchCancel = () => {
        this.#cb.cancelInteraction();
      };

      map.on('touchmove', this.#onMapLineTouchMove);
      window.addEventListener('touchend', this.#onMapLineTouchEnd, { once: true });
      window.addEventListener('touchcancel', this.#onMapLineTouchCancel, { once: true });
    });

    map.on('click', (ev) => {
      if (this.#hasLandmarkHit(map, ev.point)) {
        return;
      }
      this.#cb.onDismissLandmark();
      if (this.#cb.getViewMode() !== 'edit') return;
      const now = Date.now();
      const cooled = expireCooldown(this.#cb.getInteraction(), now);
      this.#cb.setInteraction(cooled);
      if (
        !canAppendOnClick(cooled, now) ||
        (ev.originalEvent?.target instanceof Element &&
          ev.originalEvent.target.closest('.map-anchor-pin'))
      ) {
        return;
      }
      if (
        map.getLayer('route-anchors-dots-layer') &&
        map.queryRenderedFeatures(ev.point, { layers: ['route-anchors-dots-layer'] }).length > 0
      ) {
        return;
      }
      const [x, y] = lngLatToGame(ev.lngLat.lng, ev.lngLat.lat);
      this.#cb.onAppendAnchor(x, y);
    });
  }

  cleanupLegShapeListeners() {
    if (this.#map && this.#onMapLineMove) {
      this.#map.off('mousemove', this.#onMapLineMove);
    }
    if (this.#onMapLineUp) {
      window.removeEventListener('mouseup', this.#onMapLineUp);
    }
    if (this.#map && this.#onMapLineTouchMove) {
      this.#map.off('touchmove', this.#onMapLineTouchMove);
    }
    if (this.#onMapLineTouchEnd) {
      window.removeEventListener('touchend', this.#onMapLineTouchEnd);
    }
    if (this.#onMapLineTouchCancel) {
      window.removeEventListener('touchcancel', this.#onMapLineTouchCancel);
    }
    if (this.#onDotDragMove) {
      window.removeEventListener('mousemove', this.#onDotDragMove);
    }
    if (this.#onDotDragUp) {
      window.removeEventListener('mouseup', this.#onDotDragUp);
    }
    this.#onMapLineMove = null;
    this.#onMapLineUp = null;
    this.#onMapLineTouchMove = null;
    this.#onMapLineTouchEnd = null;
    this.#onMapLineTouchCancel = null;
    this.#onDotDragMove = null;
    this.#onDotDragUp = null;
    if (this.#map) {
      this.#map.dragPan.enable();
      this.#map.getCanvas().style.cursor = '';
    }
    this.updateLineHoverMarker(null, false);
    this.#cb.onRouteHoverPoint?.(null, null);
  }

  resize() {
    this.#map?.resize();
  }

  /** @param {'night' | 'day'} theme @param {MapTileVersions | undefined} [tileVersions] */
  setStyle(theme, tileVersions) {
    if (!this.#map) return;
    const nextUrl = resolveTileUrl(theme, tileVersions);
    this.#appliedTileUrl = nextUrl;
    this.#styleReady = false;
    this.#landmarksAllowOverlap = false;
    this.#map.setStyle(buildMapStyle(theme, tileVersions));
  }

  /** Refresh style if `mapConfig.tile_versions` resolved to a newer URL after initial mount. */
  syncTileVersionIfChanged() {
    if (!this.#map) return;
    const theme = this.#cb.getTheme();
    const tileVersions = this.#cb.getTileVersions();
    const nextUrl = resolveTileUrl(theme, tileVersions);
    if (this.#appliedTileUrl !== null && nextUrl !== this.#appliedTileUrl) {
      this.setStyle(theme, tileVersions);
    }
  }

  zoomIn() {
    this.#map?.zoomIn({ duration: prefersReducedMotion() ? 0 : 220 });
  }

  zoomOut() {
    this.#map?.zoomOut({ duration: prefersReducedMotion() ? 0 : 220 });
  }

  resetView() {
    this.#map?.easeTo({
      center: INITIAL_CENTER,
      zoom: INITIAL_ZOOM,
      duration: prefersReducedMotion() ? 0 : 350,
    });
  }

  /** @param {number} posX @param {number} posY */
  centerOnPoint(posX, posY) {
    if (!this.#map) return;
    this.#programmaticMove = true;
    try {
      this.#map.easeTo({
        center: gameToLngLat(posX, posY),
        zoom: Math.max(this.#map.getZoom(), 13),
        duration: prefersReducedMotion() ? 0 : 450,
      });
    } finally {
      this.#programmaticMove = false;
    }
  }

  /** Pan map center to `(posX, posY)` without altering the user's zoom level. @param {number} posX @param {number} posY */
  panToPoint(posX, posY) {
    if (!this.#map) return;
    this.#programmaticMove = true;
    try {
      this.#map.easeTo({
        center: gameToLngLat(posX, posY),
        duration: prefersReducedMotion() ? 0 : 220,
      });
    } finally {
      this.#programmaticMove = false;
    }
  }

  /** @param {number} x @param {number} y @param {number} z */
  jumpToCamera(x, y, z) {
    if (!this.#map) return;
    this.#map.jumpTo({
      center: gameToLngLat(x, y),
      zoom: z,
    });
  }

  /** @param {number} x @param {number} y */
  flyToAnchor(x, y) {
    if (!this.#map) return;
    this.#map.flyTo({
      center: gameToLngLat(x, y),
      zoom: Math.max(this.#map.getZoom(), 13.2),
      duration: prefersReducedMotion() ? 0 : 420,
    });
  }

  /**
   * @param {number} minX
   * @param {number} maxX
   * @param {number} minY
   * @param {number} maxY
   * @param {{ top: number; bottom: number; left: number; right: number }} padding
   */
  fitBounds(minX, maxX, minY, maxY, padding) {
    if (!this.#map) return;
    const motionDur = prefersReducedMotion() ? 0 : 400;
    if (maxX - minX < 20 && maxY - minY < 20) {
      this.#map.easeTo({ center: gameToLngLat(minX, minY), zoom: 13.5, duration: motionDur });
      return;
    }
    this.#map.fitBounds([gameToLngLat(minX, minY), gameToLngLat(maxX, maxY)], {
      padding,
      maxZoom: 14.5,
      duration: prefersReducedMotion() ? 0 : 450,
    });
  }

  /** @param {MapRoadsPayload | null} roadsData */
  #getRoadsGeoJson(roadsData) {
    if (!roadsData) {
      this.#roadsGeoJson = null;
      this.#roadsGeoJsonSource = null;
      return EMPTY_MULTI_LINE_FC;
    }
    if (this.#roadsGeoJsonSource !== roadsData || !this.#roadsGeoJson) {
      this.#roadsGeoJsonSource = roadsData;
      this.#roadsGeoJson = buildRoadsGeoJson(roadsData, gameToLngLat);
    }
    return this.#roadsGeoJson;
  }

  /**
   * @param {boolean} showRoads
   * @param {MapRoadsPayload | null} roadsData
   * @param {'night' | 'day'} theme
   */
  syncRoadsOverlay(showRoads, roadsData, theme) {
    if (!this.#map || !this.#styleReady) return;
    const src = this.#map.getSource('road-graph-overlay');
    const visible = Boolean(showRoads && roadsData);
    if (src && 'setData' in src && typeof src.setData === 'function') {
      src.setData(visible ? this.#getRoadsGeoJson(roadsData) : EMPTY_MULTI_LINE_FC);
    }
    for (const spec of ROAD_LAYER_SPECS) {
      const layerId = `road-graph-${spec.key}`;
      if (!this.#map.getLayer(layerId)) continue;
      this.#map.setLayoutProperty(layerId, 'visibility', visible ? 'visible' : 'none');
      this.#map.setPaintProperty(layerId, 'line-color', roadColorForTheme(spec, theme));
      this.#map.setPaintProperty(layerId, 'line-opacity', roadOpacityPaint(spec, theme));
    }
  }

  /** @param {MapRegionGroup[] | null} groups */
  syncRegionsOverlay(groups) {
    if (!this.#map || !this.#styleReady) return;
    if (this.#regionsGeoJsonSource !== groups) {
      this.#regionsGeoJsonSource = groups;
      this.#regionsGeoJson = buildRegionsGeoJson(groups);
    }
    const src = this.#map.getSource('region-labels');
    if (src && 'setData' in src && typeof src.setData === 'function') {
      src.setData(this.#regionsGeoJson);
    }
  }

  /** @param {MapHighwayShield[] | null} shields */
  syncShieldsOverlay(shields) {
    if (!this.#map || !this.#styleReady) return;
    if (this.#shieldsGeoJsonSource !== shields) {
      this.#shieldsGeoJsonSource = shields;
      this.#shieldsGeoJson = buildShieldsGeoJson(shields);
    }
    const src = this.#map.getSource('highway-shields');
    if (src && 'setData' in src && typeof src.setData === 'function') {
      src.setData(this.#shieldsGeoJson);
    }
  }

  /**
   * @param {boolean} showLandmarks
   * @param {MapLandmark[] | null} landmarks
   */
  syncLandmarksOverlay(showLandmarks, landmarks) {
    if (!this.#map || !this.#styleReady) return;
    const visible = Boolean(showLandmarks && landmarks && landmarks.length > 0);
    if (this.#landmarksGeoJsonSource !== landmarks) {
      this.#landmarksGeoJsonSource = landmarks;
      this.#landmarksGeoJson = buildLandmarksGeoJson(landmarks);
    }
    const src = this.#map.getSource('scenic-landmarks');
    if (src && 'setData' in src && typeof src.setData === 'function') {
      src.setData(visible ? this.#landmarksGeoJson : EMPTY_POINT_FC);
    }
    for (const layerId of ['landmarks-layer', 'landmarks-selected', 'landmarks-labels']) {
      if (this.#map.getLayer(layerId)) {
        this.#map.setLayoutProperty(layerId, 'visibility', visible ? 'visible' : 'none');
      }
    }
    this.#syncLandmarksOverlap(this.#map);
  }

  /** @param {string | null} selectedId */
  syncSelectedLandmark(selectedId) {
    if (!this.#map || !this.#styleReady || !this.#map.getLayer('landmarks-selected')) return;
    this.#map.setFilter('landmarks-selected', ['==', ['get', 'id'], selectedId ?? '']);
  }

  /** @param {RoutePoint[]} trail */
  syncTrailOverlay(trail) {
    if (!this.#map || !this.#styleReady) return;
    const src = this.#map.getSource('ride-trail');
    if (src && 'setData' in src && typeof src.setData === 'function') {
      src.setData(pointsToLineFc(trail));
    }
  }

  /** @param {RoutePoint[]} activeGeom */
  syncActiveRouteOverlay(activeGeom) {
    if (!this.#map || !this.#styleReady) return;
    const src = this.#map.getSource('active-route-line');
    if (src && 'setData' in src && typeof src.setData === 'function') {
      src.setData(pointsToLineFc(activeGeom));
    }
  }

  /** @param {RouteView} view */
  syncRouteLayer(view) {
    if (!this.#map || !this.#styleReady) return;
    const src = this.#map.getSource('route-line');
    if (src && 'setData' in src && typeof src.setData === 'function') {
      src.setData(
        this.#cb.getViewMode() === 'edit' ? pointsToLineFc(view.geometry) : EMPTY_LINE_FC,
      );
    }
    if (this.#map.getLayer('route-stroke')) {
      this.#map.setPaintProperty(
        'route-stroke',
        'line-opacity',
        view.retainedPriorSnap ? 0.42 : 0.96,
      );
    }
    if (this.#map.getLayer('route-casing')) {
      this.#map.setPaintProperty(
        'route-casing',
        'line-opacity',
        view.retainedPriorSnap ? 0.36 : 0.86,
      );
    }
  }

  /** @param {{ x: number; y: number } | null} sample */
  syncRouteHoverCursor(sample) {
    if (!this.#map || !this.#styleReady) return;
    const src = this.#map.getSource('route-hover-cursor');
    if (!src || !('setData' in src) || typeof src.setData !== 'function') return;
    if (!sample || !Number.isFinite(sample.x) || !Number.isFinite(sample.y)) {
      src.setData(EMPTY_POINT_FC);
      return;
    }
    src.setData({
      type: 'FeatureCollection',
      features: [
        {
          type: 'Feature',
          properties: {},
          geometry: {
            type: 'Point',
            coordinates: gameToLngLat(sample.x, sample.y),
          },
        },
      ],
    });
  }

  syncHoveredAnchorDot() {
    if (!this.#map || !this.#styleReady) return;
    if (!this.#map.getLayer('route-anchors-dot-hover')) return;
    this.#map.setFilter('route-anchors-dot-hover', [
      '==',
      ['get', 'index'],
      this.#cb.getHoveredAnchorIdx() ?? -1,
    ]);
  }

  /** @param {RoutePoint[]} pts */
  syncRubberBand(pts) {
    if (!this.#map || !this.#styleReady) return;
    const src = this.#map.getSource('route-rubberband');
    if (src && 'setData' in src && typeof src.setData === 'function') {
      src.setData(pointsToLineFc(pts));
    }
  }

  /** @param {RoutePoint[]} pts */
  syncZoomHighlightOverlay(pts) {
    if (!this.#map || !this.#styleReady) return;
    const src = this.#map.getSource('route-zoom-highlight');
    if (src && 'setData' in src && typeof src.setData === 'function') {
      src.setData(pointsToLineFc(pts));
    }
  }

  /**
   * Live-update a single clustered anchor dot coordinate during direct WebGL dot dragging.
   * @param {number} index
   * @param {number} x
   * @param {number} y
   */
  #updateDotFeaturePosition(index, x, y) {
    if (!this.#map || !this.#styleReady || this.#currentDotFeatures.length === 0) return;
    const dotSrc = this.#map.getSource('route-anchors-dots');
    if (!dotSrc || !('setData' in dotSrc) || typeof dotSrc.setData !== 'function') return;
    const updated = this.#currentDotFeatures.map((feat) =>
      feat.properties?.index === index
        ? {
            ...feat,
            geometry: {
              type: /** @type {'Point'} */ ('Point'),
              coordinates: gameToLngLat(x, y),
            },
          }
        : feat,
    );
    dotSrc.setData({ type: 'FeatureCollection', features: updated });
  }

  /**
   * @param {{ x: number; y: number } | null} pt
   * @param {boolean} dragging
   */
  updateLineHoverMarker(pt, dragging) {
    if (!this.#map || !pt) {
      this.#lineHoverMarker?.remove();
      this.#lineHoverMarker = null;
      return;
    }
    const lngLat = gameToLngLat(pt.x, pt.y);
    if (!this.#lineHoverMarker) {
      const el = document.createElement('div');
      el.className = 'map-line-hover-dot';
      el.classList.toggle('is-dragging', dragging);
      el.title = 'Drag or click to reshape';
      this.#lineHoverMarker = new maplibregl.Marker({ element: el, anchor: 'center' })
        .setLngLat(lngLat)
        .addTo(this.#map);
    } else {
      this.#lineHoverMarker.setLngLat(lngLat);
      this.#lineHoverMarker.getElement().classList.toggle('is-dragging', dragging);
    }
  }

  #clearAllMarkers() {
    for (const entry of this.#markerMap.values()) {
      entry.marker.remove();
    }
    this.#markerMap.clear();
  }

  /**
   * Reconcile draggable anchor DOM markers in place keyed by control-point id,
   * creating/removing only when pins enter or leave the active pin set.
   * @param {RouteView} view
   */
  syncAnchorMarkers(view) {
    if (!this.#map) {
      this.#clearAllMarkers();
      return;
    }
    if (this.#cb.getViewMode() !== 'edit') {
      this.#clearAllMarkers();
      this.#currentDotFeatures = [];
      const dotSrc = this.#styleReady ? this.#map.getSource('route-anchors-dots') : null;
      if (dotSrc && 'setData' in dotSrc && typeof dotSrc.setData === 'function') {
        dotSrc.setData(EMPTY_POINT_FC);
      }
      return;
    }

    const list = view.displayPoints;
    const n = list.length;
    const rev = this.#cb.getReverseRoute() && n > 1;
    const focusedIdx = this.#cb.getFocusedAnchorIdx();
    const clustered = n > ANCHOR_CLUSTER_THRESHOLD;
    /** @type {Array<GeoJSON.Feature<GeoJSON.Point>>} */
    const dotFeatures = [];
    /** @type {Set<string>} */
    const keepIds = new Set();

    for (let i = 0; i < n; i += 1) {
      const a = list[i];
      const effIdx = rev ? n - 1 - i : i;
      const isStart = effIdx === 0;
      const isEnd = effIdx === n - 1 && n > 1;
      const isPromoted = focusedIdx === i;

      if (clustered && !isStart && !isEnd && !isPromoted) {
        dotFeatures.push({
          type: 'Feature',
          properties: { index: i },
          geometry: {
            type: 'Point',
            coordinates: gameToLngLat(a.x, a.y),
          },
        });
        continue;
      }

      keepIds.add(a.id);
      const isFocused = focusedIdx === i;
      const labelNum = effIdx + 1;
      const title = `Point ${labelNum} — drag to move (${Math.round(a.x)}, ${Math.round(a.y)})`;
      const lngLat = gameToLngLat(a.x, a.y);

      const existing = this.#markerMap.get(a.id);
      if (existing) {
        existing.index = i;
        existing.el.classList.toggle('is-start', isStart);
        existing.el.classList.toggle('is-end', isEnd);
        existing.el.classList.toggle('is-focused', isFocused);
        if (existing.el.title !== title) {
          existing.el.title = title;
        }
        const labelStr = String(labelNum);
        if (existing.inner.textContent !== labelStr) {
          existing.inner.textContent = labelStr;
        }
        existing.marker.setLngLat(lngLat);
        continue;
      }

      const el = document.createElement('div');
      el.className = 'map-anchor-pin is-draggable';
      el.classList.toggle('is-start', isStart);
      el.classList.toggle('is-end', isEnd);
      el.classList.toggle('is-focused', isFocused);
      el.title = title;
      const inner = document.createElement('span');
      inner.className = 'map-anchor-pin-inner';
      inner.textContent = String(labelNum);
      el.appendChild(inner);

      const marker = new maplibregl.Marker({ element: el, anchor: 'center', draggable: true })
        .setLngLat(lngLat)
        .addTo(this.#map);

      /** @type {AnchorMarkerEntry} */
      const entry = { id: a.id, index: i, marker, el, inner };

      el.addEventListener('click', (ev) => {
        ev.stopPropagation();
        this.#cb.onFocusAnchor(entry.index);
      });

      marker.on('dragstart', () => {
        const idx = entry.index;
        const ll = marker.getLngLat();
        const [gx, gy] = lngLatToGame(ll.lng, ll.lat);
        const { prev, next: nextAnchor } = this.#cb.neighborAnchors(idx);
        const cur = this.#cb.getInteraction();
        const next = startAnchorDrag(cur, {
          index: idx,
          startX: gx,
          startY: gy,
          x: gx,
          y: gy,
          prev,
          next: nextAnchor,
        });
        if (next === cur) return;
        this.#cb.transitionInteraction(next);
        this.#cb.onFocusAnchor(idx);
        this.updateLineHoverMarker(null, false);
        this.syncRubberBand(this.#cb.rubberBandPts(prev, gx, gy, nextAnchor));
      });

      marker.on('drag', () => {
        const idx = entry.index;
        const cur = this.#cb.getInteraction();
        if (cur.kind !== 'dragging-anchor' || cur.index !== idx) return;
        const ll = marker.getLngLat();
        const [gx, gy] = lngLatToGame(ll.lng, ll.lat);
        const next = moveAnchorDrag(cur, { x: gx, y: gy, moved: true });
        this.#cb.transitionInteraction(next);
        if (next.kind === 'dragging-anchor') {
          this.syncRubberBand(this.#cb.rubberBandPts(next.prev, gx, gy, next.next));
        }
      });

      marker.on('dragend', () => {
        const idx = entry.index;
        const cur = this.#cb.getInteraction();
        if (cur.kind !== 'dragging-anchor' || cur.index !== idx) return;
        const ll = marker.getLngLat();
        const [gx, gy] = lngLatToGame(ll.lng, ll.lat);
        const moved = cur.moved || Math.hypot(gx - cur.startX, gy - cur.startY) > 0.01;
        const finalState = moveAnchorDrag(cur, { x: gx, y: gy, moved });
        const { state: committed, effect } = commitInteraction(finalState, Date.now());
        if (effect.type === 'move-anchor') {
          if (this.#cb.onMoveAnchor(effect.index, effect.x, effect.y)) {
            this.#cb.onClearMarkersDirty();
          }
        }
        this.#cb.transitionInteraction(committed);
      });

      this.#markerMap.set(a.id, entry);
    }

    for (const [id, entry] of this.#markerMap) {
      if (!keepIds.has(id)) {
        entry.marker.remove();
        this.#markerMap.delete(id);
      }
    }

    this.#currentDotFeatures = dotFeatures;
    const dotSrc = this.#styleReady ? this.#map.getSource('route-anchors-dots') : null;
    if (dotSrc && 'setData' in dotSrc && typeof dotSrc.setData === 'function') {
      dotSrc.setData(
        dotFeatures.length > 0
          ? { type: 'FeatureCollection', features: dotFeatures }
          : EMPTY_POINT_FC,
      );
    }
    this.syncHoveredAnchorDot();
  }

  /** @param {{ x: number; y: number; headingRad: number; isLive: boolean } | null} riderPos */
  syncRiderMarker(riderPos) {
    if (!this.#map) return;
    if (!riderPos) {
      this.#riderMarker?.remove();
      this.#riderMarker = null;
      this.#riderMarkerMode = null;
      this.#riderChevronEl = null;
      return;
    }
    const mode = riderPos.isLive ? 'live' : 'last-known';
    const lngLat = gameToLngLat(riderPos.x, riderPos.y);

    if (!this.#riderMarker || this.#riderMarkerMode !== mode) {
      this.#riderMarker?.remove();
      const el = document.createElement('div');
      el.className = `map-rider-pin ${riderPos.isLive ? 'is-live' : 'is-last-known'}`;
      el.dataset.riderState = mode;
      el.title = riderPos.isLive
        ? 'Live Rider Position'
        : 'Last Known Ride Position (game offline)';
      if (riderPos.isLive) {
        el.innerHTML =
          '<svg viewBox="0 0 24 24" width="22" height="22"><polygon points="12,2 20,20 12,15.5 4,20" fill="#f8fafc" stroke="#0b0f16" stroke-width="2.2" stroke-linejoin="round"/></svg>';
        this.#riderChevronEl = /** @type {HTMLElement | null} */ (el.firstElementChild);
      } else {
        el.innerHTML =
          '<svg viewBox="0 0 24 24" width="22" height="22"><circle cx="12" cy="12" r="8" fill="rgba(248,250,252,0.18)" stroke="rgba(248,250,252,0.72)" stroke-width="2.2"/><circle cx="12" cy="12" r="3.4" fill="#f8fafc" stroke="#0b0f16" stroke-width="1.4"/></svg>';
        this.#riderChevronEl = null;
      }
      this.#riderMarkerMode = mode;
      this.#riderMarker = new maplibregl.Marker({ element: el, anchor: 'center' })
        .setLngLat(lngLat)
        .addTo(this.#map);
    } else {
      this.#riderMarker.setLngLat(lngLat);
    }

    if (riderPos.isLive && this.#riderChevronEl) {
      const bearing = gtaHeadingToBearing(riderPos.headingRad);
      this.#riderChevronEl.style.transform = `rotate(${bearing.toFixed(1)}deg)`;
    }
  }

  destroy() {
    this.cleanupLegShapeListeners();
    this.#resizeObserver?.disconnect();
    this.#resizeObserver = null;
    this.#clearAllMarkers();
    this.#currentDotFeatures = [];
    this.#suppressNextDotClick = false;
    this.#lineHoverMarker?.remove();
    this.#lineHoverMarker = null;
    this.#riderMarker?.remove();
    this.#riderMarker = null;
    this.#riderMarkerMode = null;
    this.#riderChevronEl = null;
    this.#styleReady = false;
    this.#tileLoaded = false;
    this.#landmarksAllowOverlap = false;
    this.#appliedTileUrl = null;
    if (this.#map) {
      try {
        this.#map.remove();
      } catch {
        // Ignore teardown errors on lost WebGL contexts.
      }
      this.#map = null;
    }
  }
}
