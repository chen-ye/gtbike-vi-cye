import { LitElement, html, svg } from 'lit';
import * as maplibregl from 'maplibre-gl';
import {
  EMPTY_LINE_FC,
  EMPTY_POINT_FC,
  INITIAL_CENTER,
  INITIAL_ZOOM,
  MAP_MAX_BOUNDS,
  SVG_WORLD_DEFAULT,
  canUseWebGL,
  ensurePmtilesProtocol,
  gameToLngLat,
  gtaHeadingToBearing,
  lngLatToGame,
  pointsToLineFc,
  prefersReducedMotion,
  ringsToSvgPath,
} from './map-common.js';
import {
  IDLE,
  SHAPE_DRAG_THRESHOLD_PX,
  canAppendOnClick,
  canShowLineHover,
  canSyncMarkers,
  cancelInteraction,
  commitInteraction,
  expireCooldown,
  isInteractiveDrag,
  moveAnchorDrag,
  moveLegShape,
  startAnchorDrag,
  startLegShape,
  startPan,
  updatePan,
} from './route-interaction.js';
import {
  DRAFT_STORAGE_KEY,
  EMPTY_DRAFT,
  anchorGeomIndices,
  appendControlPoint,
  buildRoadsGeoJson,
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
  moveControlPoint,
  orientSurfaceSpans,
  removeControlPoint,
  reorderControlPoint,
  serializeDraft,
  setDraftLoop,
  setDraftName,
  setDraftReverse,
  summarizeSurface,
  surfaceClassById,
  surfaceClassByKey,
  undoControlPoint,
} from './route-model.js';

export { gameToLngLat, lngLatToGame };

/**
 * @typedef {import('./client.js').BridgeClient} BridgeClient
 * @typedef {import('./client.js').UiSnapshot} UiSnapshot
 * @typedef {import('./client.js').RoutePoint} RoutePoint
 * @typedef {import('./client.js').RouteSummary} RouteSummary
 * @typedef {import('./client.js').RouteDefinition} RouteDefinition
 * @typedef {import('./client.js').MapConfig} MapConfig
 * @typedef {import('./client.js').MapRoadsPayload} MapRoadsPayload
 * @typedef {import('./client.js').BasemapData} BasemapData
 * @typedef {import('./client.js').RecordingInfo} RecordingInfo
 * @typedef {import('./client.js').SurfaceSpan} SurfaceSpan
 * @typedef {import('./route-interaction.js').MapInteraction} MapInteraction
 * @typedef {import('./route-model.js').RouteDraft} RouteDraft
 * @typedef {import('./route-model.js').DerivedSnap} DerivedSnap
 * @typedef {import('./route-model.js').DisplayControlPoint} DisplayControlPoint
 * @typedef {import('./route-model.js').RouteView} RouteView
 * @typedef {import('./route-model.js').RouteViewMode} RouteViewMode
 * @typedef {import('./route-model.js').SurfaceClassKey} SurfaceClassKey
 */

const M_TO_MI = 1 / 1609.344;
const M_TO_FT = 3.2808399;
const DELETE_CONFIRM_TIMEOUT_MS = 8000;
const TRAIL_MAX_POINTS = 600;
const TRAIL_MIN_STEP_M = 4;

const ANCHOR_CLUSTER_THRESHOLD = 12;
const ROUTE_POINTS_COLLAPSE_THRESHOLD = 10;

/** @type {GeoJSON.FeatureCollection<GeoJSON.MultiLineString>} */
const EMPTY_MULTI_LINE_FC = { type: 'FeatureCollection', features: [] };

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
function roadColorForTheme(spec, theme) {
  return theme === 'day' ? spec.colorDay : spec.colorNight;
}

