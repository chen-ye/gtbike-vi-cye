/**
 * Pure SVG renderers for the `#routes` floating elevation profile, surface strip,
 * live progress cursor, route sparkline, and shape silhouette thumbnail.
 */

import { html, svg } from 'lit';
import {
  isDefaultRoutingOptions,
  orientSurfaceSpans,
  sliceRouteByDistance,
  summarizeRoutingOptions,
  summarizeSurface,
  surfaceClassById,
} from './route-model.js';
import {
  GRADE_BANDS,
  buildColoredRuns,
  formatDistance,
  formatElevation,
  gradeColor,
  signed,
} from './telemetry-format.js';

/**
 * @typedef {import('./client.js').ActiveRouteSummary} ActiveRouteSummary
 * @typedef {import('./client.js').RouteDefinition} RouteDefinition
 * @typedef {import('./client.js').RoutePoint} RoutePoint
 * @typedef {import('./client.js').RouteWarning} RouteWarning
 * @typedef {import('./route-model.js').RouteSample} RouteSample
 * @typedef {import('./route-model.js').RouteView} RouteView
 * @typedef {import('./route-model.js').RouteViewMode} RouteViewMode
 */

/**
 * Orient route warning distance intervals to match `reverse` direction.
 * @param {readonly RouteWarning[] | undefined} warnings
 * @param {number} totalDistanceM
 * @param {boolean} reverse
 * @returns {RouteWarning[]}
 */
export function orientWarnings(warnings, totalDistanceM, reverse) {
  if (!Array.isArray(warnings) || warnings.length === 0) return [];
  if (!reverse) return warnings.map((w) => ({ ...w }));
  const rawTotal =
    Number.isFinite(totalDistanceM) && totalDistanceM > 0
      ? totalDistanceM
      : warnings.reduce((acc, w) => (Number.isFinite(w.end_m) ? Math.max(acc, w.end_m) : acc), 0);
  return warnings
    .map((w) => ({
      ...w,
      start_m: Math.max(0, rawTotal - w.end_m),
      end_m: Math.max(0, rawTotal - w.start_m),
    }))
    .sort((a, b) => a.start_m - b.start_m);
}

/**
 * @param {RouteWarning['kind']} kind
 * @returns {{ fill: string; stroke: string }}
 */
function warningChartColors(kind) {
  if (kind === 'derelict_bridge_gap') {
    return { fill: 'rgba(239, 68, 68, 0.16)', stroke: '#ef4444' };
  }
  if (kind === 'drawbridge') {
    return { fill: 'rgba(245, 158, 11, 0.16)', stroke: '#f59e0b' };
  }
  return { fill: 'rgba(249, 115, 22, 0.16)', stroke: '#f97316' };
}

/**
 * Render a tiny inline elevation sparkline from `0..=255` profile samples.
 * @param {number[]} samples
 * @param {boolean} active
 */
