import { LitElement, html } from 'lit';
import * as maplibregl from 'maplibre-gl';
import {
  EMPTY_LINE_FC,
  EMPTY_POINT_FC,
  INITIAL_CENTER,
  MAP_ATTRIBUTION_COMPACT,
  MAP_GLYPHS_URL,
  MAP_MAX_BOUNDS,
  buildLandmarkLayers,
  buildLandmarksGeoJson,
  buildRegionSymbolLayers,
  buildRegionsGeoJson,
  buildRouteArrowLayer,
  buildShieldSymbolLayer,
  buildShieldsGeoJson,
  ensurePmtilesProtocol,
  gameToLngLat,
  gtaHeadingToBearing,
  isWebGLAvailable,
  pointsToLineFc,
  prefersReducedMotion,
} from './map-common.js';
import {
  DOWNHILL_ARROW_ICON_ID,
  hazardIconId,
  registerBikeOverlayIcons,
  registerHighwayShieldIcons,
  registerMapPoiIcons,
  registerRouteArrowIcons,
} from './map-icons.js';
import { hasLiveRiderPos } from './ride-store.js';
import { BIKE_COLORS, buildBikeGeoJson, buildHazardsGeoJson } from './route-model.js';

/**
 * @typedef {import('./client.js').BridgeClient} BridgeClient
 * @typedef {import('./client.js').UiSnapshot} UiSnapshot
 * @typedef {import('./client.js').RoutePoint} RoutePoint
 * @typedef {import('./client.js').RouteDefinition} RouteDefinition
 * @typedef {import('./ride-store.js').RideSessionStore} RideSessionStore
 */

const MINIMAP_ZOOM = 14.5;
const MINIMAP_MIN_ZOOM = 8;
const MINIMAP_MAX_ZOOM = 16;
const MINIMAP_ZOOM_STEP = 0.75;
const MINIMAP_THEME = /** @type {'night' | 'day'} */ ('night');
const BIKE_OVERLAY_MIN_ZOOM = 12.5;

/**
 * Subtle cycling infrastructure and major hazard layers kept strictly beneath route and trail strokes.
 * @param {'night' | 'day'} theme
 * @returns {Array<import('maplibre-gl').LineLayerSpecification | import('maplibre-gl').SymbolLayerSpecification>}
 */
