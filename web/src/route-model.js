/**
 * Pure reactive route builder data model separating immutable user-authored
 * sources of truth (`RouteDraft`) from derived projections (`DerivedSnap`, `RouteView`).
 */

import { gameToLngLat } from './map-common.js';

/**
 * @typedef {import('./client.js').MapConfig} MapConfig
 * @typedef {import('./client.js').RouteDefinition} RouteDefinition
 * @typedef {import('./client.js').RouteDetailResponse} RouteDetailResponse
 * @typedef {import('./client.js').RoutePoint} RoutePoint
 * @typedef {import('./client.js').RouteSurface} RouteSurface
 * @typedef {import('./client.js').RouteWarning} RouteWarning
 * @typedef {import('./client.js').RoutingOptions} RoutingOptions
 * @typedef {import('./client.js').SnappedRoute} SnappedRoute
 * @typedef {import('./client.js').SurfacePreference} SurfacePreference
 * @typedef {import('./client.js').SurfaceSpan} SurfaceSpan
 * @typedef {import('./client.js').MapRoadsPayload} MapRoadsPayload
 */

/**
 * @typedef {'bike_lane' | 'paved_path' | 'unpaved_trail'} BikeInfraKind
 */

/**
 * @typedef {'derelict_span' | 'drawbridge' | 'stunt_jump'} HazardKind
 */

/**
 * @typedef {{
 *   lines: GeoJSON.FeatureCollection<GeoJSON.LineString>;
 *   downhill: GeoJSON.FeatureCollection<GeoJSON.LineString>;
 * }} BikeGeoJson
 */

/**
 * @typedef {'paved' | 'highway' | 'dirt' | 'tunnel' | 'rail'} SurfaceClassKey
 */

/**
 * @typedef {'paved_m' | 'highway_m' | 'dirt_m' | 'tunnel_m' | 'rail_m'} SurfaceMetersKey
 */

/**
 * @typedef {{
 *   key: SurfaceClassKey;
 *   classId: number;
 *   metersKey: SurfaceMetersKey;
 *   label: string;
 *   color: string;
 *   colorDay: string;
 * }} SurfaceClassMeta
 */

/**
 * @typedef {{
 *   key: SurfaceClassKey;
 *   classId: number;
 *   label: string;
 *   meters: number;
 *   pct: number;
 *   color: string;
 * }} SurfaceSummaryItem
 */

/**
 * @typedef {{ id: string; x: number; y: number; name?: string | null }} ControlPoint
 */

/**
 * @typedef {{
 *   undoStack: readonly RouteDraft[];
 *   redoStack: readonly RouteDraft[];
 *   lastCoalesceKey: string | null;
 *   lastCoalesceAtMs: number;
 * }} DraftHistory
 */

/**
 * @typedef {{
 *   editingRouteId: string | null;
 *   name: string;
 *   controlPoints: readonly ControlPoint[];
 *   loopRoute: boolean;
 *   reverseRoute: boolean;
 *   routing: RoutingOptions;
 * }} RouteDraft
 */

/**
 * @typedef {{
 *   distanceM: number;
 *   totalDistanceM: number;
 *   x: number;
 *   y: number;
 *   elevM: number;
 *   gradePct: number;
 * }} RouteSample
 */

/**
 * @typedef {RouteSample & { distToLineM: number }} ProjectedRouteSample
 */

/**
 * @typedef {{ key: string; data: SnappedRoute }} DerivedSnap
 */

/**
 * @typedef {{ id: string; x: number; y: number; z: number | null; name: string | null }} DisplayControlPoint
 */

/**
 * @typedef {{ cumM: number; legM: number; elevM: number | null }} LegMetric
 */

/**
 * @typedef {'view' | 'edit'} RouteViewMode
 */

/**
 * @typedef {{
 *   point: DisplayControlPoint;
 *   canonicalIndex: number;
 *   displayIndex: number;
 *   isStart: boolean;
 *   isEnd: boolean;
 *   legM: number;
 *   elevM: number | null;
 * }} EffectiveRoutePoint
 */

/**
 * @typedef {{
 *   snapKey: string;
 *   displayPoints: DisplayControlPoint[];
 *   canonicalGeometry: RoutePoint[];
 *   geometry: RoutePoint[];
 *   profileSamples: number[];
 *   surface: RouteSurface | null;
 *   surfaceSpans: SurfaceSpan[];
 *   totalDistanceM: number;
 *   elevGainM: number;
 *   waypointCount: number;
 *   isStale: boolean;
 *   retainedPriorSnap: boolean;
 *   anchorGeomOffsets: number[];
 *   unsnappedLegs: number[];
 *   warnings: RouteWarning[];
 *   legMetrics: LegMetric[];
 * }} RouteView
 */

export const DRAFT_STORAGE_KEY = 'gtbikevi.routeDraft.v1';

/**
 * Simplified green-only cycling overlay palette for Night and Day basemaps.
 */
export const BIKE_COLORS = Object.freeze({
  night: Object.freeze({
    primary: '#22c55e',
    downhill: '#4ade80',
  }),
  day: Object.freeze({
    primary: '#15803d',
    downhill: '#047857',
  }),
});

export const DERELICT_MAJOR_MIN_M = 50;
export const DRAWBRIDGE_MAJOR_MIN_M = 15;

/** @type {readonly SurfaceClassMeta[]} */
export const SURFACE_CLASSES = Object.freeze([
  Object.freeze({
    key: 'paved',
    classId: 0,
    metersKey: 'paved_m',
    label: 'Paved',
    color: '#8da4be',
    colorDay: '#4b6584',
  }),
  Object.freeze({
    key: 'highway',
    classId: 1,
    metersKey: 'highway_m',
    label: 'Highway',
    color: '#e0635a',
    colorDay: '#c93b32',
  }),
  Object.freeze({
    key: 'dirt',
    classId: 2,
    metersKey: 'dirt_m',
    label: 'Dirt',
    color: '#c48b6c',
    colorDay: '#8f4a2a',
  }),
  Object.freeze({
    key: 'tunnel',
    classId: 3,
    metersKey: 'tunnel_m',
    label: 'Tunnel',
    color: '#a78bfa',
    colorDay: '#7c3aed',
  }),
  Object.freeze({
    key: 'rail',
    classId: 5,
    metersKey: 'rail_m',
    label: 'Rail',
    color: '#64748b',
    colorDay: '#475569',
  }),
]);

/** @param {SurfaceClassMeta} meta @param {'night' | 'day'} theme @returns {string} */
export function surfaceClassColor(meta, theme) {
  return theme === 'day' ? meta.colorDay : meta.color;
}

/** @param {number} classId @returns {SurfaceClassMeta} */
export function surfaceClassById(classId) {
  return SURFACE_CLASSES.find((c) => c.classId === classId) ?? SURFACE_CLASSES[0];
}

/** @param {SurfaceClassKey} key @returns {SurfaceClassMeta} */
export function surfaceClassByKey(key) {
  return SURFACE_CLASSES.find((c) => c.key === key) ?? SURFACE_CLASSES[0];
}

/**
 * Convert a route surface meter breakdown into sorted percentage slices summing to 100%
 * via the largest-remainder method. Zero-meter classes are omitted; empty/missing input returns `[]`.
 * @param {RouteSurface | null | undefined} surface
 * @returns {SurfaceSummaryItem[]}
 */
