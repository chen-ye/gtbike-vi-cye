/**
 * Pure SVG fallback map renderer and pan/zoom/projection helpers for `#routes`.
 */

import { html, svg } from 'lit';
import {
  SVG_WORLD_DEFAULT,
  extractSvgRegionLabels,
  gtaHeadingToBearing,
  ringsToSvgPath,
  sampleRouteArrows,
} from './map-common.js';
import { landmarkIconId, renderPoiIconParts } from './map-icons.js';
import {
  ANCHOR_CLUSTER_THRESHOLD,
  ROAD_LAYER_SPECS,
  roadColorForTheme,
} from './routes-maplibre.js';

/**
 * @typedef {{ x: number; y: number; w: number; h: number }} SvgViewBox
 * @typedef {{ key: string; color: string; dash: string | null; width: number; opacity: number; d: string }} SvgRoadPath
 * @typedef {import('./client.js').BasemapData} BasemapData
 * @typedef {import('./client.js').MapLandmark} MapLandmark
 * @typedef {import('./client.js').MapRegionGroup} MapRegionGroup
 * @typedef {import('./client.js').MapRoadsPayload} MapRoadsPayload
 * @typedef {import('./client.js').RoutePoint} RoutePoint
 * @typedef {import('./client.js').UiSnapshot} UiSnapshot
 * @typedef {import('./route-interaction.js').MapInteraction} MapInteraction
 * @typedef {import('./route-model.js').RouteView} RouteView
 * @typedef {import('./route-model.js').RouteViewMode} RouteViewMode
 */

/** @returns {SvgViewBox} */
export function defaultSvgView() {
  return {
    x: SVG_WORLD_DEFAULT.minX,
    y: -SVG_WORLD_DEFAULT.maxY,
    w: SVG_WORLD_DEFAULT.maxX - SVG_WORLD_DEFAULT.minX,
    h: SVG_WORLD_DEFAULT.maxY - SVG_WORLD_DEFAULT.minY,
  };
}

/**
 * @param {SvgViewBox} v
 * @param {number} factor
 * @returns {SvgViewBox}
 */
export function svgZoomView(v, factor) {
  const nw = Math.max(800, Math.min(34000, v.w * factor));
  const nh = Math.max(800, Math.min(34000, v.h * factor));
  return {
    x: v.x + (v.w - nw) * 0.5,
    y: v.y + (v.h - nh) * 0.5,
    w: nw,
    h: nh,
  };
}

/**
 * @param {number} minX
 * @param {number} maxX
 * @param {number} minY
 * @param {number} maxY
 * @returns {SvgViewBox}
 */
export function svgFitBounds(minX, maxX, minY, maxY) {
  const pad = Math.max(350, Math.max(maxX - minX, maxY - minY) * 0.18);
  const w = Math.max(1000, maxX - minX + pad * 2);
  const h = Math.max(1000, maxY - minY + pad * 2);
  const cx = (minX + maxX) * 0.5;
  const cy = (minY + maxY) * 0.5;
  return { x: cx - w * 0.5, y: -cy - h * 0.5, w, h };
}

/**
 * @param {SVGSVGElement} el
 * @param {SvgViewBox} v
 * @param {number} clientX
 * @param {number} clientY
 * @returns {[number, number] | null}
 */
export function svgClientToWorld(el, v, clientX, clientY) {
  const rect = el.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) return null;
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
 * @param {MapRoadsPayload} roadsData
 * @param {'night' | 'day'} theme
 * @returns {SvgRoadPath[]}
 */