function buildMinimapBikeLayers(theme) {
  const bikeColors = BIKE_COLORS[theme];
  const arrowHaloColor = theme === 'day' ? 'rgba(244, 241, 234, 0.85)' : 'rgba(10, 14, 20, 0.85)';
  return [
    {
      id: 'bike-lane-left',
      type: 'line',
      source: 'bike-infra',
      minzoom: BIKE_OVERLAY_MIN_ZOOM,
      filter: ['==', ['get', 'kind'], 'bike_lane'],
      layout: { 'line-cap': 'round', 'line-join': 'round' },
      paint: {
        'line-color': bikeColors.primary,
        'line-width': ['interpolate', ['linear'], ['zoom'], 12.5, 1.0, 14.5, 1.35, 16, 1.75],
        'line-offset': ['interpolate', ['linear'], ['zoom'], 12.5, -1.9, 14.5, -2.8, 16, -3.7],
        'line-opacity': 0.56,
      },
    },
    {
      id: 'bike-lane-right',
      type: 'line',
      source: 'bike-infra',
      minzoom: BIKE_OVERLAY_MIN_ZOOM,
      filter: ['==', ['get', 'kind'], 'bike_lane'],
      layout: { 'line-cap': 'round', 'line-join': 'round' },
      paint: {
        'line-color': bikeColors.primary,
        'line-width': ['interpolate', ['linear'], ['zoom'], 12.5, 1.0, 14.5, 1.35, 16, 1.75],
        'line-offset': ['interpolate', ['linear'], ['zoom'], 12.5, 1.9, 14.5, 2.8, 16, 3.7],
        'line-opacity': 0.56,
      },
    },
    {
      id: 'bike-paved-path',
      type: 'line',
      source: 'bike-infra',
      minzoom: BIKE_OVERLAY_MIN_ZOOM,
      filter: ['==', ['get', 'kind'], 'paved_path'],
      layout: { 'line-cap': 'round', 'line-join': 'round' },
      paint: {
        'line-color': bikeColors.primary,
        'line-width': ['interpolate', ['linear'], ['zoom'], 12.5, 1.5, 14.5, 2.1, 16, 2.7],
        'line-opacity': 0.6,
      },
    },
    {
      id: 'bike-unpaved-trail',
      type: 'line',
      source: 'bike-infra',
      minzoom: BIKE_OVERLAY_MIN_ZOOM,
      filter: ['==', ['get', 'kind'], 'unpaved_trail'],
      layout: { 'line-cap': 'butt', 'line-join': 'round' },
      paint: {
        'line-color': bikeColors.primary,
        'line-width': ['interpolate', ['linear'], ['zoom'], 12.5, 1.5, 14.5, 2.1, 16, 2.7],
        'line-dasharray': [2.2, 1.8],
        'line-opacity': 0.6,
      },
    },
    {
      id: 'bike-downhill-line',
      type: 'line',
      source: 'bike-downhill',
      minzoom: BIKE_OVERLAY_MIN_ZOOM,
      layout: { 'line-cap': 'round', 'line-join': 'round' },
      paint: {
        'line-color': bikeColors.downhill,
        'line-width': ['interpolate', ['linear'], ['zoom'], 12.5, 1.9, 14.5, 2.5, 16, 3.2],
        'line-opacity': 0.65,
      },
    },
    {
      id: 'bike-downhill-arrows',
      type: 'symbol',
      source: 'bike-downhill',
      minzoom: BIKE_OVERLAY_MIN_ZOOM,
      layout: {
        'symbol-placement': 'line',
        'symbol-spacing': 72,
        'icon-image': DOWNHILL_ARROW_ICON_ID,
        'icon-size': ['interpolate', ['linear'], ['zoom'], 12.5, 0.52, 14.5, 0.68, 16, 0.8],
        'icon-rotation-alignment': 'map',
        'icon-pitch-alignment': 'map',
        'icon-keep-upright': false,
        'icon-allow-overlap': false,
        'icon-ignore-placement': true,
      },
      paint: {
        'icon-color': bikeColors.downhill,
        'icon-halo-color': arrowHaloColor,
        'icon-halo-width': 1.0,
        'icon-opacity': 0.82,
      },
    },
    {
      id: 'road-hazards-major',
      type: 'symbol',
      source: 'road-hazards',
      minzoom: BIKE_OVERLAY_MIN_ZOOM,
      filter: ['==', ['get', 'major'], true],
      layout: {
        'icon-image': [
          'match',
          ['get', 'kind'],
          'derelict_span',
          hazardIconId('derelict_span'),
          'drawbridge',
          hazardIconId('drawbridge'),
          hazardIconId('stunt_jump'),
        ],
        'icon-size': ['interpolate', ['linear'], ['zoom'], 12.5, 0.62, 14.5, 0.74, 16, 0.86],
        'icon-padding': 2,
        'icon-allow-overlap': false,
      },
      paint: {
        'icon-opacity': 0.85,
      },
    },
  ];
}

/**
 * @param {'night' | 'day'} [theme]
 * @returns {import('maplibre-gl').StyleSpecification}
 */
