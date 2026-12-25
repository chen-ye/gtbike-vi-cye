import { LitElement, html, svg } from 'lit';
import {
  LANDMARK_COLOR_KEY,
  MAP_ATTRIBUTION_TEXT,
  canUseWebGL,
  gameToLngLat,
  landmarkCategoryLabel,
  lngLatToGame,
  normalizeLandmarkScreenshotUrl,
} from './map-common.js';
import { landmarkIconId, renderPoiIconSvg } from './map-icons.js';
import {
  formatRoutesHash,
  mapCameraToSvgView,
  parseRoutesHashParams,
  svgViewToMapCamera,
} from './map-url-state.js';
import { resolveRiderMarkerPos } from './ride-store.js';
import {
  IDLE,
  SHAPE_DRAG_THRESHOLD_PX,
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
  DEFAULT_ROUTING_OPTIONS,
  DRAFT_STORAGE_KEY,
  EMPTY_DRAFT,
  EMPTY_DRAFT_HISTORY,
  HIGHWAY_PRESETS,
  anchorGeomIndices,
  appendControlPoint,
  clampZoomWindow,
  deriveRouteView,
  derivedSnapFromSavedRoute,
  deserializeDraft,
  draftFromSavedRoute,
  draftGeometryKey,
  draftSnapKey,
  effectiveRoutePoints,
  enterEditMode,
  exitEditMode,
  initialViewMode,
  insertControlPoint,
  isDefaultRoutingOptions,
  moveControlPoint,
  normalizeRoutingOptions,
  panZoomWindow,
  projectPointOntoRoute,
  recordDraftEdit,
  redoDraft,
  removeControlPoint,
  reorderControlPoint,
  sampleRouteAtDistance,
  serializeDraft,
  setDraftLoop,
  setDraftName,
  setDraftReverse,
  setDraftRouting,
  sliceRouteByDistance,
  summarizeRoutingOptions,
  summarizeSurface,
  undoDraft,
} from './route-model.js';
import {
  renderChevronIcon,
  renderElevationProfile,
  renderShapeThumbnail,
  renderTinySparkline,
} from './routes-elevation.js';
import {
  buildSvgRoadPaths,
  defaultSvgView,
  renderSvgFallbackMap,
  svgClientToWorld,
  svgFitBounds,
  svgZoomView,
} from './routes-map-svg.js';
import {
  ROAD_LAYER_SPECS,
  ROAD_LEGEND_ITEMS,
  RoutesMapLibreController,
  roadColorForTheme,
} from './routes-maplibre.js';
import { formatDistance, formatElevation, formatNextWpDist } from './telemetry-format.js';

export { gameToLngLat, lngLatToGame };

/**
 * @typedef {import('./client.js').BridgeClient} BridgeClient
 * @typedef {import('./client.js').UiSnapshot} UiSnapshot
 * @typedef {import('./client.js').RoutePoint} RoutePoint
 * @typedef {import('./client.js').RouteSummary} RouteSummary
 * @typedef {import('./client.js').RouteDefinition} RouteDefinition
 * @typedef {import('./client.js').MapConfig} MapConfig
 * @typedef {import('./client.js').MapHighwayShield} MapHighwayShield
 * @typedef {import('./client.js').MapLandmark} MapLandmark
 * @typedef {import('./client.js').MapRegionGroup} MapRegionGroup
 * @typedef {import('./client.js').MapRoadsPayload} MapRoadsPayload
 * @typedef {import('./client.js').BasemapData} BasemapData
 * @typedef {import('./client.js').RecordingInfo} RecordingInfo
 * @typedef {import('./ride-store.js').RideSessionStore} RideSessionStore
 * @typedef {import('./route-interaction.js').MapInteraction} MapInteraction
 * @typedef {import('./route-model.js').RouteDraft} RouteDraft
 * @typedef {import('./route-model.js').DraftHistory} DraftHistory
 * @typedef {import('./route-model.js').DerivedSnap} DerivedSnap
 * @typedef {import('./route-model.js').DisplayControlPoint} DisplayControlPoint
 * @typedef {import('./route-model.js').RouteSample} RouteSample
 * @typedef {import('./route-model.js').RouteView} RouteView
 * @typedef {import('./route-model.js').RouteViewMode} RouteViewMode
 * @typedef {import('./client.js').RoutingOptions} RoutingOptions
 * @typedef {import('./routes-map-svg.js').SvgRoadPath} SvgRoadPath
 * @typedef {import('./routes-maplibre.js').MapEngineState} MapEngineState
 * @typedef {import('./routes-maplibre.js').RoadsOverlayState} RoadsOverlayState
 */

const DELETE_CONFIRM_TIMEOUT_MS = 8000;
const FEEDBACK_DISMISS_TIMEOUT_MS = 4500;
const ROUTE_POINTS_COLLAPSE_THRESHOLD = 10;
const URL_STATE_DEBOUNCE_MS = 200;
const ROUTING_SNAP_DEBOUNCE_MS = 180;

/**
 * Crisp 18×18 Lucide-style stroke icons for the `#routes` map tools bar.
 * @param {'sun' | 'moon' | 'roads' | 'landmarks' | 'fit' | 'center' | 'zoom-in' | 'zoom-out'} icon
 */
function renderMapToolIcon(icon) {
  switch (icon) {
    case 'sun':
      return svg`
        <svg class="routes-tool-icon" viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <circle cx="12" cy="12" r="4" />
          <path d="M12 2.5v2.2M12 19.3v2.2M4.9 4.9l1.6 1.6M17.5 17.5l1.6 1.6M2.5 12h2.2M19.3 12h2.2M4.9 19.1l1.6-1.6M17.5 6.5l1.6-1.6" />
        </svg>
      `;
    case 'moon':
      return svg`
        <svg class="routes-tool-icon" viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M20.2 14.3A8.2 8.2 0 1 1 9.7 3.8a6.4 6.4 0 0 0 10.5 10.5Z" />
        </svg>
      `;
    case 'roads':
      return svg`
        <svg class="routes-tool-icon" viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M7.5 3.5 3.5 20.5M16.5 3.5l4 17M12 4.5v2.5M12 10.5v3M12 17v2.5" />
        </svg>
      `;
    case 'landmarks':
      return svg`
        <svg class="routes-tool-icon" viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M12 21s-6.5-5.6-6.5-10.7a6.5 6.5 0 1 1 13 0C18.5 15.4 12 21 12 21Z" />
          <circle cx="12" cy="10.2" r="2.3" />
        </svg>
      `;
    case 'fit':
      return svg`
        <svg class="routes-tool-icon" viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M4 9V5.5A1.5 1.5 0 0 1 5.5 4H9M15 4h3.5A1.5 1.5 0 0 1 20 5.5V9M20 15v3.5a1.5 1.5 0 0 1-1.5 1.5H15M9 20H5.5A1.5 1.5 0 0 1 4 18.5V15" />
          <circle cx="12" cy="12" r="2" />
        </svg>
      `;
    case 'center':
      return svg`
        <svg class="routes-tool-icon" viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <circle cx="12" cy="12" r="6" />
          <circle cx="12" cy="12" r="1.8" fill="currentColor" stroke="none" />
          <path d="M12 2.5v3.2M12 18.3v3.2M2.5 12h3.2M18.3 12h3.2" />
        </svg>
      `;
    case 'zoom-in':
      return svg`
        <svg class="routes-tool-icon" viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M12 5.5v13M5.5 12h13" />
        </svg>
      `;
    case 'zoom-out':
      return svg`
        <svg class="routes-tool-icon" viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M5.5 12h13" />
        </svg>
      `;
  }
}

/**
 * Crisp 15×15 Lucide-style stroke icons for compact saved route card actions.
 * @param {'export' | 'delete'} icon
 */
function renderRouteCardIcon(icon) {
  switch (icon) {
    case 'export':
      return svg`
        <svg class="route-icon-svg" viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M12 3.5v12M7.5 11l4.5 4.5 4.5-4.5M4.5 19.5h15" />
        </svg>
      `;
    case 'delete':
      return svg`
        <svg class="route-icon-svg" viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M4.5 6.5h15M9.5 6.5V4.8a1 1 0 0 1 1-1h3a1 1 0 0 1 1 1v1.7M6.8 6.5l.8 12.2a1.5 1.5 0 0 0 1.5 1.3h5.8a1.5 1.5 0 0 0 1.5-1.3l.8-12.2M10.2 11v5M13.8 11v5" />
        </svg>
      `;
  }
}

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

export class GtbRoutesView extends LitElement {
  static properties = {
    client: { attribute: false },
    store: { attribute: false },
    snapshot: { attribute: false },
    isImperial: { type: Boolean },
    connected: { type: Boolean },
    active: { type: Boolean },
    mapTheme: { state: true },
    engineState: { state: true },
    roadsState: { state: true },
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
    routingOpen: { state: true },
    focusedAnchorIdx: { state: true },
    hoveredAnchorIdx: { state: true },
    hoverRouteSample: { state: true },
    svgRubberBand: { state: true },
    svgLineHover: { state: true },
    roadsData: { state: true },
    roadsError: { state: true },
    regionsData: { state: true },
    shieldsData: { state: true },
    landmarksData: { state: true },
    landmarksState: { state: true },
    landmarksError: { state: true },
    selectedLandmark: { state: true },
    landmarkImgFailedId: { state: true },
    mapSyncing: { state: true },
    mapSyncError: { state: true },
    followingRider: { state: true },
    elevZoomWindow: { state: true },
    elevZoomSelect: { state: true },
    elevChartWidth: { state: true },
    gradeLegendOpen: { state: true },
    draftHistory: { state: true },
    startChoice: { state: true },
  };

  /** @type {RoutesMapLibreController} */
  #mapCtrl;
  /** @type {RideSessionStore | null} */
  #boundStore = null;
  /** @type {(() => void) | null} */
  #releaseRouteDef = null;
  /** @type {() => void} */
  #onStoreChange;
  /** @type {RouteView} */
  #routeView;
  /** @type {SvgRoadPath[] | null} */
  #svgRoadPaths = null;
  /** @type {MapRoadsPayload | null} */
  #svgRoadPathsSource = null;
  /** @type {'night' | 'day' | null} */
  #svgRoadPathsTheme = null;
  /** @type {MapInteraction} */
  #interaction = IDLE;
  #markersDirty = false;
  #hasAutoFramed = false;
  #lastFollowPosKey = '';
  #prevConnected = false;
  #snapSeq = 0;
  #loadSeq = 0;
  /** @type {string | null} */
  #lastSnapKey = null;
  /** @type {string | null} */
  #failedSnapKey = null;
  /** @type {{ key: string; draft: RouteDraft } | null} */
  #pendingSnap = null;
  /** @type {number | null} */
  #deleteTimer = null;
  /** @type {number | null} */
  #feedbackTimer = null;
  /** @type {number | null} */
  #mapSyncPollTimer = null;
  /** @type {number | null} */
  #urlSyncTimer = null;
  /** @type {number | null} */
  #routingSnapTimer = null;
  /** @type {string | null} */
  #lastGeomSnapKey = null;
  /** @type {{ x: number; y: number; z: number } | null} */
  #initialCamera = null;
  /** @type {{ x: number; y: number; z: number } | null} */
  #lastCamera = null;
  #urlStateHydrated = false;
  #initialWantRoads = false;
  #initialWantLandmarks = false;
  /** @type {() => void} */
  #onHashChange;
  /** @type {(ev: KeyboardEvent) => void} */
  #onKeyDown;
  /** @type {() => void} */
  #onWindowBlur;
  /** @type {(ev: PointerEvent) => void} */
  #onWindowPointerDown;
  /** @type {ResizeObserver | null} */
  #elevResizeObserver = null;
  /** @type {Element | null} */
  #elevObservedEl = null;
  #elevRouteKey = '';
  #gradeLegendPinned = false;
  /** @type {{ startClientX: number; startM: number; active: boolean; viewStartM: number; viewEndM: number; padLeft: number; plotW: number; svgW: number; pointerId: number } | null} */
  #elevPlotDrag = null;
  /** @type {{ mode: 'pan' | 'left' | 'right' | 'jump'; startClientX: number; startWin: [number, number]; total2d: number; padLeft: number; plotW: number; svgW: number } | null} */
  #elevMiniDrag = null;

