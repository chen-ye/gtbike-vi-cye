import { LitElement, html, svg } from 'lit';
import * as maplibregl from 'maplibre-gl';
import {
  EMPTY_LINE_FC,
  EMPTY_POINT_FC,
  INITIAL_CENTER,
  MAP_ATTRIBUTION_COMPACT,
  MAP_GLYPHS_URL,
  MAP_MAX_BOUNDS,
  buildRegionSymbolLayers,
  buildRegionsGeoJson,
  buildRouteArrowLayer,
  buildShieldSymbolLayer,
  buildShieldsGeoJson,
  canUseWebGL,
  ensurePmtilesProtocol,
  gameToLngLat,
  gtaHeadingToBearing,
  pointsToLineFc,
  prefersReducedMotion,
  ringsToSvgPath,
  sampleRouteArrows,
} from './map-common.js';
import { registerRouteArrowIcons } from './map-icons.js';
import { hasLiveRiderPos } from './ride-store.js';

/**
 * @typedef {import('./client.js').BridgeClient} BridgeClient
 * @typedef {import('./client.js').UiSnapshot} UiSnapshot
 * @typedef {import('./client.js').RoutePoint} RoutePoint
 * @typedef {import('./client.js').RouteDefinition} RouteDefinition
 * @typedef {import('./client.js').BasemapData} BasemapData
 * @typedef {import('./ride-store.js').RideSessionStore} RideSessionStore
 */

const MINIMAP_ZOOM = 14.5;
const SVG_SPAN_M = 760;

/** @returns {import('maplibre-gl').StyleSpecification} */
function buildMinimapStyle() {
  return {
    version: 8,
    glyphs: MAP_GLYPHS_URL,
    sources: {
      leonida: {
        type: 'raster',
        url: 'pmtiles://https://map-tiles.b-cdn.net/assets/gtavi/night_v4.pmtiles',
        tileSize: 256,
        minzoom: 8,
        maxzoom: 16,
      },
      'region-labels': {
        type: 'geojson',
        data: EMPTY_POINT_FC,
      },
      'highway-shields': {
        type: 'geojson',
        data: EMPTY_POINT_FC,
      },
      'ride-trail': {
        type: 'geojson',
        data: EMPTY_LINE_FC,
      },
      'active-route': {
        type: 'geojson',
        data: EMPTY_LINE_FC,
      },
      'next-wp': {
        type: 'geojson',
        data: EMPTY_POINT_FC,
      },
    },
    layers: [
      {
        id: 'bg',
        type: 'background',
        paint: { 'background-color': '#0a0e14' },
      },
      {
        id: 'leonida-tiles',
        type: 'raster',
        source: 'leonida',
        paint: { 'raster-fade-duration': 100 },
      },
      ...buildRegionSymbolLayers('night', { subtle: true }),
      buildShieldSymbolLayer('night', { subtle: true }),
      {
        id: 'active-route-casing',
        type: 'line',
        source: 'active-route',
        layout: { 'line-cap': 'round', 'line-join': 'round' },
        paint: {
          'line-color': '#0a0e14',
          'line-width': 6.5,
          'line-opacity': 0.85,
        },
      },
      {
        id: 'active-route-stroke',
        type: 'line',
        source: 'active-route',
        layout: { 'line-cap': 'round', 'line-join': 'round' },
        paint: {
          'line-color': '#38bdf8',
          'line-width': 3.2,
          'line-opacity': 0.96,
        },
      },
      {
        id: 'ride-trail-casing',
        type: 'line',
        source: 'ride-trail',
        layout: { 'line-cap': 'round', 'line-join': 'round' },
        paint: {
          'line-color': '#0a0e14',
          'line-width': 5.0,
          'line-opacity': 0.65,
        },
      },
      {
        id: 'ride-trail-stroke',
        type: 'line',
        source: 'ride-trail',
        layout: { 'line-cap': 'round', 'line-join': 'round' },
        paint: {
          'line-color': '#e879f9',
          'line-width': 3.0,
          'line-opacity': 0.92,
        },
      },
      buildRouteArrowLayer('active-route-dir-arrows', 'active-route', 'night'),
      {
        id: 'next-wp-halo',
        type: 'circle',
        source: 'next-wp',
        paint: {
          'circle-radius': 7,
          'circle-color': '#0a0e14',
          'circle-stroke-width': 2,
          'circle-stroke-color': '#38bdf8',
        },
      },
      {
        id: 'next-wp-core',
        type: 'circle',
        source: 'next-wp',
        paint: {
          'circle-radius': 3,
          'circle-color': '#f8fafc',
        },
      },
    ],
  };
}