export function summarizeSurface(surface) {
  if (!surface || typeof surface !== 'object') return [];
  /** @type {Array<{ meta: SurfaceClassMeta; meters: number; exact: number; floor: number; rem: number; idx: number }>} */
  const entries = [];
  let totalM = 0;

  for (const meta of SURFACE_CLASSES) {
    const raw = surface[meta.metersKey];
    const meters = typeof raw === 'number' && Number.isFinite(raw) && raw > 0 ? raw : 0;
    if (meters <= 0) continue;
    totalM += meters;
    entries.push({ meta, meters, exact: 0, floor: 0, rem: 0, idx: entries.length });
  }

  if (totalM <= 0 || entries.length === 0) return [];

  let floorSum = 0;
  for (const e of entries) {
    e.exact = (e.meters / totalM) * 100;
    e.floor = Math.floor(e.exact);
    e.rem = e.exact - e.floor;
    floorSum += e.floor;
  }

  const remaining = Math.max(0, 100 - floorSum);
  const byRem = [...entries].sort((a, b) => {
    if (b.rem !== a.rem) return b.rem - a.rem;
    if (b.meters !== a.meters) return b.meters - a.meters;
    return a.idx - b.idx;
  });
  for (let i = 0; i < remaining && i < byRem.length; i += 1) {
    byRem[i].floor += 1;
  }

  return entries
    .map((e) => ({
      key: e.meta.key,
      classId: e.meta.classId,
      label: e.meta.label,
      meters: e.meters,
      pct: e.floor,
      color: e.meta.color,
    }))
    .sort((a, b) => {
      if (b.meters !== a.meters) return b.meters - a.meters;
      if (b.pct !== a.pct) return b.pct - a.pct;
      return a.classId - b.classId;
    });
}

/**
 * Copy `surface_spans` and optionally reverse them along `totalDistanceM`.
 * @param {readonly SurfaceSpan[] | undefined} spans
 * @param {number} totalDistanceM
 * @param {boolean} reverse
 * @returns {SurfaceSpan[]}
 */
export function orientSurfaceSpans(spans, totalDistanceM, reverse) {
  if (!Array.isArray(spans) || spans.length === 0) return [];
  if (!reverse) return spans.map((s) => ({ start_m: s.start_m, end_m: s.end_m, class: s.class }));
  const rawTotal =
    Number.isFinite(totalDistanceM) && totalDistanceM > 0
      ? totalDistanceM
      : spans.reduce((acc, s) => (Number.isFinite(s.end_m) ? Math.max(acc, s.end_m) : acc), 0);
  return spans
    .map((s) => ({
      start_m: Math.max(0, rawTotal - s.end_m),
      end_m: Math.max(0, rawTotal - s.start_m),
      class: s.class,
    }))
    .reverse();
}

/**
 * Convert a `/api/map/roads` payload into a GeoJSON FeatureCollection with 5 MultiLineString
 * features (one per surface class: paved, highway, dirt, tunnel, rail).
 * @param {MapRoadsPayload | null | undefined} payload
 * @param {(x: number, y: number) => [number, number]} worldToLngLat
 * @returns {GeoJSON.FeatureCollection<GeoJSON.MultiLineString>}
 */
export function buildRoadsGeoJson(payload, worldToLngLat) {
  const linesByClass = payload?.lines && typeof payload.lines === 'object' ? payload.lines : {};
  /** @type {Array<GeoJSON.Feature<GeoJSON.MultiLineString>>} */
  const features = SURFACE_CLASSES.map((meta) => {
    const rawLines = Array.isArray(linesByClass[meta.key]) ? linesByClass[meta.key] : [];
    /** @type {Array<Array<[number, number]>>} */
    const coordinates = [];
    for (const flat of rawLines) {
      if (!Array.isArray(flat) || flat.length < 4) continue;
      /** @type {Array<[number, number]>} */
      const line = [];
      for (let i = 0; i + 1 < flat.length; i += 2) {
        const x = flat[i];
        const y = flat[i + 1];
        if (!Number.isFinite(x) || !Number.isFinite(y)) continue;
        line.push(worldToLngLat(x, y));
      }
      if (line.length >= 2) {
        coordinates.push(line);
      }
    }
    return {
      type: 'Feature',
      properties: {
        class: meta.key,
        classId: meta.classId,
        label: meta.label,
        color: meta.color,
      },
      geometry: {
        type: 'MultiLineString',
        coordinates,
      },
    };
  });
  return {
    type: 'FeatureCollection',
    features,
  };
}

/**
 * Resolve initial bike/MTB layer visibility from explicit URL state or local map metadata.
 * @param {MapConfig | null | undefined} mapConfig
 * @param {boolean | undefined} urlBike
 * @returns {boolean}
 */
export function resolveBikeLayerDefault(mapConfig, urlBike) {
  if (typeof urlBike === 'boolean') return urlBike;
  return Boolean(mapConfig?.has_bike_meta);
}

/**
 * Convert cycling infrastructure and downhill MTB routes from `/api/map/roads` into
 * separate GeoJSON LineString FeatureCollections.
 * @param {MapRoadsPayload | null | undefined} roadsPayload
 * @param {(x: number, y: number) => [number, number]} [worldToLngLat]
 * @returns {BikeGeoJson}
 */
export function buildBikeGeoJson(roadsPayload, worldToLngLat = gameToLngLat) {
  const bike = roadsPayload?.bike;
  /** @type {Array<GeoJSON.Feature<GeoJSON.LineString>>} */
  const lineFeatures = [];
  /** @type {Array<GeoJSON.Feature<GeoJSON.LineString>>} */
  const downhillFeatures = [];

  if (bike && typeof bike === 'object') {
    /** @type {readonly BikeInfraKind[]} */
    const kinds = ['bike_lane', 'paved_path', 'unpaved_trail'];
    for (const kind of kinds) {
      const rawLines = Array.isArray(bike[kind]) ? bike[kind] : [];
      for (const poly of rawLines) {
        if (!Array.isArray(poly) || poly.length < 2) continue;
        /** @type {Array<[number, number]>} */
        const coordinates = [];
        for (const pt of poly) {
          if (!Array.isArray(pt) || pt.length < 2) continue;
          const x = pt[0];
          const y = pt[1];
          if (!Number.isFinite(x) || !Number.isFinite(y)) continue;
          coordinates.push(worldToLngLat(x, y));
        }
        if (coordinates.length >= 2) {
          lineFeatures.push({
            type: 'Feature',
            properties: { kind },
            geometry: {
              type: 'LineString',
              coordinates,
            },
          });
        }
      }
    }

    const rawDownhill = Array.isArray(bike.downhill_routes) ? bike.downhill_routes : [];
    for (const route of rawDownhill) {
      if (!route || !Array.isArray(route.points) || route.points.length < 2) continue;
      /** @type {Array<[number, number]>} */
      const coordinates = [];
      for (const pt of route.points) {
        if (!Array.isArray(pt) || pt.length < 2) continue;
        const x = pt[0];
        const y = pt[1];
        if (!Number.isFinite(x) || !Number.isFinite(y)) continue;
        coordinates.push(worldToLngLat(x, y));
      }
      if (coordinates.length >= 2) {
        downhillFeatures.push({
          type: 'Feature',
          properties: {
            id: typeof route.id === 'string' ? route.id : '',
            label: typeof route.label === 'string' ? route.label : 'Downhill Trail',
            drop_m: Number.isFinite(route.drop_m) ? route.drop_m : 0,
            length_m: Number.isFinite(route.length_m) ? route.length_m : 0,
            avg_grade_pct: Number.isFinite(route.avg_grade_pct) ? route.avg_grade_pct : 0,
          },
          geometry: {
            type: 'LineString',
            coordinates,
          },
        });
      }
    }
  }

  return {
    lines: {
      type: 'FeatureCollection',
      features: lineFeatures,
    },
    downhill: {
      type: 'FeatureCollection',
      features: downhillFeatures,
    },
  };
}

/**
 * Convert bridge hazards and stunt jumps from `/api/map/roads` into a Point FeatureCollection.
 * Short bridge micro-stubs receive `major: false` so map styling can keep the overview clean
 * while retaining full data (`derelict_span` major at `>= 50 m`, `drawbridge` at `>= 15 m`).
 * @param {MapRoadsPayload | null | undefined} roadsPayload
 * @param {(x: number, y: number) => [number, number]} [worldToLngLat]
 * @returns {GeoJSON.FeatureCollection<GeoJSON.Point>}
 */
