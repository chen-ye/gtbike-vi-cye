/**
 * Pure reactive route builder data model separating immutable user-authored
 * sources of truth (`RouteDraft`) from derived projections (`DerivedSnap`, `RouteView`).
 */

/**
 * @typedef {import('./client.js').RouteDefinition} RouteDefinition
 * @typedef {import('./client.js').RoutePoint} RoutePoint
 * @typedef {import('./client.js').RouteSurface} RouteSurface
 * @typedef {import('./client.js').SnappedRoute} SnappedRoute
 * @typedef {import('./client.js').SurfaceSpan} SurfaceSpan
 * @typedef {import('./client.js').MapRoadsPayload} MapRoadsPayload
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
 *   editingRouteId: string | null;
 *   name: string;
 *   controlPoints: readonly ControlPoint[];
 *   loopRoute: boolean;
 *   reverseRoute: boolean;
 * }} RouteDraft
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
 *   legMetrics: LegMetric[];
 * }} RouteView
 */

export const DRAFT_STORAGE_KEY = 'gtbikevi.routeDraft.v1';

/** @type {readonly SurfaceClassMeta[]} */
export const SURFACE_CLASSES = Object.freeze([
  Object.freeze({
    key: 'paved',
    classId: 0,
    metersKey: 'paved_m',
    label: 'Paved',
    color: '#60a5fa',
  }),
  Object.freeze({
    key: 'highway',
    classId: 1,
    metersKey: 'highway_m',
    label: 'Highway',
    color: '#f59e0b',
  }),
  Object.freeze({
    key: 'dirt',
    classId: 2,
    metersKey: 'dirt_m',
    label: 'Dirt',
    color: '#a3e635',
  }),
  Object.freeze({
    key: 'tunnel',
    classId: 3,
    metersKey: 'tunnel_m',
    label: 'Tunnel',
    color: '#c084fc',
  }),
  Object.freeze({
    key: 'rail',
    classId: 5,
    metersKey: 'rail_m',
    label: 'Rail',
    color: '#94a3b8',
  }),
]);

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

/** @type {RouteDraft} */
export const EMPTY_DRAFT = Object.freeze({
  editingRouteId: null,
  name: '',
  controlPoints: Object.freeze([]),
  loopRoute: false,
  reverseRoute: false,
});

/**
 * Append a new control point to the end of the draft.
 * @param {RouteDraft} draft
 * @param {number} x
 * @param {number} y
 * @param {string} [id]
 * @returns {RouteDraft}
 */
export function appendControlPoint(draft, x, y, id = createControlPointId()) {
  if (!Number.isFinite(x) || !Number.isFinite(y)) return draft;
  const pt = { id, x: roundCoord(x), y: roundCoord(y) };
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
  };
}

/**
 * Build a `DerivedSnap` envelope from a saved `RouteDefinition` when precomputed geometry exists.
 * Returns `null` if the saved route has no geometry yet so the view will derive a snap reactively.
 * @param {RouteDraft} draft
 * @param {RouteDefinition} def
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
      snapped_to_graph: true,
    },
  };
}

/**
 * Deterministic key describing the inputs that affect road snapping:
 * control-point coordinates and `loopRoute`.
 * Intentionally excludes `editingRouteId`, `name`, `reverseRoute`, and point labels.
 * @param {RouteDraft} draft
 * @returns {string}
 */