export function renderTinySparkline(samples, active) {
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
  const stroke = active ? '#38bdf8' : '#94a3b8';
  const fill = active ? 'rgba(56, 189, 248, 0.24)' : 'rgba(148, 163, 184, 0.16)';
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
export function renderShapeThumbnail(points, active) {
  const stroke = active ? '#38bdf8' : '#94a3b8';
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

/**
 * Compute cumulative 2D distance points `{ d, z }` along a polyline.
 * @param {readonly RoutePoint[]} geom
 * @returns {{ rawPts: Array<{ d: number; z: number }>; total2d: number }}
 */
function buildCumPts2d(geom) {
  /** @type {Array<{ d: number; z: number }>} */
  const rawPts = [];
  let cumD = 0;
  rawPts.push({ d: 0, z: Number.isFinite(geom[0].z) ? geom[0].z : 0 });
  for (let i = 1; i < geom.length; i += 1) {
    const a = geom[i - 1];
    const b = geom[i];
    const step = Math.hypot(b.x - a.x, b.y - a.y);
    if (Number.isFinite(step)) cumD += step;
    rawPts.push({ d: cumD, z: Number.isFinite(b.z) ? b.z : 0 });
  }
  return { rawPts, total2d: Math.max(0, cumD) };
}

/**
 * Downsample `{ d, z }` points evenly to at most `maxPts`.
 * @param {Array<{ d: number; z: number }>} rawPts
 * @param {number} maxPts
 * @returns {Array<{ d: number; z: number }>}
 */
function downsampleProfilePts(rawPts, maxPts) {
  if (rawPts.length <= maxPts) return rawPts;
  /** @type {Array<{ d: number; z: number }>} */
  const out = [];
  for (let i = 0; i < maxPts; i += 1) {
    const idx = Math.round((i / (maxPts - 1)) * (rawPts.length - 1));
    out.push(rawPts[idx]);
  }
  return out;
}

/**
 * Interpolate `z` at distance `targetD` in a sorted `{ d, z }[]` array.
 * @param {Array<{ d: number; z: number }>} pts
 * @param {number} targetD
 * @returns {number}
 */
function interpZAtD(pts, targetD) {
  if (pts.length === 0) return 0;
  if (pts.length === 1 || targetD <= pts[0].d) return pts[0].z;
  const last = pts[pts.length - 1];
  if (targetD >= last.d) return last.z;
  let lo = 0;
  let hi = pts.length - 1;
  while (hi - lo > 1) {
    const mid = (lo + hi) >> 1;
    if (pts[mid].d <= targetD) lo = mid;
    else hi = mid;
  }
  const p0 = pts[lo];
  const p1 = pts[hi];
  const spanD = Math.max(1e-6, p1.d - p0.d);
  const t = Math.max(0, Math.min(1, (targetD - p0.d) / spanD));
  return p0.z + (p1.z - p0.z) * t;
}

/**
 * Compute padded elevation axis bounds `{ zLo, zSpan }`.
 * @param {Array<{ d: number; z: number }>} pts
 * @returns {{ zLo: number; zSpan: number }}
 */
function elevBounds(pts) {
  let minZ = Number.POSITIVE_INFINITY;
  let maxZ = Number.NEGATIVE_INFINITY;
  for (const p of pts) {
    if (p.z < minZ) minZ = p.z;
    if (p.z > maxZ) maxZ = p.z;
  }
  const rawSpan = Number.isFinite(minZ) && Number.isFinite(maxZ) ? maxZ - minZ : 0;
  if (rawSpan < 10) {
    const mid = Number.isFinite(minZ) ? (minZ + maxZ) * 0.5 : 0;
    return { zLo: mid - 5, zSpan: 10 };
  }
  const zLo = minZ - rawSpan * 0.14;
  const zHi = maxZ + rawSpan * 0.14;
  return { zLo, zSpan: Math.max(10, zHi - zLo) };
}

/**
 * Build distance tick positions along `[startM, endM]`.
 * @param {number} startM
 * @param {number} endM
 * @param {number} maxTicks
 * @returns {number[]}
 */
function buildDistTicks(startM, endM, maxTicks) {
  if (maxTicks < 2 || endM <= startM) return [];
  const count = Math.max(2, Math.min(maxTicks, 7));
  /** @type {number[]} */
  const out = [];
  for (let i = 0; i < count; i += 1) {
    out.push(startM + (i / (count - 1)) * (endM - startM));
  }
  return out;
}

/**
 * Render the floating elevation & grade profile card for `#routes`.
 * @param {{
 *   view: RouteView;
 *   viewMode: RouteViewMode;
 *   reverseDraft: boolean;
 *   activeRoute: ActiveRouteSummary | null;
 *   activeRouteDef: RouteDefinition | null;
 *   activeGeom: RoutePoint[];
 *   warnings?: readonly RouteWarning[];
 *   graphLoaded: boolean;
 *   isImperial: boolean;
 *   chartWidth?: number;
 *   zoomWindow?: [number, number] | null;
 *   zoomSelect?: [number, number] | null;
 *   gradeLegendOpen?: boolean;
 *   hoverSample?: (RouteSample & { source: 'elevation' | 'map' }) | null;
 *   onHoverDistance?: (distM: number | null) => void;
 *   onPlotPointerDown?: (ev: PointerEvent, total2d: number, viewStartM: number, viewEndM: number, padLeft: number, plotW: number, svgW: number) => void;
 *   onPlotPointerMove?: (ev: PointerEvent, total2d: number, viewStartM: number, viewEndM: number, padLeft: number, plotW: number, svgW: number) => void;
 *   onPlotPointerUp?: (ev: PointerEvent, total2d: number) => void;
 *   onPlotPointerCancel?: () => void;
 *   onPlotDoubleClick?: () => void;
 *   onResetZoom?: () => void;
 *   onMinimapPointerDown?: (ev: PointerEvent, mode: 'pan' | 'left' | 'right' | 'jump', total2d: number, padLeft: number, plotW: number, svgW: number) => void;
 *   onMinimapPointerMove?: (ev: PointerEvent, total2d: number, padLeft: number, plotW: number, svgW: number) => void;
 *   onMinimapPointerUp?: () => void;
 *   onMinimapPointerCancel?: () => void;
 *   onGradeLegendToggle?: () => void;
 *   onGradeLegendHover?: (open: boolean) => void;
 * }} params
 */
export function renderElevationProfile(params) {
  const {
    view,
    viewMode,
    reverseDraft,
    activeRoute,
    activeRouteDef,
    activeGeom,
    warnings = [],
    graphLoaded,
    isImperial,
    chartWidth = 560,
    zoomWindow = null,
    zoomSelect = null,
    gradeLegendOpen = false,
    hoverSample = null,
    onHoverDistance,
    onPlotPointerDown,
    onPlotPointerMove,
    onPlotPointerUp,
    onPlotPointerCancel,
    onPlotDoubleClick,
    onResetZoom,
    onMinimapPointerDown,
    onMinimapPointerMove,
    onMinimapPointerUp,
    onMinimapPointerCancel,
    onGradeLegendToggle,
    onGradeLegendHover,
  } = params;
  const draftGeom = view.geometry;
  const hasDraft = viewMode === 'edit' && view.displayPoints.length >= 2 && draftGeom.length >= 2;
  const hasActive = !hasDraft && Boolean(activeRoute) && activeGeom.length >= 2;

  if (!hasDraft && !hasActive) {
    return null;
  }

  const geom = hasDraft ? draftGeom : activeGeom;
  const fullDistM = hasDraft
    ? view.totalDistanceM
    : (activeRoute?.total_distance_m ?? activeRouteDef?.total_distance_m ?? 0);
  const activeReverse = activeRoute?.reverse ?? activeRouteDef?.reverse ?? false;
  const surface = hasDraft ? view.surface : (activeRouteDef?.surface ?? null);
  const surfaceSpans = hasDraft
    ? view.surfaceSpans
    : orientSurfaceSpans(activeRouteDef?.surface_spans, fullDistM, activeReverse);
  const surfaceBreakdown = summarizeSurface(surface);

  const { rawPts: fullRawPts, total2d } = buildCumPts2d(geom);
  const fullTotalD = Math.max(1, total2d);

  const isZoomed = zoomWindow !== null && zoomWindow[1] > zoomWindow[0];
  const viewStartM = isZoomed ? Math.max(0, Math.min(fullTotalD, zoomWindow[0])) : 0;
  const viewEndM = isZoomed
    ? Math.max(viewStartM + 1, Math.min(fullTotalD, zoomWindow[1]))
    : fullTotalD;
  const viewSpanM = Math.max(1, viewEndM - viewStartM);

  const zoomedSlice = isZoomed ? sliceRouteByDistance(geom, viewStartM, viewEndM) : null;
  const plotRawPts =
    zoomedSlice && zoomedSlice.points.length >= 2
      ? buildCumPts2d(zoomedSlice.points).rawPts.map((p) => ({ d: viewStartM + p.d, z: p.z }))
      : fullRawPts;

  const W = Math.max(260, Math.round(chartWidth));
  const H = 88;
  const showTicks = W >= 380 || isZoomed;
  const padTop = 8;
  const stripH = surfaceSpans.length > 0 ? 3 : 0;
  const tickH = showTicks ? 13 : 0;
  const padBot = stripH + tickH + 4;
  const padLeft = 8;
  const padRight = 8;
  const plotW = Math.max(100, W - padLeft - padRight);
  const plotH = Math.max(28, H - padTop - padBot);
  const yBase = H - padBot;

  const maxPts = Math.min(320, Math.max(140, Math.round(plotW / 2.5)));
  const sampled = downsampleProfilePts(plotRawPts, maxPts);
  const { zLo, zSpan } = elevBounds(sampled);

  const spanMaxD = surfaceSpans.reduce(
    (acc, s) => (Number.isFinite(s.end_m) ? Math.max(acc, s.end_m) : acc),
    0,
  );
  const spanTotalD = Math.max(1, spanMaxD > 0 ? spanMaxD : fullDistM > 0 ? fullDistM : fullTotalD);
  const spanScale = spanTotalD / fullTotalD;
  const orientedWarnings = orientWarnings(
    warnings,
    spanTotalD,
    hasDraft ? reverseDraft : activeReverse,
  );

  const svgPts = sampled.map((p) => ({
    x: padLeft + ((p.d - viewStartM) / viewSpanM) * plotW,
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

  const displayDistM = zoomedSlice
    ? zoomedSlice.totalDistanceM
    : fullDistM > 0
      ? fullDistM
      : fullTotalD;
  const gainM = zoomedSlice
    ? zoomedSlice.elevGainM
    : hasDraft
      ? view.elevGainM
      : (activeRouteDef?.elev_gain_m ?? 0);
  const tagLeft = hasDraft
    ? `ELEVATION PROFILE${reverseDraft ? ' · REV' : ''}${isZoomed ? ' · ZOOM' : ''}`
    : `ACTIVE · ${activeRoute?.name ?? 'ROUTE'}${isZoomed ? ' · ZOOM' : ''}`;

  const rawActiveTotal =
    activeRoute && activeRoute.total_distance_m > 0 ? activeRoute.total_distance_m : fullTotalD;
  const activeProgressFrac =
    hasActive && activeRoute
      ? activeRoute.finished
        ? 1
        : Math.max(
            0,
            Math.min(1, rawActiveTotal > 0 ? activeRoute.distance_done_m / rawActiveTotal : 0),
          )
      : null;
  const activeProgressD = activeProgressFrac !== null ? activeProgressFrac * fullTotalD : null;
  const progressInView =
    activeProgressD !== null && activeProgressD >= viewStartM && activeProgressD <= viewEndM;
  const progressX =
    activeProgressD !== null
      ? Math.max(
          padLeft,
          Math.min(padLeft + plotW, padLeft + ((activeProgressD - viewStartM) / viewSpanM) * plotW),
        )
      : null;
  const progressDotY =
    progressInView && activeProgressD !== null
      ? padTop +
        plotH * (1 - Math.max(0, Math.min(1, (interpZAtD(sampled, activeProgressD) - zLo) / zSpan)))
      : yBase;
  const showProgressClip = activeProgressD !== null && !isZoomed;

  const hasUnsnappedHint = hasDraft && view.unsnappedLegs.length > 0 && graphLoaded;
  const unsnappedHintText =
    view.unsnappedLegs.length > 1
      ? `${view.unsnappedLegs.length} off-road segments: straight line`
      : 'Off-road segment: straight line';
  const showActiveRoutingPill =
    hasActive && activeRouteDef?.routing && !isDefaultRoutingOptions(activeRouteDef.routing);
  const activeRoutingSummary = showActiveRoutingPill
    ? summarizeRoutingOptions(activeRouteDef?.routing)
    : '';

  const hoverDistM = hoverSample ? hoverSample.distanceM : null;
  const hoverNormInView = hoverDistM !== null ? (hoverDistM - viewStartM) / viewSpanM : null;
  const hoverInView =
    hoverNormInView !== null && hoverNormInView >= -0.001 && hoverNormInView <= 1.001;
  const hoverClampedNorm = hoverNormInView !== null ? Math.max(0, Math.min(1, hoverNormInView)) : 0;
  const hoverX = hoverInView ? padLeft + hoverClampedNorm * plotW : null;
  const hoverDotY =
    hoverInView && hoverDistM !== null && sampled.length >= 2
      ? padTop +
        plotH * (1 - Math.max(0, Math.min(1, (interpZAtD(sampled, hoverDistM) - zLo) / zSpan)))
      : yBase;

  const showHover = hoverX !== null && hoverSample !== null && zoomSelect === null;
  const hoverLeftPct = hoverX !== null ? (hoverX / W) * 100 : 0;
  const hoverTopPct = (hoverDotY / H) * 100;
  const hoverFlipLeft = hoverClampedNorm > 0.62;
  const hoverGradeColor = hoverSample ? gradeColor(hoverSample.gradePct) : '';

  const selLoM = zoomSelect ? Math.max(viewStartM, Math.min(viewEndM, zoomSelect[0])) : 0;
  const selHiM = zoomSelect ? Math.max(viewStartM, Math.min(viewEndM, zoomSelect[1])) : 0;
  const selX0 = padLeft + ((selLoM - viewStartM) / viewSpanM) * plotW;
  const selX1 = padLeft + ((selHiM - viewStartM) / viewSpanM) * plotW;
  const selSlice =
    zoomSelect && selHiM - selLoM >= 1 ? sliceRouteByDistance(geom, selLoM, selHiM) : null;
  const selCenterPct = (((selX0 + selX1) * 0.5) / W) * 100;

  const tickCount = W >= 900 ? 6 : W >= 620 ? 5 : W >= 440 ? 4 : 3;
  const ticks = showTicks ? buildDistTicks(viewStartM, viewEndM, tickCount) : [];

  const curveStrokeFor = (/** @type {{ color: string }} */ run) => run.color;

  // Overview minimap strip (shown when zoomed)
  const miniH = 24;
  const miniPadY = 3;
  const miniPlotH = miniH - miniPadY * 2;
  const miniSampled = isZoomed
    ? downsampleProfilePts(fullRawPts, Math.min(200, Math.max(80, Math.round(plotW / 4))))
    : [];
  const miniBounds = isZoomed ? elevBounds(miniSampled) : { zLo: 0, zSpan: 10 };
  const miniSvgPts = miniSampled.map((p) => ({
    x: padLeft + (p.d / fullTotalD) * plotW,
    y:
      miniPadY +
      miniPlotH * (1 - Math.max(0, Math.min(1, (p.z - miniBounds.zLo) / miniBounds.zSpan))),
  }));
  const miniLineD = miniSvgPts
    .map((p, i) => `${i === 0 ? 'M' : 'L'} ${p.x.toFixed(1)} ${p.y.toFixed(1)}`)
    .join(' ');
  const miniAreaD =
    miniSvgPts.length >= 2
      ? `${miniLineD} L ${(padLeft + plotW).toFixed(1)} ${miniH} L ${padLeft} ${miniH} Z`
      : '';
  const brushX0 = padLeft + (viewStartM / fullTotalD) * plotW;
  const brushX1 = padLeft + (viewEndM / fullTotalD) * plotW;
  const brushW = Math.max(10, brushX1 - brushX0);
  const miniHoverX =
    isZoomed && hoverDistM !== null
      ? padLeft + (Math.max(0, Math.min(fullTotalD, hoverDistM)) / fullTotalD) * plotW
      : null;

  /** @param {PointerEvent} ev */
  const handleHoverFallback = (ev) => {
    if (!onHoverDistance || total2d <= 0) return;
    const el = /** @type {SVGSVGElement} */ (ev.currentTarget);
    const rect = el.getBoundingClientRect();
    if (rect.width <= 0) return;
    const relX = ((ev.clientX - rect.left) / rect.width) * W;
    const frac = Math.max(0, Math.min(1, (relX - padLeft) / plotW));
    onHoverDistance(viewStartM + frac * viewSpanM);
  };

  const handleHoverLeave = () => {
    if (zoomSelect === null) {
      onHoverDistance?.(null);
    }
  };

  const elevMinLabel = formatElevation(Math.max(0, zLo), isImperial);
  const elevMaxLabel = formatElevation(Math.max(0, zLo + zSpan), isImperial);

  return html`
    <aside
      class="routes-card routes-float-profile ${isZoomed ? 'is-zoomed' : ''}"
      data-profile-mode=${hasDraft ? 'draft' : 'active'}
      data-zoomed=${String(isZoomed)}
      aria-label="Route elevation profile"
    >
      <div class="elev-header">
        <span class="elev-title">${tagLeft}</span>
        <div class="elev-header-right">
          ${!isZoomed && W >= 540 ? html`<span class="elev-zoom-hint">Drag to zoom</span>` : null}
          ${
            isZoomed
              ? html`
                  <button
                    type="button"
                    class="elev-reset-btn"
                    data-testid="btn-elevation-reset-zoom"
                    @click=${() => onResetZoom?.()}
                  >
                    Reset Zoom
                  </button>
                `
              : null
          }
          <span class="elev-stats" data-testid="route-profile-stats">
            ${formatDistance(displayDistM, isImperial)} · +${formatElevation(gainM, isImperial)}
          </span>
          <span
            class="elev-legend-wrap"
            @pointerenter=${() => onGradeLegendHover?.(true)}
            @pointerleave=${() => onGradeLegendHover?.(false)}
          >
            <button
              type="button"
              class="elev-legend-btn ${gradeLegendOpen ? 'is-open' : ''}"
              data-testid="btn-grade-legend"
              aria-label="Grade color bands"
              aria-expanded=${String(gradeLegendOpen)}
              aria-controls="elev-grade-legend-popover"
              title="Grade color bands"
              @click=${(/** @type {MouseEvent} */ e) => {
                e.stopPropagation();
                onGradeLegendToggle?.();
              }}
            >
              ?
            </button>
          </span>
        </div>
      </div>

      ${
        gradeLegendOpen
          ? html`
              <div
                id="elev-grade-legend-popover"
                class="grade-legend-popover"
                data-testid="grade-legend-popover"
                role="region"
                aria-label="Grade color bands"
                @pointerdown=${(/** @type {PointerEvent} */ e) => e.stopPropagation()}
                @click=${(/** @type {MouseEvent} */ e) => e.stopPropagation()}
              >
                <div class="grade-legend-title">Grade Color Bands</div>
                ${GRADE_BANDS.map(
                  (band) => html`
                    <div class="grade-legend-row" data-grade-band=${band.id}>
                      <span
                        class="grade-legend-swatch"
                        style="background: ${band.color};"
                        aria-hidden="true"
                      ></span>
                      <span class="grade-legend-range">${band.range}</span>
                      <span class="grade-legend-label">${band.label}</span>
                    </div>
                  `,
                )}
              </div>
            `
          : null
      }

      <div
        class="chart-well routes-profile-well ${view.retainedPriorSnap ? 'is-snapping' : ''}"
        data-testid="route-profile-chart"
      >
        <svg
          class="routes-elevation-svg"
          viewBox="0 0 ${W} ${H}"
          preserveAspectRatio="none"
          role="img"
          aria-label="Pre-ride elevation and grade profile"
          @pointerdown=${(/** @type {PointerEvent} */ ev) => {
            if (onPlotPointerDown) {
              onPlotPointerDown(ev, total2d, viewStartM, viewEndM, padLeft, plotW, W);
            } else {
              handleHoverFallback(ev);
            }
          }}
          @pointermove=${(/** @type {PointerEvent} */ ev) => {
            if (onPlotPointerMove) {
              onPlotPointerMove(ev, total2d, viewStartM, viewEndM, padLeft, plotW, W);
            } else {
              handleHoverFallback(ev);
            }
          }}
          @pointerup=${(/** @type {PointerEvent} */ ev) => {
            onPlotPointerUp?.(ev, total2d);
          }}
          @pointercancel=${() => {
            onPlotPointerCancel?.();
            handleHoverLeave();
          }}
          @pointerleave=${handleHoverLeave}
          @dblclick=${() => {
            onPlotDoubleClick?.();
          }}
        >
          ${
            showProgressClip && progressX !== null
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
            showProgressClip && progressX !== null
              ? svg`
                  <g clip-path="url(#route-prof-done-clip)" opacity="0.36">
                    ${runs.map(
                      (run) => svg`
                        <path d=${run.areaD} fill=${run.color} fill-opacity="0.24" />
                        <path
                          class="chart-stroke"
                          d=${run.lineD}
                          fill="none"
                          stroke=${curveStrokeFor(run)}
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
                          stroke=${curveStrokeFor(run)}
                          stroke-linejoin="round"
                          stroke-linecap="round"
                        />
                      `,
                    )}
                  </g>
                `
              : runs.map(
                  (run) => svg`
                    <path d=${run.areaD} fill=${run.color} fill-opacity=${hasDraft ? '0.26' : '0.24'} />
                    <path
                      class="chart-stroke ${hasDraft ? 'is-draft-stroke' : ''}"
                      data-testid=${hasDraft ? 'elev-draft-curve' : ''}
                      d=${run.lineD}
                      fill="none"
                      stroke=${curveStrokeFor(run)}
                      stroke-linejoin="round"
                      stroke-linecap="round"
                    />
                  `,
                )
          }
          ${
            progressInView && progressX !== null
              ? svg`
                  <rect
                    class="route-profile-cursor"
                    data-testid="route-profile-progress-cursor"
                    x=${(progressX - 0.75).toFixed(1)}
                    y=${padTop}
                    width="1.5"
                    height=${yBase - padTop}
                    fill="#38bdf8"
                    fill-opacity="0.92"
                  />
                `
              : null
          }
          ${
            zoomSelect !== null && selX1 - selX0 >= 1
              ? svg`
                  <rect
                    class="elev-zoom-sel-band"
                    data-testid="elev-zoom-sel-band"
                    x=${selX0.toFixed(1)}
                    y=${padTop}
                    width=${(selX1 - selX0).toFixed(1)}
                    height=${yBase - padTop}
                  />
                `
              : null
          }
          ${
            orientedWarnings.length > 0
              ? svg`
                  <g data-testid="route-profile-warnings">
                    ${orientedWarnings.map((w) => {
                      const s0 = Math.max(0, w.start_m) / spanScale;
                      const s1 = Math.min(spanTotalD, Math.max(w.start_m, w.end_m)) / spanScale;
                      const c0 = Math.max(viewStartM, s0);
                      const c1 = Math.min(viewEndM, s1);
                      if (s1 < viewStartM || s0 > viewEndM) return null;
                      const x0 = padLeft + ((c0 - viewStartM) / viewSpanM) * plotW;
                      const x1 = padLeft + ((c1 - viewStartM) / viewSpanM) * plotW;
                      const bandW = Math.max(2, x1 - x0);
                      const cx = Math.max(padLeft, Math.min(padLeft + plotW, (x0 + x1) * 0.5));
                      const colors = warningChartColors(w.kind);
                      return svg`
                        <g data-testid="elev-warning-marker" data-warning-kind=${w.kind}>
                          <title>${w.label}</title>
                          <rect
                            x=${(x1 - x0 >= 2 ? x0 : cx - 1).toFixed(1)}
                            y=${padTop}
                            width=${bandW.toFixed(1)}
                            height=${(yBase - padTop).toFixed(1)}
                            fill=${colors.fill}
                          />
                          <rect
                            x=${(x1 - x0 >= 4 ? x0 : cx - 2).toFixed(1)}
                            y=${(yBase - 3).toFixed(1)}
                            width=${Math.max(4, x1 - x0).toFixed(1)}
                            height="3"
                            rx="1"
                            fill=${colors.stroke}
                          />
                        </g>
                      `;
                    })}
                  </g>
                `
              : null
          }
          ${
            stripH > 0
              ? svg`
                  <g data-testid="route-profile-surface-strip">
                    ${surfaceSpans.map((span) => {
                      const s0 = Math.max(0, span.start_m) / spanScale;
                      const s1 =
                        Math.min(spanTotalD, Math.max(span.start_m, span.end_m)) / spanScale;
                      const c0 = Math.max(viewStartM, s0);
                      const c1 = Math.min(viewEndM, s1);
                      if (c1 <= c0) return null;
                      const x0 = padLeft + ((c0 - viewStartM) / viewSpanM) * plotW;
                      const x1 = padLeft + ((c1 - viewStartM) / viewSpanM) * plotW;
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
          ${ticks.map((d, i) => {
            const x = padLeft + ((d - viewStartM) / viewSpanM) * plotW;
            const anchor = i === 0 ? 'start' : i === ticks.length - 1 ? 'end' : 'middle';
            return svg`
              <text
                class="elev-tick-label"
                x=${x.toFixed(1)}
                y=${(H - stripH - 2).toFixed(1)}
                text-anchor=${anchor}
              >${formatDistance(d, isImperial)}</text>
            `;
          })}
          ${
            showHover && hoverX !== null
              ? svg`
                  <rect
                    class="route-hover-hairline"
                    data-testid="route-hover-hairline"
                    x=${(hoverX - 0.75).toFixed(1)}
                    y=${padTop}
                    width="1.5"
                    height=${yBase - padTop}
                  />
                `
              : null
          }
        </svg>
        <span class="elev-y-bound is-max" aria-hidden="true">${elevMaxLabel}</span>
        <span class="elev-y-bound is-min" aria-hidden="true">${elevMinLabel}</span>
        ${
          progressInView && progressX !== null
            ? html`<span
                class="chart-dot"
                style="left: ${((progressX / W) * 100).toFixed(2)}%; top: ${((progressDotY / H) * 100).toFixed(2)}%; --dot-color: #38bdf8"
                aria-hidden="true"
              ></span>`
            : null
        }
        ${
          selSlice !== null
            ? html`
                <div
                  class="elev-zoom-sel-readout"
                  data-testid="elev-zoom-sel-readout"
                  style="left: ${Math.max(12, Math.min(88, selCenterPct)).toFixed(2)}%;"
                >
                  ${formatDistance(selSlice.totalDistanceM, isImperial)} · +${formatElevation(selSlice.elevGainM, isImperial)} · avg ${signed(selSlice.avgGradePct, 1)}%
                </div>
              `
            : null
        }
        ${
          showHover && hoverSample
            ? html`
                <span
                  class="chart-dot route-hover-dot"
                  data-testid="route-hover-dot"
                  style="left: ${hoverLeftPct.toFixed(2)}%; top: ${hoverTopPct.toFixed(2)}%; --dot-color: ${hoverGradeColor}"
                  aria-hidden="true"
                ></span>
                <div
                  class="route-hover-readout ${hoverFlipLeft ? 'is-flip-left' : ''}"
                  data-testid="route-hover-readout"
                  style="left: ${hoverLeftPct.toFixed(2)}%;"
                >
                  <span>${formatDistance(hoverSample.distanceM, isImperial)}</span>
                  <span aria-hidden="true">·</span>
                  <span>${formatElevation(hoverSample.elevM, isImperial)}</span>
                  <span aria-hidden="true">·</span>
                  <span style="color: ${hoverGradeColor}">${signed(hoverSample.gradePct, 1)}%</span>
                </div>
              `
            : null
        }
      </div>

      ${
        isZoomed
          ? html`
              <div class="elev-minimap-well" data-testid="elevation-minimap">
                <svg
                  class="elev-minimap-svg"
                  viewBox="0 0 ${W} ${miniH}"
                  preserveAspectRatio="none"
                  role="img"
                  aria-label="Elevation zoom overview minimap"
                  @pointerdown=${(/** @type {PointerEvent} */ ev) => {
                    onMinimapPointerDown?.(ev, 'jump', total2d, padLeft, plotW, W);
                  }}
                  @pointermove=${(/** @type {PointerEvent} */ ev) => {
                    onMinimapPointerMove?.(ev, total2d, padLeft, plotW, W);
                  }}
                  @pointerup=${() => onMinimapPointerUp?.()}
                  @pointercancel=${() => onMinimapPointerCancel?.()}
                  @dblclick=${() => onResetZoom?.()}
                >
                  ${miniAreaD ? svg`<path d=${miniAreaD} fill="rgba(148, 163, 184, 0.2)" />` : null}
                  ${
                    miniLineD
                      ? svg`<path d=${miniLineD} fill="none" stroke="rgba(203, 213, 225, 0.55)" stroke-width="1.2" vector-effect="non-scaling-stroke" />`
                      : null
                  }
                  <rect x=${padLeft} y="0" width=${Math.max(0, brushX0 - padLeft).toFixed(1)} height=${miniH} fill="rgba(10, 14, 20, 0.62)" />
                  <rect x=${brushX1.toFixed(1)} y="0" width=${Math.max(0, padLeft + plotW - brushX1).toFixed(1)} height=${miniH} fill="rgba(10, 14, 20, 0.62)" />
                  <rect
                    class="elev-minimap-brush"
                    data-testid="elevation-minimap-brush"
                    x=${brushX0.toFixed(1)}
                    y="1"
                    width=${brushW.toFixed(1)}
                    height=${miniH - 2}
                    rx="2"
                    @pointerdown=${(/** @type {PointerEvent} */ ev) => {
                      ev.stopPropagation();
                      onMinimapPointerDown?.(ev, 'pan', total2d, padLeft, plotW, W);
                    }}
                  />
                  <rect
                    class="elev-minimap-handle is-left"
                    data-testid="elevation-minimap-handle-left"
                    x=${(brushX0 - 4).toFixed(1)}
                    y="0"
                    width="8"
                    height=${miniH}
                    @pointerdown=${(/** @type {PointerEvent} */ ev) => {
                      ev.stopPropagation();
                      onMinimapPointerDown?.(ev, 'left', total2d, padLeft, plotW, W);
                    }}
                  />
                  <rect
                    class="elev-minimap-handle is-right"
                    data-testid="elevation-minimap-handle-right"
                    x=${(brushX1 - 4).toFixed(1)}
                    y="0"
                    width="8"
                    height=${miniH}
                    @pointerdown=${(/** @type {PointerEvent} */ ev) => {
                      ev.stopPropagation();
                      onMinimapPointerDown?.(ev, 'right', total2d, padLeft, plotW, W);
                    }}
                  />
                  ${
                    miniHoverX !== null
                      ? svg`
                          <line
                            x1=${miniHoverX.toFixed(1)}
                            y1="0"
                            x2=${miniHoverX.toFixed(1)}
                            y2=${miniH}
                            stroke="rgba(248, 250, 252, 0.65)"
                            stroke-width="1"
                          />
                        `
                      : null
                  }
                </svg>
              </div>
            `
          : null
      }

      ${
        surfaceBreakdown.length > 0 || showActiveRoutingPill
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
                  ${
                    showActiveRoutingPill
                      ? html`
                          <span
                            class="route-routing-pill"
                            data-testid="active-route-routing-pill"
                            title="Route pathfinder preference"
                          >
                            ${activeRoutingSummary}
                          </span>
                        `
                      : null
                  }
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