export function buildHazardsGeoJson(roadsPayload, worldToLngLat = gameToLngLat) {
  const hazards = roadsPayload?.hazards;
  /** @type {Array<GeoJSON.Feature<GeoJSON.Point>>} */
  const features = [];

  if (hazards && typeof hazards === 'object') {
    const derelict = Array.isArray(hazards.derelict_spans) ? hazards.derelict_spans : [];
    for (const pt of derelict) {
      if (!pt || !Number.isFinite(pt.x) || !Number.isFinite(pt.y)) continue;
      const lengthM = Number.isFinite(pt.length_m) && pt.length_m > 0 ? pt.length_m : 0;
      features.push({
        type: 'Feature',
        properties: {
          kind: /** @type {HazardKind} */ ('derelict_span'),
          length_m: lengthM,
          label:
            lengthM > 0
              ? `Derelict bridge span (${Math.round(lengthM)} m)`
              : 'Derelict bridge span',
          major: lengthM >= DERELICT_MAJOR_MIN_M,
        },
        geometry: {
          type: 'Point',
          coordinates: worldToLngLat(pt.x, pt.y),
        },
      });
    }

    const drawbridges = Array.isArray(hazards.drawbridges) ? hazards.drawbridges : [];
    for (const pt of drawbridges) {
      if (!pt || !Number.isFinite(pt.x) || !Number.isFinite(pt.y)) continue;
      const lengthM = Number.isFinite(pt.length_m) && pt.length_m > 0 ? pt.length_m : 0;
      features.push({
        type: 'Feature',
        properties: {
          kind: /** @type {HazardKind} */ ('drawbridge'),
          length_m: lengthM,
          label: lengthM > 0 ? `Drawbridge (${Math.round(lengthM)} m)` : 'Drawbridge',
          major: lengthM >= DRAWBRIDGE_MAJOR_MIN_M,
        },
        geometry: {
          type: 'Point',
          coordinates: worldToLngLat(pt.x, pt.y),
        },
      });
    }

    const stuntJumps = Array.isArray(hazards.stunt_jumps) ? hazards.stunt_jumps : [];
    for (const pt of stuntJumps) {
      if (!Array.isArray(pt) || pt.length < 2) continue;
      const x = pt[0];
      const y = pt[1];
      if (!Number.isFinite(x) || !Number.isFinite(y)) continue;
      features.push({
        type: 'Feature',
        properties: {
          kind: /** @type {HazardKind} */ ('stunt_jump'),
          length_m: 0,
          label: 'Stunt jump',
          major: true,
        },
        geometry: {
          type: 'Point',
          coordinates: worldToLngLat(x, y),
        },
      });
    }
  }

  return {
    type: 'FeatureCollection',
    features,
  };
}

let nextControlPointSeq = 1;

/** @returns {string} */
export function createControlPointId() {
  const id = `cp_${nextControlPointSeq}`;
  nextControlPointSeq += 1;
  return id;
}

/** @param {number} v */
function roundCoord(v) {
  return Number(v.toFixed(2));
}

/** @type {Readonly<RoutingOptions>} */
export const DEFAULT_ROUTING_OPTIONS = Object.freeze({
  surface_preference: /** @type {SurfacePreference} */ ('balanced'),
  highway_penalty: 1.0,
  oneway_penalty: 4.5,
  alley_penalty: 2.2,
  backtrack_penalty: 2.2,
  uturn_penalty_m: 80.0,
  avoid_stunt_jumps: true,
});

export const HIGHWAY_PRESETS = Object.freeze([
  Object.freeze({ id: 'allow', label: 'Allow', value: 1.0 }),
  Object.freeze({ id: 'avoid', label: 'Avoid', value: 3.5 }),
  Object.freeze({ id: 'strong', label: 'Strong', value: 8.0 }),
]);

/**
 * @param {unknown} raw
 * @param {number} fallback
 * @param {number} min
 * @param {number} max
 * @returns {number}
 */
function sanitizeRoutingNumber(raw, fallback, min, max) {
  return typeof raw === 'number' && Number.isFinite(raw)
    ? Math.max(min, Math.min(max, raw))
    : fallback;
}

/**
 * Normalize an arbitrary payload into a valid, admissible `RoutingOptions` object.
 * @param {Partial<RoutingOptions> | null | undefined} raw
 * @returns {RoutingOptions}
 */
export function normalizeRoutingOptions(raw) {
  if (!raw || typeof raw !== 'object') {
    return { ...DEFAULT_ROUTING_OPTIONS };
  }
  const pref = raw.surface_preference;
  /** @type {SurfacePreference} */
  const surface_preference = pref === 'prefer_paved' || pref === 'prefer_dirt' ? pref : 'balanced';
  return {
    surface_preference,
    highway_penalty: sanitizeRoutingNumber(
      raw.highway_penalty,
      DEFAULT_ROUTING_OPTIONS.highway_penalty,
      1.0,
      10.0,
    ),
    oneway_penalty: sanitizeRoutingNumber(
      raw.oneway_penalty,
      DEFAULT_ROUTING_OPTIONS.oneway_penalty,
      1.0,
      10.0,
    ),
    alley_penalty: sanitizeRoutingNumber(
      raw.alley_penalty,
      DEFAULT_ROUTING_OPTIONS.alley_penalty,
      1.0,
      10.0,
    ),
    backtrack_penalty: sanitizeRoutingNumber(
      raw.backtrack_penalty,
      DEFAULT_ROUTING_OPTIONS.backtrack_penalty,
      1.0,
      10.0,
    ),
    uturn_penalty_m: sanitizeRoutingNumber(
      raw.uturn_penalty_m,
      DEFAULT_ROUTING_OPTIONS.uturn_penalty_m,
      0.0,
      500.0,
    ),
    avoid_stunt_jumps:
      typeof raw.avoid_stunt_jumps === 'boolean'
        ? raw.avoid_stunt_jumps
        : Boolean(DEFAULT_ROUTING_OPTIONS.avoid_stunt_jumps),
  };
}

/**
 * Compare two `RoutingOptions` objects after normalization.
 * @param {Partial<RoutingOptions> | null | undefined} a
 * @param {Partial<RoutingOptions> | null | undefined} b
 * @returns {boolean}
 */
export function routingOptionsEqual(a, b) {
  const na = normalizeRoutingOptions(a);
  const nb = normalizeRoutingOptions(b);
  return (
    na.surface_preference === nb.surface_preference &&
    Math.abs(na.highway_penalty - nb.highway_penalty) < 1e-6 &&
    Math.abs(na.oneway_penalty - nb.oneway_penalty) < 1e-6 &&
    Math.abs(na.alley_penalty - nb.alley_penalty) < 1e-6 &&
    Math.abs(na.backtrack_penalty - nb.backtrack_penalty) < 1e-6 &&
    Math.abs(na.uturn_penalty_m - nb.uturn_penalty_m) < 1e-6 &&
    na.avoid_stunt_jumps === nb.avoid_stunt_jumps
  );
}

/**
 * Return `true` when `opts` matches `DEFAULT_ROUTING_OPTIONS`.
 * @param {Partial<RoutingOptions> | null | undefined} opts
 * @returns {boolean}
 */
export function isDefaultRoutingOptions(opts) {
  return routingOptionsEqual(opts, DEFAULT_ROUTING_OPTIONS);
}

/**
 * Produce a concise human summary badge for routing options (e.g. `Default`, `Paved · Avoid Hwys`).
 * @param {Partial<RoutingOptions> | null | undefined} opts
 * @returns {string}
 */