/** Draw order (bottom to top) so prominent road classes sit above base paved roads. @type {readonly RoadLayerSpec[]} */
const ROAD_LAYER_SPECS = Object.freeze([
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

/**
 * @param {RoadLayerSpec} spec
 * @param {'night' | 'day'} theme
 * @returns {import('maplibre-gl').DataDrivenPropertyValueSpecification<number>}
 */
function roadOpacityPaint(spec, theme) {
  const low = theme === 'day' ? spec.opacityDay : spec.opacityNight;
  const high = theme === 'day' ? spec.opacityDayZoomed : spec.opacityNightZoomed;
  if (typeof high === 'number') {
    return ['interpolate', ['linear'], ['zoom'], 10, low, 13, high];
  }
  return low;
}

/** Legend display order: Highway, Paved, Dirt, Tunnel, Rail. @type {readonly RoadLayerSpec[]} */
const ROAD_LEGEND_ITEMS = Object.freeze(
  ['highway', 'paved', 'dirt', 'tunnel', 'rail']
    .map((key) => ROAD_LAYER_SPECS.find((s) => s.key === key))
    .filter((s) => s !== undefined),
);

/** @returns {RouteDraft} */
function loadPersistedDraft() {
  try {
    return deserializeDraft(window.localStorage.getItem(DRAFT_STORAGE_KEY));
  } catch {
    return EMPTY_DRAFT;
  }
}

/** @param {RouteDraft} draft */
function savePersistedDraft(draft) {
  try {
    const serialized = serializeDraft(draft);
    if (serialized === null) {
      window.localStorage.removeItem(DRAFT_STORAGE_KEY);
      return;
    }
    window.localStorage.setItem(DRAFT_STORAGE_KEY, serialized);
  } catch {
    // Ignore storage quota or private-browsing errors.
  }
}

/**
 * @param {'night' | 'day'} theme
 * @returns {import('maplibre-gl').StyleSpecification}
 */
function buildMapStyle(theme) {
  const file = theme === 'day' ? 'day_v4.pmtiles' : 'night_v4.pmtiles';
  return {
    version: 8,
    sources: {
      leonida: {
        type: 'raster',
        url: `pmtiles://https://map-tiles.b-cdn.net/assets/gtavi/${file}`,
        tileSize: 256,
        minzoom: 8,
        maxzoom: 16,
      },
      'road-graph-overlay': {
        type: 'geojson',
        data: EMPTY_MULTI_LINE_FC,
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
      'route-anchors-dots': {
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
      {
        id: 'ride-trail-stroke',
        type: 'line',
        source: 'ride-trail',
        layout: { 'line-cap': 'round', 'line-join': 'round' },
        paint: {
          'line-color': '#e879f9',
          'line-width': 2.6,
          'line-opacity': 0.85,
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
          'line-color': '#f59e0b',
          'line-width': 3.5,
          'line-opacity': 0.92,
        },
      },
      {
        id: 'route-casing',
        type: 'line',
        source: 'route-line',
        layout: { 'line-cap': 'round', 'line-join': 'round' },
        paint: {
          'line-color': '#0a0e14',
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
          'line-color': '#38bdf8',
          'line-width': 3.5,
          'line-opacity': 0.96,
        },
      },
      {
        id: 'route-hit',
        type: 'line',
        source: 'route-line',
        layout: { 'line-cap': 'round', 'line-join': 'round' },
        paint: {
          'line-color': '#38bdf8',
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
            1.5,
            10.5,
            2.5,
            12.5,
            4,
            14.5,
            5.5,
          ],
          'circle-color': '#38bdf8',
          'circle-opacity': ['interpolate', ['linear'], ['zoom'], 8.5, 0.35, 11, 0.85],
          'circle-stroke-width': ['interpolate', ['linear'], ['zoom'], 9, 0.5, 13, 1.5],
          'circle-stroke-color': '#0a0e14',
          'circle-stroke-opacity': ['interpolate', ['linear'], ['zoom'], 8.5, 0.35, 11, 0.85],
        },
      },
      {
        id: 'route-anchors-dot-hover',
        type: 'circle',
        source: 'route-anchors-dots',
        filter: ['==', ['get', 'index'], -1],
        paint: {
          'circle-radius': ['interpolate', ['linear'], ['zoom'], 8.5, 4.5, 11.5, 6.5, 14.5, 8],
          'circle-color': '#7dd3fc',
          'circle-opacity': 0.95,
          'circle-stroke-width': 2,
          'circle-stroke-color': '#f8fafc',
        },
      },
    ],
  };
}

/** @param {number} gradePct */
function gradeColor(gradePct) {
  if (!Number.isFinite(gradePct)) return '#cbd5e1';
  if (gradePct >= 8) return '#ef4444';
  if (gradePct >= 3) return '#f59e0b';
  if (gradePct <= -1) return '#22c55e';
  return '#cbd5e1';
}

/**
 * @param {number} meters
 * @param {boolean} isImperial
 */
function formatDistance(meters, isImperial) {
  const m = Number.isFinite(meters) ? Math.max(0, meters) : 0;
  if (isImperial) {
    return `${(m * M_TO_MI).toFixed(1)} mi`;
  }
  return `${(m / 1000).toFixed(1)} km`;
}

/**
 * @param {number} meters
 * @param {boolean} isImperial
 */
function formatElevation(meters, isImperial) {
  const m = Number.isFinite(meters) ? Math.max(0, meters) : 0;
  if (isImperial) {
    return `${Math.round(m * M_TO_FT).toLocaleString()} ft`;
  }
  return `${Math.round(m).toLocaleString()} m`;
}

/**
 * @param {Array<{ x: number; y: number }>} pts
 * @param {(i: number) => string} colorAtSeg
 * @param {number} yBase
 */
function buildColoredRuns(pts, colorAtSeg, yBase) {
  const n = pts.length;
  if (n < 2) return [];
  /** @type {Array<{ color: string; lineD: string; areaD: string }>} */
  const runs = [];
  let start = 0;
  let curColor = colorAtSeg(0);

  /**
   * @param {number} s
   * @param {number} e
   * @param {string} color
   */
  const pushRun = (s, e, color) => {
    const first = pts[s];
    const last = pts[e];
    let lineD = `M ${first.x.toFixed(1)} ${first.y.toFixed(1)}`;
    for (let k = s + 1; k <= e; k += 1) {
      lineD += ` L ${pts[k].x.toFixed(1)} ${pts[k].y.toFixed(1)}`;
    }
    const areaD = `${lineD} L ${last.x.toFixed(1)} ${yBase.toFixed(1)} L ${first.x.toFixed(1)} ${yBase.toFixed(1)} Z`;
    runs.push({ color, lineD, areaD });
  };

  for (let i = 1; i < n - 1; i += 1) {
    const nextColor = colorAtSeg(i);
    if (nextColor !== curColor) {
      pushRun(start, i, curColor);
      start = i;
      curColor = nextColor;
    }
  }
  pushRun(start, n - 1, curColor);
  return runs;
}

/**
 * Render a tiny inline elevation sparkline from `0..=255` profile samples.
 * @param {number[]} samples
 * @param {boolean} active
 */
function renderTinySparkline(samples, active) {
  const W = 68;
  const H = 22;
  const padY = 3;
  const innerH = H - padY * 2;
  if (!Array.isArray(samples) || samples.length < 2) {
    return svg`
      <svg class="route-mini-spark" viewBox="0 0 ${W} ${H}" preserveAspectRatio="none" aria-hidden="true">
        <line x1="0" y1="${H - 4}" x2="${W}" y2="${H - 4}" stroke="#334155" stroke-width="1.2" />
      </svg>
    `;
  }
  const n = samples.length;
  let lineD = '';
  for (let i = 0; i < n; i += 1) {
    const x = (i / (n - 1)) * W;
    const norm = Math.max(0, Math.min(1, samples[i] / 255));
    const y = padY + innerH * (1 - norm);
    lineD += i === 0 ? `M ${x.toFixed(1)} ${y.toFixed(1)}` : ` L ${x.toFixed(1)} ${y.toFixed(1)}`;
  }
  const areaD = `${lineD} L ${W} ${H} L 0 ${H} Z`;
  const stroke = active ? '#f59e0b' : '#94a3b8';
  const fill = active ? 'rgba(245, 158, 11, 0.24)' : 'rgba(148, 163, 184, 0.16)';
  return svg`
    <svg class="route-mini-spark" viewBox="0 0 ${W} ${H}" preserveAspectRatio="none" aria-hidden="true">
      <path d=${areaD} fill=${fill} />
      <path d=${lineD} fill="none" stroke=${stroke} stroke-width="1.5" vector-effect="non-scaling-stroke" />
    </svg>
  `;
}

/**
 * Render a compact 44x44 2D route silhouette SVG from aspect-preserved `0..=255` `[x, y]` points.
 * @param {Array<[number, number]> | undefined} points
 * @param {boolean} active
 */
function renderShapeThumbnail(points, active) {
  const stroke = active ? '#f59e0b' : '#38bdf8';
  if (!Array.isArray(points) || points.length < 2) {
    return svg`
      <svg class="route-shape-thumb is-empty" viewBox="-16 -16 287 287" preserveAspectRatio="xMidYMid meet" aria-hidden="true">
        <line x1="24" y1="128" x2="231" y2="128" stroke="#263142" stroke-width="8" stroke-dasharray="16 14" stroke-linecap="round" />
        <circle cx="48" cy="128" r="14" fill="#334155" />
      </svg>
    `;
  }
  const polyPts = points.map(([x, y]) => `${x.toFixed(1)},${y.toFixed(1)}`).join(' ');
  const [sx, sy] = points[0];
  return svg`
    <svg class="route-shape-thumb" viewBox="-16 -16 287 287" preserveAspectRatio="xMidYMid meet" aria-hidden="true">
      <polyline
        points=${polyPts}
        fill="none"
        stroke="#0a0e14"
        stroke-width="4.5"
        stroke-linecap="round"
        stroke-linejoin="round"
        vector-effect="non-scaling-stroke"
      />
      <polyline
        points=${polyPts}
        fill="none"
        stroke=${stroke}
        stroke-width="2.2"
        stroke-linecap="round"
        stroke-linejoin="round"
        vector-effect="non-scaling-stroke"
      />
      <circle
        cx=${sx.toFixed(1)}
        cy=${sy.toFixed(1)}
        r="12"
        fill="#22c55e"
        stroke="#0a0e14"
        stroke-width="5"
      />
    </svg>
  `;
}

/** @param {boolean} collapsed */
function renderChevronIcon(collapsed) {
  return svg`
    <svg class="routes-chevron ${collapsed ? 'is-collapsed' : ''}" viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
      <path d="M4 6l4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" />
    </svg>
  `;
}

export class GtbRoutesView extends LitElement {
  static properties = {
    client: { attribute: false },
    snapshot: { attribute: false },
    isImperial: { type: Boolean },
    connected: { type: Boolean },
    mapTheme: { state: true },
    mapMode: { state: true },
    mapConfig: { state: true },
    basemap: { state: true },
    savedRoutes: { state: true },
    activeRouteDef: { state: true },
    trail: { state: true },
    draft: { state: true },
    derivedSnap: { state: true },
    snapping: { state: true },
    saving: { state: true },
    feedback: { state: true },
    deleteArmedId: { state: true },
    recordingsOpen: { state: true },
    recordings: { state: true },
    recordingsLoading: { state: true },
    svgView: { state: true },
    builderCollapsed: { state: true },
    savedCollapsed: { state: true },
    mobileTab: { state: true },
    mobileSheetCollapsed: { state: true },
    viewMode: { state: true },
    showAllRoutePoints: { state: true },
    focusedAnchorIdx: { state: true },
    hoveredAnchorIdx: { state: true },
    svgRubberBand: { state: true },
    svgLineHover: { state: true },
    showRoads: { state: true },
    roadsLoading: { state: true },
    roadsData: { state: true },
    roadsError: { state: true },
    mapSyncing: { state: true },
    mapSyncError: { state: true },
  };

  /** @type {import('maplibre-gl').Map | null} */
  #map = null;
  /** @type {ResizeObserver | null} */
  #resizeObserver = null;
  /** @type {import('maplibre-gl').Marker[]} */
  #anchorMarkers = [];
  /** @type {import('maplibre-gl').Marker | null} */
  #riderMarker = null;
  /** @type {HTMLElement | null} */
  #riderChevronEl = null;
  /** @type {import('maplibre-gl').Marker | null} */
  #lineHoverMarker = null;
  /** @type {GeoJSON.FeatureCollection<GeoJSON.MultiLineString> | null} */
  #roadsGeoJson = null;
  /** @type {MapRoadsPayload | null} */
  #roadsGeoJsonSource = null;
  /** @type {Array<{ key: string; color: string; dash: string | null; width: number; opacity: number; d: string }> | null} */
  #svgRoadPaths = null;
  /** @type {MapRoadsPayload | null} */
  #svgRoadPathsSource = null;
  /** @type {'night' | 'day' | null} */
  #svgRoadPathsTheme = null;
  /** @type {MapInteraction} */
  #interaction = IDLE;
  #markersDirty = false;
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
  #mapStyleReady = false;
  #mapTileLoaded = false;
  #hasAutoFramed = false;
  #prevConnected = false;
  #snapSeq = 0;
  #loadSeq = 0;
  /** @type {string | null} */
  #lastSnapKey = null;
  /** @type {string | null} */
  #failedSnapKey = null;
  /** @type {{ key: string; draft: RouteDraft } | null} */
  #pendingSnap = null;
  /** @type {string | null} */
  #fetchedActiveRouteId = null;
  /** @type {RoutePoint[]} */
  #rawTrail = [];
  /** @type {number | null} */
  #lastElapsedS = null;
  /** @type {number | null} */
  #deleteTimer = null;
  /** @type {number | null} */
  #mapSyncPollTimer = null;
  /** @type {(ev: KeyboardEvent) => void} */
  #onKeyDown;
  /** @type {() => void} */
  #onWindowBlur;

  constructor() {
    super();
    /** @type {BridgeClient | null} */
    this.client = null;
    /** @type {UiSnapshot | null} */
    this.snapshot = null;
    this.isImperial = false;
    this.connected = false;
    /** @type {'night' | 'day'} */
    this.mapTheme = 'night';
    /** @type {'maplibre' | 'svg'} */
    this.mapMode = canUseWebGL() ? 'maplibre' : 'svg';
    /** @type {MapConfig | null} */
    this.mapConfig = null;
    /** @type {BasemapData | null} */
    this.basemap = null;
    /** @type {RouteSummary[]} */
    this.savedRoutes = [];
    /** @type {RouteDefinition | null} */
    this.activeRouteDef = null;
    /** @type {RoutePoint[]} */
    this.trail = [];
    /** @type {RouteDraft} */
    this.draft = EMPTY_DRAFT;
    /** @type {DerivedSnap | null} */
    this.derivedSnap = null;
    this.snapping = false;
    this.saving = false;
    /** @type {{ tone: 'ok' | 'err' | 'info'; text: string } | null} */
    this.feedback = null;
    /** @type {string | null} */
    this.deleteArmedId = null;
    this.recordingsOpen = false;
    /** @type {RecordingInfo[]} */
    this.recordings = [];
    this.recordingsLoading = false;
    this.builderCollapsed = false;
    this.savedCollapsed = false;
    /** @type {'builder' | 'saved'} */
    this.mobileTab = 'builder';
    this.mobileSheetCollapsed = false;
    /** @type {RouteViewMode} */
    this.viewMode = 'view';
    this.showAllRoutePoints = false;
    /** @type {number | null} */
    this.focusedAnchorIdx = null;
    /** @type {number | null} */
    this.hoveredAnchorIdx = null;
    /** @type {RoutePoint[]} */
    this.svgRubberBand = [];
    /** @type {{ x: number; y: number } | null} */
    this.svgLineHover = null;
    this.showRoads = false;
    this.roadsLoading = false;
    /** @type {MapRoadsPayload | null} */
    this.roadsData = null;
    /** @type {string | null} */
    this.roadsError = null;
    this.mapSyncing = false;
    /** @type {string | null} */
    this.mapSyncError = null;
    this.svgView = {
      x: SVG_WORLD_DEFAULT.minX,
      y: -SVG_WORLD_DEFAULT.maxY,
      w: SVG_WORLD_DEFAULT.maxX - SVG_WORLD_DEFAULT.minX,
      h: SVG_WORLD_DEFAULT.maxY - SVG_WORLD_DEFAULT.minY,
    };

    this.#onKeyDown = (ev) => {
      if (ev.key === 'Escape') {
        this.#cancelInteraction();
        this.#disarmDelete();
        if (this.recordingsOpen) {
          this.recordingsOpen = false;
        }
      }
    };
    this.#onWindowBlur = () => {
      this.#cancelInteraction();
    };
  }

  createRenderRoot() {
    return this;
  }

  connectedCallback() {
    super.connectedCallback();
    window.addEventListener('keydown', this.#onKeyDown);
    window.addEventListener('blur', this.#onWindowBlur);
    this.#restoreDraft();
    this.#prevConnected = Boolean(this.connected);
    void this.#loadInitialData();
  }

  disconnectedCallback() {
    window.removeEventListener('keydown', this.#onKeyDown);
    window.removeEventListener('blur', this.#onWindowBlur);
    this.#cancelInteraction();
    this.#disarmDelete();
    this.#stopMapSyncPoll();
    this.#destroyMap();
    super.disconnectedCallback();
  }

  #restoreDraft() {
    this.draft = loadPersistedDraft();
    this.viewMode = initialViewMode(this.draft);
  }

  #persistDraft() {
    savePersistedDraft(this.draft);
  }

  /** @param {Map<string, unknown>} changed */
  willUpdate(changed) {
    const key = draftSnapKey(this.draft);

    if (this.#failedSnapKey !== null && key !== this.#failedSnapKey) {
      this.#failedSnapKey = null;
    }

    if (changed.has('connected') && Boolean(this.connected) && !this.#prevConnected) {
      this.#failedSnapKey = null;
      if (
        this.draft.controlPoints.length >= 1 &&
        (!this.derivedSnap ||
          this.derivedSnap.key !== key ||
          (Boolean(this.mapConfig?.graph_loaded) &&
            this.derivedSnap.data.snapped_to_graph === false))
      ) {
        this.#lastSnapKey = null;
      }
    }

    if (
      changed.has('mapConfig') &&
      this.mapConfig?.graph_loaded &&
      this.draft.controlPoints.length >= 1 &&
      this.derivedSnap?.key === key &&
      this.derivedSnap.data.snapped_to_graph === false
    ) {
      this.#lastSnapKey = null;
      this.#failedSnapKey = null;
    }

    if (this.draft.controlPoints.length === 0) {
      if (
        this.#lastSnapKey !== null ||
        this.#failedSnapKey !== null ||
        this.#pendingSnap !== null ||
        this.derivedSnap !== null ||
        this.snapping
      ) {
        this.#snapSeq += 1;
        this.#lastSnapKey = null;
        this.#failedSnapKey = null;
        this.#pendingSnap = null;
        this.derivedSnap = null;
        this.snapping = false;
      }
      return;
    }

    if (this.connected && this.client && key !== this.#lastSnapKey && key !== this.#failedSnapKey) {
      this.#lastSnapKey = key;
      this.#pendingSnap = { key, draft: this.draft };
      this.snapping = true;
    }
  }

  /** @param {Map<string, unknown>} changed */
  updated(changed) {
    if (changed.has('connected')) {
      const nowConnected = Boolean(this.connected);
      if (nowConnected && !this.#prevConnected) {
        this.#fetchedActiveRouteId = null;
        void this.#loadInitialData();
      }
      this.#prevConnected = nowConnected;
    }
    if (changed.has('draft')) {
      this.#persistDraft();
    }
    if (this.#pendingSnap) {
      const pending = this.#pendingSnap;
      this.#pendingSnap = null;
      void this.#syncDerivedSnap(pending.key, pending.draft);
    }
    if (this.mapMode === 'maplibre' && !this.#map) {
      this.#initMap();
    }
    if (changed.has('snapshot')) {
      this.#ingestLivePosition();
      this.#syncActiveRouteFetch();
      if (this.#map) {
        this.#syncRiderMarker();
      }
    }
    if (this.#map) {
      if (
        changed.has('draft') ||
        changed.has('derivedSnap') ||
        changed.has('snapping') ||
        changed.has('viewMode')
      ) {
        const view = deriveRouteView(this.draft, this.derivedSnap, { snapping: this.snapping });
        this.#syncMapRouteLayer(view);
        // Never destroy & recreate MapLibre markers while a drag/shape gesture is in flight —
        // defer syncing until `#transition` exits the interactive drag state.
        if (changed.has('draft') || changed.has('derivedSnap') || changed.has('viewMode')) {
          if (canSyncMarkers(this.#interaction)) {
            this.#markersDirty = false;
            this.#syncAnchorMarkers(view);
          } else {
            this.#markersDirty = true;
          }
        }
      } else if (changed.has('focusedAnchorIdx')) {
        if (canSyncMarkers(this.#interaction)) {
          this.#markersDirty = false;
          this.#syncAnchorMarkers(
            deriveRouteView(this.draft, this.derivedSnap, { snapping: this.snapping }),
          );
        } else {
          this.#markersDirty = true;
        }
      }
      if (changed.has('hoveredAnchorIdx')) {
        this.#syncHoveredAnchorDot();
      }
      if (changed.has('activeRouteDef')) {
        this.#syncActiveRouteOverlay();
        this.#maybeAutoFrame();
      }
      if (changed.has('trail')) {
        this.#syncTrailOverlay();
        this.#maybeAutoFrame();
      }
      if (changed.has('showRoads') || changed.has('roadsData') || changed.has('mapTheme')) {
        this.#syncRoadsOverlay();
      }
    } else if (changed.has('activeRouteDef') || changed.has('trail')) {
      this.#maybeAutoFrame();
    }
  }

  async #loadInitialData() {
    if (!this.client) return;
    const [cfgRes, listRes, trailRes] = await Promise.allSettled([
      this.client.getMapConfig(),
      this.client.listRoutes(),
      this.client.getRideTrail(),
    ]);
    if (cfgRes.status === 'fulfilled') {
      this.mapConfig = cfgRes.value;
      if (cfgRes.value.map_sync_status === 'syncing') {
        this.mapSyncing = true;
        this.#startMapSyncPoll();
      } else if (cfgRes.value.map_sync_status === 'error') {
        this.mapSyncing = false;
        this.mapSyncError = cfgRes.value.map_sync_error ?? 'Road graph download failed.';
      } else if (cfgRes.value.graph_loaded) {
        this.mapSyncing = false;
        this.mapSyncError = null;
        this.#stopMapSyncPoll();
      }
    }
    if (listRes.status === 'fulfilled') {
      this.savedRoutes = listRes.value.routes ?? [];
    }
    if (trailRes.status === 'fulfilled' && Array.isArray(trailRes.value?.points)) {
      this.#rawTrail = trailRes.value.points.slice();
      this.trail = downsampleTrail(this.#rawTrail, TRAIL_MAX_POINTS);
    }
    this.#syncActiveRouteFetch();
    if (this.mapMode === 'svg' && this.mapConfig?.has_basemap) {
      void this.#loadBasemap();
    }
    this.#maybeAutoFrame();
  }

  async #loadBasemap() {
    if (!this.client || this.basemap) return;
    try {
      const data = await this.client.getBasemap();
      if (data?.bounds) {
        this.basemap = data;
      }
    } catch {
      // Grid-only fallback remains fully functional if basemap JSON isn't installed.
    }
  }

  #stopMapSyncPoll() {
    if (this.#mapSyncPollTimer !== null) {
      window.clearInterval(this.#mapSyncPollTimer);
      this.#mapSyncPollTimer = null;
    }
  }

  #startMapSyncPoll() {
    if (this.#mapSyncPollTimer !== null) return;
    this.#mapSyncPollTimer = window.setInterval(() => {
      void this.#pollMapConfigOnce();
    }, 1000);
  }

  async #pollMapConfigOnce() {
    if (!this.client) {
      this.#stopMapSyncPoll();
      return;
    }
    try {
      const cfg = await this.client.getMapConfig();
      const prevLoaded = Boolean(this.mapConfig?.graph_loaded);
      this.mapConfig = cfg;
      if (cfg.graph_loaded) {
        this.mapSyncing = false;
        this.mapSyncError = null;
        this.#stopMapSyncPoll();
        if (!prevLoaded && this.showRoads) {
          this.roadsData = null;
          void this.#loadRoads();
        }
        return;
      }
      if (cfg.map_sync_status === 'syncing' || cfg.graph_loading) {
        this.mapSyncing = true;
        return;
      }
      if (cfg.map_sync_status === 'error') {
        this.mapSyncing = false;
        this.mapSyncError = cfg.map_sync_error ?? 'Road graph download failed.';
        this.#stopMapSyncPoll();
        return;
      }
      this.mapSyncing = false;
      this.#stopMapSyncPoll();
    } catch {
      // Keep polling on transient network blip while user waits.
    }
  }

  async #triggerMapSync() {
    if (!this.client || this.mapSyncing) return;
    this.mapSyncing = true;
    this.mapSyncError = null;
    try {
      const res = await this.client.syncMapData(false);
      if (res?.map_sync_status === 'error') {
        this.mapSyncing = false;
        this.mapSyncError = res.error ?? 'Road graph download failed.';
        return;
      }
      this.#startMapSyncPoll();
      void this.#pollMapConfigOnce();
    } catch (err) {
      this.mapSyncing = false;
      this.mapSyncError = err instanceof Error ? err.message : 'Road graph download failed.';
    }
  }

  /** @param {boolean} floating */
  #renderMapDownloadBanner(floating) {
    if (!this.mapConfig || this.mapConfig.graph_loaded || this.mapConfig.graph_loading) {
      return null;
    }
    const busy = this.mapSyncing || this.mapConfig.map_sync_status === 'syncing';
    const errText =
      this.mapSyncError ??
      (this.mapConfig.map_sync_status === 'error'
        ? (this.mapConfig.map_sync_error ?? 'Road graph download failed.')
        : null);
    return html`
      <div
        class="routes-map-download ${floating ? 'routes-card is-floating' : ''}"
        data-testid="routes-map-download-banner"
      >
        <div class="routes-map-download-row">
          <span class="routes-map-download-text">
            Road graph not downloaded (straight-line routing).
          </span>
          <button
            type="button"
            class="keycap compact"
            data-testid="btn-download-road-graph"
            ?disabled=${busy}
            @click=${() => this.#triggerMapSync()}
          >
            ${busy ? 'Downloading…' : 'Download (~8 MB)'}
          </button>
        </div>
        ${errText ? html`<p class="routes-map-download-err" role="alert">${errText}</p>` : null}
      </div>
    `;
  }

  async #refreshRoutes() {
    if (!this.client) return;
    try {
      const res = await this.client.listRoutes();
      this.savedRoutes = res.routes ?? [];
    } catch {
      // Keep current list on transient fetch error.
    }
  }

  #syncActiveRouteFetch() {
    const activeId = this.snapshot?.active_route?.id ?? null;
    if (!activeId) {
      if (this.#fetchedActiveRouteId !== null || this.activeRouteDef !== null) {
        this.#fetchedActiveRouteId = null;
        this.activeRouteDef = null;
      }
      return;
    }
    if (activeId === this.#fetchedActiveRouteId || !this.client) return;
    this.#fetchedActiveRouteId = activeId;
    void this.client
      .getRoute(activeId)
      .then((def) => {
        if (this.#fetchedActiveRouteId === activeId) {
          this.activeRouteDef = def;
        }
      })
      .catch(() => {
        if (this.#fetchedActiveRouteId === activeId) {
          this.#fetchedActiveRouteId = null;
        }
      });
  }

  #ingestLivePosition() {
    const s = this.snapshot;
    if (!s) return;
    const prevElapsed = this.#lastElapsedS;
    const rideReset =
      prevElapsed !== null &&
      ((s.elapsed_s + 5 < prevElapsed && s.elapsed_s <= 5) ||
        (s.distance_m === 0 && prevElapsed > 0 && s.elapsed_s === 0));
    this.#lastElapsedS = s.elapsed_s;
    if (rideReset) {
      this.#rawTrail = [];
      this.trail = [];
    }

    if (!this.#hasLiveRiderPos()) return;
    const px = /** @type {number} */ (s.pos_x);
    const py = /** @type {number} */ (s.pos_y);
    const last = this.#rawTrail.at(-1);
    if (!last || Math.hypot(px - last.x, py - last.y) >= TRAIL_MIN_STEP_M) {
      this.#rawTrail.push({ x: px, y: py, z: 0 });
      this.trail = downsampleTrail(this.#rawTrail, TRAIL_MAX_POINTS);
    }
  }

  #activateSvgFallback() {
    if (this.mapMode === 'svg') return;
    this.#destroyMap();
    this.mapMode = 'svg';
    if (this.mapConfig?.has_basemap) {
      void this.#loadBasemap();
    }
  }

  #initMap() {
    const container = this.querySelector('.routes-maplibre-host');
    if (!(container instanceof HTMLElement)) return;
    try {
      ensurePmtilesProtocol();
      const map = new maplibregl.Map({
        container,
        style: buildMapStyle(this.mapTheme),
        center: INITIAL_CENTER,
        zoom: INITIAL_ZOOM,
        minZoom: 8,
        maxZoom: 16,
        maxBounds: MAP_MAX_BOUNDS,
        attributionControl: false,
        dragRotate: false,
        pitchWithRotate: false,
      });

      map.on('style.load', () => {
        this.#mapStyleReady = true;
        this.#syncRoadsOverlay();
        this.#syncTrailOverlay();
        this.#syncActiveRouteOverlay();
        const view = deriveRouteView(this.draft, this.derivedSnap, { snapping: this.snapping });
        this.#syncMapRouteLayer(view);
        if (canSyncMarkers(this.#interaction)) {
          this.#markersDirty = false;
          this.#syncAnchorMarkers(view);
        } else {
          this.#markersDirty = true;
        }
        this.#syncHoveredAnchorDot();
        this.#syncRiderMarker();
        this.#maybeAutoFrame();
      });

      map.on('dragstart', () => {
        this.#hasAutoFramed = true;
      });

      map.on('zoomstart', (ev) => {
        if (ev?.originalEvent) {
          this.#hasAutoFramed = true;
        }
      });

      map.on('load', () => {
        map.resize();
      });

      map.on('sourcedata', (ev) => {
        if (ev.sourceId === 'leonida' && ev.isSourceLoaded) {
          this.#mapTileLoaded = true;
        }
      });

      map.on('error', (ev) => {
        const errMsg = String(ev?.error?.message ?? '');
        const isTileOrGlErr =
          !this.#mapTileLoaded || /webgl|gpu|context|pmtiles|failed to fetch|network/i.test(errMsg);
        if (isTileOrGlErr) {
          this.#activateSvgFallback();
        }
      });

      map.on('mousemove', 'route-hit', (ev) => {
        if (
          this.viewMode !== 'edit' ||
          !canShowLineHover(this.#interaction) ||
          this.draft.controlPoints.length < 2 ||
          (ev.originalEvent?.target instanceof Element &&
            ev.originalEvent.target.closest('.map-anchor-pin')) ||
          (map.getLayer('route-anchors-dots-layer') &&
            map.queryRenderedFeatures(ev.point, { layers: ['route-anchors-dots-layer'] }).length >
              0)
        ) {
          this.#updateLineHoverMarker(null, false);
          return;
        }
        const [gx, gy] = lngLatToGame(ev.lngLat.lng, ev.lngLat.lat);
        const leg = this.#findClosestLeg(gx, gy);
        if (!leg) return;
        map.getCanvas().style.cursor = 'pointer';
        this.#updateLineHoverMarker({ x: leg.closestX, y: leg.closestY }, false);
      });

      map.on('mouseleave', 'route-hit', () => {
        if (this.#interaction.kind === 'shaping-leg') return;
        map.getCanvas().style.cursor = '';
        this.#updateLineHoverMarker(null, false);
      });

      map.on('mousedown', 'route-hit', (ev) => {
        if (
          this.viewMode !== 'edit' ||
          ev.originalEvent.button !== 0 ||
          this.draft.controlPoints.length < 2 ||
          (ev.originalEvent.target instanceof Element &&
            ev.originalEvent.target.closest('.map-anchor-pin')) ||
          (map.getLayer('route-anchors-dots-layer') &&
            map.queryRenderedFeatures(ev.point, { layers: ['route-anchors-dots-layer'] }).length >
              0)
        ) {
          return;
        }
        const [gx, gy] = lngLatToGame(ev.lngLat.lng, ev.lngLat.lat);
        const leg = this.#findClosestLeg(gx, gy);
        if (!leg) return;

        const next = startLegShape(this.#interaction, {
          insertIndex: leg.insertIndex,
          prev: leg.prev,
          next: leg.next,
          startX: ev.originalEvent.clientX,
          startY: ev.originalEvent.clientY,
          x: leg.closestX,
          y: leg.closestY,
        });
        if (next === this.#interaction) return;

        ev.preventDefault();
        this.#transition(next);
        map.dragPan.disable();
        this.#updateLineHoverMarker({ x: leg.closestX, y: leg.closestY }, false);

        this.#onMapLineMove = (moveEv) => {
          if (this.#interaction.kind !== 'shaping-leg') return;
          const moved =
            this.#interaction.moved ||
            Math.hypot(
              moveEv.originalEvent.clientX - this.#interaction.startX,
              moveEv.originalEvent.clientY - this.#interaction.startY,
            ) >= SHAPE_DRAG_THRESHOLD_PX;
          if (!moved) return;
          const [mx, my] = lngLatToGame(moveEv.lngLat.lng, moveEv.lngLat.lat);
          const nextState = moveLegShape(this.#interaction, { x: mx, y: my, moved: true });
          this.#transition(nextState);
          if (nextState.kind !== 'shaping-leg') return;
          map.getCanvas().style.cursor = 'grabbing';
          this.#updateLineHoverMarker({ x: mx, y: my }, true);
          this.#syncRubberBand(this.#rubberBandPts(nextState.prev, mx, my, nextState.next));
        };

        this.#onMapLineUp = () => {
          const { state: committed, effect } = commitInteraction(this.#interaction, Date.now());
          if (effect.type === 'insert-anchor') {
            if (this.#insertAnchor(effect.insertIndex, effect.x, effect.y)) {
              this.#markersDirty = false;
            }
          }
          this.#transition(committed);
        };

        map.on('mousemove', this.#onMapLineMove);
        window.addEventListener('mouseup', this.#onMapLineUp, { once: true });
      });

      map.on('mouseenter', 'route-anchors-dots-layer', (ev) => {
        if (this.viewMode !== 'edit') return;
        const idx = ev.features?.[0]?.properties?.index;
        if (typeof idx === 'number' && Number.isFinite(idx)) {
          map.getCanvas().style.cursor = 'pointer';
          this.hoveredAnchorIdx = idx;
        }
      });

      map.on('mouseleave', 'route-anchors-dots-layer', () => {
        if (this.#interaction.kind !== 'shaping-leg') {
          map.getCanvas().style.cursor = '';
        }
        this.hoveredAnchorIdx = null;
      });

      map.on('click', 'route-anchors-dots-layer', (ev) => {
        if (this.viewMode !== 'edit') return;
        const idx = ev.features?.[0]?.properties?.index;
        if (typeof idx === 'number' && Number.isFinite(idx)) {
          ev.originalEvent?.stopPropagation();
          this.focusedAnchorIdx = idx;
          this.hoveredAnchorIdx = null;
        }
      });

      map.on('touchstart', 'route-hit', (ev) => {
        const orig = ev.originalEvent;
        if (
          this.viewMode !== 'edit' ||
          orig.touches.length !== 1 ||
          this.draft.controlPoints.length < 2 ||
          (orig.target instanceof Element && orig.target.closest('.map-anchor-pin')) ||
          (map.getLayer('route-anchors-dots-layer') &&
            map.queryRenderedFeatures(ev.point, { layers: ['route-anchors-dots-layer'] }).length >
              0)
        ) {
          return;
        }
        const [gx, gy] = lngLatToGame(ev.lngLat.lng, ev.lngLat.lat);
        const leg = this.#findClosestLeg(gx, gy);
        if (!leg) return;

        const touch = orig.touches[0];
        const next = startLegShape(this.#interaction, {
          insertIndex: leg.insertIndex,
          prev: leg.prev,
          next: leg.next,
          startX: touch.clientX,
          startY: touch.clientY,
          x: leg.closestX,
          y: leg.closestY,
        });
        if (next === this.#interaction) return;

        ev.preventDefault();
        this.#transition(next);
        map.dragPan.disable();
        this.#updateLineHoverMarker({ x: leg.closestX, y: leg.closestY }, false);

        this.#onMapLineTouchMove = (moveEv) => {
          if (this.#interaction.kind !== 'shaping-leg') return;
          if (moveEv.originalEvent.touches.length !== 1) {
            this.#cancelInteraction();
            return;
          }
          const t = moveEv.originalEvent.touches[0];
          const moved =
            this.#interaction.moved ||
            Math.hypot(
              t.clientX - this.#interaction.startX,
              t.clientY - this.#interaction.startY,
            ) >= SHAPE_DRAG_THRESHOLD_PX;
          if (!moved) return;
          const [mx, my] = lngLatToGame(moveEv.lngLat.lng, moveEv.lngLat.lat);
          const nextState = moveLegShape(this.#interaction, { x: mx, y: my, moved: true });
          this.#transition(nextState);
          if (nextState.kind !== 'shaping-leg') return;
          this.#updateLineHoverMarker({ x: mx, y: my }, true);
          this.#syncRubberBand(this.#rubberBandPts(nextState.prev, mx, my, nextState.next));
        };

        this.#onMapLineTouchEnd = () => {
          const { state: committed, effect } = commitInteraction(this.#interaction, Date.now());
          if (effect.type === 'insert-anchor') {
            if (this.#insertAnchor(effect.insertIndex, effect.x, effect.y)) {
              this.#markersDirty = false;
            }
          }
          this.#transition(committed);
        };

        this.#onMapLineTouchCancel = () => {
          this.#cancelInteraction();
        };

        map.on('touchmove', this.#onMapLineTouchMove);
        window.addEventListener('touchend', this.#onMapLineTouchEnd, { once: true });
        window.addEventListener('touchcancel', this.#onMapLineTouchCancel, { once: true });
      });

      map.on('click', (ev) => {
        if (this.viewMode !== 'edit') return;
        const now = Date.now();
        this.#interaction = expireCooldown(this.#interaction, now);
        if (
          !canAppendOnClick(this.#interaction, now) ||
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
        this.#appendAnchor(x, y);
      });

      this.#map = map;

      if (typeof ResizeObserver !== 'undefined') {
        this.#resizeObserver?.disconnect();
        this.#resizeObserver = new ResizeObserver(() => {
          this.#map?.resize();
        });
        this.#resizeObserver.observe(container);
      }
    } catch {
      this.#activateSvgFallback();
    }
  }

  /** @param {MapInteraction} next */
  #transition(next) {
    const prev = this.#interaction;
    this.#interaction = next;
    if (prev.kind === next.kind) return;

    if (prev.kind === 'shaping-leg') {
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
      this.#onMapLineMove = null;
      this.#onMapLineUp = null;
      this.#onMapLineTouchMove = null;
      this.#onMapLineTouchEnd = null;
      this.#onMapLineTouchCancel = null;
      if (this.#map) {
        this.#map.dragPan.enable();
        this.#map.getCanvas().style.cursor = '';
      }
      this.#updateLineHoverMarker(null, false);
      this.svgLineHover = null;
    }

    if (isInteractiveDrag(prev) && !isInteractiveDrag(next)) {
      this.#syncRubberBand([]);
      this.svgRubberBand = [];
      if (prev.kind === 'dragging-anchor' && next.kind === 'idle') {
        this.#markersDirty = true;
      }
      if (this.#markersDirty && canSyncMarkers(next)) {
        this.#markersDirty = false;
        this.#syncAnchorMarkers(
          deriveRouteView(this.draft, this.derivedSnap, { snapping: this.snapping }),
        );
      }
    }
  }

  #cancelInteraction() {
    this.#transition(cancelInteraction());
  }

  /**
   * @param {number} index
   * @param {DisplayControlPoint[]} [points]
   * @returns {{ prev: DisplayControlPoint | null; next: DisplayControlPoint | null }}
   */
  #neighborAnchors(index, points = deriveRouteView(this.draft, this.derivedSnap).displayPoints) {
    const len = points.length;
    const prev =
      index > 0 ? points[index - 1] : this.draft.loopRoute && len >= 2 ? points[len - 1] : null;
    const next =
      index < len - 1 ? points[index + 1] : this.draft.loopRoute && len >= 2 ? points[0] : null;
    return { prev, next };
  }

  #destroyMap() {
    this.#cancelInteraction();
    this.#markersDirty = false;
    this.#resizeObserver?.disconnect();
    this.#resizeObserver = null;
    for (const m of this.#anchorMarkers) {
      m.remove();
    }
    this.#anchorMarkers = [];
    this.#lineHoverMarker?.remove();
    this.#lineHoverMarker = null;
    this.#riderMarker?.remove();
    this.#riderMarker = null;
    this.#riderChevronEl = null;
    this.#mapStyleReady = false;
    this.#mapTileLoaded = false;
    if (this.#map) {
      try {
        this.#map.remove();
      } catch {
        // Ignore teardown errors on lost WebGL contexts.
      }
      this.#map = null;
    }
  }

  /**
   * Build the 2- or 3-point rubber-band polyline `[prev, cursor, next]`.
   * @param {{ x: number; y: number; z?: number | null } | null} prev
   * @param {number} x
   * @param {number} y
   * @param {{ x: number; y: number; z?: number | null } | null} next
   * @returns {RoutePoint[]}
   */
  #rubberBandPts(prev, x, y, next) {
    /** @type {RoutePoint[]} */
    const pts = [];
    if (prev) pts.push({ x: prev.x, y: prev.y, z: prev.z ?? 0 });
    pts.push({ x, y, z: 0 });
    if (next) pts.push({ x: next.x, y: next.y, z: next.z ?? 0 });
    return pts.length >= 2 ? pts : [];
  }

  /**
   * Project `(px, py)` onto the closest segment of the draft geometry and find its enclosing anchor leg.
   * @param {number} px
   * @param {number} py
   */
  #findClosestLeg(px, py) {
    const view = deriveRouteView(this.draft, this.derivedSnap);
    const pts = view.displayPoints;
    const m = pts.length;
    const geom = view.canonicalGeometry;
    if (m < 2 || geom.length < 2) return null;

    let bestSeg = 0;
    let bestD2 = Number.POSITIVE_INFINITY;
    let closestX = geom[0].x;
    let closestY = geom[0].y;

    for (let j = 0; j < geom.length - 1; j += 1) {
      const ax = geom[j].x;
      const ay = geom[j].y;
      const bx = geom[j + 1].x;
      const by = geom[j + 1].y;
      const vx = bx - ax;
      const vy = by - ay;
      const len2 = vx * vx + vy * vy;
      const t =
        len2 > 1e-6 ? Math.max(0, Math.min(1, ((px - ax) * vx + (py - ay) * vy) / len2)) : 0;
      const cx = ax + vx * t;
      const cy = ay + vy * t;
      const dx = px - cx;
      const dy = py - cy;
      const d2 = dx * dx + dy * dy;
      if (d2 < bestD2) {
        bestD2 = d2;
        bestSeg = j;
        closestX = cx;
        closestY = cy;
      }
    }

    const anchorIdx =
      view.anchorGeomOffsets.length === m
        ? view.anchorGeomOffsets
        : anchorGeomIndices(pts, geom, this.draft.loopRoute);
    let legIdx = 0;
    for (let k = 0; k < m - 1; k += 1) {
      if (bestSeg >= anchorIdx[k] && bestSeg < anchorIdx[k + 1]) {
        legIdx = k;
        break;
      }
      if (k === m - 2) {
        legIdx = this.draft.loopRoute && bestSeg >= anchorIdx[m - 1] ? m - 1 : m - 2;
      }
    }

    const insertIndex = legIdx + 1;
    const prev = pts[legIdx];
    const next = insertIndex < m ? pts[insertIndex] : this.draft.loopRoute ? pts[0] : null;
    return { insertIndex, prev, next, closestX, closestY, distSq: bestD2 };
  }

  #maybeAutoFrame() {
    if (this.#hasAutoFramed || this.viewMode !== 'view') return;
    if (this.#map && !this.#mapStyleReady) return;
    const activeGeom = this.#activeOverlayGeometry();
    if (activeGeom.length >= 2) {
      this.#hasAutoFramed = true;
      this.#fitPoints(activeGeom);
      return;
    }
    if (this.trail.length >= 2) {
      this.#hasAutoFramed = true;
      this.#fitPoints(this.trail);
    }
  }

  #activeOverlayGeometry() {
    const def = this.activeRouteDef;
    if (!def || def.geometry.length < 2) return [];
    const reverse = this.snapshot?.active_route?.reverse ?? def.reverse;
    return reverse ? [...def.geometry].reverse() : def.geometry;
  }

  #toggleRoads() {
    const next = !this.showRoads;
    this.showRoads = next;
    if (next && !this.roadsData && !this.roadsLoading) {
      void this.#loadRoads();
    }
  }

  async #loadRoads() {
    if (!this.client || this.roadsLoading) return;
    this.roadsLoading = true;
    this.roadsError = null;
    try {
      const payload = await this.client.getMapRoads();
      this.roadsData = payload;
    } catch (err) {
      this.roadsError = err instanceof Error ? err.message : 'Failed to load roads';
    } finally {
      this.roadsLoading = false;
    }
  }

  #getRoadsGeoJson() {
    if (!this.roadsData) {
      this.#roadsGeoJson = null;
      this.#roadsGeoJsonSource = null;
      return EMPTY_MULTI_LINE_FC;
    }
    if (this.#roadsGeoJsonSource !== this.roadsData || !this.#roadsGeoJson) {
      this.#roadsGeoJsonSource = this.roadsData;
      this.#roadsGeoJson = buildRoadsGeoJson(this.roadsData, gameToLngLat);
    }
    return this.#roadsGeoJson;
  }

  #getSvgRoadPaths() {
    if (!this.showRoads || !this.roadsData?.lines) return [];
    const theme = this.mapTheme;
    if (
      this.#svgRoadPathsSource !== this.roadsData ||
      this.#svgRoadPathsTheme !== theme ||
      !this.#svgRoadPaths
    ) {
      const linesByClass = this.roadsData.lines;
      this.#svgRoadPathsSource = this.roadsData;
      this.#svgRoadPathsTheme = theme;
      this.#svgRoadPaths = ROAD_LAYER_SPECS.map((spec) => {
        const rawLines = Array.isArray(linesByClass[spec.key]) ? linesByClass[spec.key] : [];
        let d = '';
        for (const flat of rawLines) {
          if (!Array.isArray(flat) || flat.length < 4) continue;
          let started = false;
          for (let i = 0; i + 1 < flat.length; i += 2) {
            const x = flat[i];
            const y = flat[i + 1];
            if (!Number.isFinite(x) || !Number.isFinite(y)) continue;
            d += `${started ? 'L' : 'M'}${x.toFixed(0)} ${(-y).toFixed(0)} `;
            started = true;
          }
        }
        return {
          key: spec.key,
          color: roadColorForTheme(spec, theme),
          dash: spec.svgDash,
          width: spec.widthMin,
          opacity: theme === 'day' ? spec.opacityDay : spec.opacityNight,
          d: d.trim(),
        };
      }).filter((item) => item.d.length > 0);
    }
    return this.#svgRoadPaths;
  }

  #syncRoadsOverlay() {
    if (!this.#map || !this.#mapStyleReady) return;
    const src = this.#map.getSource('road-graph-overlay');
    const visible = Boolean(this.showRoads && this.roadsData);
    if (src && 'setData' in src && typeof src.setData === 'function') {
      src.setData(visible ? this.#getRoadsGeoJson() : EMPTY_MULTI_LINE_FC);
    }
    for (const spec of ROAD_LAYER_SPECS) {
      const layerId = `road-graph-${spec.key}`;
      if (!this.#map.getLayer(layerId)) continue;
      this.#map.setLayoutProperty(layerId, 'visibility', visible ? 'visible' : 'none');
      this.#map.setPaintProperty(layerId, 'line-color', roadColorForTheme(spec, this.mapTheme));
      this.#map.setPaintProperty(layerId, 'line-opacity', roadOpacityPaint(spec, this.mapTheme));
    }
  }

  #syncTrailOverlay() {
    if (!this.#map || !this.#mapStyleReady) return;
    const src = this.#map.getSource('ride-trail');
    if (src && 'setData' in src && typeof src.setData === 'function') {
      src.setData(pointsToLineFc(this.trail));
    }
  }

  #syncActiveRouteOverlay() {
    if (!this.#map || !this.#mapStyleReady) return;
    const src = this.#map.getSource('active-route-line');
    if (src && 'setData' in src && typeof src.setData === 'function') {
      src.setData(pointsToLineFc(this.#activeOverlayGeometry()));
    }
  }

  /** @param {RouteView} [view] */
  #syncMapRouteLayer(
    view = deriveRouteView(this.draft, this.derivedSnap, { snapping: this.snapping }),
  ) {
    if (!this.#map || !this.#mapStyleReady) return;
    const src = this.#map.getSource('route-line');
    if (src && 'setData' in src && typeof src.setData === 'function') {
      src.setData(this.viewMode === 'edit' ? pointsToLineFc(view.geometry) : EMPTY_LINE_FC);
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

  #syncHoveredAnchorDot() {
    if (!this.#map || !this.#mapStyleReady) return;
    if (!this.#map.getLayer('route-anchors-dot-hover')) return;
    this.#map.setFilter('route-anchors-dot-hover', [
      '==',
      ['get', 'index'],
      this.hoveredAnchorIdx ?? -1,
    ]);
  }

  /** @param {RoutePoint[]} pts */
  #syncRubberBand(pts) {
    if (!this.#map || !this.#mapStyleReady) return;
    const src = this.#map.getSource('route-rubberband');
    if (src && 'setData' in src && typeof src.setData === 'function') {
      src.setData(pointsToLineFc(pts));
    }
  }

  /**
   * @param {{ x: number; y: number } | null} pt
   * @param {boolean} dragging
   */
  #updateLineHoverMarker(pt, dragging) {
    if (!this.#map || !pt) {
      this.#lineHoverMarker?.remove();
      this.#lineHoverMarker = null;
      return;
    }
    const lngLat = gameToLngLat(pt.x, pt.y);
    if (!this.#lineHoverMarker) {
      const el = document.createElement('div');
      el.className = `map-line-hover-dot${dragging ? ' is-dragging' : ''}`;
      el.title = 'Drag or click to reshape';
      this.#lineHoverMarker = new maplibregl.Marker({ element: el, anchor: 'center' })
        .setLngLat(lngLat)
        .addTo(this.#map);
    } else {
      this.#lineHoverMarker.setLngLat(lngLat);
      this.#lineHoverMarker.getElement().className = `map-line-hover-dot${dragging ? ' is-dragging' : ''}`;
    }
  }

  /** @param {RouteView} [view] */
  #syncAnchorMarkers(
    view = deriveRouteView(this.draft, this.derivedSnap, { snapping: this.snapping }),
  ) {
    for (const m of this.#anchorMarkers) {
      m.remove();
    }
    this.#anchorMarkers = [];
    if (!this.#map) return;
    if (this.viewMode !== 'edit') {
      const dotSrc = this.#mapStyleReady ? this.#map.getSource('route-anchors-dots') : null;
      if (dotSrc && 'setData' in dotSrc && typeof dotSrc.setData === 'function') {
        dotSrc.setData(EMPTY_POINT_FC);
      }
      return;
    }

    const list = view.displayPoints;
    const n = list.length;
    const rev = this.draft.reverseRoute && n > 1;
    const clustered = n > ANCHOR_CLUSTER_THRESHOLD;
    /** @type {Array<GeoJSON.Feature<GeoJSON.Point>>} */
    const dotFeatures = [];

    for (let i = 0; i < n; i += 1) {
      const a = list[i];
      const effIdx = rev ? n - 1 - i : i;
      const isStart = effIdx === 0;
      const isEnd = effIdx === n - 1 && n > 1;
      const isPromoted = this.focusedAnchorIdx === i;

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

      const el = document.createElement('div');
      const roleCls = isStart ? ' is-start' : isEnd ? ' is-end' : '';
      const focusCls = this.focusedAnchorIdx === i ? ' is-focused' : '';
      const labelNum = effIdx + 1;
      el.className = `map-anchor-pin is-draggable${roleCls}${focusCls}`;
      el.title = `Point ${labelNum} — drag to move (${Math.round(a.x)}, ${Math.round(a.y)})`;
      const inner = document.createElement('span');
      inner.className = 'map-anchor-pin-inner';
      inner.textContent = String(labelNum);
      el.appendChild(inner);
      el.addEventListener('click', (ev) => {
        ev.stopPropagation();
        this.focusedAnchorIdx = i;
      });

      const marker = new maplibregl.Marker({ element: el, anchor: 'center', draggable: true })
        .setLngLat(gameToLngLat(a.x, a.y))
        .addTo(this.#map);

      marker.on('dragstart', () => {
        const ll = marker.getLngLat();
        const [gx, gy] = lngLatToGame(ll.lng, ll.lat);
        const { prev, next: nextAnchor } = this.#neighborAnchors(i);
        const next = startAnchorDrag(this.#interaction, {
          index: i,
          startX: gx,
          startY: gy,
          x: gx,
          y: gy,
          prev,
          next: nextAnchor,
        });
        if (next === this.#interaction) return;
        this.#transition(next);
        this.focusedAnchorIdx = i;
        this.#updateLineHoverMarker(null, false);
        this.#syncRubberBand(this.#rubberBandPts(prev, gx, gy, nextAnchor));
      });

      marker.on('drag', () => {
        if (this.#interaction.kind !== 'dragging-anchor' || this.#interaction.index !== i) return;
        const ll = marker.getLngLat();
        const [gx, gy] = lngLatToGame(ll.lng, ll.lat);
        const next = moveAnchorDrag(this.#interaction, { x: gx, y: gy, moved: true });
        this.#transition(next);
        if (next.kind === 'dragging-anchor') {
          this.#syncRubberBand(this.#rubberBandPts(next.prev, gx, gy, next.next));
        }
      });

      marker.on('dragend', () => {
        if (this.#interaction.kind !== 'dragging-anchor' || this.#interaction.index !== i) return;
        const ll = marker.getLngLat();
        const [gx, gy] = lngLatToGame(ll.lng, ll.lat);
        const moved =
          this.#interaction.moved ||
          Math.hypot(gx - this.#interaction.startX, gy - this.#interaction.startY) > 0.01;
        const finalState = moveAnchorDrag(this.#interaction, { x: gx, y: gy, moved });
        const { state: committed, effect } = commitInteraction(finalState, Date.now());
        if (effect.type === 'move-anchor') {
          if (this.#updateAnchorPosition(effect.index, effect.x, effect.y)) {
            this.#markersDirty = false;
          }
        }
        this.#transition(committed);
      });

      this.#anchorMarkers.push(marker);
    }

    const dotSrc = this.#mapStyleReady ? this.#map.getSource('route-anchors-dots') : null;
    if (dotSrc && 'setData' in dotSrc && typeof dotSrc.setData === 'function') {
      dotSrc.setData(
        dotFeatures.length > 0
          ? { type: 'FeatureCollection', features: dotFeatures }
          : EMPTY_POINT_FC,
      );
    }
    this.#syncHoveredAnchorDot();
  }

  #hasLiveRiderPos() {
    const s = this.snapshot;
    if (!s || s.game_state === 'WAIT') return false;
    return Number.isFinite(s.pos_x) && Number.isFinite(s.pos_y);
  }

  #syncRiderMarker() {
    if (!this.#map) return;
    if (!this.#hasLiveRiderPos()) {
      this.#riderMarker?.remove();
      this.#riderMarker = null;
      this.#riderChevronEl = null;
      return;
    }
    const posX = /** @type {number} */ (this.snapshot?.pos_x);
    const posY = /** @type {number} */ (this.snapshot?.pos_y);
    const bearing = gtaHeadingToBearing(this.snapshot?.heading_rad ?? 0);
    const lngLat = gameToLngLat(posX, posY);

    if (!this.#riderMarker) {
      const el = document.createElement('div');
      el.className = 'map-rider-pin';
      el.title = 'Live Rider Position';
      el.innerHTML =
        '<svg viewBox="0 0 24 24" width="22" height="22"><polygon points="12,2 20,20 12,15.5 4,20" fill="#22c55e" stroke="#0a0e14" stroke-width="2.2" stroke-linejoin="round"/></svg>';
      const chevron = /** @type {HTMLElement | null} */ (el.firstElementChild);
      this.#riderChevronEl = chevron;
      this.#riderMarker = new maplibregl.Marker({ element: el, anchor: 'center' })
        .setLngLat(lngLat)
        .addTo(this.#map);
    } else {
      this.#riderMarker.setLngLat(lngLat);
    }

    if (this.#riderChevronEl) {
      this.#riderChevronEl.style.transform = `rotate(${bearing.toFixed(1)}deg)`;
    }
  }

  /** @param {'night' | 'day'} theme */
  #setMapTheme(theme) {
    if (this.mapTheme === theme) return;
    this.mapTheme = theme;
    if (this.#map) {
      this.#mapStyleReady = false;
      this.#map.setStyle(buildMapStyle(theme));
    }
  }

  #zoomIn() {
    if (this.#map) {
      this.#map.zoomIn({ duration: prefersReducedMotion() ? 0 : 220 });
    } else {
      this.#svgZoom(0.75);
    }
  }

  #zoomOut() {
    if (this.#map) {
      this.#map.zoomOut({ duration: prefersReducedMotion() ? 0 : 220 });
    } else {
      this.#svgZoom(1.33);
    }
  }

  #resetView() {
    if (this.#map) {
      this.#map.easeTo({
        center: INITIAL_CENTER,
        zoom: INITIAL_ZOOM,
        duration: prefersReducedMotion() ? 0 : 350,
      });
    } else {
      this.#svgResetView();
    }
  }

  #centerOnRider() {
    if (!this.#hasLiveRiderPos()) return;
    const posX = /** @type {number} */ (this.snapshot?.pos_x);
    const posY = /** @type {number} */ (this.snapshot?.pos_y);
    if (this.#map) {
      this.#map.easeTo({
        center: gameToLngLat(posX, posY),
        zoom: Math.max(this.#map.getZoom(), 13),
        duration: prefersReducedMotion() ? 0 : 450,
      });
    } else {
      const span = 2200;
      this.svgView = {
        x: posX - span * 0.5,
        y: -posY - span * 0.5,
        w: span,
        h: span,
      };
    }
  }

  /** @param {RoutePoint[]} points */
  #fitPoints(points) {
    if (points.length === 0) return;
    let minX = Number.POSITIVE_INFINITY;
    let maxX = Number.NEGATIVE_INFINITY;
    let minY = Number.POSITIVE_INFINITY;
    let maxY = Number.NEGATIVE_INFINITY;
    for (const p of points) {
      if (p.x < minX) minX = p.x;
      if (p.x > maxX) maxX = p.x;
      if (p.y < minY) minY = p.y;
      if (p.y > maxY) maxY = p.y;
    }
    if (!Number.isFinite(minX)) return;

    if (this.#map) {
      const motionDur = prefersReducedMotion() ? 0 : 400;
      if (points.length === 1 || (maxX - minX < 20 && maxY - minY < 20)) {
        this.#map.easeTo({ center: gameToLngLat(minX, minY), zoom: 13.5, duration: motionDur });
      } else {
        const sw = gameToLngLat(minX, minY);
        const ne = gameToLngLat(maxX, maxY);
        const wide = this.clientWidth >= 901;
        const padding = wide
          ? {
              top: 64,
              bottom: 148,
              left: this.builderCollapsed ? 64 : 352,
              right: this.savedCollapsed ? 64 : 332,
            }
          : { top: 88, bottom: 28, left: 28, right: 28 };
        this.#map.fitBounds([sw, ne], {
          padding,
          maxZoom: 14.5,
          duration: prefersReducedMotion() ? 0 : 450,
        });
      }
    } else {
      const pad = Math.max(350, Math.max(maxX - minX, maxY - minY) * 0.18);
      const w = Math.max(1000, maxX - minX + pad * 2);
      const h = Math.max(1000, maxY - minY + pad * 2);
      const cx = (minX + maxX) * 0.5;
      const cy = (minY + maxY) * 0.5;
      this.svgView = { x: cx - w * 0.5, y: -cy - h * 0.5, w, h };
    }
  }

  /**
   * @param {number} x
   * @param {number} y
   */
  #appendAnchor(x, y) {
    const next = appendControlPoint(this.draft, x, y);
    if (next === this.draft) return;
    this.#loadSeq += 1;
    this.feedback = null;
    this.draft = next;
    this.focusedAnchorIdx = next.controlPoints.length - 1;
  }

  /**
   * @param {number} index
   * @param {number} x
   * @param {number} y
   * @returns {boolean}
   */
  #updateAnchorPosition(index, x, y) {
    const next = moveControlPoint(this.draft, index, x, y);
    if (next === this.draft) return false;
    this.#loadSeq += 1;
    this.feedback = null;
    this.draft = next;
    this.focusedAnchorIdx = index;
    return true;
  }

  /**
   * @param {number} index
   * @param {number} x
   * @param {number} y
   * @returns {boolean}
   */
  #insertAnchor(index, x, y) {
    const clamped = Math.max(0, Math.min(this.draft.controlPoints.length, index));
    const next = insertControlPoint(this.draft, index, x, y);
    if (next === this.draft) return false;
    this.#loadSeq += 1;
    this.feedback = null;
    this.hoveredAnchorIdx = null;
    this.draft = next;
    this.focusedAnchorIdx = clamped;
    return true;
  }

  /**
   * @param {number} index
   * @param {-1 | 1} delta
   */
  #moveAnchor(index, delta) {
    const next = reorderControlPoint(this.draft, index, delta);
    if (next === this.draft) return;
    this.#loadSeq += 1;
    this.feedback = null;
    this.hoveredAnchorIdx = null;
    this.draft = next;
    this.focusedAnchorIdx = index + delta;
  }

  /** @param {number} index */
  #removeAnchor(index) {
    const next = removeControlPoint(this.draft, index);
    if (next === this.draft) return;
    this.#loadSeq += 1;
    this.feedback = null;
    this.hoveredAnchorIdx = null;
    this.draft = next;
    if (this.focusedAnchorIdx === index) {
      this.focusedAnchorIdx = null;
    } else if (this.focusedAnchorIdx !== null && this.focusedAnchorIdx > index) {
      this.focusedAnchorIdx -= 1;
    }
  }

  /** @param {number} index */
  #focusAnchor(index) {
    const view = deriveRouteView(this.draft, this.derivedSnap);
    const a = view.displayPoints[index];
    if (!a) return;
    this.focusedAnchorIdx = index;
    if (this.#map) {
      this.#map.flyTo({
        center: gameToLngLat(a.x, a.y),
        zoom: Math.max(this.#map.getZoom(), 13.2),
        duration: prefersReducedMotion() ? 0 : 420,
      });
    } else {
      const span = Math.min(this.svgView.w, 3600);
      this.svgView = {
        x: a.x - span * 0.5,
        y: -a.y - span * 0.5,
        w: span,
        h: span,
      };
    }
  }

  #undoAnchor() {
    const next = undoControlPoint(this.draft);
    if (next === this.draft) return;
    this.#loadSeq += 1;
    this.feedback = null;
    this.hoveredAnchorIdx = null;
    this.draft = next;
    if (this.focusedAnchorIdx !== null && this.focusedAnchorIdx >= next.controlPoints.length) {
      this.focusedAnchorIdx = null;
    }
  }

  #enterEditMode() {
    this.viewMode = enterEditMode();
    this.builderCollapsed = false;
    this.mobileTab = 'builder';
    this.mobileSheetCollapsed = false;
    this.feedback = null;
  }

  #exitEditMode() {
    this.#clearBuilder();
    this.recordingsOpen = false;
    this.viewMode = exitEditMode();
  }

  #clearBuilder() {
    this.#cancelInteraction();
    this.#loadSeq += 1;
    this.#snapSeq += 1;
    this.#lastSnapKey = null;
    this.#failedSnapKey = null;
    this.#pendingSnap = null;
    this.draft = EMPTY_DRAFT;
    this.derivedSnap = null;
    this.snapping = false;
    this.feedback = null;
    this.focusedAnchorIdx = null;
    this.hoveredAnchorIdx = null;
    this.showAllRoutePoints = false;
    this.svgRubberBand = [];
    this.svgLineHover = null;
  }

  /** @param {boolean} loop */
  #setLoopRoute(loop) {
    const next = setDraftLoop(this.draft, loop);
    if (next === this.draft) return;
    this.#loadSeq += 1;
    this.draft = next;
  }

  /** @param {boolean} reverse */
  #setReverseRoute(reverse) {
    const next = setDraftReverse(this.draft, reverse);
    if (next === this.draft) return;
    this.#loadSeq += 1;
    this.draft = next;
  }

  /**
   * Fetch derived snapped road geometry for `(key, draft)`.
   * Never mutates `this.draft.controlPoints`.
   * @param {string} key
   * @param {RouteDraft} draft
   */
  async #syncDerivedSnap(key, draft) {
    if (!this.client || draft.controlPoints.length === 0) return;
    const seq = ++this.#snapSeq;
    try {
      const reqAnchors = draft.controlPoints.map((cp) => ({
        x: cp.x,
        y: cp.y,
        ...(cp.name ? { name: cp.name } : {}),
      }));
      const res = await this.client.snapRoute(reqAnchors, draft.loopRoute);
      if (seq !== this.#snapSeq) return;
      if (this.#failedSnapKey === key) {
        this.#failedSnapKey = null;
      }
      this.derivedSnap = { key, data: res };
    } catch (err) {
      if (seq !== this.#snapSeq) return;
      if (this.#lastSnapKey === key) {
        this.#lastSnapKey = null;
      }
      this.#failedSnapKey = key;
      const msg = err instanceof Error ? err.message : 'Failed to snap route';
      this.feedback = { tone: 'err', text: msg };
    } finally {
      if (seq === this.#snapSeq) {
        this.snapping = false;
      }
    }
  }

  async #saveCurrentRoute() {
    if (!this.client || this.draft.controlPoints.length < 2 || this.saving) return;
    const view = deriveRouteView(this.draft, this.derivedSnap);
    const snapData = !view.isStale && this.derivedSnap ? this.derivedSnap.data : null;
    const anchorsToSave = view.displayPoints.map((p) => ({
      x: p.x,
      y: p.y,
      ...(typeof p.z === 'number' && Number.isFinite(p.z) ? { z: p.z } : {}),
      ...(p.name ? { name: p.name } : {}),
    }));
    const nameAtSaveStart = this.draft.name;
    const trimmed = nameAtSaveStart.trim() || `Leonida Route ${this.savedRoutes.length + 1}`;
    this.saving = true;
    this.feedback = null;
    try {
      const saved = await this.client.saveRoute({
        ...(this.draft.editingRouteId ? { id: this.draft.editingRouteId } : {}),
        name: trimmed,
        loop_route: this.draft.loopRoute,
        reverse: this.draft.reverseRoute,
        anchors: anchorsToSave,
        ...(snapData?.waypoints?.length ? { waypoints: snapData.waypoints } : {}),
        ...(snapData?.geometry?.length ? { geometry: snapData.geometry } : {}),
        ...(snapData?.surface ? { surface: snapData.surface } : {}),
        ...(snapData?.surface_spans?.length ? { surface_spans: snapData.surface_spans } : {}),
      });
      this.draft = {
        ...this.draft,
        editingRouteId: saved.id,
        name: this.draft.name === nameAtSaveStart ? saved.name : this.draft.name,
      };
      this.feedback = { tone: 'ok', text: `Saved "${saved.name}"` };
      await this.#refreshRoutes();
    } catch (err) {
      const msg = err instanceof Error ? err.message : 'Failed to save route';
      this.feedback = { tone: 'err', text: msg };
    } finally {
      this.saving = false;
    }
  }

  /** @param {RouteDefinition} route */
  #loadRouteIntoBuilder(route) {
    this.#loadSeq += 1;
    this.#snapSeq += 1;
    const nextDraft = draftFromSavedRoute(route);
    const seededSnap = derivedSnapFromSavedRoute(nextDraft, route);
    this.#pendingSnap = null;
    this.#failedSnapKey = null;
    if (seededSnap) {
      this.#lastSnapKey = seededSnap.key;
      this.derivedSnap = seededSnap;
    } else {
      this.#lastSnapKey = null;
      this.derivedSnap = null;
    }
    this.snapping = false;
    this.showAllRoutePoints = false;
    this.focusedAnchorIdx = null;
    this.hoveredAnchorIdx = null;
    this.viewMode = enterEditMode();
    this.builderCollapsed = false;
    this.mobileTab = 'builder';
    this.mobileSheetCollapsed = false;
    this.draft = nextDraft;
    const fitPts =
      route.geometry.length > 0
        ? route.geometry
        : nextDraft.controlPoints.map((cp) => ({ x: cp.x, y: cp.y, z: 0 }));
    this.#fitPoints(fitPts);
  }

  /** @param {string} id */
  async #loadSavedRoute(id) {
    if (!this.client) return;
    const seq = ++this.#loadSeq;
    this.feedback = null;
    try {
      const route = await this.client.getRoute(id);
      if (seq !== this.#loadSeq) return;
      this.#loadRouteIntoBuilder(route);
    } catch (err) {
      if (seq !== this.#loadSeq) return;
      const msg = err instanceof Error ? err.message : 'Failed to load route';
      this.feedback = { tone: 'err', text: msg };
    }
  }

  /** @param {RouteSummary} route */
  async #startRoute(route) {
    if (!this.client) return;
    this.feedback = null;
    try {
      const isEditingThis = this.draft.editingRouteId === route.id;
      await this.client.activateRoute(route.id, {
        loop_route: isEditingThis ? this.draft.loopRoute : route.loop_route,
        reverse: isEditingThis ? this.draft.reverseRoute : route.reverse,
      });
      this.feedback = { tone: 'ok', text: `Started "${route.name}"` };
      await this.#refreshRoutes();
    } catch (err) {
      const msg = err instanceof Error ? err.message : 'Failed to start route';
      this.feedback = { tone: 'err', text: msg };
    }
  }

  async #stopRoute() {
    if (!this.client) return;
    this.feedback = null;
    try {
      await this.client.stopRoute();
      await this.#refreshRoutes();
    } catch (err) {
      const msg = err instanceof Error ? err.message : 'Failed to stop route';
      this.feedback = { tone: 'err', text: msg };
    }
  }

  /** @param {string} id */
  #armDelete(id) {
    this.#disarmDelete();
    this.deleteArmedId = id;
    this.#deleteTimer = window.setTimeout(() => {
      this.deleteArmedId = null;
      this.#deleteTimer = null;
    }, DELETE_CONFIRM_TIMEOUT_MS);
  }

  #disarmDelete() {
    if (this.#deleteTimer !== null) {
      window.clearTimeout(this.#deleteTimer);
      this.#deleteTimer = null;
    }
    this.deleteArmedId = null;
  }

  /** @param {string} id */
  async #confirmDelete(id) {
    this.#disarmDelete();
    if (!this.client) return;
    this.feedback = null;
    try {
      await this.client.deleteRoute(id);
      if (this.draft.editingRouteId === id) {
        this.draft = { ...this.draft, editingRouteId: null };
      }
      await this.#refreshRoutes();
    } catch (err) {
      const msg = err instanceof Error ? err.message : 'Failed to delete route';
      this.feedback = { tone: 'err', text: msg };
    }
  }

  #triggerImportGpx() {
    const input = this.querySelector('#route-gpx-file');
    if (input instanceof HTMLInputElement) {
      input.value = '';
      input.click();
    }
  }

  /** @param {Event} ev */
  async #onGpxFileSelected(ev) {
    const input = /** @type {HTMLInputElement} */ (ev.currentTarget);
    const file = input.files?.[0];
    if (!file || !this.client) return;
    this.feedback = null;
    try {
      const gpx = await file.text();
      const stem = file.name.replace(/\.gpx$/i, '').trim() || 'Imported GPX Route';
      const name = this.draft.name.trim() || stem;
      const saved = await this.client.importGpx(name, gpx, this.draft.loopRoute);
      this.#loadRouteIntoBuilder(saved);
      this.feedback = { tone: 'ok', text: `Imported "${saved.name}"` };
      await this.#refreshRoutes();
    } catch (err) {
      const msg = err instanceof Error ? err.message : 'Failed to import GPX';
      this.feedback = { tone: 'err', text: msg };
    }
  }

  async #toggleRecordingsDrawer() {
    this.recordingsOpen = !this.recordingsOpen;
    if (!this.recordingsOpen || !this.client) return;
    this.recordingsLoading = true;
    try {
      const res = await this.client.listRecordings();
      this.recordings = res.recordings ?? [];
    } catch {
      this.recordings = [];
    } finally {
      this.recordingsLoading = false;
    }
  }

  /** @param {string} [filename] */
  async #convertFromRecording(filename) {
    if (!this.client) return;
    this.feedback = null;
    try {
      const customName = this.draft.name.trim();
      const saved = await this.client.routeFromRecording({
        ...(filename ? { filename } : {}),
        ...(customName ? { name: customName } : {}),
        loop_route: this.draft.loopRoute,
      });
      this.recordingsOpen = false;
      this.#loadRouteIntoBuilder(saved);
      this.feedback = { tone: 'ok', text: `Created "${saved.name}" from ride` };
      await this.#refreshRoutes();
    } catch (err) {
      const msg = err instanceof Error ? err.message : 'Failed to convert recording';
      this.feedback = { tone: 'err', text: msg };
    }
  }

  /* ---------- Interactive SVG Basemap Fallback Pan/Zoom/Click ---------- */

  /** @param {number} factor */
  #svgZoom(factor) {
    const v = this.svgView;
    const nw = Math.max(800, Math.min(34000, v.w * factor));
    const nh = Math.max(800, Math.min(34000, v.h * factor));
    this.svgView = {
      x: v.x + (v.w - nw) * 0.5,
      y: v.y + (v.h - nh) * 0.5,
      w: nw,
      h: nh,
    };
  }

  #svgResetView() {
    this.svgView = {
      x: SVG_WORLD_DEFAULT.minX,
      y: -SVG_WORLD_DEFAULT.maxY,
      w: SVG_WORLD_DEFAULT.maxX - SVG_WORLD_DEFAULT.minX,
      h: SVG_WORLD_DEFAULT.maxY - SVG_WORLD_DEFAULT.minY,
    };
  }

  /** @param {WheelEvent} ev */
  #onSvgWheel(ev) {
    this.#hasAutoFramed = true;
    ev.preventDefault();
    const factor = ev.deltaY > 0 ? 1.2 : 0.82;
    this.#svgZoom(factor);
  }

  /**
   * @param {SVGSVGElement} el
   * @param {number} clientX
   * @param {number} clientY
   * @returns {[number, number] | null}
   */
  #svgClientToWorld(el, clientX, clientY) {
    const rect = el.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return null;
    const v = this.svgView;
    const scale = Math.max(v.w / rect.width, v.h / rect.height);
    const renderedW = v.w / scale;
    const renderedH = v.h / scale;
    const offX = (rect.width - renderedW) * 0.5;
    const offY = (rect.height - renderedH) * 0.5;
    const worldX = v.x + (clientX - rect.left - offX) * scale;
    const worldY = -(v.y + (clientY - rect.top - offY) * scale);
    return [worldX, worldY];
  }

  /**
   * @param {number} idx
   * @param {PointerEvent} ev
   */
  #onSvgAnchorPointerDown(idx, ev) {
    if (this.viewMode !== 'edit' || ev.button !== 0) return;
    const svgEl = this.querySelector('.routes-svg-canvas');
    if (!(svgEl instanceof SVGSVGElement)) return;
    const view = deriveRouteView(this.draft, this.derivedSnap);
    const a = view.displayPoints[idx];
    if (!a) return;
    const { prev, next: nextAnchor } = this.#neighborAnchors(idx, view.displayPoints);
    const next = startAnchorDrag(this.#interaction, {
      index: idx,
      startX: ev.clientX,
      startY: ev.clientY,
      x: a.x,
      y: a.y,
      prev,
      next: nextAnchor,
    });
    if (next === this.#interaction) return;
    ev.stopPropagation();
    svgEl.setPointerCapture(ev.pointerId);
    this.svgLineHover = null;
    this.focusedAnchorIdx = idx;
    this.#transition(next);
  }

  /** @param {PointerEvent} ev */
  #onSvgRouteHover(ev) {
    if (
      this.viewMode !== 'edit' ||
      !canShowLineHover(this.#interaction) ||
      this.draft.controlPoints.length < 2
    ) {
      return;
    }
    const svgEl = this.querySelector('.routes-svg-canvas');
    if (!(svgEl instanceof SVGSVGElement)) return;
    const pt = this.#svgClientToWorld(svgEl, ev.clientX, ev.clientY);
    if (!pt) return;
    const leg = this.#findClosestLeg(pt[0], pt[1]);
    this.svgLineHover = leg ? { x: leg.closestX, y: leg.closestY } : null;
  }

  /** @param {PointerEvent} ev */
  #onSvgRoutePointerDown(ev) {
    if (this.viewMode !== 'edit' || ev.button !== 0 || this.draft.controlPoints.length < 2) return;
    const svgEl = this.querySelector('.routes-svg-canvas');
    if (!(svgEl instanceof SVGSVGElement)) return;
    const pt = this.#svgClientToWorld(svgEl, ev.clientX, ev.clientY);
    if (!pt) return;
    const leg = this.#findClosestLeg(pt[0], pt[1]);
    if (!leg) return;
    const next = startLegShape(this.#interaction, {
      insertIndex: leg.insertIndex,
      prev: leg.prev,
      next: leg.next,
      startX: ev.clientX,
      startY: ev.clientY,
      x: leg.closestX,
      y: leg.closestY,
    });
    if (next === this.#interaction) return;
    ev.stopPropagation();
    svgEl.setPointerCapture(ev.pointerId);
    this.#transition(next);
    this.svgLineHover = { x: leg.closestX, y: leg.closestY };
  }

  /** @param {PointerEvent} ev */
  #onSvgPointerDown(ev) {
    if (ev.button !== 0) return;
    const now = Date.now();
    this.#interaction = expireCooldown(this.#interaction, now);
    const next = startPan(
      this.#interaction,
      {
        startX: ev.clientX,
        startY: ev.clientY,
        vx: this.svgView.x,
        vy: this.svgView.y,
      },
      now,
    );
    if (next === this.#interaction) return;
    const el = /** @type {SVGSVGElement} */ (ev.currentTarget);
    el.setPointerCapture(ev.pointerId);
    this.#transition(next);
  }

  /** @param {PointerEvent} ev */
  #onSvgPointerMove(ev) {
    const el = /** @type {SVGSVGElement} */ (ev.currentTarget);
    const cur = this.#interaction;
    switch (cur.kind) {
      case 'dragging-anchor': {
        const moved =
          cur.moved || Math.hypot(ev.clientX - cur.startX, ev.clientY - cur.startY) >= 5;
        if (!moved) return;
        const pt = this.#svgClientToWorld(el, ev.clientX, ev.clientY);
        if (!pt) return;
        const [wx, wy] = pt;
        const next = moveAnchorDrag(cur, { x: wx, y: wy, moved: true });
        this.#transition(next);
        this.svgRubberBand = this.#rubberBandPts(cur.prev, wx, wy, cur.next);
        return;
      }
      case 'shaping-leg': {
        const moved =
          cur.moved ||
          Math.hypot(ev.clientX - cur.startX, ev.clientY - cur.startY) >= SHAPE_DRAG_THRESHOLD_PX;
        if (!moved) return;
        const pt = this.#svgClientToWorld(el, ev.clientX, ev.clientY);
        if (!pt) return;
        const [wx, wy] = pt;
        const next = moveLegShape(cur, { x: wx, y: wy, moved: true });
        this.#transition(next);
        this.svgLineHover = { x: wx, y: wy };
        this.svgRubberBand = this.#rubberBandPts(cur.prev, wx, wy, cur.next);
        return;
      }
      case 'panning': {
        const rect = el.getBoundingClientRect();
        if (rect.width <= 0 || rect.height <= 0) return;
        const scale = Math.max(this.svgView.w / rect.width, this.svgView.h / rect.height);
        const { state: next, viewBox } = updatePan(cur, {
          clientX: ev.clientX,
          clientY: ev.clientY,
          scale,
          thresholdPx: 6,
        });
        if (next !== cur) {
          this.#transition(next);
        }
        if (viewBox) {
          this.#hasAutoFramed = true;
          this.svgView = {
            ...this.svgView,
            x: viewBox.x,
            y: viewBox.y,
          };
        }
        return;
      }
      case 'idle':
      case 'just-committed':
        return;
    }
  }

  /** @param {PointerEvent} ev */
  #onSvgPointerUp(ev) {
    const cur = this.#interaction;
    switch (cur.kind) {
      case 'dragging-anchor': {
        const { state: committed, effect } = commitInteraction(cur, Date.now());
        if (effect.type === 'move-anchor') {
          if (this.#updateAnchorPosition(effect.index, effect.x, effect.y)) {
            this.#markersDirty = false;
          }
        }
        this.#transition(committed);
        return;
      }
      case 'shaping-leg': {
        const { state: committed, effect } = commitInteraction(cur, Date.now());
        if (effect.type === 'insert-anchor') {
          if (this.#insertAnchor(effect.insertIndex, effect.x, effect.y)) {
            this.#markersDirty = false;
          }
        }
        this.#transition(committed);
        return;
      }
      case 'panning': {
        if (cur.moved) {
          const { state: committed } = commitInteraction(cur, Date.now());
          this.#transition(committed);
          return;
        }
        this.#cancelInteraction();
        if (this.viewMode !== 'edit') return;
        const el = /** @type {SVGSVGElement} */ (ev.currentTarget);
        const pt = this.#svgClientToWorld(el, ev.clientX, ev.clientY);
        if (!pt) return;
        this.#appendAnchor(pt[0], pt[1]);
        return;
      }
      case 'idle':
      case 'just-committed':
        return;
    }
  }

  #onSvgPointerCancel() {
    this.#cancelInteraction();
  }

  /** @param {RouteView} view */
  #renderSvgFallbackMap(view) {
    const isEdit = this.viewMode === 'edit';
    const v = this.svgView;
    const geom = isEdit ? view.geometry : [];
    const activeGeom = this.#activeOverlayGeometry();
    const geomPts = geom.map((p) => `${p.x.toFixed(1)},${(-p.y).toFixed(1)}`).join(' ');
    const activePts = activeGeom.map((p) => `${p.x.toFixed(1)},${(-p.y).toFixed(1)}`).join(' ');
    const trailPts = this.trail.map((p) => `${p.x.toFixed(1)},${(-p.y).toFixed(1)}`).join(' ');
    const rubberPts = this.svgRubberBand
      .map((p) => `${p.x.toFixed(1)},${(-p.y).toFixed(1)}`)
      .join(' ');
    const scaleFactor = v.w / 1000;
    const pinR = Math.max(40, scaleFactor * 11);
    const fontSize = Math.max(36, scaleFactor * 10);
    const labelSize = Math.max(44, scaleFactor * 10.5);

    const gridStep = 2000;
    const gxStart = Math.floor((v.x - v.w) / gridStep) * gridStep;
    const gxEnd = Math.ceil((v.x + v.w * 2) / gridStep) * gridStep;
    const gyStart = Math.floor((v.y - v.h) / gridStep) * gridStep;
    const gyEnd = Math.ceil((v.y + v.h * 2) / gridStep) * gridStep;
    /** @type {number[]} */
    const gridXs = [];
    for (let x = gxStart; x <= gxEnd; x += gridStep) gridXs.push(x);
    /** @type {number[]} */
    const gridYs = [];
    for (let y = gyStart; y <= gyEnd; y += gridStep) gridYs.push(y);

    const landRegions = (this.basemap?.land_regions ?? []).filter(
      (r) => r.level === 'state' || r.level === 'county',
    );
    const waterBodies = this.basemap?.water ?? [];
    const majorPlaces = (this.basemap?.places ?? [])
      .filter((p) => p.kind === 'county' || p.kind === 'town')
      .slice(0, 28);
    const svgRoads = this.#getSvgRoadPaths();

    const hasRider = this.#hasLiveRiderPos();
    const riderX = this.snapshot?.pos_x ?? 0;
    const riderY = this.snapshot?.pos_y ?? 0;
    const riderBearing = gtaHeadingToBearing(this.snapshot?.heading_rad ?? 0);
    const chev = pinR * 1.1;

    const isDay = this.mapTheme === 'day';
    const gridStroke = isDay ? 'rgba(71,85,105,0.12)' : 'rgba(148,163,184,0.07)';
    const landStateFill = isDay ? '#e8dfd0' : '#141b25';
    const landCountyFill = isDay ? 'rgba(216, 204, 184, 0.5)' : 'rgba(30, 41, 59, 0.34)';
    const landStroke = isDay ? '#c7ba9f' : '#283446';
    const waterFill = isDay ? '#b8d0e0' : '#0b1724';
    const waterStroke = isDay ? '#96b4c8' : '#182b40';
    const placeFill = isDay ? 'rgba(51, 65, 85, 0.68)' : 'rgba(148, 163, 184, 0.55)';

    return html`
      <div
        class="routes-svg-wrap"
        data-testid="routes-svg-map"
        data-map-theme=${this.mapTheme}
        style=${isDay ? 'background: #b8d0e0;' : ''}
      >
        <svg
          class="routes-svg-canvas"
          viewBox="${v.x.toFixed(0)} ${v.y.toFixed(0)} ${v.w.toFixed(0)} ${v.h.toFixed(0)}"
          preserveAspectRatio="xMidYMid meet"
          role="application"
          aria-label="Leonida interactive route map"
          @wheel=${this.#onSvgWheel}
          @pointerdown=${this.#onSvgPointerDown}
          @pointermove=${this.#onSvgPointerMove}
          @pointerup=${this.#onSvgPointerUp}
          @pointercancel=${this.#onSvgPointerCancel}
        >
          ${gridXs.map(
            (x) =>
              svg`<line x1=${x} y1=${gyStart} x2=${x} y2=${gyEnd} stroke=${gridStroke} stroke-width=${scaleFactor * 1} />`,
          )}
          ${gridYs.map(
            (y) =>
              svg`<line x1=${gxStart} y1=${y} x2=${gxEnd} y2=${y} stroke=${gridStroke} stroke-width=${scaleFactor * 1} />`,
          )}

          ${landRegions.map(
            (reg) => svg`
              <path
                d=${ringsToSvgPath(reg.rings)}
                fill=${reg.level === 'state' ? landStateFill : landCountyFill}
                stroke=${landStroke}
                stroke-width=${scaleFactor * 1.4}
              />
            `,
          )}

          ${waterBodies.map(
            (w) => svg`
              <path
                d=${ringsToSvgPath(w.rings)}
                fill=${waterFill}
                stroke=${waterStroke}
                stroke-width=${scaleFactor * 1}
              />
            `,
          )}

          ${majorPlaces.map(
            (p) => svg`
              <text
                x=${p.x.toFixed(0)}
                y=${(-p.y).toFixed(0)}
                fill=${placeFill}
                font-size=${labelSize.toFixed(0)}
                font-family="Bahnschrift, sans-serif"
                text-anchor="middle"
                style="pointer-events: none; user-select: none;"
              >${p.name}</text>
            `,
          )}

          ${
            svgRoads.length > 0
              ? svg`
                  <g class="svg-road-graph-layer" data-testid="svg-roads-layer" style="pointer-events: none;">
                    ${svgRoads.map(
                      (layer) => svg`
                        <path
                          data-road-class=${layer.key}
                          d=${layer.d}
                          fill="none"
                          stroke=${layer.color}
                          stroke-opacity=${layer.opacity}
                          stroke-width=${(scaleFactor * layer.width).toFixed(1)}
                          stroke-dasharray=${
                            layer.dash
                              ? layer.dash
                                  .split(' ')
                                  .map((n) => (Number(n) * scaleFactor).toFixed(1))
                                  .join(' ')
                              : 'none'
                          }
                          stroke-linecap="round"
                          stroke-linejoin="round"
                        />
                      `,
                    )}
                  </g>
                `
              : null
          }

          ${
            this.trail.length >= 2
              ? svg`
                  <polyline
                    points=${trailPts}
                    fill="none"
                    stroke="#e879f9"
                    stroke-width=${(scaleFactor * 2.6).toFixed(1)}
                    stroke-opacity="0.85"
                    stroke-linecap="round"
                    stroke-linejoin="round"
                  />
                `
              : null
          }

          ${
            activeGeom.length >= 2
              ? svg`
                  <polyline
                    points=${activePts}
                    fill="none"
                    stroke="#0a0e14"
                    stroke-width=${(scaleFactor * 6.5).toFixed(1)}
                    stroke-linecap="round"
                    stroke-linejoin="round"
                  />
                  <polyline
                    points=${activePts}
                    fill="none"
                    stroke="#f59e0b"
                    stroke-width=${(scaleFactor * 3.2).toFixed(1)}
                    stroke-linecap="round"
                    stroke-linejoin="round"
                  />
                `
              : null
          }

          ${
            geom.length >= 2
              ? svg`
                  <polyline
                    points=${geomPts}
                    fill="none"
                    stroke="#0a0e14"
                    stroke-opacity=${view.retainedPriorSnap ? '0.36' : '1'}
                    stroke-width=${(scaleFactor * 6.5).toFixed(1)}
                    stroke-linecap="round"
                    stroke-linejoin="round"
                  />
                  <polyline
                    points=${geomPts}
                    fill="none"
                    stroke="#38bdf8"
                    stroke-opacity=${view.retainedPriorSnap ? '0.42' : '1'}
                    stroke-width=${(scaleFactor * 3.2).toFixed(1)}
                    stroke-linecap="round"
                    stroke-linejoin="round"
                  />
                  <polyline
                    class="svg-route-hit"
                    points=${geomPts}
                    fill="none"
                    stroke="transparent"
                    stroke-width=${(scaleFactor * 16).toFixed(1)}
                    stroke-linecap="round"
                    stroke-linejoin="round"
                    @pointermove=${this.#onSvgRouteHover}
                    @pointerleave=${() => {
                      if (this.#interaction.kind !== 'shaping-leg') this.svgLineHover = null;
                    }}
                    @pointerdown=${this.#onSvgRoutePointerDown}
                  >
                    <title>Drag or click to reshape</title>
                  </polyline>
                `
              : null
          }

          ${
            this.svgRubberBand.length >= 2
              ? svg`
                  <polyline
                    points=${rubberPts}
                    fill="none"
                    stroke="#f8fafc"
                    stroke-width=${(scaleFactor * 2.4).toFixed(1)}
                    stroke-dasharray="${(scaleFactor * 6).toFixed(1)} ${(scaleFactor * 5).toFixed(1)}"
                    stroke-linecap="round"
                    stroke-linejoin="round"
                    style="pointer-events: none;"
                  />
                `
              : null
          }

          ${
            this.svgLineHover
              ? svg`
                  <circle
                    cx=${this.svgLineHover.x.toFixed(1)}
                    cy=${(-this.svgLineHover.y).toFixed(1)}
                    r=${(pinR * 0.56).toFixed(1)}
                    fill="#f8fafc"
                    stroke="#0a0e14"
                    stroke-width=${(scaleFactor * 2.2).toFixed(1)}
                    style="pointer-events: none;"
                  />
                `
              : null
          }

          ${(isEdit ? view.displayPoints : []).map((a, idx) => {
            const n = view.displayPoints.length;
            const rev = this.draft.reverseRoute && n > 1;
            const effIdx = rev ? n - 1 - idx : idx;
            const isStart = effIdx === 0;
            const isEnd = effIdx === n - 1 && n > 1;
            const labelNum = effIdx + 1;
            const isFocused = this.focusedAnchorIdx === idx;
            const clustered = n > ANCHOR_CLUSTER_THRESHOLD;
            const cur = this.#interaction;
            const draggingThis = cur.kind === 'dragging-anchor' && cur.index === idx && cur.moved;
            const px = draggingThis && cur.kind === 'dragging-anchor' ? cur.x : a.x;
            const py = draggingThis && cur.kind === 'dragging-anchor' ? cur.y : a.y;

            if (clustered && !isStart && !isEnd && !isFocused) {
              return svg`
                <circle
                  class="svg-anchor-dot"
                  cx=${px.toFixed(1)}
                  cy=${(-py).toFixed(1)}
                  r=${(pinR * 0.45).toFixed(1)}
                  fill="#38bdf8"
                  stroke="#0a0e14"
                  stroke-width=${(scaleFactor * 1.4).toFixed(1)}
                  @pointerdown=${(/** @type {PointerEvent} */ e) => e.stopPropagation()}
                  @click=${(/** @type {MouseEvent} */ e) => {
                    e.stopPropagation();
                    this.focusedAnchorIdx = idx;
                  }}
                >
                  <title>Point ${labelNum} — click to select</title>
                </circle>
              `;
            }

            const strokeCol = isStart ? '#22c55e' : isEnd ? '#f59e0b' : '#38bdf8';
            return svg`
              <g
                class="svg-anchor-handle"
                transform="translate(${px.toFixed(1)}, ${(-py).toFixed(1)})"
                @pointerdown=${(/** @type {PointerEvent} */ e) => this.#onSvgAnchorPointerDown(idx, e)}
              >
                <title>Point ${labelNum} — drag to move</title>
                ${
                  isFocused
                    ? svg`<circle r=${(pinR * 1.38).toFixed(1)} fill="none" stroke="#f8fafc" stroke-opacity="0.7" stroke-width=${(scaleFactor * 1.8).toFixed(1)} />`
                    : null
                }
                <circle
                  r=${pinR.toFixed(1)}
                  fill="#161a21"
                  stroke=${strokeCol}
                  stroke-width=${(scaleFactor * 2.2).toFixed(1)}
                />
                <text
                  y=${(fontSize * 0.35).toFixed(1)}
                  fill="#f8fafc"
                  font-size=${fontSize.toFixed(1)}
                  font-weight="700"
                  font-family="Bahnschrift, sans-serif"
                  text-anchor="middle"
                  style="pointer-events: none; user-select: none;"
                >${labelNum}</text>
              </g>
            `;
          })}

          ${
            hasRider
              ? svg`
                  <g transform="translate(${riderX.toFixed(1)}, ${(-riderY).toFixed(1)}) rotate(${riderBearing.toFixed(1)})">
                    <polygon
                      points="0,${(-chev).toFixed(1)} ${(chev * 0.78).toFixed(1)},${(chev * 0.85).toFixed(1)} 0,${(chev * 0.42).toFixed(1)} ${(-chev * 0.78).toFixed(1)},${(chev * 0.85).toFixed(1)}"
                      fill="#22c55e"
                      stroke="#0a0e14"
                      stroke-width=${(scaleFactor * 2.2).toFixed(1)}
                      stroke-linejoin="round"
                    />
                  </g>
                `
              : null
          }
        </svg>
      </div>
    `;
  }

  /** @param {RouteView} view */
  #renderRoutePointsList(view) {
    const effList = effectiveRoutePoints(view, this.draft.reverseRoute);
    if (effList.length === 0) return null;
    const rev = this.draft.reverseRoute && effList.length > 1;
    const isImperial = this.isImperial;
    const shouldCollapse = effList.length > ROUTE_POINTS_COLLAPSE_THRESHOLD;
    const expanded = !shouldCollapse || this.showAllRoutePoints;

    /** @type {Array<import('./route-model.js').EffectiveRoutePoint | { toggle: true }>} */
    const rows = [];
    if (expanded) {
      rows.push(...effList);
    } else {
      rows.push(effList[0]);
      if (this.focusedAnchorIdx !== null) {
        const focused = effList.find(
          (item) =>
            item.canonicalIndex === this.focusedAnchorIdx &&
            item.displayIndex > 0 &&
            item.displayIndex < effList.length - 1,
        );
        if (focused) {
          rows.push(focused);
        }
      }
      rows.push({ toggle: true });
      rows.push(effList[effList.length - 1]);
    }

    return html`
      <div class="route-points-section" data-testid="route-points-section">
        <div class="route-points-head">
          <span class="lcd-label">ROUTE POINTS</span>
          <span class="route-points-count">${effList.length}</span>
        </div>
        <div class="route-points-list" data-testid="route-points-list">
          ${rows.map((row) => {
            if ('toggle' in row) {
              return html`
                <div class="route-point-row route-points-toggle-row">
                  <button
                    type="button"
                    class="route-points-expand-btn"
                    data-testid="btn-toggle-all-points"
                    @click=${() => {
                      this.showAllRoutePoints = true;
                    }}
                  >
                    Show all ${effList.length} points
                  </button>
                </div>
              `;
            }

            const { point: a, canonicalIndex: idx, displayIndex: dispIdx, isStart, isEnd } = row;
            const isFocused = this.focusedAnchorIdx === idx;
            const dotCls = isStart ? 'is-start' : isEnd ? 'is-end' : '';
            const label =
              a.name?.trim() || (isStart ? 'Start' : isEnd ? 'Finish' : `Pt ${dispIdx + 1}`);
            const distText =
              effList.length < 2
                ? `${Math.round(a.x)}, ${Math.round(a.y)}`
                : isStart
                  ? formatDistance(0, isImperial)
                  : `+${formatDistance(row.legM, isImperial)}`;
            const elevText =
              typeof row.elevM === 'number' && Number.isFinite(row.elevM)
                ? ` · ${formatElevation(row.elevM, isImperial)}`
                : '';

            return html`
              <div
                class="route-point-row ${isFocused ? 'is-focused' : ''}"
                data-testid="route-point-${dispIdx}"
              >
                <button
                  type="button"
                  class="route-point-focus"
                  title="Pan map to ${label}"
                  @click=${() => this.#focusAnchor(idx)}
                >
                  <span class="route-point-badge ${dotCls}">${dispIdx + 1}</span>
                  <span class="route-point-label">${label}</span>
                  <span class="route-point-meta">${distText}${elevText}</span>
                </button>
                <div class="route-point-actions">
                  <button
                    type="button"
                    class="route-pt-btn"
                    data-testid="btn-point-up-${idx}"
                    title="Move point up"
                    aria-label="Move point ${dispIdx + 1} up"
                    ?disabled=${dispIdx === 0}
                    @click=${() => this.#moveAnchor(idx, rev ? 1 : -1)}
                  >
                    ↑
                  </button>
                  <button
                    type="button"
                    class="route-pt-btn"
                    data-testid="btn-point-down-${idx}"
                    title="Move point down"
                    aria-label="Move point ${dispIdx + 1} down"
                    ?disabled=${dispIdx === effList.length - 1}
                    @click=${() => this.#moveAnchor(idx, rev ? -1 : 1)}
                  >
                    ↓
                  </button>
                  <button
                    type="button"
                    class="route-pt-btn is-del"
                    data-testid="btn-point-remove-${idx}"
                    title="Remove point"
                    aria-label="Remove point ${dispIdx + 1}"
                    @click=${() => this.#removeAnchor(idx)}
                  >
                    ×
                  </button>
                </div>
              </div>
            `;
          })}
          ${
            shouldCollapse && expanded
              ? html`
                  <div class="route-point-row route-points-toggle-row">
                    <button
                      type="button"
                      class="route-points-expand-btn"
                      data-testid="btn-toggle-all-points"
                      @click=${() => {
                        this.showAllRoutePoints = false;
                      }}
                    >
                      Show fewer
                    </button>
                  </div>
                `
              : null
          }
        </div>
      </div>
    `;
  }

  #renderRoadsLegend() {
    if (!this.showRoads) return null;
    const lines = this.roadsData?.lines;
    const hasLines = Boolean(
      lines &&
        ROAD_LAYER_SPECS.some(
          (spec) => Array.isArray(lines[spec.key]) && lines[spec.key].length > 0,
        ),
    );
    return html`
      <aside
        class="roads-legend"
        aria-label="Road surface legend"
        data-testid="roads-legend"
        data-map-theme=${this.mapTheme}
      >
        ${ROAD_LEGEND_ITEMS.map(
          (spec) => html`
            <div class="roads-legend-item" data-road-legend=${spec.key}>
              <svg class="roads-legend-swatch" viewBox="0 0 20 4" width="20" height="4" aria-hidden="true">
                <line
                  x1="0"
                  y1="2"
                  x2="20"
                  y2="2"
                  stroke=${roadColorForTheme(spec, this.mapTheme)}
                  stroke-width="2.5"
                  stroke-linecap="round"
                  stroke-dasharray=${spec.key === 'rail' ? '1.5 3' : spec.key === 'tunnel' ? '3 3' : spec.key === 'dirt' ? '5 3' : 'none'}
                />
              </svg>
              <span class="roads-legend-label">${spec.label}</span>
            </div>
          `,
        )}
        ${
          this.roadsLoading
            ? html`<span class="roads-legend-note">Loading…</span>`
            : this.roadsError
              ? html`<span class="roads-legend-note is-err">${this.roadsError}</span>`
              : this.mapConfig && !this.mapConfig.graph_loaded
                ? html`<span class="roads-legend-note is-wrap" data-testid="roads-meta-note">
                    Download road graph to view roads
                  </span>`
                : !hasLines
                  ? html`<span class="roads-legend-note">No road data</span>`
                  : this.mapConfig?.graph_loaded && !this.mapConfig.has_road_meta
                    ? html`<span class="roads-legend-note is-wrap" data-testid="roads-meta-note">
                        Surface types unavailable (showing all as paved).
                      </span>`
                    : null
        }
      </aside>
    `;
  }

  /** @param {RouteView} view */
  #renderElevationProfile(view) {
    const activeRoute = this.snapshot?.active_route ?? null;
    const draftGeom = view.geometry;
    const activeGeom = this.#activeOverlayGeometry();
    const hasDraft =
      this.viewMode === 'edit' && view.displayPoints.length >= 2 && draftGeom.length >= 2;
    const hasActive = !hasDraft && Boolean(activeRoute) && activeGeom.length >= 2;

    if (!hasDraft && !hasActive) {
      return null;
    }

    const geom = hasDraft ? draftGeom : activeGeom;
    const isImperial = this.isImperial;

    const totalDistM = hasDraft
      ? view.totalDistanceM
      : (activeRoute?.total_distance_m ?? this.activeRouteDef?.total_distance_m ?? 0);
    const activeReverse = activeRoute?.reverse ?? this.activeRouteDef?.reverse ?? false;
    const surface = hasDraft ? view.surface : (this.activeRouteDef?.surface ?? null);
    const surfaceSpans = hasDraft
      ? view.surfaceSpans
      : orientSurfaceSpans(this.activeRouteDef?.surface_spans, totalDistM, activeReverse);
    const surfaceBreakdown = summarizeSurface(surface);

    const W = 560;
    const H = 96;
    const padTop = 28;
    const stripH = surfaceSpans.length > 0 ? 3 : 0;
    const padBot = stripH > 0 ? 9 : 6;
    const padLeft = 6;
    const padRight = 6;
    const plotW = W - padLeft - padRight;
    const plotH = H - padTop - padBot;
    const yBase = H - padBot;

    /** @type {Array<{ d: number; z: number }>} */
    const rawPts = [];
    let cumD = 0;
    rawPts.push({ d: 0, z: geom[0].z });
    for (let i = 1; i < geom.length; i += 1) {
      const a = geom[i - 1];
      const b = geom[i];
      const step = Math.hypot(b.x - a.x, b.y - a.y, b.z - a.z);
      if (Number.isFinite(step)) cumD += step;
      rawPts.push({ d: cumD, z: b.z });
    }

    const maxPts = 160;
    /** @type {Array<{ d: number; z: number }>} */
    const sampled = [];
    if (rawPts.length <= maxPts) {
      sampled.push(...rawPts);
    } else {
      for (let i = 0; i < maxPts; i += 1) {
        const idx = Math.round((i / (maxPts - 1)) * (rawPts.length - 1));
        sampled.push(rawPts[idx]);
      }
    }

    let minZ = Number.POSITIVE_INFINITY;
    let maxZ = Number.NEGATIVE_INFINITY;
    for (const p of sampled) {
      if (p.z < minZ) minZ = p.z;
      if (p.z > maxZ) maxZ = p.z;
    }
    const rawSpan = Number.isFinite(minZ) && Number.isFinite(maxZ) ? maxZ - minZ : 0;
    let zLo = minZ;
    let zHi = maxZ;
    if (rawSpan < 10) {
      const mid = Number.isFinite(minZ) ? (minZ + maxZ) * 0.5 : 0;
      zLo = mid - 5;
      zHi = mid + 5;
    } else {
      zLo = minZ - rawSpan * 0.14;
      zHi = maxZ + rawSpan * 0.14;
    }
    const zSpan = Math.max(10, zHi - zLo);
    const totalD = Math.max(1, cumD);
    const spanMaxD = surfaceSpans.reduce(
      (acc, s) => (Number.isFinite(s.end_m) ? Math.max(acc, s.end_m) : acc),
      0,
    );
    const spanTotalD = Math.max(1, spanMaxD > 0 ? spanMaxD : totalDistM > 0 ? totalDistM : cumD);

    const svgPts = sampled.map((p) => ({
      x: padLeft + (p.d / totalD) * plotW,
      y: padTop + plotH * (1 - Math.max(0, Math.min(1, (p.z - zLo) / zSpan))),
    }));

    const runs = buildColoredRuns(
      svgPts,
      (i) => {
        const dd = Math.max(1, sampled[i + 1].d - sampled[i].d);
        const dz = sampled[i + 1].z - sampled[i].z;
        return gradeColor((dz / dd) * 100);
      },
      yBase,
    );

    const displayDistM = totalDistM > 0 ? totalDistM : cumD;
    const gainM = hasDraft ? view.elevGainM : (this.activeRouteDef?.elev_gain_m ?? 0);
    const wpCount = hasDraft
      ? view.waypointCount
      : (activeRoute?.total_wps ?? this.activeRouteDef?.waypoints?.length ?? 0);
    const tagLeft = hasDraft
      ? `ELEVATION PROFILE${this.draft.reverseRoute ? ' · REV' : ''}`
      : `ACTIVE · ${activeRoute?.name ?? 'ROUTE'}`;

    const rawActiveTotal =
      activeRoute && activeRoute.total_distance_m > 0 ? activeRoute.total_distance_m : totalD;
    const activeProgress =
      hasActive && activeRoute
        ? activeRoute.finished
          ? 1
          : Math.max(
              0,
              Math.min(1, rawActiveTotal > 0 ? activeRoute.distance_done_m / rawActiveTotal : 0),
            )
        : null;
    const progressX = activeProgress !== null ? padLeft + activeProgress * plotW : null;
    let progressDotY = yBase;
    if (activeProgress !== null && sampled.length >= 2) {
      const targetD = activeProgress * totalD;
      let lo = 0;
      for (let i = 0; i < sampled.length - 1; i += 1) {
        if (sampled[i + 1].d >= targetD) {
          lo = i;
          break;
        }
        lo = i;
      }
      const p0 = sampled[lo];
      const p1 = sampled[Math.min(sampled.length - 1, lo + 1)];
      const spanD = Math.max(1e-6, p1.d - p0.d);
      const t = Math.max(0, Math.min(1, (targetD - p0.d) / spanD));
      const z = p0.z + (p1.z - p0.z) * t;
      progressDotY = padTop + plotH * (1 - Math.max(0, Math.min(1, (z - zLo) / zSpan)));
    }

    const hasUnsnappedHint =
      hasDraft && view.unsnappedLegs.length > 0 && Boolean(this.mapConfig?.graph_loaded);
    const unsnappedHintText =
      view.unsnappedLegs.length > 1
        ? `${view.unsnappedLegs.length} off-road segments: straight line`
        : 'Off-road segment: straight line';

    return html`
      <aside class="routes-card routes-float-profile" aria-label="Route elevation profile">
        <div
          class="chart-well routes-profile-well ${view.retainedPriorSnap ? 'is-snapping' : ''}"
          data-testid="route-profile-chart"
        >
          <svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="none" role="img" aria-label="Pre-ride elevation and grade profile">
            ${
              progressX !== null
                ? svg`
                    <defs>
                      <clipPath id="route-prof-done-clip">
                        <rect x="0" y="0" width=${progressX.toFixed(1)} height=${H} />
                      </clipPath>
                      <clipPath id="route-prof-rem-clip">
                        <rect
                          x=${progressX.toFixed(1)}
                          y="0"
                          width=${Math.max(0, W - progressX).toFixed(1)}
                          height=${H}
                        />
                      </clipPath>
                    </defs>
                  `
                : null
            }
            ${[0.25, 0.5, 0.75].map(
              (frac) => svg`
                <line
                  class="chart-gridline"
                  x1="0"
                  y1=${(padTop + plotH * frac).toFixed(1)}
                  x2=${W}
                  y2=${(padTop + plotH * frac).toFixed(1)}
                />
              `,
            )}
            ${
              progressX !== null
                ? svg`
                    <g clip-path="url(#route-prof-done-clip)" opacity="0.36">
                      ${runs.map(
                        (run) => svg`
                          <path d=${run.areaD} fill=${run.color} fill-opacity="0.24" />
                          <path
                            class="chart-stroke"
                            d=${run.lineD}
                            fill="none"
                            stroke=${run.color}
                            stroke-linejoin="round"
                            stroke-linecap="round"
                          />
                        `,
                      )}
                    </g>
                    <g clip-path="url(#route-prof-rem-clip)">
                      ${runs.map(
                        (run) => svg`
                          <path d=${run.areaD} fill=${run.color} fill-opacity="0.24" />
                          <path
                            class="chart-stroke"
                            d=${run.lineD}
                            fill="none"
                            stroke=${run.color}
                            stroke-linejoin="round"
                            stroke-linecap="round"
                          />
                        `,
                      )}
                    </g>
                    <rect
                      class="route-profile-cursor"
                      data-testid="route-profile-progress-cursor"
                      x=${(progressX - 0.75).toFixed(1)}
                      y=${padTop}
                      width="1.5"
                      height=${yBase - padTop}
                      fill="#f59e0b"
                      fill-opacity="0.92"
                    />
                  `
                : runs.map(
                    (run) => svg`
                      <path d=${run.areaD} fill=${run.color} fill-opacity="0.24" />
                      <path
                        class="chart-stroke"
                        d=${run.lineD}
                        fill="none"
                        stroke=${run.color}
                        stroke-linejoin="round"
                        stroke-linecap="round"
                      />
                    `,
                  )
            }
            ${
              stripH > 0
                ? svg`
                    <g data-testid="route-profile-surface-strip">
                      ${surfaceSpans.map((span) => {
                        const x0 = padLeft + (Math.max(0, span.start_m) / spanTotalD) * plotW;
                        const x1 =
                          padLeft +
                          (Math.min(spanTotalD, Math.max(span.start_m, span.end_m)) / spanTotalD) *
                            plotW;
                        const w = Math.max(0.8, x1 - x0);
                        const meta = surfaceClassById(span.class);
                        return svg`
                          <rect
                            x=${x0.toFixed(1)}
                            y=${(H - stripH).toFixed(1)}
                            width=${w.toFixed(1)}
                            height=${stripH}
                            fill=${meta.color}
                          />
                        `;
                      })}
                    </g>
                  `
                : null
            }
          </svg>
          ${
            progressX !== null
              ? html`<span
                  class="chart-dot"
                  style="left: ${((progressX / W) * 100).toFixed(2)}%; top: ${((progressDotY / H) * 100).toFixed(2)}%; --dot-color: #f59e0b"
                  aria-hidden="true"
                ></span>`
              : null
          }
          <span class="chart-tag chart-tag-tl">${tagLeft}</span>
          <span class="chart-tag chart-tag-tr" data-testid="route-profile-stats">
            ${formatDistance(displayDistM, isImperial)} · +${formatElevation(gainM, isImperial)} · ${wpCount} WP
          </span>
        </div>
        ${
          surfaceBreakdown.length > 0
            ? html`
                <div class="route-surface-summary" data-testid="route-surface-summary">
                  <div class="route-surface-pills">
                    ${surfaceBreakdown.map(
                      (item) => html`
                        <span class="route-surface-pill">
                          <span
                            class="route-surface-dot"
                            style="background: ${item.color};"
                            aria-hidden="true"
                          ></span>
                          ${item.pct}% ${item.label}
                        </span>
                      `,
                    )}
                  </div>
                </div>
              `
            : null
        }
        ${
          hasUnsnappedHint
            ? html`
                <div class="route-unsnapped-hint" data-testid="route-unsnapped-hint">
                  ${unsnappedHintText}
                </div>
              `
            : null
        }
      </aside>
    `;
  }

  render() {
    const snap = this.snapshot;
    const activeRoute = snap?.active_route ?? null;
    const isImperial = this.isImperial;
    const hasRider = this.#hasLiveRiderPos();
    const graphUnavailable = this.mapConfig !== null && !this.mapConfig.graph_loaded;
    const view = deriveRouteView(this.draft, this.derivedSnap, { snapping: this.snapping });
    const hasUnsnappedLegs = view.unsnappedLegs.length > 0 && Boolean(this.mapConfig?.graph_loaded);
    const pointCount = this.draft.controlPoints.length;

    const sortedRoutes = (() => {
      if (!activeRoute) return this.savedRoutes;
      const activeIdx = this.savedRoutes.findIndex((r) => r.id === activeRoute.id);
      if (activeIdx === 0) return this.savedRoutes;
      if (activeIdx > 0) {
        return [
          this.savedRoutes[activeIdx],
          ...this.savedRoutes.slice(0, activeIdx),
          ...this.savedRoutes.slice(activeIdx + 1),
        ];
      }
      /** @type {RouteSummary} */
      const synthetic = {
        id: activeRoute.id,
        name: activeRoute.name,
        description: '',
        loop_route: activeRoute.loop_route,
        reverse: activeRoute.reverse,
        waypoint_count: activeRoute.total_wps,
        anchor_count: 0,
        total_distance_m: activeRoute.total_distance_m,
        elev_gain_m: 0,
        profile_samples: activeRoute.profile_samples ?? [],
        updated_at_unix_s: 0,
      };
      return [synthetic, ...this.savedRoutes];
    })();

    const isEdit = this.viewMode === 'edit';
    const hasRideTrail = this.trail.length >= 2 || (snap?.trackpoints ?? 0) >= 2;

    return html`
      <div
        class="routes-stage"
        data-view-mode=${this.viewMode}
        data-mobile-panel=${this.mobileTab}
        data-mobile-sheet-collapsed=${String(this.mobileSheetCollapsed)}
      >
        <h1 class="sr-only">Leonida Routes</h1>
        <input
          id="route-gpx-file"
          type="file"
          accept=".gpx,application/gpx+xml"
          hidden
          @change=${(/** @type {Event} */ e) => this.#onGpxFileSelected(e)}
        />
        <div class="routes-map-frame" data-testid="routes-map-frame">
          ${
            this.mapMode === 'maplibre'
              ? html`<div class="routes-maplibre-host" data-testid="routes-maplibre"></div>`
              : this.#renderSvgFallbackMap(view)
          }

          <div class="routes-map-tools" role="toolbar" aria-label="Map tools" data-testid="routes-map-tools">
            <div
              class="seg-control"
              role="group"
              aria-label="Map tile theme"
              data-testid="seg-map-theme"
            >
              <button
                type="button"
                class="seg-btn"
                aria-pressed=${String(this.mapTheme === 'night')}
                @click=${() => this.#setMapTheme('night')}
              >
                Night
              </button>
              <button
                type="button"
                class="seg-btn"
                aria-pressed=${String(this.mapTheme === 'day')}
                @click=${() => this.#setMapTheme('day')}
              >
                Day
              </button>
            </div>
            ${
              this.mapMode !== 'maplibre'
                ? html`
                    <button
                      type="button"
                      class="keycap compact"
                      title="Reset map view"
                      @click=${() => this.#resetView()}
                    >
                      Fit
                    </button>
                  `
                : null
            }
            <button
              type="button"
              class="keycap compact routes-roads-toggle ${this.showRoads ? 'is-selected' : ''}"
              data-testid="toggle-roads-layer"
              aria-pressed=${String(this.showRoads)}
              title=${
                this.roadsError
                  ? `Roads overlay error: ${this.roadsError}`
                  : 'Toggle vector road-graph surface overlay'
              }
              @click=${() => this.#toggleRoads()}
            >
              ${this.roadsLoading ? 'Roads…' : 'Roads'}
            </button>
            <button
              type="button"
              class="keycap compact routes-center-btn"
              data-testid="btn-center-rider"
              ?disabled=${!hasRider}
              title=${hasRider ? 'Pan map to live rider position' : 'Waiting for GTA VI rider coordinates'}
              @click=${() => this.#centerOnRider()}
            >
              Center
            </button>
            <div class="routes-zoom-pair" role="group" aria-label="Map zoom controls">
              <button
                type="button"
                class="keycap compact routes-zoom-btn"
                data-testid="btn-map-zoom-in"
                title="Zoom in"
                aria-label="Zoom in"
                @click=${() => this.#zoomIn()}
              >
                +
              </button>
              <button
                type="button"
                class="keycap compact routes-zoom-btn"
                data-testid="btn-map-zoom-out"
                title="Zoom out"
                aria-label="Zoom out"
                @click=${() => this.#zoomOut()}
              >
                −
              </button>
            </div>
          </div>

          ${this.#renderRoadsLegend()}
        </div>

        <div class="routes-sheet-chrome">
          ${
            isEdit
              ? html`
                  <div class="routes-sheet-tabs">
                    <div class="seg-control is-full" role="tablist" aria-label="Route tools">
                      <button
                        type="button"
                        role="tab"
                        class="seg-btn"
                        aria-selected=${String(this.mobileTab === 'builder')}
                        aria-pressed=${String(this.mobileTab === 'builder')}
                        data-testid="tab-mobile-builder"
                        @click=${() => {
                          this.mobileTab = 'builder';
                          this.mobileSheetCollapsed = false;
                        }}
                      >
                        Builder${pointCount > 0 ? ` (${pointCount})` : ''}
                      </button>
                      <button
                        type="button"
                        role="tab"
                        class="seg-btn"
                        aria-selected=${String(this.mobileTab === 'saved')}
                        aria-pressed=${String(this.mobileTab === 'saved')}
                        data-testid="tab-mobile-saved"
                        @click=${() => {
                          this.mobileTab = 'saved';
                          this.mobileSheetCollapsed = false;
                        }}
                      >
                        Saved (${this.savedRoutes.length})
                      </button>
                    </div>
                    <button
                      type="button"
                      class="keycap compact routes-mobile-done-btn"
                      data-testid="btn-exit-edit-mobile"
                      @click=${() => this.#exitEditMode()}
                    >
                      Done
                    </button>
                    <button
                      type="button"
                      class="routes-collapse-btn routes-sheet-collapse-btn"
                      data-testid="btn-toggle-mobile-sheet"
                      aria-expanded=${String(!this.mobileSheetCollapsed)}
                      aria-label=${this.mobileSheetCollapsed ? 'Expand route drawer' : 'Collapse route drawer'}
                      title=${this.mobileSheetCollapsed ? 'Expand route drawer' : 'Collapse route drawer'}
                      @click=${() => {
                        this.mobileSheetCollapsed = !this.mobileSheetCollapsed;
                      }}
                    >
                      ${renderChevronIcon(this.mobileSheetCollapsed)}
                    </button>
                  </div>
                `
              : html`
                  <div class="routes-card routes-view-bar" data-testid="routes-view-bar">
                    <div class="routes-view-bar-actions">
                      <button
                        type="button"
                        class="keycap compact primary"
                        data-testid="btn-new-route"
                        @click=${() => this.#enterEditMode()}
                      >
                        New Route
                      </button>
                      <button
                        type="button"
                        class="keycap compact"
                        data-testid="btn-view-import-gpx"
                        @click=${() => this.#triggerImportGpx()}
                      >
                        Import GPX
                      </button>
                      ${
                        hasRideTrail
                          ? html`
                              <button
                                type="button"
                                class="keycap compact"
                                data-testid="btn-view-from-ride"
                                @click=${() => {
                                  this.#enterEditMode();
                                  this.recordingsOpen = false;
                                  void this.#toggleRecordingsDrawer();
                                }}
                              >
                                From Ride
                              </button>
                            `
                          : null
                      }
                    </div>
                    <button
                      type="button"
                      class="routes-collapse-btn routes-sheet-collapse-btn routes-view-sheet-collapse"
                      data-testid="btn-toggle-mobile-sheet"
                      aria-expanded=${String(!this.mobileSheetCollapsed)}
                      aria-label=${this.mobileSheetCollapsed ? 'Expand saved routes' : 'Collapse saved routes'}
                      title=${this.mobileSheetCollapsed ? 'Expand saved routes' : 'Collapse saved routes'}
                      @click=${() => {
                        this.mobileSheetCollapsed = !this.mobileSheetCollapsed;
                      }}
                    >
                      ${renderChevronIcon(this.mobileSheetCollapsed)}
                    </button>
                  </div>
                  ${this.#renderMapDownloadBanner(true)}
                `
          }

          ${
            isEdit
              ? html`
                  <section
                    class="routes-card routes-float-builder ${this.builderCollapsed ? 'is-collapsed' : ''}"
                    aria-label="Route builder"
                  >
                    <div class="routes-card-head">
                      <div class="routes-card-title">
                        <h2>Route Builder</h2>
                        ${
                          this.snapping
                            ? html`<span class="status-token is-warn">SNAPPING</span>`
                            : graphUnavailable && this.builderCollapsed
                              ? html`<span class="status-token is-nominal" title="Road graph unavailable — using direct chords">Chord</span>`
                              : hasUnsnappedLegs
                                ? html`<span class="status-token is-warn" data-testid="routes-unsnapped-badge" title="Some off-road segments fell back to straight lines">Off-road</span>`
                                : null
                        }
                      </div>
                      <div class="routes-card-head-actions">
                        <button
                          type="button"
                          class="keycap compact routes-done-btn"
                          data-testid="btn-exit-edit"
                          @click=${() => this.#exitEditMode()}
                        >
                          Done
                        </button>
                        <button
                          type="button"
                          class="routes-collapse-btn"
                          data-testid="btn-toggle-builder"
                          aria-expanded=${String(!this.builderCollapsed)}
                          aria-label=${this.builderCollapsed ? 'Expand route builder' : 'Collapse route builder'}
                          title=${this.builderCollapsed ? 'Expand route builder' : 'Collapse route builder'}
                          @click=${() => {
                            this.builderCollapsed = !this.builderCollapsed;
                          }}
                        >
                          ${renderChevronIcon(this.builderCollapsed)}
                        </button>
                      </div>
                    </div>

            <div class="routes-card-body">
              ${this.#renderMapDownloadBanner(false)}
              <div class="routes-builder-switches">
                <div
                  class="seg-control is-full"
                  role="group"
                  aria-label="Route loop mode"
                  data-testid="seg-route-loop"
                >
                  <button
                    type="button"
                    class="seg-btn"
                    aria-pressed=${String(!this.draft.loopRoute)}
                    @click=${() => this.#setLoopRoute(false)}
                  >
                    One-Way
                  </button>
                  <button
                    type="button"
                    class="seg-btn tone-sky"
                    aria-pressed=${String(this.draft.loopRoute)}
                    @click=${() => this.#setLoopRoute(true)}
                  >
                    Loop
                  </button>
                </div>

                <div
                  class="seg-control is-full"
                  role="group"
                  aria-label="Route direction"
                  data-testid="seg-route-reverse"
                >
                  <button
                    type="button"
                    class="seg-btn"
                    aria-pressed=${String(!this.draft.reverseRoute)}
                    @click=${() => this.#setReverseRoute(false)}
                  >
                    Forward
                  </button>
                  <button
                    type="button"
                    class="seg-btn tone-amber"
                    aria-pressed=${String(this.draft.reverseRoute)}
                    @click=${() => this.#setReverseRoute(true)}
                  >
                    Reverse
                  </button>
                </div>
              </div>

              <div class="routes-builder-actions">
                <button
                  type="button"
                  class="keycap compact"
                  data-testid="btn-route-undo"
                  ?disabled=${pointCount === 0}
                  @click=${() => this.#undoAnchor()}
                >
                  Undo
                </button>
                <button
                  type="button"
                  class="keycap compact"
                  data-testid="btn-route-clear"
                  ?disabled=${pointCount === 0 && !this.draft.editingRouteId}
                  @click=${() => this.#clearBuilder()}
                >
                  Clear
                </button>
                <button
                  type="button"
                  class="keycap compact"
                  data-testid="btn-route-import-gpx"
                  @click=${() => this.#triggerImportGpx()}
                >
                  Import GPX
                </button>
                <button
                  type="button"
                  class="keycap compact ${this.recordingsOpen ? 'is-selected' : ''}"
                  data-testid="btn-route-from-ride"
                  aria-expanded=${String(this.recordingsOpen)}
                  @click=${() => this.#toggleRecordingsDrawer()}
                >
                  From Ride
                </button>
              </div>

              <div class="routes-save-row">
                <input
                  type="text"
                  class="route-name-input"
                  data-testid="input-route-name"
                  aria-label="Route name"
                  placeholder="Route name…"
                  .value=${this.draft.name}
                  @input=${(/** @type {Event} */ e) => {
                    const next = setDraftName(
                      this.draft,
                      /** @type {HTMLInputElement} */ (e.currentTarget).value,
                    );
                    if (next === this.draft) return;
                    this.#loadSeq += 1;
                    this.draft = next;
                  }}
                />
                <button
                  type="button"
                  class="keycap compact primary"
                  data-testid="btn-route-save"
                  ?disabled=${pointCount < 2 || this.saving || this.snapping}
                  @click=${() => this.#saveCurrentRoute()}
                >
                  ${this.saving ? 'Saving…' : this.draft.editingRouteId ? 'Update' : 'Save Route'}
                </button>
              </div>

              ${
                this.recordingsOpen
                  ? html`
                      <div class="routes-recordings-drawer" data-testid="recordings-drawer">
                        <div class="routes-recordings-head">
                          <span class="lcd-label">CONVERT RIDE TO ROUTE</span>
                          <button
                            type="button"
                            class="keycap compact"
                            @click=${() => {
                              this.recordingsOpen = false;
                            }}
                          >
                            Close
                          </button>
                        </div>
                        <div class="routes-recordings-list">
                          <div class="recording-row">
                            <div class="recording-info">
                              <span class="recording-name">Active Ride Track</span>
                              <span class="recording-meta">${snap?.trackpoints ?? 0} trackpoints</span>
                            </div>
                            <button
                              type="button"
                              class="keycap compact"
                              data-testid="btn-convert-active-ride"
                              ?disabled=${(snap?.trackpoints ?? 0) < 2}
                              @click=${() => this.#convertFromRecording()}
                            >
                              Convert
                            </button>
                          </div>
                          ${
                            this.recordingsLoading
                              ? html`<p class="muted">Loading saved GPX rides…</p>`
                              : this.recordings.map(
                                  (rec) => html`
                                    <div class="recording-row">
                                      <div class="recording-info">
                                        <span class="recording-name">${rec.filename}</span>
                                        <span class="recording-meta">
                                          ${Math.max(1, Math.round(rec.size_bytes / 1024))} KB
                                        </span>
                                      </div>
                                      <button
                                        type="button"
                                        class="keycap compact"
                                        @click=${() => this.#convertFromRecording(rec.filename)}
                                      >
                                        Convert
                                      </button>
                                    </div>
                                  `,
                                )
                          }
                        </div>
                      </div>
                    `
                  : null
              }

              ${
                this.feedback
                  ? html`
                      <p
                        class="routes-feedback is-${this.feedback.tone}"
                        role=${this.feedback.tone === 'err' ? 'alert' : 'status'}
                        data-testid="routes-feedback"
                      >
                        ${this.feedback.text}
                      </p>
                    `
                  : null
              }

              ${this.#renderRoutePointsList(view)}

              ${
                pointCount === 0 && !this.recordingsOpen && !this.feedback
                  ? html`<p class="routes-builder-hint">Click map to plot route</p>`
                  : null
              }
            </div>
          </section>
                `
              : null
          }

          <section
            class="routes-card routes-float-saved ${this.savedCollapsed ? 'is-collapsed' : ''}"
            aria-label="Saved routes"
          >
            <div class="routes-card-head">
              <div class="routes-card-title">
                <h2>
                  Saved Routes <span class="routes-count">(${this.savedRoutes.length})</span>
                </h2>
              </div>
              <div class="routes-card-head-actions">
                <button
                  type="button"
                  class="routes-collapse-btn"
                  data-testid="btn-toggle-saved"
                  aria-expanded=${String(!this.savedCollapsed)}
                  aria-label=${this.savedCollapsed ? 'Expand saved routes' : 'Collapse saved routes'}
                  title=${this.savedCollapsed ? 'Expand saved routes' : 'Collapse saved routes'}
                  @click=${() => {
                    this.savedCollapsed = !this.savedCollapsed;
                  }}
                >
                  ${renderChevronIcon(this.savedCollapsed)}
                </button>
              </div>
            </div>

            <div class="routes-card-body">
              ${
                sortedRoutes.length === 0
                  ? html`
                      <p class="muted routes-empty-list" data-testid="saved-routes-empty">
                        No saved routes yet. Click New Route to plot, import GPX, or convert a ride.
                      </p>
                    `
                  : html`
                      <div class="route-list" data-testid="saved-routes-list">
                        ${sortedRoutes.map((r) => {
                          const isActive = activeRoute?.id === r.id;
                          const isEditing = this.draft.editingRouteId === r.id;
                          const isArmed = this.deleteArmedId === r.id;
                          const routeSurface = summarizeSurface(r.surface);
                          const topSurfaceText = routeSurface
                            .slice(0, 2)
                            .map((s) => `${s.pct}% ${s.label}`)
                            .join(' · ');
                          return html`
                            <article
                              class="route-card ${isActive ? 'is-active' : ''} ${isEditing ? 'is-editing' : ''}"
                              data-testid="route-item-${r.id}"
                            >
                              <div class="route-card-head">
                                ${renderShapeThumbnail(r.shape_preview, isActive)}
                                <div class="route-card-title">
                                  <h3>${r.name}</h3>
                                  <span class="route-card-meta">
                                    <span>${formatDistance(r.total_distance_m, isImperial)}</span>
                                    <span>+${formatElevation(r.elev_gain_m, isImperial)}</span>
                                    <span>${r.waypoint_count} WP</span>
                                    ${r.loop_route ? html`<span>LOOP</span>` : null}
                                    ${r.reverse ? html`<span>REV</span>` : null}
                                  </span>
                                  ${
                                    isActive && activeRoute
                                      ? html`
                                          <span
                                            class="route-active-progress"
                                            data-testid="routes-active-progress"
                                          >
                                            ${formatDistance(activeRoute.distance_done_m, isImperial)} done ·
                                            ${formatDistance(activeRoute.distance_remaining_m, isImperial)} left ·
                                            WP ${Math.min(activeRoute.total_wps, activeRoute.current_wp + 1)}/${activeRoute.total_wps}
                                          </span>
                                          <div
                                            class="route-active-progress-track"
                                            data-testid="route-active-progress-bar"
                                            aria-hidden="true"
                                          >
                                            <span
                                              class="route-active-progress-fill"
                                              style="width: ${(
                                                activeRoute.finished
                                                  ? 100
                                                  : Math.max(
                                                      0,
                                                      Math.min(
                                                        100,
                                                        activeRoute.total_distance_m > 0
                                                          ? (activeRoute.distance_done_m /
                                                              activeRoute.total_distance_m) *
                                                              100
                                                          : 0,
                                                      ),
                                                    )
                                              ).toFixed(1)}%"
                                            ></span>
                                          </div>
                                        `
                                      : null
                                  }
                                  ${
                                    routeSurface.length > 0
                                      ? html`
                                          <div
                                            class="route-card-surface"
                                            data-testid="route-card-surface-${r.id}"
                                          >
                                            <div class="route-card-surface-bar" aria-hidden="true">
                                              ${routeSurface.map(
                                                (seg) => html`
                                                  <span
                                                    class="route-surface-seg"
                                                    style="flex-grow: ${seg.meters}; background: ${seg.color};"
                                                  ></span>
                                                `,
                                              )}
                                            </div>
                                            <span class="route-card-surface-label">${topSurfaceText}</span>
                                          </div>
                                        `
                                      : null
                                  }
                                </div>
                                ${renderTinySparkline(r.profile_samples, isActive)}
                              </div>

                              <div class="route-card-actions">
                                ${
                                  isArmed
                                    ? html`
                                        <button
                                          type="button"
                                          class="keycap compact danger-armed"
                                          data-testid="btn-route-delete-confirm-${r.id}"
                                          @click=${() => this.#confirmDelete(r.id)}
                                        >
                                          Confirm Delete
                                        </button>
                                        <button
                                          type="button"
                                          class="keycap compact"
                                          data-testid="btn-route-delete-cancel-${r.id}"
                                          @click=${() => this.#disarmDelete()}
                                        >
                                          Cancel
                                        </button>
                                      `
                                    : html`
                                        ${
                                          isActive
                                            ? html`
                                                <button
                                                  type="button"
                                                  class="keycap compact danger"
                                                  data-testid="btn-route-stop-${r.id}"
                                                  @click=${() => this.#stopRoute()}
                                                >
                                                  Stop
                                                </button>
                                              `
                                            : html`
                                                <button
                                                  type="button"
                                                  class="keycap compact"
                                                  data-testid="btn-route-start-${r.id}"
                                                  @click=${() => this.#startRoute(r)}
                                                >
                                                  Start
                                                </button>
                                              `
                                        }
                                        <button
                                          type="button"
                                          class="keycap compact ${isEditing ? 'is-selected' : ''}"
                                          data-testid="btn-route-load-${r.id}"
                                          @click=${() => this.#loadSavedRoute(r.id)}
                                        >
                                          Edit
                                        </button>
                                        <a
                                          class="keycap compact route-export-link"
                                          href=${this.client ? this.client.exportGpxUrl(r.id) : '#routes'}
                                          download="${r.id}.gpx"
                                          data-testid="btn-route-export-${r.id}"
                                        >
                                          GPX
                                        </a>
                                        <button
                                          type="button"
                                          class="keycap compact danger"
                                          data-testid="btn-route-delete-${r.id}"
                                          @click=${() => this.#armDelete(r.id)}
                                        >
                                          Delete
                                        </button>
                                      `
                                }
                              </div>
                            </article>
                          `;
                        })}
                      </div>
                    `
              }
            </div>
          </section>
        </div>

        ${this.#renderElevationProfile(view)}
      </div>
    `;
  }
}

customElements.define('gtb-routes-view', GtbRoutesView);
