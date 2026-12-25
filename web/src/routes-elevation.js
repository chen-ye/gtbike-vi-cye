/**
 * Pure SVG renderers for the `#routes` floating elevation profile, surface strip,
 * live progress cursor, route sparkline, shape silhouette thumbnail, and chevron icon.
 */

import { html, svg } from 'lit';
import {
  isDefaultRoutingOptions,
  orientSurfaceSpans,
  summarizeRoutingOptions,
  summarizeSurface,
  surfaceClassById,
} from './route-model.js';
import {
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
 * @typedef {import('./route-model.js').RouteSample} RouteSample
 * @typedef {import('./route-model.js').RouteView} RouteView
 * @typedef {import('./route-model.js').RouteViewMode} RouteViewMode
 */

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
export function renderShapeThumbnail(points, active) {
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
export function renderChevronIcon(collapsed) {
  return svg`
    <svg class="routes-chevron ${collapsed ? 'is-collapsed' : ''}" viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
      <path d="M4 6l4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" />
    </svg>
  `;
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
 *   graphLoaded: boolean;
 *   isImperial: boolean;
 *   hoverSample?: (RouteSample & { source: 'elevation' | 'map' }) | null;
 *   onHoverDistance?: (distM: number | null) => void;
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
    graphLoaded,
    isImperial,
    hoverSample = null,
    onHoverDistance,
  } = params;
  const draftGeom = view.geometry;
  const hasDraft = viewMode === 'edit' && view.displayPoints.length >= 2 && draftGeom.length >= 2;
  const hasActive = !hasDraft && Boolean(activeRoute) && activeGeom.length >= 2;

  if (!hasDraft && !hasActive) {
    return null;
  }

  const geom = hasDraft ? draftGeom : activeGeom;
  const totalDistM = hasDraft
    ? view.totalDistanceM
    : (activeRoute?.total_distance_m ?? activeRouteDef?.total_distance_m ?? 0);
  const activeReverse = activeRoute?.reverse ?? activeRouteDef?.reverse ?? false;
  const surface = hasDraft ? view.surface : (activeRouteDef?.surface ?? null);
  const surfaceSpans = hasDraft
    ? view.surfaceSpans
    : orientSurfaceSpans(activeRouteDef?.surface_spans, totalDistM, activeReverse);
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
  let total2d = 0;
  rawPts.push({ d: 0, z: geom[0].z });
  for (let i = 1; i < geom.length; i += 1) {
    const a = geom[i - 1];
    const b = geom[i];
    const step = Math.hypot(b.x - a.x, b.y - a.y, b.z - a.z);
    if (Number.isFinite(step)) cumD += step;
    const step2d = Math.hypot(b.x - a.x, b.y - a.y);
    if (Number.isFinite(step2d)) total2d += step2d;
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
  const gainM = hasDraft ? view.elevGainM : (activeRouteDef?.elev_gain_m ?? 0);
  const wpCount = hasDraft
    ? view.waypointCount
    : (activeRoute?.total_wps ?? activeRouteDef?.waypoints?.length ?? 0);
  const tagLeft = hasDraft
    ? `ELEVATION PROFILE${reverseDraft ? ' · REV' : ''}`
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

  const hoverFrac =
    hoverSample && hoverSample.totalDistanceM > 0
      ? Math.max(0, Math.min(1, hoverSample.distanceM / hoverSample.totalDistanceM))
      : null;
  const hoverX = hoverFrac !== null ? padLeft + hoverFrac * plotW : null;
  let hoverDotY = yBase;
  if (hoverFrac !== null && sampled.length >= 2) {
    const targetD = hoverFrac * totalD;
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
    hoverDotY = padTop + plotH * (1 - Math.max(0, Math.min(1, (z - zLo) / zSpan)));
  }

  /** @param {PointerEvent} ev */
  const handleHoverPointer = (ev) => {
    if (!onHoverDistance || total2d <= 0) return;
    const el = /** @type {SVGSVGElement} */ (ev.currentTarget);
    const rect = el.getBoundingClientRect();
    if (rect.width <= 0) return;
    const relX = ((ev.clientX - rect.left) / rect.width) * W;
    const frac = Math.max(0, Math.min(1, (relX - padLeft) / plotW));
    onHoverDistance(frac * total2d);
  };

  const handleHoverLeave = () => {
    onHoverDistance?.(null);
  };

  const hoverLeftPct = hoverX !== null ? (hoverX / W) * 100 : 0;
  const hoverTopPct = (hoverDotY / H) * 100;
  const hoverFlipLeft = hoverFrac !== null && hoverFrac > 0.62;
  const hoverGradeColor = hoverSample ? gradeColor(hoverSample.gradePct) : '';

  return html`
    <aside class="routes-card routes-float-profile" aria-label="Route elevation profile">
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
          @pointermove=${handleHoverPointer}
          @pointerdown=${handleHoverPointer}
          @pointerleave=${handleHoverLeave}
          @pointercancel=${handleHoverLeave}
        >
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
          ${
            hoverX !== null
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
        ${
          progressX !== null
            ? html`<span
                class="chart-dot"
                style="left: ${((progressX / W) * 100).toFixed(2)}%; top: ${((progressDotY / H) * 100).toFixed(2)}%; --dot-color: #f59e0b"
                aria-hidden="true"
              ></span>`
            : null
        }
        ${
          hoverX !== null && hoverSample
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
        <span class="chart-tag chart-tag-tl">${tagLeft}</span>
        <span class="chart-tag chart-tag-tr" data-testid="route-profile-stats">
          ${formatDistance(displayDistM, isImperial)} · +${formatElevation(gainM, isImperial)} · ${wpCount} WP
        </span>
      </div>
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
