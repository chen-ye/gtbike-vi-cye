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
 * Uniformly downsample a trail to at most `maxPoints` while always preserving
 * the first (`points[0]`) and last (`points[points.length - 1]`) samples.
 * @template T
 * @param {readonly T[]} points
 * @param {number} [maxPoints]
 * @returns {T[]}
 */
export function downsampleTrail(points, maxPoints = 600) {
  if (!Array.isArray(points) || points.length === 0 || maxPoints <= 0) return [];
  const cap = Math.floor(maxPoints);
  if (cap <= 0) return [];
  if (points.length <= cap) return points.slice();
  if (cap === 1) return [points[0]];
  if (cap === 2) return [points[0], points[points.length - 1]];
  const lastIdx = points.length - 1;
  /** @type {T[]} */
  const out = [];
  for (let i = 0; i < cap; i += 1) {
    const idx = Math.round((i / (cap - 1)) * lastIdx);
    out.push(points[idx]);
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