export class GtbRideMinimap extends LitElement {
  static properties = {
    client: { attribute: false },
    store: { attribute: false },
    snapshot: { attribute: false },
    embedded: { type: Boolean },
    mapMode: { state: true },
    basemap: { state: true },
    activeRouteDef: { state: true },
    trail: { state: true },
    hasMapAttribution: { state: true },
  };

  /** @type {import('maplibre-gl').Map | null} */
  #map = null;
  /** @type {ResizeObserver | null} */
  #resizeObserver = null;
  /** @type {RideSessionStore | null} */
  #boundStore = null;
  /** @type {(() => void) | null} */
  #releaseRouteDef = null;
  /** @type {() => void} */
  #onStoreChange;
  #styleReady = false;
  #tileLoaded = false;
  #lastCameraAt = 0;
  /** @type {string} */
  #lastActiveRouteKey = '';
  #overlaysRequested = false;
  /** @type {GeoJSON.FeatureCollection<GeoJSON.Point>} */
  #regionsFc = EMPTY_POINT_FC;
  /** @type {GeoJSON.FeatureCollection<GeoJSON.Point>} */
  #shieldsFc = EMPTY_POINT_FC;

  constructor() {
    super();
    /** @type {BridgeClient | null} */
    this.client = null;
    /** @type {RideSessionStore | null} */
    this.store = null;
    /** @type {UiSnapshot | null} */
    this.snapshot = null;
    this.embedded = false;
    /** @type {'maplibre' | 'svg'} */
    this.mapMode = canUseWebGL() ? 'maplibre' : 'svg';
    /** @type {BasemapData | null} */
    this.basemap = null;
    /** @type {RouteDefinition | null} */
    this.activeRouteDef = null;
    /** @type {RoutePoint[]} */
    this.trail = [];
    this.hasMapAttribution = false;

    this.#onStoreChange = () => {
      this.#pullFromStore();
    };
  }

  createRenderRoot() {
    return this;
  }

  connectedCallback() {
    super.connectedCallback();
    this.#bindStore(this.store);
    if (this.mapMode === 'svg') {
      void this.#loadBasemap();
    } else {
      void this.#loadMapOverlays();
    }
  }

  disconnectedCallback() {
    this.#bindStore(null);
    this.#destroyMap();
    super.disconnectedCallback();
  }

  /** @param {RideSessionStore | null} nextStore */
  #bindStore(nextStore) {
    if (this.#boundStore === nextStore) return;
    this.#releaseRouteDef?.();
    this.#releaseRouteDef = null;
    this.#boundStore?.removeEventListener('change', this.#onStoreChange);
    this.#boundStore = nextStore;
    if (nextStore) {
      nextStore.addEventListener('change', this.#onStoreChange);
      this.#releaseRouteDef = nextStore.retainActiveRouteDef();
      this.#pullFromStore();
    }
  }

  #pullFromStore() {
    if (!this.#boundStore) return;
    if (this.activeRouteDef !== this.#boundStore.activeRouteDef) {
      this.activeRouteDef = this.#boundStore.activeRouteDef;
    }
    if (this.trail !== this.#boundStore.trail) {
      this.trail = this.#boundStore.trail;
    }
  }

  /** @param {Map<string, unknown>} changed */
  updated(changed) {
    if (changed.has('store')) {
      this.#bindStore(this.store);
    }
    if (changed.has('client') && this.client && this.mapMode === 'maplibre') {
      void this.#loadMapOverlays();
    }
    if (this.mapMode === 'maplibre' && !this.#map) {
      this.#initMap();
    }
    if (changed.has('snapshot')) {
      const nextRouteKey = `${this.snapshot?.active_route?.id ?? ''}:${Boolean(this.snapshot?.active_route?.reverse)}`;
      if (nextRouteKey !== this.#lastActiveRouteKey) {
        this.#lastActiveRouteKey = nextRouteKey;
        this.#syncActiveRouteLayer();
      }
      this.#syncMapCamera();
      this.#syncNextWpLayer();
    }
    if (changed.has('activeRouteDef')) {
      this.#syncActiveRouteLayer();
      this.#syncNextWpLayer();
      if (!hasLiveRiderPos(this.snapshot)) {
        this.#syncMapCamera(true);
      }
    }
    if (changed.has('trail')) {
      this.#syncTrailLayer();
    }
  }

  async #loadMapOverlays() {
    if (!this.client || this.#overlaysRequested) return;
    this.#overlaysRequested = true;
    const [regionsRes, shieldsRes] = await Promise.allSettled([
      this.client.getMapRegions(),
      this.client.getMapShields(),
    ]);
    if (regionsRes.status === 'fulfilled') {
      this.#regionsFc = buildRegionsGeoJson(regionsRes.value);
      this.#syncRegionsLayer();
    }
    if (shieldsRes.status === 'fulfilled') {
      this.#shieldsFc = buildShieldsGeoJson(shieldsRes.value);
      this.#syncShieldsLayer();
    }
    this.hasMapAttribution =
      this.#regionsFc.features.length > 0 || this.#shieldsFc.features.length > 0;
  }

  #syncRegionsLayer() {
    if (!this.#map || !this.#styleReady) return;
    const src = this.#map.getSource('region-labels');
    if (src && 'setData' in src && typeof src.setData === 'function') {
      src.setData(this.#regionsFc);
    }
  }

  #syncShieldsLayer() {
    if (!this.#map || !this.#styleReady) return;
    const src = this.#map.getSource('highway-shields');
    if (src && 'setData' in src && typeof src.setData === 'function') {
      src.setData(this.#shieldsFc);
    }
  }

  async #loadBasemap() {
    if (!this.client || this.basemap) return;
    try {
      const cfg = await this.client.getMapConfig();
      if (!cfg?.has_basemap) return;
      const data = await this.client.getBasemap();
      if (data?.bounds) {
        this.basemap = data;
      }
    } catch {
      // Grid fallback remains active without basemap file.
    }
  }

  #activateSvgFallback() {
    if (this.mapMode === 'svg') return;
    this.#destroyMap();
    this.mapMode = 'svg';
    void this.#loadBasemap();
  }

  #initMap() {
    const container = this.querySelector('.minimap-maplibre-host');
    if (!(container instanceof HTMLElement)) return;
    try {
      ensurePmtilesProtocol();
      const hasRider = hasLiveRiderPos(this.snapshot);
      const center = hasRider
        ? gameToLngLat(
            /** @type {number} */ (this.snapshot?.pos_x),
            /** @type {number} */ (this.snapshot?.pos_y),
          )
        : INITIAL_CENTER;
      const bearing = gtaHeadingToBearing(this.snapshot?.heading_rad ?? 0);

      const map = new maplibregl.Map({
        container,
        style: buildMinimapStyle(),
        center,
        zoom: hasRider ? MINIMAP_ZOOM : 11,
        bearing,
        minZoom: 8,
        maxZoom: 16,
        maxBounds: MAP_MAX_BOUNDS,
        interactive: false,
        attributionControl: false,
      });

      map.on('style.load', () => {
        this.#styleReady = true;
        registerRouteArrowIcons(map);
        this.#syncRegionsLayer();
        this.#syncShieldsLayer();
        this.#syncTrailLayer();
        this.#syncActiveRouteLayer();
        this.#syncNextWpLayer();
        this.#syncMapCamera(true);
      });

      map.on('sourcedata', (ev) => {
        if (ev.sourceId === 'leonida' && ev.isSourceLoaded) {
          this.#tileLoaded = true;
        }
      });

      map.on('error', (ev) => {
        const errMsg = String(ev?.error?.message ?? '');
        if (
          !this.#tileLoaded ||
          /webgl|gpu|context|pmtiles|failed to fetch|network/i.test(errMsg)
        ) {
          this.#activateSvgFallback();
        }
      });

      map.on('load', () => {
        map.resize();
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

  #destroyMap() {
    this.#resizeObserver?.disconnect();
    this.#resizeObserver = null;
    this.#styleReady = false;
    this.#tileLoaded = false;
    if (this.#map) {
      try {
        this.#map.remove();
      } catch {
        // Ignore lost WebGL context errors during teardown.
      }
      this.#map = null;
    }
  }

  /** @param {boolean} [immediate] */
  #syncMapCamera(immediate = false) {
    if (!this.#map || !this.#styleReady) return;
    const now = performance.now();
    if (!immediate && now - this.#lastCameraAt < 90) return;
    this.#lastCameraAt = now;

    if (hasLiveRiderPos(this.snapshot)) {
      const center = gameToLngLat(
        /** @type {number} */ (this.snapshot?.pos_x),
        /** @type {number} */ (this.snapshot?.pos_y),
      );
      const bearing = gtaHeadingToBearing(this.snapshot?.heading_rad ?? 0);
      this.#map.easeTo({
        center,
        bearing,
        zoom: MINIMAP_ZOOM,
        duration: immediate || prefersReducedMotion() ? 0 : 120,
        easing: (t) => t,
      });
      return;
    }

    // If waiting for game, fit active route bounds cleanly so the full route is visible offline.
    const geom = this.#activeGeometry();
    const fitPts = geom.length >= 2 ? geom : (this.activeRouteDef?.waypoints ?? []);
    if (fitPts.length >= 2 && immediate) {
      let minX = Number.POSITIVE_INFINITY;
      let maxX = Number.NEGATIVE_INFINITY;
      let minY = Number.POSITIVE_INFINITY;
      let maxY = Number.NEGATIVE_INFINITY;
      for (const p of fitPts) {
        if (p.x < minX) minX = p.x;
        if (p.x > maxX) maxX = p.x;
        if (p.y < minY) minY = p.y;
        if (p.y > maxY) maxY = p.y;
      }
      if (Number.isFinite(minX)) {
        if (maxX - minX < 20 && maxY - minY < 20) {
          this.#map.jumpTo({
            center: gameToLngLat(minX, minY),
            zoom: 13,
            bearing: 0,
          });
        } else {
          this.#map.fitBounds([gameToLngLat(minX, minY), gameToLngLat(maxX, maxY)], {
            padding: { top: 40, bottom: 56, left: 32, right: 32 },
            maxZoom: 14,
            bearing: 0,
            duration: 0,
          });
        }
        return;
      }
    }
    const firstPt = fitPts[0];
    if (firstPt && immediate) {
      this.#map.jumpTo({
        center: gameToLngLat(firstPt.x, firstPt.y),
        zoom: 12.5,
        bearing: 0,
      });
    }
  }

  #syncTrailLayer() {
    if (!this.#map || !this.#styleReady) return;
    const src = this.#map.getSource('ride-trail');
    if (src && 'setData' in src && typeof src.setData === 'function') {
      src.setData(pointsToLineFc(this.trail));
    }
  }

  #activeGeometry() {
    const def = this.activeRouteDef;
    if (!def || def.geometry.length < 2) return [];
    const reverse = this.snapshot?.active_route?.reverse ?? def.reverse;
    return reverse ? [...def.geometry].reverse() : def.geometry;
  }

  #nextTargetWaypoint() {
    const active = this.snapshot?.active_route;
    const def = this.activeRouteDef;
    if (!active || active.finished || !def || def.waypoints.length === 0) return null;
    const wps = active.reverse ? [...def.waypoints].reverse() : def.waypoints;
    const idx = Math.max(0, Math.min(wps.length - 1, active.current_wp ?? 0));
    return wps[idx] ?? null;
  }

  #syncActiveRouteLayer() {
    if (!this.#map || !this.#styleReady) return;
    const src = this.#map.getSource('active-route');
    if (src && 'setData' in src && typeof src.setData === 'function') {
      src.setData(pointsToLineFc(this.#activeGeometry()));
    }
  }

  #syncNextWpLayer() {
    if (!this.#map || !this.#styleReady) return;
    const src = this.#map.getSource('next-wp');
    if (!src || !('setData' in src) || typeof src.setData !== 'function') return;
    const wp = this.#nextTargetWaypoint();
    if (!wp) {
      src.setData(EMPTY_POINT_FC);
      return;
    }
    /** @type {GeoJSON.FeatureCollection<GeoJSON.Point>} */
    const fc = {
      type: 'FeatureCollection',
      features: [
        {
          type: 'Feature',
          properties: {},
          geometry: {
            type: 'Point',
            coordinates: gameToLngLat(wp.x, wp.y),
          },
        },
      ],
    };
    src.setData(fc);
  }

  #renderSvgFallback() {
    const hasRider = hasLiveRiderPos(this.snapshot);
    const geom = this.#activeGeometry();
    const nextWp = this.#nextTargetWaypoint();
    const offlineFitRoute = !hasRider && geom.length >= 2;
    let rx = -3000;
    let ry = 0;
    let viewW = SVG_SPAN_M * 2.4;
    let viewH = SVG_SPAN_M;
    let vx = rx - viewW * 0.5;
    let vy = -ry - viewH * 0.5;

    if (hasRider) {
      rx = /** @type {number} */ (this.snapshot?.pos_x);
      ry = /** @type {number} */ (this.snapshot?.pos_y);
      vx = rx - viewW * 0.5;
      vy = -ry - viewH * 0.5;
    } else if (offlineFitRoute) {
      let minX = Number.POSITIVE_INFINITY;
      let maxX = Number.NEGATIVE_INFINITY;
      let minY = Number.POSITIVE_INFINITY;
      let maxY = Number.NEGATIVE_INFINITY;
      for (const p of geom) {
        if (p.x < minX) minX = p.x;
        if (p.x > maxX) maxX = p.x;
        if (p.y < minY) minY = p.y;
        if (p.y > maxY) maxY = p.y;
      }
      const pad = Math.max(180, Math.max(maxX - minX, maxY - minY) * 0.2);
      viewW = Math.max(600, maxX - minX + pad * 2);
      viewH = Math.max(360, maxY - minY + pad * 2);
      rx = (minX + maxX) * 0.5;
      ry = (minY + maxY) * 0.5;
      vx = rx - viewW * 0.5;
      vy = -ry - viewH * 0.5;
    } else if (geom[0]) {
      rx = geom[0].x;
      ry = geom[0].y;
      vx = rx - viewW * 0.5;
      vy = -ry - viewH * 0.5;
    }

    const bearing = hasRider ? gtaHeadingToBearing(this.snapshot?.heading_rad ?? 0) : 0;
    const svgRot = -bearing;
    const arrowSpacing = Math.max(80, Math.max(viewW, viewH) / 7);
    const arrowArm = Math.max(7, Math.max(viewW, viewH) * 0.0085);
    const routeArrows = sampleRouteArrows(geom, arrowSpacing, 32);
    const routeStrokeW = Math.max(9, Math.max(viewW, viewH) * 0.006);
    const routeCasingW = routeStrokeW * 1.9;

    const gridStep = Math.max(200, Math.round(Math.max(viewW, viewH) / 8 / 100) * 100);
    const gxStart = Math.floor((vx - viewW) / gridStep) * gridStep;
    const gxEnd = vx + viewW * 2;
    const gyStart = Math.floor((vy - viewH) / gridStep) * gridStep;
    const gyEnd = vy + viewH * 2;
    /** @type {number[]} */
    const gridXs = [];
    for (let x = gxStart; x <= gxEnd; x += gridStep) gridXs.push(x);
    /** @type {number[]} */
    const gridYs = [];
    for (let y = gyStart; y <= gyEnd; y += gridStep) gridYs.push(y);

    const trailPts = this.trail.map((p) => `${p.x.toFixed(1)},${(-p.y).toFixed(1)}`).join(' ');
    const routePts = geom.map((p) => `${p.x.toFixed(1)},${(-p.y).toFixed(1)}`).join(' ');
    const landRegions = (this.basemap?.land_regions ?? []).filter((r) => r.level === 'state');
    const waterBodies = this.basemap?.water ?? [];

    return html`
      <svg
        class="minimap-svg-fallback"
        data-testid="ride-minimap-svg"
        data-svg-rotation=${svgRot.toFixed(1)}
        viewBox="${vx.toFixed(0)} ${vy.toFixed(0)} ${viewW.toFixed(0)} ${viewH.toFixed(0)}"
        preserveAspectRatio=${offlineFitRoute ? 'xMidYMid meet' : 'xMidYMid slice'}
        role="img"
        aria-label="Egocentric heading-up ride minimap"
      >
        <g transform="rotate(${svgRot.toFixed(1)}, ${rx.toFixed(1)}, ${(-ry).toFixed(1)})">
          ${gridXs.map(
            (x) =>
              svg`<line x1=${x} y1=${gyStart} x2=${x} y2=${gyEnd} stroke="rgba(148,163,184,0.08)" stroke-width=${(routeStrokeW * 0.22).toFixed(1)} />`,
          )}
          ${gridYs.map(
            (y) =>
              svg`<line x1=${gxStart} y1=${y} x2=${gxEnd} y2=${y} stroke="rgba(148,163,184,0.08)" stroke-width=${(routeStrokeW * 0.22).toFixed(1)} />`,
          )}
          ${landRegions.map(
            (reg) =>
              svg`<path d=${ringsToSvgPath(reg.rings)} fill="#141b25" stroke="#283446" stroke-width="4" />`,
          )}
          ${waterBodies.map(
            (w) =>
              svg`<path d=${ringsToSvgPath(w.rings)} fill="#0b1724" stroke="#182b40" stroke-width="3" />`,
          )}
          ${
            geom.length >= 2
              ? svg`
                  <polyline
                    class="svg-minimap-active-route"
                    data-testid="svg-minimap-active-route"
                    points=${routePts}
                    fill="none"
                    stroke="#0a0e14"
                    stroke-width=${routeCasingW.toFixed(1)}
                    stroke-linecap="round"
                    stroke-linejoin="round"
                  />
                  <polyline
                    data-testid="svg-minimap-active-route-stroke"
                    points=${routePts}
                    fill="none"
                    stroke="#38bdf8"
                    stroke-width=${routeStrokeW.toFixed(1)}
                    stroke-linecap="round"
                    stroke-linejoin="round"
                  />
                `
              : null
          }
          ${
            this.trail.length >= 2
              ? svg`
                  <polyline
                    points=${trailPts}
                    fill="none"
                    stroke="#0a0e14"
                    stroke-width=${(routeStrokeW * 1.3).toFixed(1)}
                    stroke-opacity="0.65"
                    stroke-linecap="round"
                    stroke-linejoin="round"
                  />
                  <polyline
                    class="svg-minimap-ride-trail"
                    data-testid="svg-minimap-ride-trail"
                    points=${trailPts}
                    fill="none"
                    stroke="#e879f9"
                    stroke-width=${(routeStrokeW * 0.85).toFixed(1)}
                    stroke-opacity="0.92"
                    stroke-linecap="round"
                    stroke-linejoin="round"
                  />
                `
              : null
          }
          ${
            geom.length >= 2
              ? svg`
                  <g class="svg-route-arrows" data-testid="svg-minimap-route-arrows" style="pointer-events: none;" opacity="0.78">
                    ${routeArrows.map(
                      (a) => svg`
                        <path
                          transform="translate(${a.x.toFixed(1)}, ${(-a.y).toFixed(1)}) rotate(${a.angleDeg.toFixed(1)})"
                          d="M ${(-arrowArm).toFixed(1)} ${(-arrowArm * 0.9).toFixed(1)} L ${(arrowArm * 0.55).toFixed(1)} 0 L ${(-arrowArm).toFixed(1)} ${(arrowArm * 0.9).toFixed(1)}"
                          fill="none"
                          stroke="#f8fafc"
                          stroke-width=${(arrowArm * 0.34).toFixed(1)}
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
            nextWp
              ? svg`
                  <circle
                    cx=${nextWp.x.toFixed(1)}
                    cy=${(-nextWp.y).toFixed(1)}
                    r=${(routeStrokeW * 1.75).toFixed(1)}
                    fill="#0a0e14"
                    stroke="#38bdf8"
                    stroke-width=${(routeStrokeW * 0.55).toFixed(1)}
                  />
                  <circle
                    cx=${nextWp.x.toFixed(1)}
                    cy=${(-nextWp.y).toFixed(1)}
                    r=${(routeStrokeW * 0.65).toFixed(1)}
                    fill="#f8fafc"
                  />
                `
              : null
          }
        </g>
      </svg>
    `;
  }

  render() {
    const activeRoute = this.snapshot?.active_route ?? null;
    const hasRider = hasLiveRiderPos(this.snapshot);
    const bearing = gtaHeadingToBearing(this.snapshot?.heading_rad ?? 0);

    return html`
      <section
        class="${this.embedded ? 'ride-minimap-embedded' : 'ride-minimap-strip'}"
        data-testid="ride-minimap"
        data-bearing=${bearing.toFixed(1)}
        aria-label="Egocentric follow-cam minimap"
      >
        <div class="${this.embedded ? 'ride-minimap-canvas' : 'ride-minimap-lcd'}">
          ${
            this.mapMode === 'maplibre'
              ? html`<div class="minimap-maplibre-host" data-testid="ride-minimap-maplibre"></div>`
              : this.#renderSvgFallback()
          }
          ${
            hasRider
              ? html`
                  <div class="minimap-chevron" aria-hidden="true" title="Rider heading (up)">
                    <svg viewBox="0 0 24 24" width="24" height="24">
                      <polygon
                        points="12,2 20,20 12,15.5 4,20"
                        fill="#f8fafc"
                        stroke="#0b0f16"
                        stroke-width="2.2"
                        stroke-linejoin="round"
                      />
                    </svg>
                  </div>
                `
              : null
          }
          <span class="chart-tag chart-tag-tl">
            HEADING UP${activeRoute ? ` · ${activeRoute.name.toUpperCase()}` : ''}
          </span>
          ${
            hasRider
              ? html`<span class="chart-tag chart-tag-tr">${Math.round(bearing)}°</span>`
              : null
          }
          ${
            this.mapMode === 'maplibre' && this.hasMapAttribution
              ? html`<span class="minimap-attribution" data-testid="minimap-attribution">${MAP_ATTRIBUTION_COMPACT}</span>`
              : null
          }
        </div>
      </section>
    `;
  }
}

customElements.define('gtb-ride-minimap', GtbRideMinimap);