export function summarizeRoutingOptions(opts) {
  const n = normalizeRoutingOptions(opts);
  if (isDefaultRoutingOptions(n)) return 'Default';

  /** @type {string[]} */
  const parts = [];
  if (n.surface_preference === 'prefer_paved') parts.push('Paved');
  else if (n.surface_preference === 'prefer_dirt') parts.push('Dirt');

  let hwMatchedPreset = true;
  if (Math.abs(n.highway_penalty - 1.0) < 1e-6) {
    hwMatchedPreset = true;
  } else if (Math.abs(n.highway_penalty - 3.5) < 1e-6) {
    parts.push('Avoid Hwys');
  } else if (Math.abs(n.highway_penalty - 8.0) < 1e-6) {
    parts.push('No Hwys');
  } else {
    hwMatchedPreset = false;
    if (n.highway_penalty >= 7.5) parts.push('No Hwys');
    else if (n.highway_penalty >= 2.0) parts.push('Avoid Hwys');
  }

  if (n.avoid_stunt_jumps === false) {
    parts.push('Allow Jumps');
  }

  const otherCustom =
    !hwMatchedPreset ||
    Math.abs(n.oneway_penalty - DEFAULT_ROUTING_OPTIONS.oneway_penalty) >= 1e-6 ||
    Math.abs(n.alley_penalty - DEFAULT_ROUTING_OPTIONS.alley_penalty) >= 1e-6 ||
    Math.abs(n.backtrack_penalty - DEFAULT_ROUTING_OPTIONS.backtrack_penalty) >= 1e-6 ||
    Math.abs(n.uturn_penalty_m - DEFAULT_ROUTING_OPTIONS.uturn_penalty_m) >= 1e-6;
  if (otherCustom) parts.push('Custom');

  return parts.length > 0 ? parts.join(' · ') : 'Custom';
}

/** @type {RouteDraft} */
export const EMPTY_DRAFT = Object.freeze({
  editingRouteId: null,
  name: '',
  controlPoints: Object.freeze([]),
  loopRoute: false,
  reverseRoute: false,
  routing: DEFAULT_ROUTING_OPTIONS,
});

export const DRAFT_HISTORY_LIMIT = 50;
export const DRAFT_COALESCE_WINDOW_MS = 600;

/** @type {Readonly<DraftHistory>} */
export const EMPTY_DRAFT_HISTORY = Object.freeze({
  undoStack: Object.freeze([]),
  redoStack: Object.freeze([]),
  lastCoalesceKey: null,
  lastCoalesceAtMs: 0,
});

/**
 * Record an immutable `RouteDraft` transition into undo/redo history.
 * Coalesces consecutive edits with the same `coalesceKey` inside `DRAFT_COALESCE_WINDOW_MS`
 * (e.g. slider drags) into a single undo step.
 * @param {DraftHistory} history
 * @param {RouteDraft} prevDraft
 * @param {RouteDraft} nextDraft
 * @param {{ coalesceKey?: string | null; nowMs?: number }} [opts]
 * @returns {DraftHistory}
 */
export function recordDraftEdit(history, prevDraft, nextDraft, opts = {}) {
  if (prevDraft === nextDraft) return history;
  const nowMs =
    typeof opts.nowMs === 'number' && Number.isFinite(opts.nowMs) ? opts.nowMs : Date.now();
  const coalesceKey =
    typeof opts.coalesceKey === 'string' && opts.coalesceKey ? opts.coalesceKey : null;
  if (
    coalesceKey !== null &&
    history.lastCoalesceKey === coalesceKey &&
    history.undoStack.length > 0 &&
    nowMs - history.lastCoalesceAtMs <= DRAFT_COALESCE_WINDOW_MS
  ) {
    return {
      undoStack: history.undoStack,
      redoStack: Object.freeze([]),
      lastCoalesceKey: coalesceKey,
      lastCoalesceAtMs: nowMs,
    };
  }
  const nextUndo =
    history.undoStack.length >= DRAFT_HISTORY_LIMIT
      ? [...history.undoStack.slice(history.undoStack.length - DRAFT_HISTORY_LIMIT + 1), prevDraft]
      : [...history.undoStack, prevDraft];
  return {
    undoStack: nextUndo,
    redoStack: Object.freeze([]),
    lastCoalesceKey: coalesceKey,
    lastCoalesceAtMs: nowMs,
  };
}

/**
 * Pop the most recent `RouteDraft` from `undoStack` and push `currentDraft` onto `redoStack`.
 * Returns `null` when there is nothing to undo.
 * @param {DraftHistory} history
 * @param {RouteDraft} currentDraft
 * @returns {{ history: DraftHistory; draft: RouteDraft } | null}
 */
export function undoDraft(history, currentDraft) {
  if (history.undoStack.length === 0) return null;
  const draft = history.undoStack[history.undoStack.length - 1];
  const undoStack = history.undoStack.slice(0, -1);
  const redoStack =
    history.redoStack.length >= DRAFT_HISTORY_LIMIT
      ? [
          ...history.redoStack.slice(history.redoStack.length - DRAFT_HISTORY_LIMIT + 1),
          currentDraft,
        ]
      : [...history.redoStack, currentDraft];
  return {
    draft,
    history: {
      undoStack,
      redoStack,
      lastCoalesceKey: null,
      lastCoalesceAtMs: 0,
    },
  };
}

/**
 * Pop the most recent undone `RouteDraft` from `redoStack` and push `currentDraft` onto `undoStack`.
 * Returns `null` when there is nothing to redo.
 * @param {DraftHistory} history
 * @param {RouteDraft} currentDraft
 * @returns {{ history: DraftHistory; draft: RouteDraft } | null}
 */
export function redoDraft(history, currentDraft) {
  if (history.redoStack.length === 0) return null;
  const draft = history.redoStack[history.redoStack.length - 1];
  const redoStack = history.redoStack.slice(0, -1);
  const undoStack =
    history.undoStack.length >= DRAFT_HISTORY_LIMIT
      ? [
          ...history.undoStack.slice(history.undoStack.length - DRAFT_HISTORY_LIMIT + 1),
          currentDraft,
        ]
      : [...history.undoStack, currentDraft];
  return {
    draft,
    history: {
      undoStack,
      redoStack,
      lastCoalesceKey: null,
      lastCoalesceAtMs: 0,
    },
  };
}

/**
 * Append a new control point to the end of the draft.
 * @param {RouteDraft} draft
 * @param {number} x
 * @param {number} y
 * @param {string} [id]
 * @param {string} [name]
 * @returns {RouteDraft}
 */
export function appendControlPoint(draft, x, y, id = createControlPointId(), name = '') {
  if (!Number.isFinite(x) || !Number.isFinite(y)) return draft;
  const trimmedName = typeof name === 'string' ? name.trim() : '';
  const pt = {
    id,
    x: roundCoord(x),
    y: roundCoord(y),
    ...(trimmedName ? { name: trimmedName } : {}),
  };
  return {
    ...draft,
    controlPoints: [...draft.controlPoints, pt],
  };
}

/**
 * Move an existing control point by index without mutating the draft or losing its id/name.
 * @param {RouteDraft} draft
 * @param {number} index
 * @param {number} x
 * @param {number} y
 * @returns {RouteDraft}
 */
export function moveControlPoint(draft, index, x, y) {
  if (
    index < 0 ||
    index >= draft.controlPoints.length ||
    !Number.isFinite(x) ||
    !Number.isFinite(y)
  ) {
    return draft;
  }
  const rx = roundCoord(x);
  const ry = roundCoord(y);
  const cur = draft.controlPoints[index];
  if (cur.x === rx && cur.y === ry) return draft;
  return {
    ...draft,
    controlPoints: draft.controlPoints.map((cp, i) => (i === index ? { ...cp, x: rx, y: ry } : cp)),
  };
}

/**
 * Insert a new control point at `index` (clamped to `[0, length]`).
 * @param {RouteDraft} draft
 * @param {number} index
 * @param {number} x
 * @param {number} y
 * @param {string} [id]
 * @returns {RouteDraft}
 */
export function insertControlPoint(draft, index, x, y, id = createControlPointId()) {
  if (!Number.isFinite(x) || !Number.isFinite(y)) return draft;
  const clamped = Math.max(0, Math.min(draft.controlPoints.length, index));
  const next = [...draft.controlPoints];
  next.splice(clamped, 0, { id, x: roundCoord(x), y: roundCoord(y) });
  return {
    ...draft,
    controlPoints: next,
  };
}