export function buildSvgRoadPaths(roadsData, theme) {
  const linesByClass = roadsData.lines;
  return ROAD_LAYER_SPECS.map((spec) => {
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

/**
 * Render the interactive SVG fallback map.
 * @param {{
 *   view: RouteView;
 *   viewMode: RouteViewMode;
 *   svgView: SvgViewBox;
 *   mapTheme: 'night' | 'day';
 *   basemap: BasemapData | null;
 *   regions?: MapRegionGroup[] | null;
 *   landmarks?: MapLandmark[] | null;
 *   showLandmarks?: boolean;
 *   selectedLandmarkId?: string | null;
 *   svgRoads: SvgRoadPath[];
 *   activeGeom: RoutePoint[];
 *   zoomGeom?: RoutePoint[];
 *   trail: RoutePoint[];
 *   svgRubberBand: RoutePoint[];
 *   svgLineHover: { x: number; y: number } | null;
 *   hoverRouteSample?: { x: number; y: number } | null;
 *   reverseRoute: boolean;
 *   focusedAnchorIdx: number | null;
 *   interaction: MapInteraction;
 *   riderPos: { x: number; y: number; headingRad: number; isLive: boolean } | null;
 *   onWheel: (ev: WheelEvent) => void;
 *   onPointerDown: (ev: PointerEvent) => void;
 *   onPointerMove: (ev: PointerEvent) => void;
 *   onPointerUp: (ev: PointerEvent) => void;
 *   onPointerCancel: () => void;
 *   onRouteHover: (ev: PointerEvent) => void;
 *   onRouteLeave: () => void;
 *   onRoutePointerDown: (ev: PointerEvent) => void;
 *   onAnchorPointerDown: (idx: number, ev: PointerEvent) => void;
 *   onFocusAnchor: (idx: number) => void;
 *   onSelectLandmark?: (landmark: MapLandmark, point: { x: number; y: number }) => void;
 * }} params
 */
export function renderSvgFallbackMap(params) {
  const {
    view,
    viewMode,
    svgView: v,
    mapTheme,
    basemap,
    regions,
    landmarks,
    showLandmarks,
    selectedLandmarkId,
    svgRoads,
    activeGeom,
    zoomGeom = [],
    trail,
    svgRubberBand,
    svgLineHover,
    hoverRouteSample = null,
    reverseRoute,
    focusedAnchorIdx,
    interaction,
    riderPos,
  } = params;

  const isEdit = viewMode === 'edit';
  const geom = isEdit ? view.geometry : [];
  const geomPts = geom.map((p) => `${p.x.toFixed(1)},${(-p.y).toFixed(1)}`).join(' ');
  const activePts = activeGeom.map((p) => `${p.x.toFixed(1)},${(-p.y).toFixed(1)}`).join(' ');
  const zoomPts = zoomGeom.map((p) => `${p.x.toFixed(1)},${(-p.y).toFixed(1)}`).join(' ');
  const trailPts = trail.map((p) => `${p.x.toFixed(1)},${(-p.y).toFixed(1)}`).join(' ');
  const rubberPts = svgRubberBand.map((p) => `${p.x.toFixed(1)},${(-p.y).toFixed(1)}`).join(' ');
  const scaleFactor = v.w / 1000;
  const arrowSpacing = scaleFactor * 120;
  const arrowArm = scaleFactor * 4.2;
  const activeArrows =
    activeGeom.length >= 2 ? sampleRouteArrows(activeGeom, arrowSpacing, 60) : [];
  const draftArrows = geom.length >= 2 ? sampleRouteArrows(geom, arrowSpacing, 60) : [];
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

  const landRegions = (basemap?.land_regions ?? []).filter(
    (r) => r.level === 'state' || r.level === 'county',
  );
  const waterBodies = basemap?.water ?? [];
  const regionLabels = extractSvgRegionLabels(regions);
  const majorPlaces =
    regionLabels.length > 0
      ? []
      : (basemap?.places ?? [])
          .filter((p) => p.kind === 'county' || p.kind === 'town')
          .slice(0, 28);
  const visibleLandmarks = showLandmarks && Array.isArray(landmarks) ? landmarks : [];

  const riderX = riderPos?.x ?? 0;
  const riderY = riderPos?.y ?? 0;
  const riderBearing = gtaHeadingToBearing(riderPos?.headingRad ?? 0);
  const chev = pinR * 1.1;

  const isDay = mapTheme === 'day';
  const arrowStroke = isDay ? '#0f172a' : '#f8fafc';
  const arrowHalo = isDay ? 'rgba(248, 250, 252, 0.72)' : 'rgba(11, 15, 22, 0.55)';
  const gridStroke = isDay ? 'rgba(71,85,105,0.12)' : 'rgba(148,163,184,0.07)';
  const landStateFill = isDay ? '#e8dfd0' : '#141b25';
  const landCountyFill = isDay ? 'rgba(216, 204, 184, 0.5)' : 'rgba(30, 41, 59, 0.34)';
  const landStroke = isDay ? '#c7ba9f' : '#283446';
  const waterFill = isDay ? '#b8d0e0' : '#0b1724';
  const waterStroke = isDay ? '#96b4c8' : '#182b40';
  const placeFill = isDay ? 'rgba(51, 65, 85, 0.78)' : 'rgba(203, 213, 225, 0.74)';
  const placeHalo = isDay ? 'rgba(244, 241, 234, 0.9)' : 'rgba(10, 14, 20, 0.9)';
  const poiScale = (pinR * 1.55) / 24;

  return html`
    <div
      class="routes-svg-wrap"
      data-testid="routes-svg-map"
      data-map-theme=${mapTheme}
      style=${isDay ? 'background: #b8d0e0;' : ''}
    >
      <svg
        class="routes-svg-canvas"
        viewBox="${v.x.toFixed(0)} ${v.y.toFixed(0)} ${v.w.toFixed(0)} ${v.h.toFixed(0)}"
        preserveAspectRatio="xMidYMid meet"
        role="application"
        aria-label="Leonida interactive route map"
        @wheel=${params.onWheel}
        @pointerdown=${params.onPointerDown}
        @pointermove=${params.onPointerMove}
        @pointerup=${params.onPointerUp}
        @pointercancel=${params.onPointerCancel}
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

        ${regionLabels.map((r) => {
          const rSize =
            r.tier === 0 ? labelSize * 1.45 : r.tier === 1 ? labelSize * 1.15 : labelSize * 0.9;
          const rWeight = r.tier <= 1 ? '700' : '500';
          return svg`
            <text
              class="svg-region-label"
              data-region-tier=${r.tier}
              x=${r.x.toFixed(0)}
              y=${(-r.y).toFixed(0)}
              fill=${placeFill}
              stroke=${placeHalo}
              stroke-width=${(scaleFactor * 2.2).toFixed(1)}
              paint-order="stroke"
              font-size=${rSize.toFixed(0)}
              font-weight=${rWeight}
              font-family="Bahnschrift, sans-serif"
              text-anchor="middle"
              style="pointer-events: none; user-select: none;"
            >${r.title}</text>
          `;
        })}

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
                  class="svg-active-route-stroke"
                  data-testid="svg-active-route-stroke"
                  points=${activePts}
                  fill="none"
                  stroke=${isDay ? '#0284c7' : '#38bdf8'}
                  stroke-width=${(scaleFactor * 3.2).toFixed(1)}
                  stroke-linecap="round"
                  stroke-linejoin="round"
                />
              `
            : null
        }

        ${
          trail.length >= 2
            ? svg`
                <polyline
                  points=${trailPts}
                  fill="none"
                  stroke="#0a0e14"
                  stroke-width=${(scaleFactor * 5).toFixed(1)}
                  stroke-opacity="0.65"
                  stroke-linecap="round"
                  stroke-linejoin="round"
                />
                <polyline
                  class="svg-ride-trail"
                  data-testid="svg-ride-trail"
                  points=${trailPts}
                  fill="none"
                  stroke=${isDay ? '#c026d3' : '#e879f9'}
                  stroke-width=${(scaleFactor * 3).toFixed(1)}
                  stroke-opacity="0.92"
                  stroke-linecap="round"
                  stroke-linejoin="round"
                />
              `
            : null
        }

        ${
          activeArrows.length > 0
            ? svg`
                <g class="svg-route-arrows" data-testid="svg-active-route-arrows" style="pointer-events: none;" opacity="0.78">
                  ${activeArrows.map(
                    (a) => svg`
                      <g transform="translate(${a.x.toFixed(1)}, ${(-a.y).toFixed(1)}) rotate(${a.angleDeg.toFixed(1)})">
                        <path
                          d="M ${(-arrowArm).toFixed(1)} ${(-arrowArm * 0.9).toFixed(1)} L ${(arrowArm * 0.55).toFixed(1)} 0 L ${(-arrowArm).toFixed(1)} ${(arrowArm * 0.9).toFixed(1)}"
                          fill="none"
                          stroke=${arrowHalo}
                          stroke-width=${(scaleFactor * 2.8).toFixed(1)}
                          stroke-linecap="round"
                          stroke-linejoin="round"
                        />
                        <path
                          d="M ${(-arrowArm).toFixed(1)} ${(-arrowArm * 0.9).toFixed(1)} L ${(arrowArm * 0.55).toFixed(1)} 0 L ${(-arrowArm).toFixed(1)} ${(arrowArm * 0.9).toFixed(1)}"
                          fill="none"
                          stroke=${arrowStroke}
                          stroke-width=${(scaleFactor * 1.45).toFixed(1)}
                          stroke-linecap="round"
                          stroke-linejoin="round"
                        />
                      </g>
                    `,
                  )}
                </g>
              `
            : null
        }

        ${
          activeGeom.length >= 2 && !isEdit
            ? svg`
                <polyline
                  class="svg-active-route-hit"
                  points=${activePts}
                  fill="none"
                  stroke="transparent"
                  stroke-width=${(scaleFactor * 16).toFixed(1)}
                  stroke-linecap="round"
                  stroke-linejoin="round"
                  @pointermove=${params.onRouteHover}
                  @pointerleave=${params.onRouteLeave}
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
                  stroke=${isDay ? '#f8fafc' : '#0b0f16'}
                  stroke-opacity=${view.retainedPriorSnap ? '0.36' : '0.92'}
                  stroke-width=${(scaleFactor * 6.5).toFixed(1)}
                  stroke-linecap="round"
                  stroke-linejoin="round"
                />
                <polyline
                  class="svg-draft-route-stroke"
                  data-testid="svg-draft-route-stroke"
                  points=${geomPts}
                  fill="none"
                  stroke=${isDay ? '#0f172a' : '#f8fafc'}
                  stroke-opacity=${view.retainedPriorSnap ? '0.42' : '1'}
                  stroke-width=${(scaleFactor * 3.2).toFixed(1)}
                  stroke-linecap="round"
                  stroke-linejoin="round"
                />
                ${
                  draftArrows.length > 0
                    ? svg`
                        <g class="svg-route-arrows" data-testid="svg-draft-route-arrows" style="pointer-events: none;" opacity="0.78">
                          ${draftArrows.map(
                            (a) => svg`
                              <g transform="translate(${a.x.toFixed(1)}, ${(-a.y).toFixed(1)}) rotate(${a.angleDeg.toFixed(1)})">
                                <path
                                  d="M ${(-arrowArm).toFixed(1)} ${(-arrowArm * 0.9).toFixed(1)} L ${(arrowArm * 0.55).toFixed(1)} 0 L ${(-arrowArm).toFixed(1)} ${(arrowArm * 0.9).toFixed(1)}"
                                  fill="none"
                                  stroke=${arrowHalo}
                                  stroke-width=${(scaleFactor * 2.8).toFixed(1)}
                                  stroke-linecap="round"
                                  stroke-linejoin="round"
                                />
                                <path
                                  d="M ${(-arrowArm).toFixed(1)} ${(-arrowArm * 0.9).toFixed(1)} L ${(arrowArm * 0.55).toFixed(1)} 0 L ${(-arrowArm).toFixed(1)} ${(arrowArm * 0.9).toFixed(1)}"
                                  fill="none"
                                  stroke=${arrowStroke}
                                  stroke-width=${(scaleFactor * 1.45).toFixed(1)}
                                  stroke-linecap="round"
                                  stroke-linejoin="round"
                                />
                              </g>
                            `,
                          )}
                        </g>
                      `
                    : null
                }
                <polyline
                  class="svg-route-hit"
                  points=${geomPts}
                  fill="none"
                  stroke="transparent"
                  stroke-width=${(scaleFactor * 16).toFixed(1)}
                  stroke-linecap="round"
                  stroke-linejoin="round"
                  @pointermove=${params.onRouteHover}
                  @pointerleave=${params.onRouteLeave}
                  @pointerdown=${params.onRoutePointerDown}
                >
                  <title>Drag or click to reshape</title>
                </polyline>
              `
            : null
        }

        ${
          zoomGeom.length >= 2
            ? svg`
                <g class="svg-zoom-highlight-group" style="pointer-events: none;">
                  <polyline
                    points=${zoomPts}
                    fill="none"
                    stroke=${isDay ? '#0f172a' : '#f8fafc'}
                    stroke-opacity="0.45"
                    stroke-width=${(scaleFactor * 10).toFixed(1)}
                    stroke-linecap="round"
                    stroke-linejoin="round"
                  />
                  <polyline
                    class="svg-zoom-highlight"
                    data-testid="svg-zoom-highlight"
                    points=${zoomPts}
                    fill="none"
                    stroke=${isDay ? '#0284c7' : '#38bdf8'}
                    stroke-opacity="0.96"
                    stroke-width=${(scaleFactor * 4.8).toFixed(1)}
                    stroke-linecap="round"
                    stroke-linejoin="round"
                  />
                </g>
              `
            : null
        }

        ${
          svgRubberBand.length >= 2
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
          svgLineHover
            ? svg`
                <circle
                  cx=${svgLineHover.x.toFixed(1)}
                  cy=${(-svgLineHover.y).toFixed(1)}
                  r=${(pinR * 0.56).toFixed(1)}
                  fill="#f8fafc"
                  stroke="#0a0e14"
                  stroke-width=${(scaleFactor * 2.2).toFixed(1)}
                  style="pointer-events: none;"
                />
              `
            : null
        }

        ${
          hoverRouteSample
            ? svg`
                <g
                  class="route-hover-cursor"
                  data-testid="svg-route-hover-cursor"
                  style="pointer-events: none;"
                >
                  <circle
                    cx=${hoverRouteSample.x.toFixed(1)}
                    cy=${(-hoverRouteSample.y).toFixed(1)}
                    r=${(pinR * 0.85).toFixed(1)}
                    fill=${isDay ? 'rgba(15, 23, 42, 0.25)' : 'rgba(56, 189, 248, 0.28)'}
                  />
                  <circle
                    cx=${hoverRouteSample.x.toFixed(1)}
                    cy=${(-hoverRouteSample.y).toFixed(1)}
                    r=${(pinR * 0.5).toFixed(1)}
                    fill=${isDay ? '#0284c7' : '#38bdf8'}
                    stroke=${isDay ? '#0f172a' : '#f8fafc'}
                    stroke-width=${(scaleFactor * 2).toFixed(1)}
                  />
                </g>
              `
            : null
        }

        ${(isEdit ? view.displayPoints : []).map((a, idx) => {
          const n = view.displayPoints.length;
          const rev = reverseRoute && n > 1;
          const effIdx = rev ? n - 1 - idx : idx;
          const isStart = effIdx === 0;
          const isEnd = effIdx === n - 1 && n > 1;
          const labelNum = effIdx + 1;
          const isFocused = focusedAnchorIdx === idx;
          const clustered = n > ANCHOR_CLUSTER_THRESHOLD;
          const draggingThis =
            interaction.kind === 'dragging-anchor' &&
            interaction.index === idx &&
            interaction.moved;
          const px = draggingThis && interaction.kind === 'dragging-anchor' ? interaction.x : a.x;
          const py = draggingThis && interaction.kind === 'dragging-anchor' ? interaction.y : a.y;

          if (clustered && !isStart && !isEnd && !isFocused) {
            return svg`
              <circle
                class="svg-anchor-dot"
                data-anchor-index=${idx}
                cx=${px.toFixed(1)}
                cy=${(-py).toFixed(1)}
                r=${(pinR * 0.5).toFixed(1)}
                fill=${isDay ? '#0f172a' : '#f8fafc'}
                stroke=${isDay ? '#f8fafc' : '#0b0f16'}
                stroke-width=${(scaleFactor * 1.5).toFixed(1)}
                @pointerdown=${(/** @type {PointerEvent} */ e) => params.onAnchorPointerDown(idx, e)}
                @click=${(/** @type {MouseEvent} */ e) => {
                  e.stopPropagation();
                  params.onFocusAnchor(idx);
                }}
              >
                <title>Point ${labelNum} — drag to move</title>
              </circle>
            `;
          }

          const strokeCol = isStart ? '#22c55e' : isEnd ? '#f43f5e' : isDay ? '#0f172a' : '#f8fafc';
          return svg`
            <g
              class="svg-anchor-handle"
              data-anchor-index=${idx}
              transform="translate(${px.toFixed(1)}, ${(-py).toFixed(1)})"
              @pointerdown=${(/** @type {PointerEvent} */ e) => params.onAnchorPointerDown(idx, e)}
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
          visibleLandmarks.length > 0
            ? svg`
                <g class="svg-landmarks-layer" data-testid="svg-landmarks-layer">
                  ${visibleLandmarks.map((lm) => {
                    const iconId = landmarkIconId(lm.category);
                    return svg`
                      ${
                        selectedLandmarkId === lm.id
                          ? svg`
                              <circle
                                class="svg-landmark-selected-ring"
                                data-testid="svg-landmark-selected-ring"
                                cx=${lm.x.toFixed(1)}
                                cy=${(-lm.y).toFixed(1)}
                                r=${(pinR * 1.18).toFixed(1)}
                                fill=${isDay ? 'rgba(248, 250, 252, 0.32)' : 'rgba(56, 189, 248, 0.2)'}
                                stroke=${isDay ? '#0f172a' : '#f8fafc'}
                                stroke-width=${(scaleFactor * 2.4).toFixed(1)}
                                style="pointer-events: none;"
                              />
                            `
                          : null
                      }
                      <g
                        class="svg-landmark-dot"
                        data-testid="svg-landmark-${lm.id}"
                        data-poi-icon=${iconId}
                        transform="translate(${lm.x.toFixed(1)}, ${(-lm.y).toFixed(1)}) scale(${poiScale.toFixed(3)}) translate(-12, -12)"
                        style="cursor: pointer;"
                        @pointerdown=${(/** @type {PointerEvent} */ e) => {
                          e.stopPropagation();
                        }}
                        @click=${(/** @type {MouseEvent} */ e) => {
                          e.stopPropagation();
                          const wrap = /** @type {Element | null} */ (e.currentTarget)?.closest(
                            '.routes-svg-wrap',
                          );
                          const rect = wrap?.getBoundingClientRect();
                          const px = rect ? e.clientX - rect.left : e.clientX;
                          const py = rect ? e.clientY - rect.top : e.clientY;
                          params.onSelectLandmark?.(lm, { x: px, y: py });
                        }}
                      >
                        <title>${lm.name}</title>
                        ${renderPoiIconParts(iconId)}
                      </g>
                    `;
                  })}
                </g>
              `
            : null
        }

        ${
          riderPos
            ? riderPos.isLive
              ? svg`
                  <g
                    class="svg-rider-marker is-live"
                    data-testid="svg-rider-marker"
                    data-rider-state="live"
                    transform="translate(${riderX.toFixed(1)}, ${(-riderY).toFixed(1)}) rotate(${riderBearing.toFixed(1)})"
                  >
                    <title>Live Rider Position</title>
                    <polygon
                      points="0,${(-chev).toFixed(1)} ${(chev * 0.78).toFixed(1)},${(chev * 0.85).toFixed(1)} 0,${(chev * 0.42).toFixed(1)} ${(-chev * 0.78).toFixed(1)},${(chev * 0.85).toFixed(1)}"
                      fill="#f8fafc"
                      stroke="#0b0f16"
                      stroke-width=${(scaleFactor * 2.2).toFixed(1)}
                      stroke-linejoin="round"
                    />
                  </g>
                `
              : svg`
                  <g
                    class="svg-rider-marker is-last-known"
                    data-testid="svg-rider-marker"
                    data-rider-state="last-known"
                    transform="translate(${riderX.toFixed(1)}, ${(-riderY).toFixed(1)})"
                  >
                    <title>Last Known Ride Position (game offline)</title>
                    <circle
                      r=${(pinR * 0.95).toFixed(1)}
                      fill="rgba(248, 250, 252, 0.18)"
                      stroke="rgba(248, 250, 252, 0.72)"
                      stroke-width=${(scaleFactor * 2.2).toFixed(1)}
                    />
                    <circle
                      r=${(pinR * 0.4).toFixed(1)}
                      fill="#f8fafc"
                      stroke="#0b0f16"
                      stroke-width=${(scaleFactor * 1.4).toFixed(1)}
                    />
                  </g>
                `
            : null
        }
      </svg>
    </div>
  `;
}