  constructor() {
    super();
    /** @type {BridgeClient | null} */
    this.client = null;
    /** @type {RideSessionStore | null} */
    this.store = null;
    /** @type {UiSnapshot | null} */
    this.snapshot = null;
    this.isImperial = false;
    this.connected = false;
    this.active = true;
    /** @type {'night' | 'day'} */
    this.mapTheme = 'night';
    /** @type {MapEngineState} */
    this.engineState = canUseWebGL() ? 'maplibre' : 'svg-fallback';
    /** @type {RoadsOverlayState} */
    this.roadsState = 'hidden';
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
    this.routingOpen = false;
    /** @type {number | null} */
    this.focusedAnchorIdx = null;
    /** @type {number | null} */
    this.hoveredAnchorIdx = null;
    /** @type {(RouteSample & { source: 'elevation' | 'map' }) | null} */
    this.hoverRouteSample = null;
    /** @type {RoutePoint[]} */
    this.svgRubberBand = [];
    /** @type {{ x: number; y: number } | null} */
    this.svgLineHover = null;
    /** @type {MapRoadsPayload | null} */
    this.roadsData = null;
    /** @type {string | null} */
    this.roadsError = null;
    /** @type {MapRegionGroup[] | null} */
    this.regionsData = null;
    /** @type {MapHighwayShield[] | null} */
    this.shieldsData = null;
    /** @type {MapLandmark[] | null} */
    this.landmarksData = null;
    /** @type {RoadsOverlayState} */
    this.landmarksState = 'hidden';
    /** @type {string | null} */
    this.landmarksError = null;
    /** @type {{ landmark: MapLandmark; x: number; y: number } | null} */
    this.selectedLandmark = null;
    /** @type {string | null} */
    this.landmarkImgFailedId = null;
    this.mapSyncing = false;
    /** @type {string | null} */
    this.mapSyncError = null;
    this.followingRider = false;
    /** @type {[number, number] | null} */
    this.elevZoomWindow = null;
    /** @type {[number, number] | null} */
    this.elevZoomSelect = null;
    this.elevChartWidth = 560;
    this.gradeLegendOpen = false;
    /** @type {DraftHistory} */
    this.draftHistory = EMPTY_DRAFT_HISTORY;
    /** @type {{ route: RouteSummary; distToStartM: number; distToNearestM: number } | null} */
    this.startChoice = null;
    this.svgView = defaultSvgView();
    this.#routeView = deriveRouteView(this.draft, this.derivedSnap);

    this.#mapCtrl = new RoutesMapLibreController({
      getTheme: () => this.mapTheme,
      getTileVersions: () => this.mapConfig?.tile_versions,
      getViewMode: () => this.viewMode,
      getRouteView: () => this.#routeView,
      getControlPointCount: () => this.draft.controlPoints.length,
      getReverseRoute: () => this.draft.reverseRoute,
      getFocusedAnchorIdx: () => this.focusedAnchorIdx,
      getHoveredAnchorIdx: () => this.hoveredAnchorIdx,
      getInteraction: () => this.#interaction,
      setInteraction: (next) => {
        this.#interaction = next;
      },
      transitionInteraction: (next) => this.#transition(next),
      cancelInteraction: () => this.#cancelInteraction(),
      findClosestLeg: (gx, gy) => this.#findClosestLeg(gx, gy),
      neighborAnchors: (idx) => this.#neighborAnchors(idx),
      rubberBandPts: (prev, x, y, next) => this.#rubberBandPts(prev, x, y, next),
      onAppendAnchor: (x, y) => this.#appendAnchor(x, y),
      onInsertAnchor: (idx, x, y) => this.#insertAnchor(idx, x, y),
      onMoveAnchor: (idx, x, y) => this.#updateAnchorPosition(idx, x, y),
      onFocusAnchor: (idx) => {
        this.focusedAnchorIdx = idx;
      },
      onHoverAnchor: (idx) => {
        this.hoveredAnchorIdx = idx;
      },
      onSelectLandmark: (landmark, point) => {
        this.#selectLandmark(landmark, point);
      },
      onDismissLandmark: () => {
        if (this.selectedLandmark) {
          this.selectedLandmark = null;
        }
      },
      onClearMarkersDirty: () => {
        this.#markersDirty = false;
      },
      onAutoFrameLock: () => {
        this.#hasAutoFramed = true;
      },
      onUserPan: () => {
        this.#stopFollowingRider();
      },
      getInitialCamera: () => this.#initialCamera,
      onCameraSettled: (cam) => {
        this.#lastCamera = cam;
        this.#scheduleUrlStateSync();
      },
      onRouteHoverPoint: (gx, gy) => {
        if (gx === null || gy === null) {
          this.#clearHoverSampleIfSource('map');
          return;
        }
        this.#setHoverFromWorld(gx, gy);
      },
      onStyleLoaded: () => {
        this.#mapCtrl.syncRoadsOverlay(this.#roadsVisible(), this.roadsData, this.mapTheme);
        this.#mapCtrl.syncRegionsOverlay(this.regionsData);
        this.#mapCtrl.syncShieldsOverlay(this.shieldsData);
        this.#mapCtrl.syncLandmarksOverlay(this.#landmarksVisible(), this.landmarksData);
        this.#mapCtrl.syncSelectedLandmark(this.selectedLandmark?.landmark.id ?? null);
        this.#mapCtrl.syncTrailOverlay(this.trail);
        this.#mapCtrl.syncActiveRouteOverlay(this.#activeOverlayGeometry());
        this.#mapCtrl.syncRouteLayer(this.#routeView);
        this.#mapCtrl.syncZoomHighlightOverlay(this.#zoomOverlayGeometry());
        this.#mapCtrl.syncRouteHoverCursor(this.hoverRouteSample);
        if (canSyncMarkers(this.#interaction)) {
          this.#markersDirty = false;
          this.#mapCtrl.syncAnchorMarkers(this.#routeView);
        } else {
          this.#markersDirty = true;
        }
        this.#mapCtrl.syncHoveredAnchorDot();
        this.#mapCtrl.syncRiderMarker(resolveRiderMarkerPos(this.snapshot, this.trail));
        this.#maybeAutoFrame();
      },
      onFallbackToSvg: () => this.#activateSvgFallback(),
    });