/**
 * Reorder a control point by `delta` positions (e.g. `-1` up, `+1` down).
 * @param {RouteDraft} draft
 * @param {number} index
 * @param {number} delta
 * @returns {RouteDraft}
 */
export function reorderControlPoint(draft, index, delta) {
  const target = index + delta;
  if (
    delta === 0 ||
    index < 0 ||
    index >= draft.controlPoints.length ||
    target < 0 ||
    target >= draft.controlPoints.length
  ) {
    return draft;
  }
  const next = [...draft.controlPoints];
  const [moved] = next.splice(index, 1);
  next.splice(target, 0, moved);
  return {
    ...draft,
    controlPoints: next,
  };
}

/**
 * Remove a control point by index.
 * @param {RouteDraft} draft
 * @param {number} index
 * @returns {RouteDraft}
 */
export function removeControlPoint(draft, index) {
  if (index < 0 || index >= draft.controlPoints.length) return draft;
  return {
    ...draft,
    controlPoints: draft.controlPoints.filter((_, i) => i !== index),
  };
}

/**
 * Remove the last control point from the draft.
 * @param {RouteDraft} draft
 * @returns {RouteDraft}
 */
export function undoControlPoint(draft) {
  if (draft.controlPoints.length === 0) return draft;
  return {
    ...draft,
    controlPoints: draft.controlPoints.slice(0, -1),
  };
}

/**
 * Update the route draft name without touching control points or snap key.
 * @param {RouteDraft} draft
 * @param {string} name
 * @returns {RouteDraft}
 */
export function setDraftName(draft, name) {
  if (draft.name === name) return draft;
  return { ...draft, name };
}

/**
 * Update whether the route draft closes into a loop.
 * @param {RouteDraft} draft
 * @param {boolean} loopRoute
 * @returns {RouteDraft}
 */
export function setDraftLoop(draft, loopRoute) {
  const next = Boolean(loopRoute);
  if (draft.loopRoute === next) return draft;
  return { ...draft, loopRoute: next };
}

/**
 * Update whether the derived route view is reversed (never changes `draftSnapKey`).
 * @param {RouteDraft} draft
 * @param {boolean} reverseRoute
 * @returns {RouteDraft}
 */
export function setDraftReverse(draft, reverseRoute) {
  const next = Boolean(reverseRoute);
  if (draft.reverseRoute === next) return draft;
  return { ...draft, reverseRoute: next };
}

/**
 * Update pathfinder routing options immutably (returns same reference when unchanged).
 * @param {RouteDraft} draft
 * @param {Partial<RoutingOptions>} patch
 * @returns {RouteDraft}
 */
export function setDraftRouting(draft, patch) {
  const next = normalizeRoutingOptions({ ...draft.routing, ...patch });
  if (routingOptionsEqual(draft.routing, next)) return draft;
  return { ...draft, routing: next };
}

/**
 * Seed a fresh `RouteDraft` containing only user-authored source fields from a saved route.
 * @param {RouteDefinition} def
 * @returns {RouteDraft}
 */
export function draftFromSavedRoute(def) {
  const rawAnchors = Array.isArray(def.anchors) ? def.anchors : [];
  /** @type {ControlPoint[]} */
  const controlPoints = [];
  for (const a of rawAnchors) {
    if (!a || !Number.isFinite(a.x) || !Number.isFinite(a.y)) continue;
    const name = typeof a.name === 'string' && a.name.trim() ? a.name.trim() : null;
    controlPoints.push({
      id: createControlPointId(),
      x: roundCoord(a.x),
      y: roundCoord(a.y),
      ...(name ? { name } : {}),
    });
  }
  return {
    editingRouteId: typeof def.id === 'string' && def.id ? def.id : null,
    name: typeof def.name === 'string' ? def.name : '',
    controlPoints,
    loopRoute: Boolean(def.loop_route),
    reverseRoute: Boolean(def.reverse),
    routing: normalizeRoutingOptions(def.routing),
  };
}

/**
 * Build a `DerivedSnap` envelope from a saved `RouteDefinition` (or `RouteDetailResponse`)
 * when precomputed geometry exists.
 * Returns `null` if the saved route has no geometry yet so the view will derive a snap reactively.
 * @param {RouteDraft} draft
 * @param {RouteDetailResponse} def
 * @returns {DerivedSnap | null}
 */
export function derivedSnapFromSavedRoute(draft, def) {
  if (!Array.isArray(def.geometry) || def.geometry.length < 2) return null;
  return {
    key: draftSnapKey(draft),
    data: {
      anchors: def.anchors ?? [],
      waypoints: def.waypoints ?? [],
      geometry: def.geometry,
      total_distance_m: def.total_distance_m,
      elev_gain_m: def.elev_gain_m,
      profile_samples: def.profile_samples ?? [],
      ...(def.surface ? { surface: def.surface } : {}),
      ...(Array.isArray(def.surface_spans) && def.surface_spans.length > 0
        ? { surface_spans: def.surface_spans }
        : {}),
      ...(Array.isArray(def.warnings) && def.warnings.length > 0 ? { warnings: def.warnings } : {}),
      routing: normalizeRoutingOptions(def.routing),
      snapped_to_graph: true,
    },
  };
}

/**
 * Deterministic key describing only the routing options portion of a snap request.
 * @param {Partial<RoutingOptions> | null | undefined} opts
 * @returns {string}
 */
export function routingSnapKey(opts) {
  const r = normalizeRoutingOptions(opts);
  return `${r.surface_preference},${r.highway_penalty.toFixed(2)},${r.oneway_penalty.toFixed(2)},${r.alley_penalty.toFixed(2)},${r.backtrack_penalty.toFixed(2)},${r.uturn_penalty_m.toFixed(1)},${r.avoid_stunt_jumps === false ? 0 : 1}`;
}

/**
 * Deterministic key describing the geometry portion (coordinates + `loopRoute`) of a snap request.
 * @param {RouteDraft} draft
 * @returns {string}
 */
export function draftGeometryKey(draft) {
  const coords = draft.controlPoints.map((p) => `${p.x.toFixed(2)},${p.y.toFixed(2)}`).join(';');
  return `${draft.loopRoute ? 'loop' : 'open'}:${coords}`;
}

/**
 * Deterministic key describing the inputs that affect road snapping:
 * control-point coordinates, `loopRoute`, and `routing`.
 * Intentionally excludes `editingRouteId`, `name`, `reverseRoute`, and point labels.
 * @param {RouteDraft} draft
 * @returns {string}
 */
export function draftSnapKey(draft) {
  return `${draftGeometryKey(draft)}|r:${routingSnapKey(draft.routing)}`;
}

/**
 * Map each control point to its monotonically increasing vertex index along `geom`.
 * @param {Array<{ x: number; y: number }>} points
 * @param {RoutePoint[]} geom
 * @param {boolean} loopRoute
 * @returns {number[]}
 */
export function anchorGeomIndices(points, geom, loopRoute) {
  const m = points.length;
  if (m === 0 || geom.length < 2) return [];
  /** @type {number[]} */
  const indices = [0];
  let searchStart = 0;
  const maxEnd = geom.length - 1;
  const isDuplicateClosing =
    loopRoute &&
    m >= 2 &&
    Math.hypot(points[m - 1].x - points[0].x, points[m - 1].y - points[0].y) <= 1;
  for (let k = 1; k < m; k += 1) {
    const a = points[k];
    if (k === m - 1 && (!loopRoute || isDuplicateClosing)) {
      indices.push(maxEnd);
      continue;
    }
    const limit = loopRoute ? Math.max(searchStart, geom.length - 2) : maxEnd;
    let bestIdx = Math.min(searchStart, maxEnd);
    let bestD2 = Number.POSITIVE_INFINITY;
    for (let j = searchStart; j <= limit; j += 1) {
      const dx = geom[j].x - a.x;
      const dy = geom[j].y - a.y;
      const d2 = dx * dx + dy * dy;
      if (d2 < bestD2) {
        bestD2 = d2;
        bestIdx = j;
      }
    }
    indices.push(bestIdx);
    searchStart = bestIdx;
  }
  return indices;
}