export function draftSnapKey(draft) {
  const coords = draft.controlPoints.map((p) => `${p.x.toFixed(2)},${p.y.toFixed(2)}`).join(';');
  return `${draft.loopRoute ? 'loop' : 'open'}:${coords}`;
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
  const limit = loopRoute ? geom.length - 2 : geom.length - 1;
  for (let k = 1; k < m; k += 1) {
    const a = points[k];
    if (!loopRoute && k === m - 1) {
      indices.push(geom.length - 1);
      continue;
    }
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
 * Derive the full rendered route view purely from `draft` and the latest `DerivedSnap`.
 * Never mutates `draft` or `draft.controlPoints`.
 * @param {RouteDraft} draft
 * @param {DerivedSnap | null} snapped
 * @returns {RouteView}
 */
export function deriveRouteView(draft, snapped) {
  const snapKey = draftSnapKey(draft);
  const isMatching = snapped !== null && snapped.key === snapKey;
  const isStale = draft.controlPoints.length >= 1 && !isMatching;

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
  let canonicalGeometry = [];
  if (isMatching && Array.isArray(snapped.data.geometry) && snapped.data.geometry.length >= 2) {
    canonicalGeometry = snapped.data.geometry;
  } else if (draft.controlPoints.length >= 2) {
    const pts = draft.controlPoints.map((cp) => ({ x: cp.x, y: cp.y, z: 0 }));
    if (draft.loopRoute) pts.push(pts[0]);
    canonicalGeometry = pts;
  }

  const geometry =
    canonicalGeometry.length < 2
      ? []
      : draft.reverseRoute
        ? [...canonicalGeometry].reverse()
        : canonicalGeometry;

  const profileSamples =
    isMatching && Array.isArray(snapped.data.profile_samples)
      ? draft.reverseRoute
        ? [...snapped.data.profile_samples].reverse()
        : [...snapped.data.profile_samples]
      : [];

  let chordDistM = 0;
  for (let i = 1; i < canonicalGeometry.length; i += 1) {
    const a = canonicalGeometry[i - 1];
    const b = canonicalGeometry[i];
    const step = Math.hypot(b.x - a.x, b.y - a.y, b.z - a.z);
    if (Number.isFinite(step)) chordDistM += step;
  }

  const totalDistanceM =
    isMatching && Number.isFinite(snapped.data.total_distance_m)
      ? snapped.data.total_distance_m
      : chordDistM;

  const elevGainM =
    isMatching && Number.isFinite(snapped.data.elev_gain_m) ? snapped.data.elev_gain_m : 0;

  const waypointCount =
    isMatching && Array.isArray(snapped.data.waypoints) ? snapped.data.waypoints.length : 0;

  const surface = isMatching && snapped.data.surface ? snapped.data.surface : null;
  const surfaceSpans = isMatching
    ? orientSurfaceSpans(snapped.data.surface_spans, totalDistanceM, draft.reverseRoute)
    : [];

  /** @type {LegMetric[]} */
  let legMetrics = [];
  if (displayPoints.length === 1 || (displayPoints.length > 1 && canonicalGeometry.length < 2)) {
    legMetrics = displayPoints.map((p) => ({
      cumM: 0,
      legM: 0,
      elevM: p.z,
    }));
  } else if (displayPoints.length >= 2) {
    /** @type {number[]} */
    const cumAtGeom = [0];
    for (let i = 1; i < canonicalGeometry.length; i += 1) {
      const a = canonicalGeometry[i - 1];
      const b = canonicalGeometry[i];
      const step = Math.hypot(b.x - a.x, b.y - a.y, b.z - a.z);
      cumAtGeom.push(cumAtGeom[i - 1] + (Number.isFinite(step) ? step : 0));
    }
    const anchorIdx = anchorGeomIndices(displayPoints, canonicalGeometry, draft.loopRoute);
    legMetrics = displayPoints.map((p, k) => {
      const gIdx = anchorIdx[k] ?? 0;
      const cumM = cumAtGeom[gIdx] ?? 0;
      const prevCum = k > 0 ? (cumAtGeom[anchorIdx[k - 1] ?? 0] ?? 0) : 0;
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
  if (draft.controlPoints.length === 0 && !draft.name.trim() && !draft.editingRouteId) {
    return null;
  }
  return JSON.stringify({
    editingRouteId: draft.editingRouteId,
    name: draft.name,
    loopRoute: Boolean(draft.loopRoute),
    reverseRoute: Boolean(draft.reverseRoute),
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
    };
  } catch {
    return EMPTY_DRAFT;
  }
}