    this.#onHashChange = () => {
      if (!this.active) return;
      this.#applyHashParams(window.location.hash, false);
    };

    this.#onStoreChange = () => {
      this.#pullFromStore();
    };

    this.#onKeyDown = (ev) => {
      if (!this.active) return;
      if (this.viewMode === 'edit' && (ev.ctrlKey || ev.metaKey)) {
        const target = ev.target instanceof Element ? ev.target : null;
        const isTextEntry = Boolean(
          target?.closest('input, textarea, select, [contenteditable="true"]'),
        );
        if (!isTextEntry) {
          const lower = ev.key.toLowerCase();
          if (lower === 'z' && !ev.shiftKey) {
            ev.preventDefault();
            this.#undoDraftEdit();
            return;
          }
          if ((lower === 'z' && ev.shiftKey) || lower === 'y') {
            ev.preventDefault();
            this.#redoDraftEdit();
            return;
          }
        }
      }
      if (ev.key === 'Escape') {
        this.#cancelInteraction();
        this.#disarmDelete();
        if (this.startChoice) {
          this.startChoice = null;
        }
        if (this.selectedLandmark) {
          this.selectedLandmark = null;
        }
        if (this.recordingsOpen) {
          this.recordingsOpen = false;
        }
        if (this.gradeLegendOpen) {
          this.#gradeLegendPinned = false;
          this.gradeLegendOpen = false;
        }
        if (this.feedback) {
          this.feedback = null;
        }
      }
    };
    this.#onWindowBlur = () => {
      this.#cancelInteraction();
    };
    this.#onWindowPointerDown = (ev) => {
      if (!this.gradeLegendOpen) return;
      const target = ev.target instanceof Element ? ev.target : null;
      if (
        target?.closest('[data-testid="btn-grade-legend"]') ||
        target?.closest('[data-testid="grade-legend-popover"]')
      ) {
        return;
      }
      this.#gradeLegendPinned = false;
      this.gradeLegendOpen = false;
    };
  }

  createRenderRoot() {
    return this;
  }

  connectedCallback() {
    super.connectedCallback();
    window.addEventListener('keydown', this.#onKeyDown);
    window.addEventListener('blur', this.#onWindowBlur);
    window.addEventListener('pointerdown', this.#onWindowPointerDown);
    window.addEventListener('hashchange', this.#onHashChange);
    this.#applyHashParams(window.location.hash, true);
    this.#urlStateHydrated = true;
    this.#restoreDraft();
    this.#bindStore(this.store);
    this.#prevConnected = Boolean(this.connected);
    void this.#loadInitialData();
  }

  disconnectedCallback() {
    window.removeEventListener('keydown', this.#onKeyDown);
    window.removeEventListener('blur', this.#onWindowBlur);
    window.removeEventListener('pointerdown', this.#onWindowPointerDown);
    window.removeEventListener('hashchange', this.#onHashChange);
    this.#elevResizeObserver?.disconnect();
    this.#elevResizeObserver = null;
    this.#elevObservedEl = null;
    this.#elevPlotDrag = null;
    this.#elevMiniDrag = null;
    this.#clearUrlSyncTimer();
    this.#clearRoutingSnapTimer();
    this.#clearFeedbackTimer();
    this.#bindStore(null);
    this.#cancelInteraction();
    this.#disarmDelete();
    this.#stopMapSyncPoll();
    this.#mapCtrl.destroy();
    super.disconnectedCallback();
  }

  /**
   * @param {string} hash
   * @param {boolean} isInitial
   */
  #applyHashParams(hash, isInitial) {
    const parsed = parseRoutesHashParams(hash);
    if (!parsed) return;

    if (parsed.theme !== this.mapTheme) {
      this.mapTheme = parsed.theme;
      if (!isInitial && this.#mapCtrl.mounted) {
        this.#mapCtrl.setStyle(parsed.theme, this.mapConfig?.tile_versions);
      }
    }

    if (parsed.roads) {
      if (this.roadsData) {
        this.roadsState = 'ready';
      } else if (isInitial) {
        this.#initialWantRoads = true;
      } else {
        void this.#loadRoads();
      }
    } else if (!isInitial && this.#roadsVisible()) {
      this.roadsState = 'hidden';
    }

    if (parsed.landmarks) {
      if (this.landmarksData) {
        this.landmarksState = 'ready';
      } else if (isInitial) {
        this.#initialWantLandmarks = true;
      } else {
        void this.#loadLandmarks();
      }
    } else if (!isInitial && this.#landmarksVisible()) {
      this.landmarksState = 'hidden';
      this.selectedLandmark = null;
    }

    if (
      typeof parsed.x === 'number' &&
      typeof parsed.y === 'number' &&
      typeof parsed.z === 'number'
    ) {
      const cam = { x: parsed.x, y: parsed.y, z: parsed.z };
      this.#hasAutoFramed = true;
      this.#lastCamera = cam;
      if (isInitial) {
        this.#initialCamera = cam;
        this.svgView = mapCameraToSvgView(cam.x, cam.y, cam.z);
      } else if (this.#mapCtrl.mounted) {
        this.#mapCtrl.jumpToCamera(cam.x, cam.y, cam.z);
      } else {
        this.svgView = mapCameraToSvgView(cam.x, cam.y, cam.z);
      }
    }
  }

  #clearUrlSyncTimer() {
    if (this.#urlSyncTimer !== null) {
      window.clearTimeout(this.#urlSyncTimer);
      this.#urlSyncTimer = null;
    }
  }

  #clearFeedbackTimer() {
    if (this.#feedbackTimer !== null) {
      window.clearTimeout(this.#feedbackTimer);
      this.#feedbackTimer = null;
    }
  }

  #clearRoutingSnapTimer() {
    if (this.#routingSnapTimer !== null) {
      window.clearTimeout(this.#routingSnapTimer);
      this.#routingSnapTimer = null;
    }
  }

  #flushUrlStateSync() {
    this.#clearUrlSyncTimer();
    if (!this.active || !this.#urlStateHydrated) return;
    if (parseRoutesHashParams(window.location.hash) === null) return;
    const cam = this.#lastCamera;
    const nextHash = formatRoutesHash({
      ...(cam ? { x: cam.x, y: cam.y, z: cam.z } : {}),
      theme: this.mapTheme,
      roads: this.#roadsVisible() || this.#initialWantRoads,
      landmarks: this.#landmarksVisible() || this.#initialWantLandmarks,
    });
    if (window.location.hash !== nextHash) {
      window.history.replaceState(
        null,
        '',
        `${window.location.pathname}${window.location.search}${nextHash}`,
      );
    }
  }

  #scheduleUrlStateSync(immediate = false) {
    if (!this.active || !this.#urlStateHydrated) return;
    this.#clearUrlSyncTimer();
    if (immediate) {
      this.#flushUrlStateSync();
      return;
    }
    this.#urlSyncTimer = window.setTimeout(() => {
      this.#urlSyncTimer = null;
      this.#flushUrlStateSync();
    }, URL_STATE_DEBOUNCE_MS);
  }

  #displayedRouteGeometry() {
    const draftGeom = this.#routeView.geometry;
    if (
      this.viewMode === 'edit' &&
      this.#routeView.displayPoints.length >= 2 &&
      draftGeom.length >= 2
    ) {
      return draftGeom;
    }
    return this.#activeOverlayGeometry();
  }

  /** @param {number | null} distM */
  #setHoverFromDistance(distM) {
    if (distM === null) {
      this.#clearHoverSampleIfSource('elevation');
      return;
    }
    const geom = this.#displayedRouteGeometry();
    const sample = sampleRouteAtDistance(geom, distM, false);
    this.hoverRouteSample = sample ? { ...sample, source: 'elevation' } : null;
  }

  /** @param {number} gx @param {number} gy @param {number} [maxDistM] */
  #setHoverFromWorld(gx, gy, maxDistM = Number.POSITIVE_INFINITY) {
    const geom = this.#displayedRouteGeometry();
    const sample = projectPointOntoRoute(geom, gx, gy, false, maxDistM);
    this.hoverRouteSample = sample ? { ...sample, source: 'map' } : null;
  }

  /** @param {'elevation' | 'map'} source */
  #clearHoverSampleIfSource(source) {
    if (this.hoverRouteSample?.source === source) {
      this.hoverRouteSample = null;
    }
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

  #restoreDraft() {
    this.draft = loadPersistedDraft();
    this.viewMode = initialViewMode(this.draft);
  }

  #persistDraft() {
    savePersistedDraft(this.draft);
  }

  #roadsVisible() {
    return this.roadsState !== 'hidden';
  }

  #landmarksVisible() {
    return this.landmarksState !== 'hidden';
  }

  /** @param {Map<string, unknown>} changed */
  willUpdate(changed) {
    if (changed.has('feedback')) {
      this.#clearFeedbackTimer();
      if (this.feedback && this.feedback.tone !== 'err') {
        const expected = this.feedback;
        this.#feedbackTimer = window.setTimeout(() => {
          this.#feedbackTimer = null;
          if (this.feedback === expected) {
            this.feedback = null;
          }
        }, FEEDBACK_DISMISS_TIMEOUT_MS);
      }
    }
    if (changed.has('store')) {
      this.#bindStore(this.store);
    }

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
      this.#clearRoutingSnapTimer();
      this.#lastGeomSnapKey = null;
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
    } else if (
      this.connected &&
      this.client &&
      key !== this.#lastSnapKey &&
      key !== this.#failedSnapKey
    ) {
      const geomKey = draftGeometryKey(this.draft);
      const routingOnlyChange =
        this.#lastGeomSnapKey !== null &&
        geomKey === this.#lastGeomSnapKey &&
        this.draft.controlPoints.length >= 2;
      this.#lastGeomSnapKey = geomKey;
      this.#lastSnapKey = key;
      if (routingOnlyChange) {
        this.#clearRoutingSnapTimer();
        const snapDraft = this.draft;
        this.snapping = true;
        this.#routingSnapTimer = window.setTimeout(() => {
          this.#routingSnapTimer = null;
          if (draftSnapKey(this.draft) === key && this.connected && this.client) {
            void this.#syncDerivedSnap(key, snapDraft);
          }
        }, ROUTING_SNAP_DEBOUNCE_MS);
      } else {
        this.#clearRoutingSnapTimer();
        this.#pendingSnap = { key, draft: this.draft };
        this.snapping = true;
      }
    }

    // Memoize RouteView ONCE per update cycle instead of recomputing throughout render().
    this.#routeView = deriveRouteView(this.draft, this.derivedSnap, { snapping: this.snapping });

    // Auto-reset elevation zoom window when the displayed route identity or direction changes.
    const activeRoute = this.snapshot?.active_route ?? null;
    const isDraftProf =
      this.viewMode === 'edit' &&
      this.#routeView.displayPoints.length >= 2 &&
      this.#routeView.geometry.length >= 2;
    const nextElevKey = isDraftProf
      ? `draft:${this.draft.editingRouteId ?? ''}:${this.draft.reverseRoute ? 'r' : 'f'}:${this.#routeView.geometry.length}:${Math.round(this.#routeView.totalDistanceM)}`
      : activeRoute
        ? `active:${activeRoute.id}:${activeRoute.reverse ? 'r' : 'f'}:${this.#activeOverlayGeometry().length}:${Math.round(activeRoute.total_distance_m)}`
        : '';
    if (nextElevKey !== this.#elevRouteKey) {
      this.#elevRouteKey = nextElevKey;
      if (this.elevZoomWindow !== null) this.elevZoomWindow = null;
      if (this.elevZoomSelect !== null) this.elevZoomSelect = null;
      this.#elevPlotDrag = null;
      this.#elevMiniDrag = null;
    }
  }

  /** @param {Map<string, unknown>} changed */
  updated(changed) {
    if (changed.has('connected')) {
      const nowConnected = Boolean(this.connected);
      if (nowConnected && !this.#prevConnected) {
        void this.#loadInitialData();
      }
      this.#prevConnected = nowConnected;
    }
    if (changed.has('active') && this.active) {
      window.requestAnimationFrame(() => this.#mapCtrl.resize());
    }
    if (changed.has('draft')) {
      this.#persistDraft();
    }
    if (this.#pendingSnap) {
      const pending = this.#pendingSnap;
      this.#pendingSnap = null;
      void this.#syncDerivedSnap(pending.key, pending.draft);
    }
    if (this.engineState === 'maplibre' && !this.#mapCtrl.mounted) {
      const container = this.querySelector('.routes-maplibre-host');
      if (container instanceof HTMLElement) {
        this.#mapCtrl.init(container);
      }
    }
    if (changed.has('mapConfig')) {
      this.#mapCtrl.syncTileVersionIfChanged();
    }
    if ((changed.has('snapshot') || changed.has('trail')) && this.#mapCtrl.mounted) {
      this.#mapCtrl.syncRiderMarker(resolveRiderMarkerPos(this.snapshot, this.trail));
    }
    if (this.followingRider && (changed.has('snapshot') || changed.has('trail'))) {
      const riderPos = resolveRiderMarkerPos(this.snapshot, this.trail);
      if (riderPos) {
        const posKey = `${riderPos.x.toFixed(1)},${riderPos.y.toFixed(1)}`;
        if (posKey !== this.#lastFollowPosKey) {
          this.#lastFollowPosKey = posKey;
          if (this.#mapCtrl.mounted) {
            this.#mapCtrl.panToPoint(riderPos.x, riderPos.y);
          } else {
            this.svgView = {
              ...this.svgView,
              x: riderPos.x - this.svgView.w * 0.5,
              y: -riderPos.y - this.svgView.h * 0.5,
            };
          }
        }
      }
    }
    if (this.#mapCtrl.mounted) {
      if (
        changed.has('draft') ||
        changed.has('derivedSnap') ||
        changed.has('snapping') ||
        changed.has('viewMode')
      ) {
        this.#mapCtrl.syncRouteLayer(this.#routeView);
        if (changed.has('draft') || changed.has('derivedSnap') || changed.has('viewMode')) {
          if (canSyncMarkers(this.#interaction)) {
            this.#markersDirty = false;
            this.#mapCtrl.syncAnchorMarkers(this.#routeView);
          } else {
            this.#markersDirty = true;
          }
        }
      } else if (changed.has('focusedAnchorIdx')) {
        if (canSyncMarkers(this.#interaction)) {
          this.#markersDirty = false;
          this.#mapCtrl.syncAnchorMarkers(this.#routeView);
        } else {
          this.#markersDirty = true;
        }
      }
      if (changed.has('hoveredAnchorIdx')) {
        this.#mapCtrl.syncHoveredAnchorDot();
      }
      if (changed.has('hoverRouteSample')) {
        this.#mapCtrl.syncRouteHoverCursor(this.hoverRouteSample);
      }
      if (changed.has('activeRouteDef')) {
        this.#mapCtrl.syncActiveRouteOverlay(this.#activeOverlayGeometry());
        this.#mapCtrl.syncZoomHighlightOverlay(this.#zoomOverlayGeometry());
        this.#maybeAutoFrame();
      }
      if (
        changed.has('elevZoomWindow') ||
        changed.has('draft') ||
        changed.has('derivedSnap') ||
        changed.has('viewMode')
      ) {
        this.#mapCtrl.syncZoomHighlightOverlay(this.#zoomOverlayGeometry());
      }
      if (changed.has('trail')) {
        this.#mapCtrl.syncTrailOverlay(this.trail);
        this.#maybeAutoFrame();
      }
      if (changed.has('roadsState') || changed.has('roadsData') || changed.has('mapTheme')) {
        this.#mapCtrl.syncRoadsOverlay(this.#roadsVisible(), this.roadsData, this.mapTheme);
      }
      if (changed.has('regionsData')) {
        this.#mapCtrl.syncRegionsOverlay(this.regionsData);
      }
      if (changed.has('shieldsData')) {
        this.#mapCtrl.syncShieldsOverlay(this.shieldsData);
      }
      if (changed.has('landmarksState') || changed.has('landmarksData')) {
        this.#mapCtrl.syncLandmarksOverlay(this.#landmarksVisible(), this.landmarksData);
      }
      if (changed.has('selectedLandmark') || changed.has('landmarksState')) {
        this.#mapCtrl.syncSelectedLandmark(
          this.#landmarksVisible() ? (this.selectedLandmark?.landmark.id ?? null) : null,
        );
      }
    } else if (changed.has('activeRouteDef') || changed.has('trail')) {
      this.#maybeAutoFrame();
    }
    if (changed.has('svgView') && this.engineState === 'svg-fallback') {
      this.#lastCamera = svgViewToMapCamera(this.svgView);
      this.#scheduleUrlStateSync();
    }
    if (changed.has('mapTheme') || changed.has('roadsState') || changed.has('landmarksState')) {
      this.#scheduleUrlStateSync(true);
    }
    this.#syncElevationResizeObserver();
  }

  async #loadInitialData() {
    if (!this.client) return;
    const [cfgRes, listRes] = await Promise.allSettled([
      this.client.getMapConfig(),
      this.client.listRoutes(),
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
    if (this.engineState === 'svg-fallback' && this.mapConfig?.has_basemap) {
      void this.#loadBasemap();
    }
    if (this.#initialWantRoads && !this.#roadsVisible()) {
      this.#initialWantRoads = false;
      void this.#loadRoads();
    }
    if (this.#initialWantLandmarks && !this.#landmarksVisible()) {
      this.#initialWantLandmarks = false;
      void this.#loadLandmarks();
    }
    void this.#loadMapMetadataOverlays();
    this.#maybeAutoFrame();
  }

  async #loadMapMetadataOverlays() {
    if (!this.client) return;
    const [regionsRes, shieldsRes] = await Promise.allSettled([
      this.client.getMapRegions(),
      this.client.getMapShields(),
    ]);
    if (regionsRes.status === 'fulfilled' && Array.isArray(regionsRes.value)) {
      this.regionsData = regionsRes.value;
    }
    if (shieldsRes.status === 'fulfilled' && Array.isArray(shieldsRes.value)) {
      this.shieldsData = shieldsRes.value;
    }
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
        if (!prevLoaded && this.#roadsVisible()) {
          this.roadsData = null;
          void this.#loadRoads();
        }
        if (!prevLoaded) {
          void this.#loadMapMetadataOverlays();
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

  async #refreshRoutes() {
    if (!this.client) return;
    try {
      const res = await this.client.listRoutes();
      this.savedRoutes = res.routes ?? [];
    } catch {
      // Keep current list on transient fetch error.
    }
  }

  #activateSvgFallback() {
    if (this.engineState === 'svg-fallback') return;
    this.#cancelInteraction();
    this.#markersDirty = false;
    this.#mapCtrl.destroy();
    this.engineState = 'svg-fallback';
    if (this.mapConfig?.has_basemap) {
      void this.#loadBasemap();
    }
  }

  /** @param {MapInteraction} next */
  #transition(next) {
    const prev = this.#interaction;
    this.#interaction = next;
    if (prev.kind === next.kind) return;

    if (prev.kind === 'shaping-leg' || prev.kind === 'dragging-anchor') {
      this.#mapCtrl.cleanupLegShapeListeners();
      this.svgLineHover = null;
    }

    if (isInteractiveDrag(prev) && !isInteractiveDrag(next)) {
      this.#mapCtrl.syncRubberBand([]);
      this.svgRubberBand = [];
      if (prev.kind === 'dragging-anchor' && next.kind === 'idle') {
        this.#markersDirty = true;
      }
      if (this.#markersDirty && canSyncMarkers(next)) {
        this.#markersDirty = false;
        this.#mapCtrl.syncAnchorMarkers(this.#routeView);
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
  #neighborAnchors(index, points = this.#routeView.displayPoints) {
    const len = points.length;
    const prev =
      index > 0 ? points[index - 1] : this.draft.loopRoute && len >= 2 ? points[len - 1] : null;
    const next =
      index < len - 1 ? points[index + 1] : this.draft.loopRoute && len >= 2 ? points[0] : null;
    return { prev, next };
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
    const view = this.#routeView;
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
    if (this.#mapCtrl.mounted && !this.#mapCtrl.styleReady) return;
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

  #zoomOverlayGeometry() {
    const win = this.elevZoomWindow;
    if (!win) return [];
    const geom = this.#displayedRouteGeometry();
    if (geom.length < 2) return [];
    return sliceRouteByDistance(geom, win[0], win[1])?.points ?? [];
  }

  #syncElevationResizeObserver() {
    const well = this.querySelector('.routes-profile-well');
    if (well === this.#elevObservedEl) return;
    this.#elevResizeObserver?.disconnect();
    this.#elevObservedEl = well;
    if (!well) return;
    const measure = () => {
      const w = Math.round(well.getBoundingClientRect().width);
      if (w >= 160 && Math.abs(w - this.elevChartWidth) >= 2) {
        this.elevChartWidth = w;
      }
    };
    measure();
    if (typeof ResizeObserver !== 'undefined') {
      this.#elevResizeObserver = new ResizeObserver(measure);
      this.#elevResizeObserver.observe(well);
    }
  }

  /**
   * @param {[number, number] | null} win
   */
  #fitZoomWindow(win) {
    const geom = this.#displayedRouteGeometry();
    if (geom.length < 2) return;
    if (!win) {
      this.#fitPoints(geom);
      return;
    }
    const sliced = sliceRouteByDistance(geom, win[0], win[1]);
    if (sliced && sliced.points.length >= 2) {
      this.#fitPoints(sliced.points);
    }
  }

  #resetElevZoom() {
    if (this.elevZoomWindow === null && this.elevZoomSelect === null) return;
    this.elevZoomWindow = null;
    this.elevZoomSelect = null;
    this.#elevPlotDrag = null;
    this.#elevMiniDrag = null;
    this.#fitZoomWindow(null);
  }

  /**
   * Map a clientX coordinate over an elevation/minimap SVG to a distance in meters.
   * @param {SVGSVGElement} el
   * @param {number} clientX
   * @param {number} startM
   * @param {number} endM
   * @param {number} padLeft
   * @param {number} plotW
   * @param {number} svgW
   */
  #clientXToDistM(el, clientX, startM, endM, padLeft, plotW, svgW) {
    const rect = el.getBoundingClientRect();
    if (rect.width <= 0 || plotW <= 0) return startM;
    const relX = ((clientX - rect.left) / rect.width) * svgW;
    const frac = Math.max(0, Math.min(1, (relX - padLeft) / plotW));
    return startM + frac * (endM - startM);
  }

  /**
   * @param {PointerEvent} ev
   * @param {number} total2d
   * @param {number} viewStartM
   * @param {number} viewEndM
   * @param {number} padLeft
   * @param {number} plotW
   * @param {number} svgW
   */
  #onElevPlotPointerDown(ev, total2d, viewStartM, viewEndM, padLeft, plotW, svgW) {
    if (ev.button !== 0 || total2d <= 0) return;
    const el = /** @type {SVGSVGElement} */ (ev.currentTarget);
    const startM = this.#clientXToDistM(el, ev.clientX, viewStartM, viewEndM, padLeft, plotW, svgW);
    try {
      el.setPointerCapture(ev.pointerId);
    } catch {
      // Ignore synthetic events without active pointer ids.
    }
    this.#elevPlotDrag = {
      startClientX: ev.clientX,
      startM,
      active: false,
      viewStartM,
      viewEndM,
      padLeft,
      plotW,
      svgW,
      pointerId: ev.pointerId,
    };
    this.#setHoverFromDistance(startM);
  }

  /**
   * @param {PointerEvent} ev
   * @param {number} total2d
   * @param {number} viewStartM
   * @param {number} viewEndM
   * @param {number} padLeft
   * @param {number} plotW
   * @param {number} svgW
   */
  #onElevPlotPointerMove(ev, total2d, viewStartM, viewEndM, padLeft, plotW, svgW) {
    if (total2d <= 0) return;
    const el = /** @type {SVGSVGElement} */ (ev.currentTarget);
    const drag = this.#elevPlotDrag;
    const startM = drag ? drag.viewStartM : viewStartM;
    const endM = drag ? drag.viewEndM : viewEndM;
    const curM = this.#clientXToDistM(
      el,
      ev.clientX,
      startM,
      endM,
      drag ? drag.padLeft : padLeft,
      drag ? drag.plotW : plotW,
      drag ? drag.svgW : svgW,
    );
    if (!drag) {
      this.#setHoverFromDistance(curM);
      return;
    }
    if (!drag.active && Math.abs(ev.clientX - drag.startClientX) >= 8) {
      drag.active = true;
    }
    if (drag.active) {
      this.#clearHoverSampleIfSource('elevation');
      this.elevZoomSelect = [Math.min(drag.startM, curM), Math.max(drag.startM, curM)];
    } else {
      this.#setHoverFromDistance(curM);
    }
  }

  /**
   * @param {PointerEvent} ev
   * @param {number} total2d
   */
  #onElevPlotPointerUp(ev, total2d) {
    const drag = this.#elevPlotDrag;
    this.#elevPlotDrag = null;
    if (drag && ev.currentTarget instanceof Element) {
      try {
        ev.currentTarget.releasePointerCapture(drag.pointerId);
      } catch {
        // Ignore if capture already released.
      }
    }
    const sel = this.elevZoomSelect;
    this.elevZoomSelect = null;
    if (!drag?.active || !sel || total2d <= 0) return;
    const nextWin = clampZoomWindow(sel[0], sel[1], total2d);
    this.elevZoomWindow = nextWin;
    this.#fitZoomWindow(nextWin);
  }

  #onElevPlotPointerCancel() {
    this.#elevPlotDrag = null;
    this.elevZoomSelect = null;
  }

  /**
   * @param {PointerEvent} ev
   * @param {'pan' | 'left' | 'right' | 'jump'} mode
   * @param {number} total2d
   * @param {number} padLeft
   * @param {number} plotW
   * @param {number} svgW
   */
  #onElevMinimapPointerDown(ev, mode, total2d, padLeft, plotW, svgW) {
    if (ev.button !== 0 || !this.elevZoomWindow || total2d <= 0) return;
    const el = ev.currentTarget instanceof Element ? ev.currentTarget.closest('svg') : null;
    if (!(el instanceof SVGSVGElement)) return;
    try {
      el.setPointerCapture(ev.pointerId);
    } catch {
      // Ignore synthetic events without active pointer ids.
    }
    let startWin = /** @type {[number, number]} */ ([
      this.elevZoomWindow[0],
      this.elevZoomWindow[1],
    ]);
    let effectiveMode = mode;
    if (mode === 'jump') {
      const targetM = this.#clientXToDistM(el, ev.clientX, 0, total2d, padLeft, plotW, svgW);
      const centerM = (startWin[0] + startWin[1]) * 0.5;
      const jumped = panZoomWindow(startWin, targetM - centerM, total2d);
      if (jumped) {
        startWin = jumped;
        this.elevZoomWindow = jumped;
      }
      effectiveMode = 'pan';
    }
    this.#elevMiniDrag = {
      mode: effectiveMode,
      startClientX: ev.clientX,
      startWin,
      total2d,
      padLeft,
      plotW,
      svgW,
    };
  }

  /**
   * @param {PointerEvent} ev
   * @param {number} total2d
   * @param {number} padLeft
   * @param {number} plotW
   * @param {number} svgW
   */
  #onElevMinimapPointerMove(ev, total2d, padLeft, plotW, svgW) {
    const drag = this.#elevMiniDrag;
    if (!drag || total2d <= 0) return;
    const el = /** @type {SVGSVGElement} */ (ev.currentTarget);
    const rect = el.getBoundingClientRect();
    if (rect.width <= 0 || plotW <= 0) return;
    const dxSvg = ((ev.clientX - drag.startClientX) / rect.width) * drag.svgW;
    const deltaM = (dxSvg / drag.plotW) * drag.total2d;
    const minSpan = Math.min(drag.total2d, Math.max(200, drag.total2d * 0.01));

    if (drag.mode === 'pan') {
      this.elevZoomWindow = panZoomWindow(drag.startWin, deltaM, drag.total2d);
    } else if (drag.mode === 'left') {
      const nextLo = Math.max(0, Math.min(drag.startWin[1] - minSpan, drag.startWin[0] + deltaM));
      this.elevZoomWindow = clampZoomWindow(nextLo, drag.startWin[1], drag.total2d) ?? [
        0,
        drag.total2d,
      ];
    } else if (drag.mode === 'right') {
      const nextHi = Math.min(
        drag.total2d,
        Math.max(drag.startWin[0] + minSpan, drag.startWin[1] + deltaM),
      );
      this.elevZoomWindow = clampZoomWindow(drag.startWin[0], nextHi, drag.total2d) ?? [
        0,
        drag.total2d,
      ];
    }
    void padLeft;
    void svgW;
  }

  #onElevMinimapPointerUp() {
    const drag = this.#elevMiniDrag;
    this.#elevMiniDrag = null;
    if (drag && this.elevZoomWindow) {
      this.#fitZoomWindow(this.elevZoomWindow);
    }
  }

  #onElevMinimapPointerCancel() {
    this.#elevMiniDrag = null;
  }

  #toggleGradeLegend() {
    if (this.#gradeLegendPinned) {
      this.#gradeLegendPinned = false;
      this.gradeLegendOpen = false;
    } else {
      this.#gradeLegendPinned = true;
      this.gradeLegendOpen = true;
    }
  }

  /** @param {boolean} open */
  #hoverGradeLegend(open) {
    if (this.#gradeLegendPinned) return;
    this.gradeLegendOpen = open;
  }

  #toggleRoads() {
    if (this.#roadsVisible()) {
      this.roadsState = 'hidden';
      return;
    }
    if (this.roadsData) {
      this.roadsState = 'ready';
      return;
    }
    void this.#loadRoads();
  }

  #toggleLandmarks() {
    if (this.#landmarksVisible()) {
      this.landmarksState = 'hidden';
      this.selectedLandmark = null;
      return;
    }
    if (this.landmarksData) {
      this.landmarksState = 'ready';
      return;
    }
    void this.#loadLandmarks();
  }

  async #loadLandmarks() {
    if (!this.client || this.landmarksState === 'loading') return;
    this.landmarksState = 'loading';
    this.landmarksError = null;
    try {
      const payload = await this.client.getMapLandmarks();
      this.landmarksData = payload;
      if (this.landmarksState === 'loading') {
        this.landmarksState = 'ready';
      }
    } catch (err) {
      this.landmarksError = err instanceof Error ? err.message : 'Failed to load landmarks';
      if (this.landmarksState === 'loading') {
        this.landmarksState = 'error';
      }
    }
  }

  /**
   * @param {MapLandmark} landmark
   * @param {{ x: number; y: number }} point
   */
  #selectLandmark(landmark, point) {
    this.landmarkImgFailedId = null;
    this.selectedLandmark = { landmark, x: point.x, y: point.y };
  }

  /** @param {MapLandmark} landmark */
  #addLandmarkToRoute(landmark) {
    if (this.viewMode !== 'edit') {
      this.#enterEditMode();
    }
    this.#appendAnchor(landmark.x, landmark.y, landmark.name);
    this.selectedLandmark = null;
  }

  async #loadRoads() {
    if (!this.client || this.roadsState === 'loading') return;
    this.roadsState = 'loading';
    this.roadsError = null;
    try {
      const payload = await this.client.getMapRoads();
      this.roadsData = payload;
      if (this.roadsState === 'loading') {
        this.roadsState = 'ready';
      }
    } catch (err) {
      this.roadsError = err instanceof Error ? err.message : 'Failed to load roads';
      if (this.roadsState === 'loading') {
        this.roadsState = 'error';
      }
    }
  }

  #getSvgRoadPaths() {
    if (!this.#roadsVisible() || !this.roadsData?.lines) return [];
    const theme = this.mapTheme;
    if (
      this.#svgRoadPathsSource !== this.roadsData ||
      this.#svgRoadPathsTheme !== theme ||
      !this.#svgRoadPaths
    ) {
      this.#svgRoadPathsSource = this.roadsData;
      this.#svgRoadPathsTheme = theme;
      this.#svgRoadPaths = buildSvgRoadPaths(this.roadsData, theme);
    }
    return this.#svgRoadPaths;
  }

  /** @param {'night' | 'day'} theme */
  #setMapTheme(theme) {
    if (this.mapTheme === theme) return;
    this.mapTheme = theme;
    if (this.#mapCtrl.mounted) {
      this.#mapCtrl.setStyle(theme, this.mapConfig?.tile_versions);
    }
  }

  #zoomIn() {
    if (this.#mapCtrl.mounted) {
      this.#mapCtrl.zoomIn();
    } else {
      this.svgView = svgZoomView(this.svgView, 0.75);
    }
  }

  #zoomOut() {
    if (this.#mapCtrl.mounted) {
      this.#mapCtrl.zoomOut();
    } else {
      this.svgView = svgZoomView(this.svgView, 1.33);
    }
  }

  #resetView() {
    this.#stopFollowingRider();
    if (this.#mapCtrl.mounted) {
      this.#mapCtrl.resetView();
    } else {
      this.svgView = defaultSvgView();
    }
  }

  #stopFollowingRider() {
    if (this.followingRider) {
      this.followingRider = false;
    }
    this.#lastFollowPosKey = '';
  }

  #centerOnRider() {
    const riderPos = resolveRiderMarkerPos(this.snapshot, this.trail);
    if (!riderPos) return;
    this.followingRider = true;
    this.#lastFollowPosKey = `${riderPos.x.toFixed(1)},${riderPos.y.toFixed(1)}`;
    this.#hasAutoFramed = true;
    if (this.#mapCtrl.mounted) {
      this.#mapCtrl.centerOnPoint(riderPos.x, riderPos.y);
    } else {
      const span = Math.min(this.svgView.w, 2200);
      this.svgView = { x: riderPos.x - span * 0.5, y: -riderPos.y - span * 0.5, w: span, h: span };
    }
  }

  /** @param {RoutePoint[]} points */
  #fitPoints(points) {
    if (points.length === 0) return;
    this.#stopFollowingRider();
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

    if (this.#mapCtrl.mounted) {
      const wide = this.clientWidth >= 901;
      const padding = wide
        ? {
            top: 64,
            bottom: 148,
            left: this.viewMode === 'edit' && !this.builderCollapsed ? 352 : 64,
            right: this.savedCollapsed ? 64 : 332,
          }
        : { top: 88, bottom: 28, left: 28, right: 28 };
      this.#mapCtrl.fitBounds(minX, maxX, minY, maxY, padding);
    } else {
      this.svgView = svgFitBounds(minX, maxX, minY, maxY);
    }
  }

  /**
   * Commit an immutable `RouteDraft` mutation onto `draftHistory` and trigger reactive re-snap.
   * @param {RouteDraft} next
   * @param {{ coalesceKey?: string | null }} [opts]
   * @returns {boolean}
   */
  #commitDraft(next, opts) {
    if (next === this.draft) return false;
    this.draftHistory = recordDraftEdit(this.draftHistory, this.draft, next, opts);
    this.#loadSeq += 1;
    this.feedback = null;
    this.draft = next;
    return true;
  }

  /** @param {number} x @param {number} y @param {string} [name] */
  #appendAnchor(x, y, name) {
    const next = appendControlPoint(this.draft, x, y, undefined, name);
    if (!this.#commitDraft(next)) return;
    this.focusedAnchorIdx = next.controlPoints.length - 1;
  }

  /** @param {number} index @param {number} x @param {number} y @returns {boolean} */
  #updateAnchorPosition(index, x, y) {
    const next = moveControlPoint(this.draft, index, x, y);
    if (!this.#commitDraft(next)) return false;
    this.focusedAnchorIdx = index;
    return true;
  }

  /** @param {number} index @param {number} x @param {number} y @returns {boolean} */
  #insertAnchor(index, x, y) {
    const clamped = Math.max(0, Math.min(this.draft.controlPoints.length, index));
    const next = insertControlPoint(this.draft, index, x, y);
    if (!this.#commitDraft(next)) return false;
    this.hoveredAnchorIdx = null;
    this.focusedAnchorIdx = clamped;
    return true;
  }

  /** @param {number} index @param {-1 | 1} delta */
  #moveAnchor(index, delta) {
    const next = reorderControlPoint(this.draft, index, delta);
    if (!this.#commitDraft(next)) return;
    this.hoveredAnchorIdx = null;
    this.focusedAnchorIdx = index + delta;
  }

  /** @param {number} index */
  #removeAnchor(index) {
    const next = removeControlPoint(this.draft, index);
    if (!this.#commitDraft(next)) return;
    this.hoveredAnchorIdx = null;
    if (this.focusedAnchorIdx === index) {
      this.focusedAnchorIdx = null;
    } else if (this.focusedAnchorIdx !== null && this.focusedAnchorIdx > index) {
      this.focusedAnchorIdx -= 1;
    }
  }

  /** @param {number} index */
  #focusAnchor(index) {
    const a = this.#routeView.displayPoints[index];
    if (!a) return;
    this.#stopFollowingRider();
    this.focusedAnchorIdx = index;
    if (this.#mapCtrl.mounted) {
      this.#mapCtrl.flyToAnchor(a.x, a.y);
    } else {
      const span = Math.min(this.svgView.w, 3600);
      this.svgView = { x: a.x - span * 0.5, y: -a.y - span * 0.5, w: span, h: span };
    }
  }

  /** @param {RouteDraft} targetDraft @param {DraftHistory} nextHistory */
  #applyHistoryState(targetDraft, nextHistory) {
    this.#cancelInteraction();
    this.#clearRoutingSnapTimer();
    this.#loadSeq += 1;
    this.#snapSeq += 1;
    this.#pendingSnap = null;
    this.#failedSnapKey = null;
    this.feedback = null;
    this.hoveredAnchorIdx = null;
    this.hoverRouteSample = null;
    this.draftHistory = nextHistory;
    this.draft = targetDraft;
    if (
      this.focusedAnchorIdx !== null &&
      this.focusedAnchorIdx >= targetDraft.controlPoints.length
    ) {
      this.focusedAnchorIdx = null;
    }
  }

  #undoDraftEdit() {
    const res = undoDraft(this.draftHistory, this.draft);
    if (!res) return;
    this.#applyHistoryState(res.draft, res.history);
  }

  #redoDraftEdit() {
    const res = redoDraft(this.draftHistory, this.draft);
    if (!res) return;
    this.#applyHistoryState(res.draft, res.history);
  }

  #enterEditMode() {
    this.viewMode = enterEditMode();
    this.draftHistory = EMPTY_DRAFT_HISTORY;
    this.builderCollapsed = false;
    this.mobileTab = 'builder';
    this.mobileSheetCollapsed = false;
    this.feedback = null;
    this.hoverRouteSample = null;
  }

  #exitEditMode() {
    this.#clearBuilder();
    this.draftHistory = EMPTY_DRAFT_HISTORY;
    this.recordingsOpen = false;
    this.viewMode = exitEditMode();
  }

  #clearBuilder() {
    this.#cancelInteraction();
    this.#clearRoutingSnapTimer();
    this.#lastGeomSnapKey = null;
    this.#loadSeq += 1;
    this.#snapSeq += 1;
    this.#lastSnapKey = null;
    this.#failedSnapKey = null;
    this.#pendingSnap = null;
    this.draft = EMPTY_DRAFT;
    this.draftHistory = EMPTY_DRAFT_HISTORY;
    this.derivedSnap = null;
    this.snapping = false;
    this.feedback = null;
    this.focusedAnchorIdx = null;
    this.hoveredAnchorIdx = null;
    this.hoverRouteSample = null;
    this.showAllRoutePoints = false;
    this.svgRubberBand = [];
    this.svgLineHover = null;
  }

  /** @param {boolean} loop */
  #setLoopRoute(loop) {
    this.#commitDraft(setDraftLoop(this.draft, loop));
  }

  /** @param {boolean} reverse */
  #setReverseRoute(reverse) {
    const next = setDraftReverse(this.draft, reverse);
    if (!this.#commitDraft(next)) return;
    this.hoverRouteSample = null;
  }

  /** @param {Partial<RoutingOptions>} patch */
  #setRoutingOptions(patch) {
    const keys = Object.keys(patch).sort().join(',');
    const next = setDraftRouting(this.draft, patch);
    this.#commitDraft(next, { coalesceKey: keys ? `routing:${keys}` : null });
  }

  /**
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
      const res = await this.client.snapRoute(
        reqAnchors,
        draft.loopRoute,
        normalizeRoutingOptions(draft.routing),
      );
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
    const view = this.#routeView;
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
        routing: normalizeRoutingOptions(this.draft.routing),
        anchors: anchorsToSave,
        ...(snapData?.waypoints?.length ? { waypoints: snapData.waypoints } : {}),
        ...(snapData?.geometry?.length ? { geometry: snapData.geometry } : {}),
        ...(snapData?.surface ? { surface: snapData.surface } : {}),
        ...(snapData?.surface_spans?.length ? { surface_spans: snapData.surface_spans } : {}),
      });
      this.#clearBuilder();
      this.recordingsOpen = false;
      this.viewMode = exitEditMode();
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
    this.#clearRoutingSnapTimer();
    this.#loadSeq += 1;
    this.#snapSeq += 1;
    const nextDraft = draftFromSavedRoute(route);
    const seededSnap = derivedSnapFromSavedRoute(nextDraft, route);
    this.#pendingSnap = null;
    this.#failedSnapKey = null;
    this.#lastGeomSnapKey = draftGeometryKey(nextDraft);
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
    this.hoverRouteSample = null;
    this.draftHistory = EMPTY_DRAFT_HISTORY;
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
  async #onRideRouteClick(route) {
    if (!this.client) return;
    this.#disarmDelete();
    this.startChoice = null;
    const riderPos = resolveRiderMarkerPos(this.snapshot, this.trail);
    if (!riderPos) {
      await this.#startRoute(route, 'start');
      return;
    }
    try {
      const def = await this.client.getRoute(route.id);
      const rawPts = def.geometry.length >= 2 ? def.geometry : def.waypoints;
      if (rawPts.length < 2) {
        await this.#startRoute(route, 'start');
        return;
      }
      const isEditingThis = this.draft.editingRouteId === route.id;
      const rev = isEditingThis ? this.draft.reverseRoute : route.reverse;
      const pts = rev ? [...rawPts].reverse() : rawPts;
      const distToStartM = Math.hypot(pts[0].x - riderPos.x, pts[0].y - riderPos.y);
      if (Number.isFinite(distToStartM) && distToStartM > 120) {
        const proj = projectPointOntoRoute(pts, riderPos.x, riderPos.y, false);
        const distToNearestM =
          proj && Number.isFinite(proj.distToLineM) ? proj.distToLineM : distToStartM;
        this.startChoice = { route, distToStartM, distToNearestM };
        return;
      }
    } catch {
      // Fall back to direct start if fetching route geometry fails.
    }
    await this.#startRoute(route, 'start');
  }

  /**
   * @param {RouteSummary} route
   * @param {'start' | 'nearest'} [startMode]
   */
  async #startRoute(route, startMode = 'start') {
    if (!this.client) return;
    this.startChoice = null;
    this.feedback = null;
    try {
      const isEditingThis = this.draft.editingRouteId === route.id;
      await this.client.activateRoute(route.id, {
        loop_route: isEditingThis ? this.draft.loopRoute : route.loop_route,
        reverse: isEditingThis ? this.draft.reverseRoute : route.reverse,
        start_mode: startMode,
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

  /* ---------- Interactive SVG Basemap Fallback Handlers ---------- */

  /** @param {WheelEvent} ev */
  #onSvgWheel(ev) {
    this.#hasAutoFramed = true;
    if (this.selectedLandmark) {
      this.selectedLandmark = null;
    }
    ev.preventDefault();
    const factor = ev.deltaY > 0 ? 1.2 : 0.82;
    this.svgView = svgZoomView(this.svgView, factor);
  }

  /** @param {number} idx @param {PointerEvent} ev */
  #onSvgAnchorPointerDown(idx, ev) {
    if (this.viewMode !== 'edit' || ev.button !== 0) return;
    const svgEl = this.querySelector('.routes-svg-canvas');
    if (!(svgEl instanceof SVGSVGElement)) return;
    const view = this.#routeView;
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
    if (!canShowLineHover(this.#interaction)) {
      return;
    }
    const svgEl = this.querySelector('.routes-svg-canvas');
    if (!(svgEl instanceof SVGSVGElement)) return;
    const pt = svgClientToWorld(svgEl, this.svgView, ev.clientX, ev.clientY);
    if (!pt) return;
    this.#setHoverFromWorld(pt[0], pt[1]);
    if (this.viewMode === 'edit' && this.draft.controlPoints.length >= 2) {
      const leg = this.#findClosestLeg(pt[0], pt[1]);
      this.svgLineHover = leg ? { x: leg.closestX, y: leg.closestY } : null;
    }
  }

  /** @param {PointerEvent} ev */
  #onSvgRoutePointerDown(ev) {
    if (this.viewMode !== 'edit' || ev.button !== 0 || this.draft.controlPoints.length < 2) return;
    const svgEl = this.querySelector('.routes-svg-canvas');
    if (!(svgEl instanceof SVGSVGElement)) return;
    const pt = svgClientToWorld(svgEl, this.svgView, ev.clientX, ev.clientY);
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
          cur.moved || Math.hypot(ev.clientX - cur.startX, ev.clientY - cur.startY) >= 4;
        if (!moved) return;
        const pt = svgClientToWorld(el, this.svgView, ev.clientX, ev.clientY);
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
        const pt = svgClientToWorld(el, this.svgView, ev.clientX, ev.clientY);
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
          this.#stopFollowingRider();
          if (this.selectedLandmark) {
            this.selectedLandmark = null;
          }
          this.svgView = { ...this.svgView, x: viewBox.x, y: viewBox.y };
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
        if (this.selectedLandmark) {
          this.selectedLandmark = null;
        }
        if (this.viewMode !== 'edit') return;
        const el = /** @type {SVGSVGElement} */ (ev.currentTarget);
        const pt = svgClientToWorld(el, this.svgView, ev.clientX, ev.clientY);
        if (!pt) return;
        this.#appendAnchor(pt[0], pt[1]);
        return;
      }
      case 'idle':
      case 'just-committed':
        return;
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

  #renderRoutingControls() {
    const r = normalizeRoutingOptions(this.draft.routing);
    const isDefault = isDefaultRoutingOptions(r);
    const summary = summarizeRoutingOptions(r);

    /** @type {ReadonlyArray<{ key: 'balanced' | 'prefer_paved' | 'prefer_dirt'; label: string }>} */
    const surfaces = [
      { key: 'balanced', label: 'Balanced' },
      { key: 'prefer_paved', label: 'Paved' },
      { key: 'prefer_dirt', label: 'Dirt' },
    ];

    /**
     * @type {ReadonlyArray<{
     *   field: 'highway_penalty' | 'oneway_penalty' | 'alley_penalty' | 'backtrack_penalty' | 'uturn_penalty_m';
     *   label: string;
     *   min: number;
     *   max: number;
     *   step: number;
     *   unit: string;
     *   digits: number;
     *   testId: string;
     * }>}
     */
    const sliders = [
      {
        field: 'highway_penalty',
        label: 'Highway penalty',
        min: 1.0,
        max: 10.0,
        step: 0.5,
        unit: '×',
        digits: 1,
        testId: 'slider-routing-highway',
      },
      {
        field: 'oneway_penalty',
        label: 'One-way penalty',
        min: 1.0,
        max: 10.0,
        step: 0.5,
        unit: '×',
        digits: 1,
        testId: 'slider-routing-oneway',
      },
      {
        field: 'alley_penalty',
        label: 'Alley penalty',
        min: 1.0,
        max: 10.0,
        step: 0.2,
        unit: '×',
        digits: 1,
        testId: 'slider-routing-alley',
      },
      {
        field: 'backtrack_penalty',
        label: 'Backtrack penalty',
        min: 1.0,
        max: 10.0,
        step: 0.2,
        unit: '×',
        digits: 1,
        testId: 'slider-routing-backtrack',
      },
      {
        field: 'uturn_penalty_m',
        label: 'U-turn penalty',
        min: 0,
        max: 500,
        step: 10,
        unit: ' m',
        digits: 0,
        testId: 'slider-routing-uturn',
      },
    ];

    return html`
      <div class="routing-section" data-testid="routing-section">
        <button
          type="button"
          class="routing-toggle-btn"
          data-testid="btn-toggle-routing"
          aria-expanded=${String(this.routingOpen)}
          @click=${() => {
            this.routingOpen = !this.routingOpen;
          }}
        >
          <span class="routing-toggle-label">Routing</span>
          <span class="routing-toggle-right">
            <span
              class="routing-summary-badge ${isDefault ? '' : 'is-custom'}"
              data-testid="routing-summary-badge"
            >
              ${summary}
            </span>
            ${renderChevronIcon(!this.routingOpen)}
          </span>
        </button>

        ${
          this.routingOpen
            ? html`
                <div class="routing-body" data-testid="routing-panel">
                  <div class="routing-group">
                    <span class="lcd-label">SURFACE</span>
                    <div
                      class="seg-control is-full"
                      role="group"
                      aria-label="Routing surface preference"
                      data-testid="seg-routing-surface"
                    >
                      ${surfaces.map(
                        (s) => html`
                          <button
                            type="button"
                            class="seg-btn"
                            aria-pressed=${String(r.surface_preference === s.key)}
                            @click=${() => this.#setRoutingOptions({ surface_preference: s.key })}
                          >
                            ${s.label}
                          </button>
                        `,
                      )}
                    </div>
                  </div>

                  <div class="routing-group">
                    <span class="lcd-label">HIGHWAYS</span>
                    <div
                      class="seg-control is-full"
                      role="group"
                      aria-label="Highway avoidance preset"
                      data-testid="seg-routing-highways"
                    >
                      ${HIGHWAY_PRESETS.map(
                        (preset) => html`
                          <button
                            type="button"
                            class="seg-btn"
                            aria-pressed=${String(Math.abs(r.highway_penalty - preset.value) < 0.01)}
                            @click=${() =>
                              this.#setRoutingOptions({ highway_penalty: preset.value })}
                          >
                            ${preset.label}
                          </button>
                        `,
                      )}
                    </div>
                  </div>

                  <div class="routing-sliders">
                    ${sliders.map((s) => {
                      const val = r[s.field];
                      return html`
                        <div class="routing-slider-row">
                          <div class="routing-slider-head">
                            <label for=${s.testId}>${s.label}</label>
                            <span class="routing-slider-val">${val.toFixed(s.digits)}${s.unit}</span>
                          </div>
                          <input
                            id=${s.testId}
                            type="range"
                            class="routing-slider"
                            data-testid=${s.testId}
                            min=${String(s.min)}
                            max=${String(s.max)}
                            step=${String(s.step)}
                            .value=${String(val)}
                            @input=${(/** @type {Event} */ e) => {
                              const parsed = Number(
                                /** @type {HTMLInputElement} */ (e.currentTarget).value,
                              );
                              if (Number.isFinite(parsed)) {
                                this.#setRoutingOptions({ [s.field]: parsed });
                              }
                            }}
                          />
                        </div>
                      `;
                    })}
                  </div>

                  ${
                    !isDefault
                      ? html`
                          <button
                            type="button"
                            class="keycap compact routing-reset-btn"
                            data-testid="btn-routing-reset"
                            @click=${() => this.#setRoutingOptions({ ...DEFAULT_ROUTING_OPTIONS })}
                          >
                            Reset Defaults
                          </button>
                        `
                      : null
                  }
                </div>
              `
            : null
        }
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

  #renderFeedbackToast() {
    if (!this.feedback) return null;
    const isErr = this.feedback.tone === 'err';
    return html`
      <div
        class="routes-feedback is-${this.feedback.tone}"
        role=${isErr ? 'alert' : 'status'}
        aria-live=${isErr ? 'assertive' : 'polite'}
        data-testid="routes-feedback"
        data-map-theme=${this.mapTheme}
      >
        <span class="routes-feedback-text">${this.feedback.text}</span>
        <button
          type="button"
          class="toast-close-btn"
          aria-label="Dismiss message"
          @click=${() => {
            this.feedback = null;
          }}
        >
          ×
        </button>
      </div>
    `;
  }

  #renderLandmarkPopover() {
    const sel = this.selectedLandmark;
    if (!sel) return null;
    const { landmark, x, y } = sel;
    const frame = this.querySelector('.routes-map-frame');
    const fw = frame ? frame.clientWidth : 960;
    const popW = 264;
    const left = Math.max(12, Math.min(fw - popW - 12, Math.round(x - popW * 0.5)));
    const placeBelow = y < 220;
    const top = placeBelow ? Math.max(60, Math.round(y + 14)) : Math.max(12, Math.round(y - 14));
    const imgUrl = normalizeLandmarkScreenshotUrl(landmark.screenshot);
    const showImg = Boolean(imgUrl) && this.landmarkImgFailedId !== landmark.id;
    const catLabel = landmarkCategoryLabel(landmark.category);
    const iconId = landmarkIconId(landmark.category);

    return html`
      <aside
        class="landmark-popover ${placeBelow ? 'is-below' : ''}"
        data-testid="landmark-popover"
        data-map-theme=${this.mapTheme}
        role="dialog"
        aria-label=${landmark.name}
        style="--lm-x: ${left}px; --lm-y: ${top}px;"
        @pointerdown=${(/** @type {PointerEvent} */ e) => e.stopPropagation()}
        @click=${(/** @type {MouseEvent} */ e) => e.stopPropagation()}
      >
        <div class="landmark-popover-head">
          <span class="landmark-popover-cat">
            ${renderPoiIconSvg(iconId, 16)}
            ${catLabel}
          </span>
          <button
            type="button"
            class="landmark-popover-close"
            data-testid="btn-landmark-close"
            aria-label="Close landmark details"
            @click=${() => {
              this.selectedLandmark = null;
            }}
          >
            ×
          </button>
        </div>
        ${
          showImg
            ? html`<img
                class="landmark-popover-img"
                data-testid="landmark-popover-img"
                src=${imgUrl}
                alt=${landmark.name}
                loading="lazy"
                @error=${() => {
                  this.landmarkImgFailedId = landmark.id;
                }}
              />`
            : null
        }
        <h3 class="landmark-popover-title" data-testid="landmark-popover-title">${landmark.name}</h3>
        <div class="landmark-popover-actions">
          <button
            type="button"
            class="keycap compact primary"
            data-testid="btn-landmark-add-route"
            @click=${() => this.#addLandmarkToRoute(landmark)}
          >
            Add to Route
          </button>
        </div>
      </aside>
    `;
  }

  #renderLandmarksLegend() {
    if (!this.#landmarksVisible()) return null;
    return html`
      <aside
        class="roads-legend landmarks-legend"
        aria-label="Landmark categories"
        data-testid="landmarks-legend"
        data-map-theme=${this.mapTheme}
      >
        ${LANDMARK_COLOR_KEY.map(
          (item) => html`
            <div class="roads-legend-item" data-landmark-key=${item.key}>
              ${renderPoiIconSvg(item.icon, 16)}
              <span class="roads-legend-label">${item.label}</span>
            </div>
          `,
        )}
        ${
          this.landmarksState === 'loading'
            ? html`<span class="roads-legend-note">Loading…</span>`
            : this.landmarksState === 'error' && this.landmarksError
              ? html`<span class="roads-legend-note is-err">${this.landmarksError}</span>`
              : this.landmarksData && this.landmarksData.length === 0
                ? html`<span class="roads-legend-note is-wrap">No landmarks cached</span>`
                : null
        }
      </aside>
    `;
  }

  #renderMapAttribution() {
    const hasShields = Boolean(this.shieldsData && this.shieldsData.length > 0);
    const hasVisibleLandmarks = Boolean(
      this.#landmarksVisible() && this.landmarksData && this.landmarksData.length > 0,
    );
    if (!hasShields && !hasVisibleLandmarks) return null;
    return html`
      <div
        class="map-attribution"
        data-testid="map-attribution"
        data-map-theme=${this.mapTheme}
      >
        ${MAP_ATTRIBUTION_TEXT}
      </div>
    `;
  }

  #renderRoadsLegend() {
    if (!this.#roadsVisible()) return null;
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
          this.roadsState === 'loading'
            ? html`<span class="roads-legend-note">Loading…</span>`
            : this.roadsState === 'error' && this.roadsError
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

  render() {
    const snap = this.snapshot;
    const activeRoute = snap?.active_route ?? null;
    const isImperial = this.isImperial;
    const riderPos = resolveRiderMarkerPos(snap, this.trail);
    const graphUnavailable = this.mapConfig !== null && !this.mapConfig.graph_loaded;
    const view = this.#routeView;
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
    const activeGeom = this.#activeOverlayGeometry();
    const zoomGeom = this.#zoomOverlayGeometry();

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
        <div
          class="routes-map-frame"
          data-testid="routes-map-frame"
          data-map-theme=${this.mapTheme}
        >
          ${
            this.engineState === 'maplibre'
              ? html`<div class="routes-maplibre-host" data-testid="routes-maplibre"></div>`
              : renderSvgFallbackMap({
                  view,
                  viewMode: this.viewMode,
                  svgView: this.svgView,
                  mapTheme: this.mapTheme,
                  basemap: this.basemap,
                  regions: this.regionsData,
                  landmarks: this.landmarksData,
                  showLandmarks: this.#landmarksVisible(),
                  selectedLandmarkId: this.selectedLandmark?.landmark.id ?? null,
                  svgRoads: this.#getSvgRoadPaths(),
                  activeGeom,
                  zoomGeom,
                  trail: this.trail,
                  svgRubberBand: this.svgRubberBand,
                  svgLineHover: this.svgLineHover,
                  hoverRouteSample: this.hoverRouteSample,
                  reverseRoute: this.draft.reverseRoute,
                  focusedAnchorIdx: this.focusedAnchorIdx,
                  interaction: this.#interaction,
                  riderPos,
                  onWheel: (ev) => this.#onSvgWheel(ev),
                  onPointerDown: (ev) => this.#onSvgPointerDown(ev),
                  onPointerMove: (ev) => this.#onSvgPointerMove(ev),
                  onPointerUp: (ev) => this.#onSvgPointerUp(ev),
                  onPointerCancel: () => this.#cancelInteraction(),
                  onRouteHover: (ev) => this.#onSvgRouteHover(ev),
                  onRouteLeave: () => {
                    if (this.#interaction.kind !== 'shaping-leg') this.svgLineHover = null;
                    this.#clearHoverSampleIfSource('map');
                  },
                  onRoutePointerDown: (ev) => this.#onSvgRoutePointerDown(ev),
                  onAnchorPointerDown: (idx, ev) => this.#onSvgAnchorPointerDown(idx, ev),
                  onFocusAnchor: (idx) => {
                    this.focusedAnchorIdx = idx;
                  },
                  onSelectLandmark: (landmark, point) => {
                    this.#selectLandmark(landmark, point);
                  },
                })
          }

          <div class="routes-map-top-right">
            <div
              class="routes-map-tools"
              role="toolbar"
              aria-label="Map tools"
              data-testid="routes-map-tools"
              data-map-theme=${this.mapTheme}
            >
              <div
                class="routes-tool-group"
                role="group"
                aria-label="Map tile theme"
                data-testid="seg-map-theme"
              >
                <button
                  type="button"
                  class="routes-tool-btn ${this.mapTheme === 'day' ? 'is-selected' : ''}"
                  aria-label=${this.mapTheme === 'night' ? 'Day map' : 'Night map'}
                  aria-pressed=${String(this.mapTheme === 'day')}
                  title=${this.mapTheme === 'night' ? 'Switch to Day map' : 'Switch to Night map'}
                  @click=${() => this.#setMapTheme(this.mapTheme === 'night' ? 'day' : 'night')}
                >
                  ${renderMapToolIcon(this.mapTheme === 'night' ? 'sun' : 'moon')}
                </button>
              </div>
              <span class="routes-tool-sep" aria-hidden="true"></span>
              ${
                this.engineState !== 'maplibre'
                  ? html`
                      <button
                        type="button"
                        class="routes-tool-btn"
                        data-testid="btn-map-fit"
                        aria-label="Reset map view"
                        title="Reset map view"
                        @click=${() => this.#resetView()}
                      >
                        ${renderMapToolIcon('fit')}
                      </button>
                    `
                  : null
              }
              <button
                type="button"
                class="routes-tool-btn routes-roads-toggle ${this.#roadsVisible() ? 'is-selected' : ''} ${this.roadsState === 'loading' ? 'is-loading' : ''}"
                data-testid="toggle-roads-layer"
                aria-label="Roads"
                aria-pressed=${String(this.#roadsVisible())}
                title=${
                  this.roadsState === 'error' && this.roadsError
                    ? `Roads overlay error: ${this.roadsError}`
                    : this.roadsState === 'loading'
                      ? 'Loading road surface overlay…'
                      : 'Toggle vector road-graph surface overlay'
                }
                @click=${() => this.#toggleRoads()}
              >
                ${renderMapToolIcon('roads')}
              </button>
              <button
                type="button"
                class="routes-tool-btn routes-roads-toggle ${this.#landmarksVisible() ? 'is-selected' : ''} ${this.landmarksState === 'loading' ? 'is-loading' : ''}"
                data-testid="toggle-landmarks-layer"
                aria-label="Landmarks"
                aria-pressed=${String(this.#landmarksVisible())}
                title=${
                  this.landmarksState === 'error' && this.landmarksError
                    ? `Landmarks error: ${this.landmarksError}`
                    : this.landmarksState === 'loading'
                      ? 'Loading scenic landmarks…'
                      : 'Toggle curated scenic landmarks'
                }
                @click=${() => this.#toggleLandmarks()}
              >
                ${renderMapToolIcon('landmarks')}
              </button>
              <button
                type="button"
                class="routes-tool-btn routes-center-btn ${this.followingRider ? 'is-active is-selected' : ''} ${riderPos && !riderPos.isLive ? 'is-last-known' : ''}"
                data-testid="btn-center-rider"
                data-rider-state=${riderPos ? (riderPos.isLive ? 'live' : 'last-known') : 'none'}
                aria-pressed=${String(this.followingRider)}
                aria-label=${
                  this.followingRider
                    ? 'Tracking rider (pan map to stop)'
                    : riderPos
                      ? riderPos.isLive
                        ? 'Center on rider'
                        : 'Center on last known position'
                      : 'Current position unavailable'
                }
                ?disabled=${!riderPos}
                title=${
                  this.followingRider
                    ? 'Tracking rider (pan map to stop)'
                    : riderPos
                      ? riderPos.isLive
                        ? 'Center on rider'
                        : 'Center on last known position (game offline)'
                      : 'Current position unavailable (game offline)'
                }
                @click=${() => this.#centerOnRider()}
              >
                ${renderMapToolIcon('center')}
              </button>
              <span class="routes-tool-sep" aria-hidden="true"></span>
              <div class="routes-zoom-pair" role="group" aria-label="Map zoom controls">
                <button
                  type="button"
                  class="routes-tool-btn routes-zoom-btn"
                  data-testid="btn-map-zoom-in"
                  title="Zoom in"
                  aria-label="Zoom in"
                  @click=${() => this.#zoomIn()}
                >
                  ${renderMapToolIcon('zoom-in')}
                </button>
                <button
                  type="button"
                  class="routes-tool-btn routes-zoom-btn"
                  data-testid="btn-map-zoom-out"
                  title="Zoom out"
                  aria-label="Zoom out"
                  @click=${() => this.#zoomOut()}
                >
                  ${renderMapToolIcon('zoom-out')}
                </button>
              </div>
            </div>

            ${
              this.#roadsVisible() || this.#landmarksVisible()
                ? html`
                    <div class="routes-legends-stack" data-testid="routes-legends-stack">
                      ${this.#renderRoadsLegend()}
                      ${this.#renderLandmarksLegend()}
                    </div>
                  `
                : null
            }
          </div>

          ${renderElevationProfile({
            view,
            viewMode: this.viewMode,
            reverseDraft: this.draft.reverseRoute,
            activeRoute,
            activeRouteDef: this.activeRouteDef,
            activeGeom,
            graphLoaded: Boolean(this.mapConfig?.graph_loaded),
            isImperial,
            chartWidth: this.elevChartWidth,
            zoomWindow: this.elevZoomWindow,
            zoomSelect: this.elevZoomSelect,
            gradeLegendOpen: this.gradeLegendOpen,
            hoverSample: this.hoverRouteSample,
            onHoverDistance: (distM) => this.#setHoverFromDistance(distM),
            onPlotPointerDown: (ev, total2d, v0, v1, padL, pW, sW) =>
              this.#onElevPlotPointerDown(ev, total2d, v0, v1, padL, pW, sW),
            onPlotPointerMove: (ev, total2d, v0, v1, padL, pW, sW) =>
              this.#onElevPlotPointerMove(ev, total2d, v0, v1, padL, pW, sW),
            onPlotPointerUp: (ev, total2d) => this.#onElevPlotPointerUp(ev, total2d),
            onPlotPointerCancel: () => this.#onElevPlotPointerCancel(),
            onPlotDoubleClick: () => this.#resetElevZoom(),
            onResetZoom: () => this.#resetElevZoom(),
            onMinimapPointerDown: (ev, mode, total2d, padL, pW, sW) =>
              this.#onElevMinimapPointerDown(ev, mode, total2d, padL, pW, sW),
            onMinimapPointerMove: (ev, total2d, padL, pW, sW) =>
              this.#onElevMinimapPointerMove(ev, total2d, padL, pW, sW),
            onMinimapPointerUp: () => this.#onElevMinimapPointerUp(),
            onMinimapPointerCancel: () => this.#onElevMinimapPointerCancel(),
            onGradeLegendToggle: () => this.#toggleGradeLegend(),
            onGradeLegendHover: (open) => this.#hoverGradeLegend(open),
          })}
          ${this.#renderFeedbackToast()}
          ${this.#renderLandmarkPopover()}
          ${this.#renderMapAttribution()}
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
                      Cancel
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
                    <div class="routes-card-head routes-builder-head">
                      <input
                        type="text"
                        class="route-name-input is-header"
                        data-testid="input-route-name"
                        aria-label="Route name"
                        placeholder="Untitled route…"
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
                      <div class="routes-card-head-actions">
                        ${
                          this.snapping
                            ? html`<span class="status-token is-warn">SNAPPING</span>`
                            : graphUnavailable && this.builderCollapsed
                              ? html`<span class="status-token is-nominal" title="Road graph unavailable — using direct chords">Chord</span>`
                              : hasUnsnappedLegs
                                ? html`<span class="status-token is-warn" data-testid="routes-unsnapped-badge" title="Some off-road segments fell back to straight lines">Off-road</span>`
                                : null
                        }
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
              <div class="routes-builder-commit-bar">
                <button
                  type="button"
                  class="keycap compact"
                  data-testid="btn-exit-edit"
                  @click=${() => this.#exitEditMode()}
                >
                  Cancel
                </button>
                <button
                  type="button"
                  class="keycap compact primary"
                  data-testid="btn-route-save"
                  ?disabled=${pointCount < 2 || this.saving || this.snapping}
                  @click=${() => this.#saveCurrentRoute()}
                >
                  ${this.saving ? 'Saving…' : 'Save'}
                </button>
              </div>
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
                  title="Undo (Ctrl+Z)"
                  ?disabled=${this.draftHistory.undoStack.length === 0}
                  @click=${() => this.#undoDraftEdit()}
                >
                  Undo
                </button>
                <button
                  type="button"
                  class="keycap compact"
                  data-testid="btn-route-redo"
                  title="Redo (Ctrl+Shift+Z)"
                  ?disabled=${this.draftHistory.redoStack.length === 0}
                  @click=${() => this.#redoDraftEdit()}
                >
                  Redo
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

              ${this.#renderRoutingControls()}

              ${this.#renderRoutePointsList(view)}

              ${
                pointCount === 0 && !this.recordingsOpen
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
                          const fullSurfaceText = routeSurface
                            .map((s) => `${s.pct}% ${s.label}`)
                            .join(' · ');
                          const activeProgressText =
                            isActive && activeRoute
                              ? activeRoute.finished
                                ? 'ACTIVE · Done'
                                : activeRoute.distance_done_m > 0
                                  ? `ACTIVE · ${formatDistance(activeRoute.distance_done_m, isImperial)} / ${formatDistance(activeRoute.total_distance_m, isImperial)}`
                                  : `ACTIVE · ${formatDistance(activeRoute.distance_remaining_m, isImperial)} left`
                              : '';
                          return html`
                            <article
                              class="route-card ${isActive ? 'is-active' : ''} ${isEditing ? 'is-editing' : ''}"
                              data-testid="route-item-${r.id}"
                            >
                              <div class="route-card-head">
                                ${renderShapeThumbnail(r.shape_preview, isActive)}
                                <div class="route-card-title">
                                  <h3 title=${r.name}>${r.name}</h3>
                                  <span class="route-card-meta">
                                    <span>${formatDistance(r.total_distance_m, isImperial)} · +${formatElevation(r.elev_gain_m, isImperial)}</span>
                                    ${r.loop_route ? html`<span class="route-card-tag">LOOP</span>` : null}
                                    ${r.reverse ? html`<span class="route-card-tag">REV</span>` : null}
                                  </span>
                                  ${
                                    isActive && activeRoute
                                      ? html`
                                          <span
                                            class="route-active-progress"
                                            data-testid="routes-active-progress"
                                          >
                                            ${activeProgressText}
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
                                            role="img"
                                            aria-label=${fullSurfaceText}
                                            title=${fullSurfaceText}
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
                                    : this.startChoice?.route.id === r.id
                                      ? html`
                                          <div
                                            class="route-start-choice"
                                            data-testid="route-start-choice-${r.id}"
                                          >
                                            <button
                                              type="button"
                                              class="keycap compact primary"
                                              data-testid="btn-start-nearest"
                                              @click=${() => this.#startRoute(r, 'nearest')}
                                            >
                                              Join Closest · ${formatNextWpDist(this.startChoice.distToNearestM, isImperial)}
                                            </button>
                                            <button
                                              type="button"
                                              class="keycap compact"
                                              data-testid="btn-start-from-start"
                                              @click=${() => this.#startRoute(r, 'start')}
                                            >
                                              Route to Start · ${formatNextWpDist(this.startChoice.distToStartM, isImperial)}
                                            </button>
                                            <button
                                              type="button"
                                              class="route-icon-btn"
                                              data-testid="btn-start-choice-cancel"
                                              aria-label="Cancel start choice"
                                              title="Cancel"
                                              @click=${() => {
                                                this.startChoice = null;
                                              }}
                                            >
                                              ×
                                            </button>
                                          </div>
                                        `
                                      : html`
                                          <div class="route-card-actions-main">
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
                                                      class="keycap compact primary"
                                                      data-testid="btn-route-start-${r.id}"
                                                      @click=${() => this.#onRideRouteClick(r)}
                                                    >
                                                      Ride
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
                                        </div>
                                        <div class="route-card-actions-util">
                                          <a
                                            class="route-icon-btn route-export-link"
                                            href=${this.client ? this.client.exportGpxUrl(r.id) : '#routes'}
                                            download="${r.id}.gpx"
                                            data-testid="btn-route-export-${r.id}"
                                            aria-label="Export GPX"
                                            title="Export GPX"
                                          >
                                            ${renderRouteCardIcon('export')}
                                          </a>
                                          <button
                                            type="button"
                                            class="route-icon-btn is-danger"
                                            data-testid="btn-route-delete-${r.id}"
                                            aria-label="Delete route"
                                            title="Delete route"
                                            @click=${() => this.#armDelete(r.id)}
                                          >
                                            ${renderRouteCardIcon('delete')}
                                          </button>
                                        </div>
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
      </div>
    `;
  }
}

customElements.define('gtb-routes-view', GtbRoutesView);