/**
 * Determine initial `#routes` interaction mode from the restored draft.
 * @param {RouteDraft} draft
 * @returns {RouteViewMode}
 */
export function initialViewMode(draft) {
  return draft.controlPoints.length > 0 || draft.editingRouteId !== null ? 'edit' : 'view';
}

/**
 * Transition into route editing mode.
 * @returns {RouteViewMode}
 */
export function enterEditMode() {
  return 'edit';
}

/**
 * Transition back to calm route viewing mode.
 * @returns {RouteViewMode}
 */
export function exitEditMode() {
  return 'view';
}

/**
 * Phase-locked power-of-2 (dyadic) stride downsampling to at most `maxPoints`,
 * always preserving `points[0]` and `points[points.length - 1]`.
 * Keeping `stride` constant between powers of 2 prevents prior vertices from
 * shifting/wiggling as live points are appended.
 * @template T
 * @param {readonly T[]} points
 * @param {number} [maxPoints]
 * @returns {T[]}
 */
export function downsampleTrail(points, maxPoints = 1200) {
  if (!Array.isArray(points) || points.length === 0 || maxPoints <= 0) return [];
  const cap = Math.floor(maxPoints);
  if (cap <= 0) return [];
  if (points.length <= cap) return points.slice();
  if (cap === 1) return [points[0]];
  if (cap === 2) return [points[0], points[points.length - 1]];

  let stride = 1;
  while (Math.floor((points.length - 1) / stride) + 2 > cap) {
    stride *= 2;
  }
  /** @type {T[]} */
  const out = [];
  for (let i = 0; i < points.length; i += stride) {
    out.push(points[i]);
  }
  const last = points[points.length - 1];
  if (out[out.length - 1] !== last) {
    out.push(last);
  }
  return out;
}

/**
 * Derive route points in effective ridden order (Start -> Finish), keeping canonical
 * `controlPoints` indices attached for mutations and matching leg distances when reversed.
 * @param {RouteView} view
 * @param {boolean} reverse
 * @returns {EffectiveRoutePoint[]}
 */
export function effectiveRoutePoints(view, reverse) {
  const list = view.displayPoints;
  const n = list.length;
  if (n === 0) return [];
  const rev = Boolean(reverse) && n > 1;
  const metrics = view.legMetrics;
  /** @type {EffectiveRoutePoint[]} */
  const out = [];
  for (let dispIdx = 0; dispIdx < n; dispIdx += 1) {
    const canonicalIndex = rev ? n - 1 - dispIdx : dispIdx;
    const point = list[canonicalIndex];
    const legM =
      dispIdx === 0
        ? 0
        : rev
          ? (metrics[canonicalIndex + 1]?.legM ?? 0)
          : (metrics[canonicalIndex]?.legM ?? 0);
    const elevM = metrics[canonicalIndex]?.elevM ?? point.z ?? null;
    out.push({
      point,
      canonicalIndex,
      displayIndex: dispIdx,
      isStart: dispIdx === 0,
      isEnd: dispIdx === n - 1 && n > 1,
      legM: Number.isFinite(legM) ? Math.max(0, legM) : 0,
      elevM,
    });
  }
  return out;
}

/**
 * Derive the full rendered route view purely from `draft` and the latest `DerivedSnap`.
 * Never mutates `draft` or `draft.controlPoints`.
 * @param {RouteDraft} draft
 * @param {DerivedSnap | null} snapped
 * @param {{ snapping?: boolean }} [options]
 * @returns {RouteView}
 */
export function deriveRouteView(draft, snapped, options = {}) {
  const snapKey = draftSnapKey(draft);
  const isMatching = snapped !== null && snapped.key === snapKey;
  const isStale = draft.controlPoints.length >= 1 && !isMatching;
  const retainedPriorSnap =
    !isMatching &&
    Boolean(options?.snapping) &&
    draft.controlPoints.length >= 2 &&
    snapped !== null &&
    Array.isArray(snapped.data.geometry) &&
    snapped.data.geometry.length >= 2;
  const useSnapVisuals = isMatching || retainedPriorSnap;

  const snapAnchors =
    isMatching &&
    Array.isArray(snapped.data.anchors) &&
    snapped.data.anchors.length === draft.controlPoints.length
      ? snapped.data.anchors
      : null;

  /** @type {DisplayControlPoint[]} */
  const displayPoints = draft.controlPoints.map((cp, i) => {
    const sa = snapAnchors ? snapAnchors[i] : null;
    if (sa && Number.isFinite(sa.x) && Number.isFinite(sa.y)) {
      return {
        id: cp.id,
        x: sa.x,
        y: sa.y,
        z: typeof sa.z === 'number' && Number.isFinite(sa.z) ? sa.z : null,
        name: cp.name ?? sa.name ?? null,
      };
    }
    return {
      id: cp.id,
      x: cp.x,
      y: cp.y,
      z: null,
      name: cp.name ?? null,
    };
  });

  /** @type {RoutePoint[]} */
  let chordGeometry = [];
  if (draft.controlPoints.length >= 2) {
    const pts = draft.controlPoints.map((cp) => ({ x: cp.x, y: cp.y, z: 0 }));
    if (draft.loopRoute) pts.push(pts[0]);
    chordGeometry = pts;
  }

  /** @type {RoutePoint[]} */
  let canonicalGeometry = [];
  if (
    useSnapVisuals &&
    snapped &&
    Array.isArray(snapped.data.geometry) &&
    snapped.data.geometry.length >= 2
  ) {
    canonicalGeometry = snapped.data.geometry;
  } else if (chordGeometry.length >= 2) {
    canonicalGeometry = chordGeometry;
  }

  const geometry =
    canonicalGeometry.length < 2
      ? []
      : draft.reverseRoute
        ? [...canonicalGeometry].reverse()
        : canonicalGeometry;

  const profileSamples =
    useSnapVisuals && snapped && Array.isArray(snapped.data.profile_samples)
      ? draft.reverseRoute
        ? [...snapped.data.profile_samples].reverse()
        : [...snapped.data.profile_samples]
      : [];

  let chordDistM = 0;
  for (let i = 1; i < chordGeometry.length; i += 1) {
    const a = chordGeometry[i - 1];
    const b = chordGeometry[i];
    const step = Math.hypot(b.x - a.x, b.y - a.y, b.z - a.z);
    if (Number.isFinite(step)) chordDistM += step;
  }

  const totalDistanceM =
    useSnapVisuals && snapped && Number.isFinite(snapped.data.total_distance_m)
      ? snapped.data.total_distance_m
      : chordDistM;

  const elevGainM =
    useSnapVisuals && snapped && Number.isFinite(snapped.data.elev_gain_m)
      ? snapped.data.elev_gain_m
      : 0;

  const waypointCount =
    useSnapVisuals && snapped && Array.isArray(snapped.data.waypoints)
      ? snapped.data.waypoints.length
      : 0;

  const surface = useSnapVisuals && snapped?.data.surface ? snapped.data.surface : null;
  const surfaceSpans =
    useSnapVisuals && snapped
      ? orientSurfaceSpans(snapped.data.surface_spans, totalDistanceM, draft.reverseRoute)
      : [];

  /** @type {number[]} */
  let anchorGeomOffsets = [];
  /** @type {number[]} */
  const unsnappedLegs =
    isMatching && Array.isArray(snapped.data.unsnapped_legs)
      ? snapped.data.unsnapped_legs.filter(
          (idx) => typeof idx === 'number' && Number.isInteger(idx) && idx >= 0,
        )
      : [];
  /** @type {RouteWarning[]} */
  const warnings =
    isMatching && Array.isArray(snapped.data.warnings) ? [...snapped.data.warnings] : [];

  /** @type {LegMetric[]} */
  let legMetrics = [];
  if (displayPoints.length === 1 || (displayPoints.length > 1 && canonicalGeometry.length < 2)) {
    legMetrics = displayPoints.map((p) => ({
      cumM: 0,
      legM: 0,
      elevM: p.z,
    }));
  } else if (retainedPriorSnap) {
    // Prior geometry belongs to an earlier draft; compute per-leg chord estimates for current points.
    let cumM = 0;
    legMetrics = displayPoints.map((p, k) => {
      if (k === 0) {
        return { cumM: 0, legM: 0, elevM: p.z };
      }
      const prev = displayPoints[k - 1];
      const step = Math.hypot(p.x - prev.x, p.y - prev.y);
      const legM = Number.isFinite(step) ? step : 0;
      cumM += legM;
      return { cumM, legM, elevM: p.z };
    });
  } else if (displayPoints.length >= 2) {
    /** @type {number[]} */
    const cumAtGeom = [0];
    for (let i = 1; i < canonicalGeometry.length; i += 1) {
      const a = canonicalGeometry[i - 1];
      const b = canonicalGeometry[i];
      const step = Math.hypot(b.x - a.x, b.y - a.y, b.z - a.z);
      cumAtGeom.push(cumAtGeom[i - 1] + (Number.isFinite(step) ? step : 0));
    }
    const maxGeomIdx = canonicalGeometry.length - 1;
    const rawOffsets = isMatching ? snapped.data.leg_geom_offsets : undefined;
    if (
      Array.isArray(rawOffsets) &&
      rawOffsets.length === displayPoints.length &&
      rawOffsets.every((idx) => typeof idx === 'number' && Number.isInteger(idx) && idx >= 0)
    ) {
      anchorGeomOffsets = rawOffsets.map((idx) => Math.min(maxGeomIdx, idx));
    } else {
      anchorGeomOffsets = anchorGeomIndices(displayPoints, canonicalGeometry, draft.loopRoute);
    }
    legMetrics = displayPoints.map((p, k) => {
      const gIdx = anchorGeomOffsets[k] ?? 0;
      const cumM = cumAtGeom[gIdx] ?? 0;
      const prevCum = k > 0 ? (cumAtGeom[anchorGeomOffsets[k - 1] ?? 0] ?? 0) : 0;
      const geomZ = isMatching ? canonicalGeometry[gIdx]?.z : undefined;
      const elevM =
        p.z !== null ? p.z : typeof geomZ === 'number' && Number.isFinite(geomZ) ? geomZ : null;
      return { cumM, legM: Math.max(0, cumM - prevCum), elevM };
    });
  }

  return {
    snapKey,
    displayPoints,
    canonicalGeometry,
    geometry,
    profileSamples,
    surface,
    surfaceSpans,
    totalDistanceM,
    elevGainM,
    waypointCount,
    isStale,
    retainedPriorSnap,
    anchorGeomOffsets,
    unsnappedLegs,
    warnings,
    legMetrics,
  };
}