function buildMinimapStyle(theme = MINIMAP_THEME) {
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
      'bike-infra': {
        type: 'geojson',
        data: EMPTY_LINE_FC,
      },
      'bike-downhill': {
        type: 'geojson',
        data: EMPTY_LINE_FC,
      },
      'road-hazards': {
        type: 'geojson',
        data: EMPTY_POINT_FC,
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
      ...buildMinimapBikeLayers(theme),
      ...buildRegionSymbolLayers(theme, { subtle: true }),
      buildShieldSymbolLayer(theme, { subtle: true }),
      ...buildLandmarkLayers(theme, { subtle: true, visible: true, includeSelection: false }),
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
      buildRouteArrowLayer('active-route-dir-arrows', 'active-route', theme),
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
    webglUnavailable: { state: true },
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
  #lastCameraAt = 0;
  /** @type {number | null} */
  #cameraFlushTimer = null;
  #userZoom = MINIMAP_ZOOM;
  /** @type {string} */
  #lastActiveRouteKey = '';
  #overlaysRequested = false;
  #bikeOverlayRequested = false;
  /** @type {GeoJSON.FeatureCollection<GeoJSON.Point>} */
  #regionsFc = EMPTY_POINT_FC;
  /** @type {GeoJSON.FeatureCollection<GeoJSON.Point>} */
  #shieldsFc = EMPTY_POINT_FC;
  /** @type {GeoJSON.FeatureCollection<GeoJSON.Point>} */
  #landmarksFc = EMPTY_POINT_FC;
  /** @type {GeoJSON.FeatureCollection<GeoJSON.LineString>} */
  #bikeLinesFc = EMPTY_LINE_FC;
  /** @type {GeoJSON.FeatureCollection<GeoJSON.LineString>} */
  #bikeDownhillFc = EMPTY_LINE_FC;
  /** @type {GeoJSON.FeatureCollection<GeoJSON.Point>} */
  #hazardsFc = EMPTY_POINT_FC;

  constructor() {
    super();
    /** @type {BridgeClient | null} */
    this.client = null;
    /** @type {RideSessionStore | null} */
    this.store = null;
    /** @type {UiSnapshot | null} */
    this.snapshot = null;
    this.embedded = false;
    this.webglUnavailable = !isWebGLAvailable();
    /** @type {RouteDefinition | null} */
    this.activeRouteDef = null;
    /** @type {RoutePoint[]} */
    this.trail = [];
    this.hasMapAttribution = false;

    this.#onStoreChange = () => {
      this.#pullFromStore();
    };
  }

  /** @returns {import('maplibre-gl').Map | null} */
  get mapInstance() {
    return this.#map;
  }

  createRenderRoot() {
    return this;
  }

  connectedCallback() {
    super.connectedCallback();
    this.#bindStore(this.store);
    if (!this.webglUnavailable) {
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
    if (changed.has('client') && this.client && !this.webglUnavailable) {
      void this.#loadMapOverlays();
    }
    if (!this.webglUnavailable && !this.#map) {
      this.#initMap();
    }
    if (changed.has('client') && this.client && this.#map && !this.webglUnavailable) {
      void this.#loadBikeOverlay();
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
    const [regionsRes, shieldsRes, landmarksRes] = await Promise.allSettled([
      this.client.getMapRegions(),
      this.client.getMapShields(),
      this.client.getMapLandmarks(),
    ]);
    if (regionsRes.status === 'fulfilled') {
      this.#regionsFc = buildRegionsGeoJson(regionsRes.value);
      this.#syncRegionsLayer();
    }
    if (shieldsRes.status === 'fulfilled') {
      this.#shieldsFc = buildShieldsGeoJson(shieldsRes.value);
      this.#syncShieldsLayer();
    }
    if (landmarksRes.status === 'fulfilled') {
      this.#landmarksFc = buildLandmarksGeoJson(landmarksRes.value);
      this.#syncLandmarksLayer();
    }
    this.hasMapAttribution =
      this.#regionsFc.features.length > 0 ||
      this.#shieldsFc.features.length > 0 ||
      this.#landmarksFc.features.length > 0;
  }

  async #loadBikeOverlay() {
    if (!this.client || !this.#map || this.#bikeOverlayRequested) return;
    this.#bikeOverlayRequested = true;
    try {
      const cfg = await this.client.getMapConfig();
      if (!this.#map || cfg?.has_bike_meta !== true) return;
      const roadsPayload = await this.client.getMapRoads();
      if (!this.#map) return;
      const bikeGeo = buildBikeGeoJson(roadsPayload);
      const hazardsGeo = buildHazardsGeoJson(roadsPayload);
      const majorHazards = hazardsGeo.features.filter((f) => f.properties?.major === true);
      this.#bikeLinesFc = bikeGeo.lines;
      this.#bikeDownhillFc = bikeGeo.downhill;
      this.#hazardsFc =
        majorHazards.length > 0
          ? { type: 'FeatureCollection', features: majorHazards }
          : EMPTY_POINT_FC;
      this.#syncBikeLayers();
      this.#syncHazardsLayer();
    } catch {
      // Absorb offline/404/network errors cleanly so the minimap remains functional.
    }
  }

  #syncBikeLayers() {
    if (!this.#map || !this.#styleReady) return;
    if (this.#bikeLinesFc.features.length > 0) {
      const linesSrc = this.#map.getSource('bike-infra');
      if (linesSrc && 'setData' in linesSrc && typeof linesSrc.setData === 'function') {
        linesSrc.setData(this.#bikeLinesFc);
      }
    }
    if (this.#bikeDownhillFc.features.length > 0) {
      const downhillSrc = this.#map.getSource('bike-downhill');
      if (downhillSrc && 'setData' in downhillSrc && typeof downhillSrc.setData === 'function') {
        downhillSrc.setData(this.#bikeDownhillFc);
      }
    }
  }

  #syncHazardsLayer() {
    if (!this.#map || !this.#styleReady) return;
    if (this.#hazardsFc.features.length === 0) return;
    const src = this.#map.getSource('road-hazards');
    if (src && 'setData' in src && typeof src.setData === 'function') {
      src.setData(this.#hazardsFc);
    }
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

  #syncLandmarksLayer() {
    if (!this.#map || !this.#styleReady) return;
    const src = this.#map.getSource('scenic-landmarks');
    if (src && 'setData' in src && typeof src.setData === 'function') {
      src.setData(this.#landmarksFc);
    }
  }

  #markWebGLUnavailable() {
    this.#destroyMap();
    this.webglUnavailable = true;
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
        zoom: hasRider ? this.#userZoom : 11,
        bearing,
        minZoom: MINIMAP_MIN_ZOOM,
        maxZoom: MINIMAP_MAX_ZOOM,
        maxBounds: MAP_MAX_BOUNDS,
        interactive: false,
        attributionControl: false,
      });

      map.on('style.load', () => {
        this.#styleReady = true;
        registerMapPoiIcons(map);
        registerRouteArrowIcons(map);
        registerHighwayShieldIcons(map, MINIMAP_THEME);
        registerBikeOverlayIcons(map);
        this.#syncBikeLayers();
        this.#syncHazardsLayer();
        this.#syncRegionsLayer();
        this.#syncShieldsLayer();
        this.#syncLandmarksLayer();
        this.#syncTrailLayer();
        this.#syncActiveRouteLayer();
        this.#syncNextWpLayer();
        this.#syncMapCamera(true);
      });

      map.on('error', (ev) => {
        const errMsg = String(ev?.error?.message ?? '');
        if (
          /webgl.*(context|unavailable|not supported|create)|failed to initialize webgl/i.test(
            errMsg,
          )
        ) {
          this.#markWebGLUnavailable();
        }
        // Absorb remote PMTiles/network fetch errors so GeoJSON layers stay rendered offline.
      });

      map.on('load', () => {
        map.resize();
      });

      this.#map = map;
      void this.#loadBikeOverlay();

      if (typeof ResizeObserver !== 'undefined') {
        this.#resizeObserver?.disconnect();
        this.#resizeObserver = new ResizeObserver(() => {
          this.#map?.resize();
        });
        this.#resizeObserver.observe(container);
      }
    } catch {
      this.#markWebGLUnavailable();
    }
  }

  #destroyMap() {
    if (this.#cameraFlushTimer !== null) {
      window.clearTimeout(this.#cameraFlushTimer);
      this.#cameraFlushTimer = null;
    }
    this.#resizeObserver?.disconnect();
    this.#resizeObserver = null;
    this.#styleReady = false;
    if (this.#map) {
      try {
        this.#map.remove();
      } catch {
        // Ignore lost WebGL context errors during teardown.
      }
      this.#map = null;
    }
  }

  /** @param {number} delta */
  #adjustZoom(delta) {
    const base =
      !hasLiveRiderPos(this.snapshot) && this.#map ? this.#map.getZoom() : this.#userZoom;
    const next = Math.max(
      MINIMAP_MIN_ZOOM,
      Math.min(MINIMAP_MAX_ZOOM, Number((base + delta).toFixed(2))),
    );
    if (next === this.#userZoom && (!this.#map || Math.abs(this.#map.getZoom() - next) < 0.01)) {
      return;
    }
    this.#userZoom = next;
    if (this.#map && this.#styleReady) {
      this.#map.easeTo({
        zoom: next,
        duration: prefersReducedMotion() ? 0 : 120,
      });
    }
    this.requestUpdate();
  }

  /** @param {boolean} [immediate] */
  #syncMapCamera(immediate = false) {
    if (!this.#map || !this.#styleReady) return;
    const now = performance.now();
    const elapsed = now - this.#lastCameraAt;
    if (!immediate && elapsed < 90) {
      if (this.#cameraFlushTimer === null) {
        this.#cameraFlushTimer = window.setTimeout(
          () => {
            this.#cameraFlushTimer = null;
            this.#syncMapCamera(false);
          },
          Math.max(1, Math.ceil(90 - elapsed)),
        );
      }
      return;
    }
    if (this.#cameraFlushTimer !== null) {
      window.clearTimeout(this.#cameraFlushTimer);
      this.#cameraFlushTimer = null;
    }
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
        zoom: this.#userZoom,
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

  render() {
    const activeRoute = this.snapshot?.active_route ?? null;
    const hasRider = hasLiveRiderPos(this.snapshot);
    const bearing = gtaHeadingToBearing(this.snapshot?.heading_rad ?? 0);
    const atMaxZoom = this.#userZoom >= MINIMAP_MAX_ZOOM;
    const atMinZoom = this.#userZoom <= MINIMAP_MIN_ZOOM;

    return html`
      <section
        class="${this.embedded ? 'ride-minimap-embedded' : 'ride-minimap-strip'}"
        data-testid="ride-minimap"
        data-bearing=${bearing.toFixed(1)}
        data-zoom=${this.#userZoom.toFixed(2)}
        aria-label="Egocentric follow-cam minimap"
      >
        <div class="${this.embedded ? 'ride-minimap-canvas' : 'ride-minimap-lcd'}">
          ${
            this.webglUnavailable
              ? html`
                  <div
                    class="map-webgl-notice"
                    data-testid="minimap-webgl-notice"
                    role="status"
                  >
                    WebGL is required to display the map.
                  </div>
                `
              : html`<div class="minimap-maplibre-host" data-testid="ride-minimap-maplibre"></div>`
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
            !this.webglUnavailable && this.hasMapAttribution
              ? html`<span class="minimap-attribution" data-testid="minimap-attribution">${MAP_ATTRIBUTION_COMPACT}</span>`
              : null
          }
          <div class="minimap-zoom-controls" role="group" aria-label="Minimap zoom controls">
            <button
              type="button"
              class="minimap-zoom-btn"
              data-testid="btn-minimap-zoom-in"
              aria-label="Zoom in minimap"
              ?disabled=${atMaxZoom}
              @click=${(/** @type {Event} */ e) => {
                e.stopPropagation();
                this.#adjustZoom(MINIMAP_ZOOM_STEP);
              }}
            >
              <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
                <path d="M8 3.5v9M3.5 8h9" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" />
              </svg>
            </button>
            <button
              type="button"
              class="minimap-zoom-btn"
              data-testid="btn-minimap-zoom-out"
              aria-label="Zoom out minimap"
              ?disabled=${atMinZoom}
              @click=${(/** @type {Event} */ e) => {
                e.stopPropagation();
                this.#adjustZoom(-MINIMAP_ZOOM_STEP);
              }}
            >
              <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
                <path d="M3.5 8h9" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" />
              </svg>
            </button>
          </div>
        </div>
      </section>
    `;
  }
}

customElements.define('gtb-ride-minimap', GtbRideMinimap);