/**
 * Serialize ONLY user-authored source-of-truth fields for `localStorage`.
 * Returns `null` for an empty draft so callers can remove the storage key.
 * @param {RouteDraft} draft
 * @returns {string | null}
 */
export function serializeDraft(draft) {
  const routing = normalizeRoutingOptions(draft.routing);
  if (
    draft.controlPoints.length === 0 &&
    !draft.name.trim() &&
    !draft.editingRouteId &&
    isDefaultRoutingOptions(routing)
  ) {
    return null;
  }
  return JSON.stringify({
    editingRouteId: draft.editingRouteId,
    name: draft.name,
    loopRoute: Boolean(draft.loopRoute),
    reverseRoute: Boolean(draft.reverseRoute),
    routing,
    controlPoints: draft.controlPoints.map((cp) => ({
      id: cp.id,
      x: cp.x,
      y: cp.y,
      ...(cp.name ? { name: cp.name } : {}),
    })),
  });
}

/**
 * Deserialize a raw `localStorage` payload into a `RouteDraft`.
 * Gracefully migrates legacy drafts (`editingId`, `reverse`, `anchors`) while
 * stripping all derived fields (`geometry`, `waypoints`, `snapped`, `z`, etc.).
 * @param {string | null | undefined} raw
 * @returns {RouteDraft}
 */
export function deserializeDraft(raw) {
  if (!raw || typeof raw !== 'string') return EMPTY_DRAFT;
  try {
    const parsed = JSON.parse(raw);
    if (!parsed || typeof parsed !== 'object') return EMPTY_DRAFT;

    const rawPoints = Array.isArray(parsed.controlPoints)
      ? parsed.controlPoints
      : Array.isArray(parsed.anchors)
        ? parsed.anchors
        : [];

    /** @type {ControlPoint[]} */
    const controlPoints = [];
    for (const item of rawPoints) {
      if (item && typeof item === 'object' && Number.isFinite(item.x) && Number.isFinite(item.y)) {
        const id =
          typeof item.id === 'string' && item.id.trim() ? item.id.trim() : createControlPointId();
        const name = typeof item.name === 'string' && item.name.trim() ? item.name.trim() : null;
        controlPoints.push({
          id,
          x: roundCoord(item.x),
          y: roundCoord(item.y),
          ...(name ? { name } : {}),
        });
      }
    }

    const editingRouteId =
      typeof parsed.editingRouteId === 'string' && parsed.editingRouteId
        ? parsed.editingRouteId
        : typeof parsed.editingId === 'string' && parsed.editingId
          ? parsed.editingId
          : null;

    const reverseRoute =
      typeof parsed.reverseRoute === 'boolean' ? parsed.reverseRoute : Boolean(parsed.reverse);

    return {
      editingRouteId,
      name: typeof parsed.name === 'string' ? parsed.name : '',
      controlPoints,
      loopRoute: Boolean(parsed.loopRoute),
      reverseRoute,
      routing: normalizeRoutingOptions(parsed.routing),
    };
  } catch {
    return EMPTY_DRAFT;
  }
}

/**
 * Compute cumulative 2D distances along `points` in effective ride direction.
 * @param {readonly RoutePoint[]} points
 * @param {boolean} reverse
 * @returns {{ ordered: readonly RoutePoint[]; cum: number[]; total: number } | null}
 */
function buildRouteCum2d(points, reverse) {
  if (!Array.isArray(points) || points.length < 2) return null;
  const ordered = reverse ? points.slice().reverse() : points;
  /** @type {number[]} */
  const cum = [0];
  let total = 0;
  for (let i = 1; i < ordered.length; i += 1) {
    const a = ordered[i - 1];
    const b = ordered[i];
    const step = Math.hypot(b.x - a.x, b.y - a.y);
    if (Number.isFinite(step) && step > 0) total += step;
    cum.push(total);
  }
  return { ordered, cum, total };
}

/**
 * Interpolate `(x, y, elevM)` at clamped 2D distance `d` along a precomputed cumulative table.
 * @param {readonly RoutePoint[]} ordered
 * @param {readonly number[]} cum
 * @param {number} total
 * @param {number} distM
 * @returns {{ x: number; y: number; elevM: number }}
 */
function interpAtDist2d(ordered, cum, total, distM) {
  if (total <= 0) {
    const p0 = ordered[0];
    return { x: p0.x, y: p0.y, elevM: Number.isFinite(p0.z) ? p0.z : 0 };
  }
  const d = Math.max(0, Math.min(total, distM));
  let lo = 0;
  let hi = cum.length - 1;
  while (hi - lo > 1) {
    const mid = (lo + hi) >> 1;
    if (cum[mid] <= d) lo = mid;
    else hi = mid;
  }
  const d0 = cum[lo];
  const d1 = cum[hi];
  const span = d1 - d0;
  const t = span > 1e-6 ? Math.max(0, Math.min(1, (d - d0) / span)) : 0;
  const a = ordered[lo];
  const b = ordered[hi];
  const za = Number.isFinite(a.z) ? a.z : 0;
  const zb = Number.isFinite(b.z) ? b.z : 0;
  return {
    x: a.x + (b.x - a.x) * t,
    y: a.y + (b.y - a.y) * t,
    elevM: za + (zb - za) * t,
  };
}

/**
 * Sample a route polyline at 2D distance `distM` in effective ride direction,
 * returning interpolated `(x, y, elevM)` and a smooth local grade `%` over a ~40 m window.
 * @param {readonly RoutePoint[]} points
 * @param {number} distM
 * @param {boolean} [reverse]
 * @returns {RouteSample | null}
 */
export function sampleRouteAtDistance(points, distM, reverse = false) {
  const table = buildRouteCum2d(points, reverse);
  if (!table || !Number.isFinite(distM)) return null;
  const { ordered, cum, total } = table;
  const d = total > 0 ? Math.max(0, Math.min(total, distM)) : 0;
  const pt = interpAtDist2d(ordered, cum, total, d);

  let gradePct = 0;
  if (total > 1e-3) {
    const half = 20;
    const d0 = Math.max(0, d - half);
    const d1 = Math.min(total, d + half);
    const span = d1 - d0;
    if (span > 1e-3) {
      const z0 = interpAtDist2d(ordered, cum, total, d0).elevM;
      const z1 = interpAtDist2d(ordered, cum, total, d1).elevM;
      gradePct = ((z1 - z0) / span) * 100;
    }
  }

  return {
    distanceM: d,
    totalDistanceM: total,
    x: pt.x,
    y: pt.y,
    elevM: pt.elevM,
    gradePct,
  };
}

/**
 * Project world coordinates `(wx, wy)` onto the nearest segment of `points`
 * in effective ride direction, returning `null` if farther than `maxDistM`.
 * @param {readonly RoutePoint[]} points
 * @param {number} wx
 * @param {number} wy
 * @param {boolean} [reverse]
 * @param {number} [maxDistM]
 * @returns {ProjectedRouteSample | null}
 */
export function projectPointOntoRoute(
  points,
  wx,
  wy,
  reverse = false,
  maxDistM = Number.POSITIVE_INFINITY,
) {
  if (!Number.isFinite(wx) || !Number.isFinite(wy)) return null;
  const table = buildRouteCum2d(points, reverse);
  if (!table) return null;
  const { ordered, cum, total } = table;

  let bestD2 = Number.POSITIVE_INFINITY;
  let bestDistM = 0;
  for (let i = 0; i < ordered.length - 1; i += 1) {
    const a = ordered[i];
    const b = ordered[i + 1];
    const vx = b.x - a.x;
    const vy = b.y - a.y;
    const len2 = vx * vx + vy * vy;
    const t =
      len2 > 1e-6 ? Math.max(0, Math.min(1, ((wx - a.x) * vx + (wy - a.y) * vy) / len2)) : 0;
    const cx = a.x + vx * t;
    const cy = a.y + vy * t;
    const dx = wx - cx;
    const dy = wy - cy;
    const d2 = dx * dx + dy * dy;
    if (d2 < bestD2) {
      bestD2 = d2;
      const segLen = cum[i + 1] - cum[i];
      bestDistM = cum[i] + segLen * t;
    }
  }

  const distToLineM = Math.sqrt(bestD2);
  if (distToLineM > maxDistM) return null;
  const sample = sampleRouteAtDistance(points, bestDistM, reverse);
  if (!sample) return null;
  return { ...sample, totalDistanceM: total, distToLineM };
}

/**
 * Clamp a requested elevation zoom window `[startM, endM]` within `[0, totalDistM]`.
 * Enforces a minimum span of `max(200 m, totalDistM * 0.01)` and returns `null` when
 * the window covers essentially the entire route (unzoomed state).
 * @param {number} startM
 * @param {number} endM
 * @param {number} totalDistM
 * @returns {[number, number] | null}
 */
export function clampZoomWindow(startM, endM, totalDistM) {
  if (
    !Number.isFinite(startM) ||
    !Number.isFinite(endM) ||
    !Number.isFinite(totalDistM) ||
    totalDistM <= 0
  ) {
    return null;
  }
  const minSpan = Math.min(totalDistM, Math.max(200, totalDistM * 0.01));
  let lo = Math.max(0, Math.min(totalDistM, Math.min(startM, endM)));
  let hi = Math.max(0, Math.min(totalDistM, Math.max(startM, endM)));
  if (hi - lo < minSpan) {
    const mid = (lo + hi) * 0.5;
    lo = mid - minSpan * 0.5;
    hi = mid + minSpan * 0.5;
    if (lo < 0) {
      hi = Math.min(totalDistM, hi - lo);
      lo = 0;
    } else if (hi > totalDistM) {
      lo = Math.max(0, lo - (hi - totalDistM));
      hi = totalDistM;
    }
  }
  if (lo <= 0.5 && hi >= totalDistM - 0.5) {
    return null;
  }
  return [lo, hi];
}

/**
 * Shift an existing elevation zoom window by `deltaM`, clamped cleanly to `[0, totalDistM]`
 * without shrinking its span.
 * @param {[number, number]} win
 * @param {number} deltaM
 * @param {number} totalDistM
 * @returns {[number, number] | null}
 */
export function panZoomWindow(win, deltaM, totalDistM) {
  if (!Number.isFinite(deltaM) || !Number.isFinite(totalDistM) || totalDistM <= 0) {
    return null;
  }
  const span = Math.max(0, Math.min(totalDistM, win[1] - win[0]));
  if (span >= totalDistM - 0.5) return null;
  const maxStart = Math.max(0, totalDistM - span);
  const lo = Math.max(0, Math.min(maxStart, win[0] + deltaM));
  return [lo, lo + span];
}

/**
 * Slice a route polyline (already in effective display order) to the 2D distance range
 * `[startM, endM]`, interpolating exact endpoints and computing summary stats.
 * @param {readonly RoutePoint[]} points
 * @param {number} startM
 * @param {number} endM
 * @returns {{
 *   points: RoutePoint[];
 *   startM: number;
 *   endM: number;
 *   totalDistanceM: number;
 *   elevGainM: number;
 *   avgGradePct: number;
 *   minElevM: number;
 *   maxElevM: number;
 * } | null}
 */
export function sliceRouteByDistance(points, startM, endM) {
  const table = buildRouteCum2d(points, false);
  if (!table || !Number.isFinite(startM) || !Number.isFinite(endM)) return null;
  const { ordered, cum, total } = table;
  if (total <= 0) return null;

  const lo = Math.max(0, Math.min(total, Math.min(startM, endM)));
  const hi = Math.max(0, Math.min(total, Math.max(startM, endM)));
  if (hi - lo < 1e-3) return null;

  const pStart = interpAtDist2d(ordered, cum, total, lo);
  const pEnd = interpAtDist2d(ordered, cum, total, hi);

  /** @type {RoutePoint[]} */
  const sliced = [{ x: pStart.x, y: pStart.y, z: pStart.elevM }];
  for (let i = 1; i < ordered.length - 1; i += 1) {
    if (cum[i] > lo + 1e-4 && cum[i] < hi - 1e-4) {
      const p = ordered[i];
      sliced.push({ x: p.x, y: p.y, z: Number.isFinite(p.z) ? p.z : 0 });
    }
  }
  sliced.push({ x: pEnd.x, y: pEnd.y, z: pEnd.elevM });

  let elevGainM = 0;
  let minElevM = sliced[0].z;
  let maxElevM = sliced[0].z;
  for (let i = 1; i < sliced.length; i += 1) {
    const z = sliced[i].z;
    if (z < minElevM) minElevM = z;
    if (z > maxElevM) maxElevM = z;
    const dz = z - sliced[i - 1].z;
    if (dz > 0) elevGainM += dz;
  }

  const distSpan = hi - lo;
  const avgGradePct = ((pEnd.elevM - pStart.elevM) / distSpan) * 100;

  return {
    points: sliced,
    startM: lo,
    endM: hi,
    totalDistanceM: distSpan,
    elevGainM,
    avgGradePct,
    minElevM,
    maxElevM,
  };
}
