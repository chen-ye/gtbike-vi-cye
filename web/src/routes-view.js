import { LitElement, html, svg } from 'lit';
import {
  LANDMARK_COLOR_KEY,
  MAP_ATTRIBUTION_TEXT,
  gameToLngLat,
  isWebGLAvailable,
  landmarkCategoryLabel,
  lngLatToGame,
  normalizeLandmarkScreenshotUrl,
  prefersReducedMotion,
} from './map-common.js';
import { landmarkIconId, renderPoiIconSvg } from './map-icons.js';
import { formatRoutesHash, parseRoutesHashParams } from './map-url-state.js';
import { resolveRiderMarkerPos } from './ride-store.js';
import { IDLE, canSyncMarkers, cancelInteraction, isInteractiveDrag } from './route-interaction.js';
import {
  BIKE_COLORS,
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
  resolveBikeLayerDefault,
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
  renderElevationProfile,
  renderShapeThumbnail,
  renderTinySparkline,
} from './routes-elevation.js';
import {
  ROAD_LAYER_SPECS,
  ROAD_LEGEND_ITEMS,
  RoutesMapLibreController,
  roadColorForTheme,
} from './routes-maplibre.js';
import { formatDistance, formatElevation, formatNextWpDist } from './telemetry-format.js';
import './ui/gtb-collapsible-section.js';
import './ui/gtb-floating-card.js';
import './ui/gtb-segmented.js';
import './ui/gtb-slider-field.js';
import {
  renderArrowDownIcon,
  renderArrowUpIcon,
  renderChevronIcon,
  renderCloseIcon,
  renderLayersIcon,
  renderWarningIcon,
} from './ui/icons.js';

export { gameToLngLat, lngLatToGame };

/**
 * @typedef {import('./client.js').BridgeClient} BridgeClient
 * @typedef {import('./client.js').UiSnapshot} UiSnapshot
 * @typedef {import('./client.js').RoutePoint} RoutePoint
 * @typedef {import('./client.js').RouteSummary} RouteSummary
 * @typedef {import('./client.js').RouteDefinition} RouteDefinition
 * @typedef {import('./client.js').RouteDetailResponse} RouteDetailResponse
 * @typedef {import('./client.js').RouteWarning} RouteWarning
 * @typedef {import('./client.js').MapConfig} MapConfig
 * @typedef {import('./client.js').MapSyncMode} MapSyncMode
 * @typedef {import('./client.js').MapHighwayShield} MapHighwayShield
 * @typedef {import('./client.js').MapLandmark} MapLandmark
 * @typedef {import('./client.js').MapRegionGroup} MapRegionGroup
 * @typedef {import('./client.js').MapRoadsPayload} MapRoadsPayload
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
 * @typedef {import('./routes-maplibre.js').HazardTooltipInfo} HazardTooltipInfo
 * @typedef {import('./routes-maplibre.js').MapEngineState} MapEngineState
 * @typedef {import('./routes-maplibre.js').RoadsOverlayState} RoadsOverlayState
 * @typedef {import('./ui/gtb-segmented.js').SegmentOption} SegmentOption
 */

const DELETE_CONFIRM_TIMEOUT_MS = 8000;
const FEEDBACK_DISMISS_TIMEOUT_MS = 4500;
const ROUTE_POINTS_COLLAPSE_THRESHOLD = 10;
const ROUTE_POINT_HIGHLIGHT_TIMEOUT_MS = 950;
const URL_STATE_DEBOUNCE_MS = 200;
const ROUTING_SNAP_DEBOUNCE_MS = 180;
const MAX_VISIBLE_WARNING_PILLS = 5;

/**
 * Crisp 18×18 Lucide-style stroke icons for the `#routes` map tools bar.
 * @param {'center' | 'zoom-in' | 'zoom-out'} icon
 */
function renderMapToolIcon(icon) {
  switch (icon) {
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
    roadsEnabled: { state: true },
    bikeEnabled: { state: true },
    roadsFetchState: { state: true },
    layersPopoverOpen: { state: true },
    hazardTooltip: { state: true },
    showAllWarnings: { state: true },
    mapConfig: { state: true },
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
    builderCollapsed: { state: true },
    savedCollapsed: { state: true },
    mobileTab: { state: true },
    mobileSheetCollapsed: { state: true },
    viewMode: { state: true },
    showAllRoutePoints: { state: true },
    routingOpen: { state: true },
    focusedAnchorIdx: { state: true },
    highlightedAnchorIdx: { state: true },
    hoveredAnchorIdx: { state: true },
    hoverRouteSample: { state: true },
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
  #highlightTimer = null;
  #scrollPointSeq = 0;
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
  #initialWantBike = false;
  /** @type {boolean | undefined} */
  #urlBikeOverride = undefined;
  #roadsFetchSeq = 0;
  #awaitingLocalRebuild = false;
  /** @type {Set<string>} */
  #resnappedAroundGapsIds = new Set();
  #landmarksFetchInFlight = false;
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
    this.engineState = isWebGLAvailable() ? 'maplibre' : 'webgl-error';
    this.roadsEnabled = false;
    this.bikeEnabled = false;
    /** @type {'idle' | 'loading' | 'ready' | 'error'} */
    this.roadsFetchState = 'idle';
    this.layersPopoverOpen = false;
    /** @type {HazardTooltipInfo | null} */
    this.hazardTooltip = null;
    this.showAllWarnings = false;
    /** @type {MapConfig | null} */
    this.mapConfig = null;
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
    this.highlightedAnchorIdx = null;
    /** @type {number | null} */
    this.hoveredAnchorIdx = null;
    /** @type {(RouteSample & { source: 'elevation' | 'map' }) | null} */
    this.hoverRouteSample = null;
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
    this.landmarksState = 'ready';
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
      getLandmarksVisible: () => this.#landmarksVisible(),
      getBikeVisible: () => this.bikeEnabled,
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
      onFocusAnchor: (idx, opts) => {
        this.focusedAnchorIdx = idx;
        if (opts?.scrollToRow) {
          this.#handleMapAnchorClickScroll(idx);
        }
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
      onHoverHazard: (info) => {
        if (info === null) {
          if (this.hazardTooltip && !this.hazardTooltip.pinned) {
            this.hazardTooltip = null;
          }
          return;
        }
        this.hazardTooltip = info;
      },
      onSelectHazard: (info) => {
        this.hazardTooltip = info;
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
        this.#mapCtrl.syncRoadsOverlay(this.roadsEnabled, this.roadsData, this.mapTheme);
        this.#mapCtrl.syncBikeOverlay(this.bikeEnabled, this.roadsData, this.mapTheme);
        this.#mapCtrl.syncRouteWarningHazards(this.#displayedRouteWarnings());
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
      onWebGLUnavailable: () => this.#markWebGLUnavailable(),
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
        if (this.layersPopoverOpen) {
          this.layersPopoverOpen = false;
          return;
        }
        if (this.gradeLegendOpen) {
          this.#gradeLegendPinned = false;
          this.gradeLegendOpen = false;
          return;
        }
        if (this.hazardTooltip) {
          this.hazardTooltip = null;
          return;
        }
        if (this.selectedLandmark) {
          this.selectedLandmark = null;
          return;
        }
        if (this.startChoice) {
          this.startChoice = null;
        }
        if (this.recordingsOpen) {
          this.recordingsOpen = false;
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
      const target = ev.target instanceof Element ? ev.target : null;
      if (this.gradeLegendOpen) {
        if (
          !target?.closest('[data-testid="btn-grade-legend"]') &&
          !target?.closest('[data-testid="grade-legend-popover"]')
        ) {
          this.#gradeLegendPinned = false;
          this.gradeLegendOpen = false;
        }
      }
      if (this.layersPopoverOpen) {
        if (
          !target?.closest('[data-testid="btn-map-layers"]') &&
          !target?.closest('[data-testid="map-layers-popover"]')
        ) {
          this.layersPopoverOpen = false;
        }
      }
      if (this.hazardTooltip?.pinned) {
        if (!target?.closest('[data-testid="hazard-tooltip"]')) {
          this.hazardTooltip = null;
        }
      }
    };
  }

  /** @returns {import('maplibre-gl').Map | null} */
  get mapInstance() {
    return this.#mapCtrl.map;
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
    this.#clearHighlightTimer();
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
      this.roadsEnabled = true;
      if (!this.roadsData) {
        if (isInitial) {
          this.#initialWantRoads = true;
        } else {
          void this.#loadRoads();
        }
      }
    } else if (!isInitial && this.roadsEnabled) {
      this.roadsEnabled = false;
    }

    if (typeof parsed.bike === 'boolean') {
      this.#urlBikeOverride = parsed.bike;
      this.bikeEnabled = parsed.bike;
      if (parsed.bike && !this.roadsData) {
        if (isInitial) {
          this.#initialWantBike = true;
        } else {
          void this.#loadRoads();
        }
      }
    } else if (isInitial) {
      this.#urlBikeOverride = undefined;
    }

    if (parsed.landmarks) {
      if (this.landmarksData) {
        this.landmarksState = 'ready';
      } else if (isInitial) {
        this.landmarksState = 'ready';
      } else if (!this.#landmarksVisible()) {
        void this.#loadLandmarks();
      }
    } else {
      if (this.#landmarksVisible()) {
        this.landmarksState = 'hidden';
        this.selectedLandmark = null;
      }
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
      } else if (this.#mapCtrl.mounted) {
        this.#mapCtrl.jumpToCamera(cam.x, cam.y, cam.z);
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

  #clearHighlightTimer() {
    if (this.#highlightTimer !== null) {
      window.clearTimeout(this.#highlightTimer);
      this.#highlightTimer = null;
    }
  }

  /** @param {number} idx */
  #triggerRowHighlight(idx) {
    this.#clearHighlightTimer();
    this.highlightedAnchorIdx = idx;
    this.#highlightTimer = window.setTimeout(() => {
      this.#highlightTimer = null;
      if (this.highlightedAnchorIdx === idx) {
        this.highlightedAnchorIdx = null;
      }
    }, ROUTE_POINT_HIGHLIGHT_TIMEOUT_MS);
  }

  /** @param {number} idx */
  #handleMapAnchorClickScroll(idx) {
    if (this.viewMode !== 'edit' || this.builderCollapsed) return;
    const totalPoints = this.#routeView.displayPoints.length;
    const allPointsVisible =
      totalPoints <= ROUTE_POINTS_COLLAPSE_THRESHOLD || this.showAllRoutePoints;
    if (!allPointsVisible) return;
    this.#triggerRowHighlight(idx);
    const seq = ++this.#scrollPointSeq;
    void this.updateComplete.then(() => {
      window.requestAnimationFrame(() => {
        if (
          seq !== this.#scrollPointSeq ||
          this.focusedAnchorIdx !== idx ||
          this.viewMode !== 'edit' ||
          this.builderCollapsed
        ) {
          return;
        }
        const curTotal = this.#routeView.displayPoints.length;
        if (curTotal > ROUTE_POINTS_COLLAPSE_THRESHOLD && !this.showAllRoutePoints) return;
        this.#scrollRoutePointRowIntoView(idx);
      });
    });
  }

  /** @param {number} idx */
  #scrollRoutePointRowIntoView(idx) {
    const list = this.querySelector('[data-testid="route-points-list"]');
    if (!(list instanceof HTMLElement) || list.clientHeight <= 0) return;
    const row = list.querySelector(`.route-point-row[data-point-index="${idx}"]`);
    if (!(row instanceof HTMLElement)) return;
    const listRect = list.getBoundingClientRect();
    const rowRect = row.getBoundingClientRect();
    if (listRect.height <= 0 || rowRect.height <= 0) return;
    const behavior = prefersReducedMotion() ? 'auto' : 'smooth';
    const innerTop = listRect.top + list.clientTop;
    const innerBottom = innerTop + list.clientHeight;
    let targetTop = list.scrollTop;
    if (rowRect.top < innerTop) {
      targetTop = Math.max(0, list.scrollTop + (rowRect.top - innerTop));
    } else if (rowRect.bottom > innerBottom) {
      targetTop = list.scrollTop + (rowRect.bottom - innerBottom);
    }
    const shift = targetTop - list.scrollTop;
    if (shift !== 0) {
      list.scrollTo({ top: targetTop, behavior });
    }
    const cardBody = list.closest('.glass-card-body');
    if (cardBody instanceof HTMLElement && cardBody.scrollHeight > cardBody.clientHeight) {
      const cbRect = cardBody.getBoundingClientRect();
      const cbInnerTop = cbRect.top + cardBody.clientTop;
      const cbInnerBottom = cbInnerTop + cardBody.clientHeight;
      const projTop = rowRect.top - shift;
      const projBottom = rowRect.bottom - shift;
      if (projTop < cbInnerTop) {
        cardBody.scrollTo({
          top: Math.max(0, cardBody.scrollTop + (projTop - cbInnerTop)),
          behavior,
        });
      } else if (projBottom > cbInnerBottom) {
        cardBody.scrollTo({
          top: cardBody.scrollTop + (projBottom - cbInnerBottom),
          behavior,
        });
      }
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
      roads: this.roadsEnabled || this.#initialWantRoads,
      landmarks: this.#landmarksVisible(),
      ...(typeof this.#urlBikeOverride === 'boolean' ? { bike: this.#urlBikeOverride } : {}),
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
    return this.roadsEnabled;
  }

  #landmarksVisible() {
    return this.landmarksState !== 'hidden';
  }

  /** @returns {RouteWarning[]} */
  #displayedRouteWarnings() {
    if (this.viewMode === 'edit' && this.#routeView.displayPoints.length >= 2) {
      return this.#routeView.warnings;
    }
    const def = /** @type {RouteDetailResponse | null} */ (this.activeRouteDef);
    return Array.isArray(def?.warnings) ? def.warnings : [];
  }

  #activeRouteHasDerelictWarning() {
    const activeRoute = this.snapshot?.active_route;
    if (!activeRoute) return false;
    const def = /** @type {RouteDetailResponse | null} */ (this.activeRouteDef);
    if (
      Array.isArray(def?.warnings) &&
      def.warnings.some((w) => w.kind === 'derelict_bridge_gap')
    ) {
      return true;
    }
    const summary = this.savedRoutes.find((r) => r.id === activeRoute.id);
    return Boolean(summary?.has_derelict_warning);
  }

  #draftHasDerelictWarning() {
    if (this.#routeView.warnings.some((w) => w.kind === 'derelict_bridge_gap')) {
      return true;
    }
    const editingId = this.draft.editingRouteId;
    if (!editingId || this.#resnappedAroundGapsIds.has(editingId)) {
      return false;
    }
    const summary = this.savedRoutes.find((r) => r.id === editingId);
    return Boolean(summary?.has_derelict_warning);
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
      if (changed.has('roadsEnabled') || changed.has('roadsData') || changed.has('mapTheme')) {
        this.#mapCtrl.syncRoadsOverlay(this.roadsEnabled, this.roadsData, this.mapTheme);
      }
      if (changed.has('bikeEnabled') || changed.has('roadsData') || changed.has('mapTheme')) {
        this.#mapCtrl.syncBikeOverlay(this.bikeEnabled, this.roadsData, this.mapTheme);
      }
      if (
        changed.has('draft') ||
        changed.has('derivedSnap') ||
        changed.has('viewMode') ||
        changed.has('activeRouteDef')
      ) {
        this.#mapCtrl.syncRouteWarningHazards(this.#displayedRouteWarnings());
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
    if (
      changed.has('mapTheme') ||
      changed.has('roadsEnabled') ||
      changed.has('bikeEnabled') ||
      changed.has('landmarksState')
    ) {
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
      const wantBike = resolveBikeLayerDefault(this.mapConfig, this.#urlBikeOverride);
      this.bikeEnabled = wantBike;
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
    const needRoadsPayload =
      this.#initialWantRoads ||
      this.#initialWantBike ||
      (this.bikeEnabled && Boolean(this.mapConfig?.graph_loaded));
    this.#initialWantRoads = false;
    this.#initialWantBike = false;
    if (needRoadsPayload && !this.roadsData) {
      void this.#loadRoads();
    }
    void this.#loadMapMetadataOverlays();
    this.#maybeAutoFrame();
  }

  async #loadMapMetadataOverlays() {
    if (!this.client) return;
    const wantLandmarks =
      this.#landmarksVisible() && !this.landmarksData && !this.#landmarksFetchInFlight;
    if (wantLandmarks) {
      this.#landmarksFetchInFlight = true;
      this.landmarksState = 'loading';
      this.landmarksError = null;
    }
    const [regionsRes, shieldsRes, landmarksRes] = await Promise.allSettled([
      this.client.getMapRegions(),
      this.client.getMapShields(),
      wantLandmarks ? this.client.getMapLandmarks() : Promise.resolve(null),
    ]);
    if (regionsRes.status === 'fulfilled' && Array.isArray(regionsRes.value)) {
      this.regionsData = regionsRes.value;
    }
    if (shieldsRes.status === 'fulfilled' && Array.isArray(shieldsRes.value)) {
      this.shieldsData = shieldsRes.value;
    }
    if (wantLandmarks) {
      this.#landmarksFetchInFlight = false;
      if (landmarksRes.status === 'fulfilled' && Array.isArray(landmarksRes.value)) {
        this.landmarksData = landmarksRes.value;
        if (this.landmarksState === 'loading') {
          this.landmarksState = 'ready';
        }
      } else if (landmarksRes.status === 'rejected') {
        const err = landmarksRes.reason;
        this.landmarksError = err instanceof Error ? err.message : 'Failed to load landmarks';
        if (this.landmarksState === 'loading') {
          this.landmarksState = 'error';
        }
      }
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
      if (cfg.map_sync_status === 'syncing' || cfg.graph_loading) {
        this.mapSyncing = true;
        return;
      }
      if (cfg.map_sync_status === 'error') {
        this.#awaitingLocalRebuild = false;
        this.mapSyncing = false;
        this.mapSyncError = cfg.map_sync_error ?? 'Road graph download failed.';
        this.#stopMapSyncPoll();
        return;
      }
      if (cfg.graph_loaded) {
        const finishedRebuild = this.#awaitingLocalRebuild;
        this.#awaitingLocalRebuild = false;
        this.mapSyncing = false;
        this.mapSyncError = null;
        this.#stopMapSyncPoll();
        const wantBike = resolveBikeLayerDefault(cfg, this.#urlBikeOverride);
        if (this.#urlBikeOverride === undefined && wantBike !== this.bikeEnabled) {
          this.bikeEnabled = wantBike;
        }
        if (finishedRebuild || (!prevLoaded && (this.roadsEnabled || this.bikeEnabled))) {
          this.roadsData = null;
          void this.#loadRoads(finishedRebuild);
        }
        if (!prevLoaded || finishedRebuild) {
          void this.#loadMapMetadataOverlays();
          void this.#refreshRoutes();
        }
        if (finishedRebuild) {
          this.feedback = { tone: 'ok', text: 'Local road graph rebuilt.' };
        }
        return;
      }
      this.#awaitingLocalRebuild = false;
      this.mapSyncing = false;
      this.#stopMapSyncPoll();
    } catch {
      // Keep polling on transient network blip while user waits.
    }
  }

  /**
   * @param {boolean} [force]
   * @param {MapSyncMode} [mode]
   */
  async #triggerMapSync(force = false, mode = undefined) {
    if (!this.client || this.mapSyncing) return;
    this.mapSyncing = true;
    this.mapSyncError = null;
    this.#awaitingLocalRebuild = mode === 'local';
    try {
      const res = await this.client.syncMapData(force, mode);
      if (res?.map_sync_status === 'error') {
        this.#awaitingLocalRebuild = false;
        this.mapSyncing = false;
        this.mapSyncError = res.error ?? 'Road graph sync failed.';
        return;
      }
      this.#startMapSyncPoll();
      void this.#pollMapConfigOnce();
    } catch (err) {
      this.#awaitingLocalRebuild = false;
      this.mapSyncing = false;
      this.mapSyncError = err instanceof Error ? err.message : 'Road graph sync failed.';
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

  #markWebGLUnavailable() {
    if (this.engineState === 'webgl-error') return;
    this.#cancelInteraction();
    this.#markersDirty = false;
    this.#mapCtrl.destroy();
    this.engineState = 'webgl-error';
  }

  /** @param {MapInteraction} next */
  #transition(next) {
    const prev = this.#interaction;
    this.#interaction = next;
    if (prev.kind === next.kind) return;

    if (prev.kind === 'shaping-leg' || prev.kind === 'dragging-anchor') {
      this.#mapCtrl.cleanupLegShapeListeners();
    }

    if (isInteractiveDrag(prev) && !isInteractiveDrag(next)) {
      this.#mapCtrl.syncRubberBand([]);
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
    const next = !this.roadsEnabled;
    this.roadsEnabled = next;
    if (next && !this.roadsData) {
      void this.#loadRoads();
    }
  }

  #toggleBike() {
    const next = !this.bikeEnabled;
    this.#urlBikeOverride = next;
    this.bikeEnabled = next;
    if (next && !this.roadsData) {
      void this.#loadRoads();
    }
  }

  #toggleLayersPopover() {
    this.layersPopoverOpen = !this.layersPopoverOpen;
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
    this.hazardTooltip = null;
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

  /** @param {boolean} [forceRefresh] */
  async #loadRoads(forceRefresh = false) {
    if (!this.client) return;
    if (!forceRefresh && this.roadsFetchState === 'loading') return;
    const seq = ++this.#roadsFetchSeq;
    this.roadsFetchState = 'loading';
    this.roadsError = null;
    try {
      /** @type {MapRoadsPayload} */
      const payload = forceRefresh
        ? await fetch('/api/map/roads', { cache: 'no-store' }).then(async (res) => {
            if (!res.ok) throw new Error(`Request failed (${res.status})`);
            return /** @type {MapRoadsPayload} */ (await res.json());
          })
        : await this.client.getMapRoads();
      if (seq !== this.#roadsFetchSeq) return;
      this.roadsData = payload;
      this.roadsFetchState = 'ready';
    } catch (err) {
      if (seq !== this.#roadsFetchSeq) return;
      this.roadsError = err instanceof Error ? err.message : 'Failed to load roads';
      this.roadsFetchState = 'error';
    }
  }

  /** @param {string | null} routeId */
  async #resnapAroundGaps(routeId) {
    if (!this.client) return;
    if (routeId && (this.viewMode !== 'edit' || this.draft.editingRouteId !== routeId)) {
      const seq = ++this.#loadSeq;
      this.feedback = null;
      try {
        const route = await this.client.getRoute(routeId);
        if (seq !== this.#loadSeq) return;
        this.#loadRouteIntoBuilder(route);
      } catch (err) {
        if (seq !== this.#loadSeq) return;
        const msg = err instanceof Error ? err.message : 'Failed to load route';
        this.feedback = { tone: 'err', text: msg };
        return;
      }
    }
    if (this.draft.controlPoints.length < 2) return;
    if (this.draft.editingRouteId) {
      this.#resnappedAroundGapsIds.add(this.draft.editingRouteId);
    }
    const nextDraft = setDraftRouting(this.draft, { avoid_stunt_jumps: true });
    this.#clearRoutingSnapTimer();
    this.#failedSnapKey = null;
    const key = draftSnapKey(nextDraft);
    this.#lastSnapKey = key;
    this.snapping = true;
    this.draft = nextDraft;
    this.feedback = {
      tone: 'info',
      text: 'Re-snapped draft around gaps. Review and click Save to update.',
    };
    void this.#syncDerivedSnap(key, nextDraft);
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
    this.#mapCtrl.zoomIn();
  }

  #zoomOut() {
    this.#mapCtrl.zoomOut();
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
    this.#mapCtrl.centerOnPoint(riderPos.x, riderPos.y);
  }

  /** @param {RoutePoint[]} points */
  #fitPoints(points) {
    if (points.length === 0) return;
    this.#stopFollowingRider();
    let minX = Number.POSITIVE_INFINITY;
    let maxX = Number.NEGATIVE_INFINITY;
    let minY = Number.NEGATIVE_INFINITY;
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
    this.#clearHighlightTimer();
    this.highlightedAnchorIdx = null;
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
    this.#mapCtrl.flyToAnchor(a.x, a.y);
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
    this.#clearHighlightTimer();
    this.highlightedAnchorIdx = null;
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
    this.#clearHighlightTimer();
    this.highlightedAnchorIdx = null;
    this.hoveredAnchorIdx = null;
    this.hoverRouteSample = null;
    this.showAllRoutePoints = false;
    this.showAllWarnings = false;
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
    this.showAllWarnings = false;
    this.focusedAnchorIdx = null;
    this.#clearHighlightTimer();
    this.highlightedAnchorIdx = null;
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

  /** @param {boolean} floating */
  #renderMapDownloadBanner(floating) {
    if (!this.mapConfig || this.mapConfig.graph_loaded || this.mapConfig.graph_loading) {
      return null;
    }
    const busy = this.mapSyncing || this.mapConfig.map_sync_status === 'syncing';
    const canLocal = Boolean(this.mapConfig.can_build_local_graph);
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
          <div class="routes-map-download-actions">
            ${
              canLocal
                ? html`
                    <button
                      type="button"
                      class="keycap compact primary"
                      data-testid="btn-banner-build-local-graph"
                      ?disabled=${busy}
                      @click=${() => this.#triggerMapSync(true, 'local')}
                    >
                      ${busy ? 'Building…' : 'Build Local Graph'}
                    </button>
                  `
                : null
            }
            <button
              type="button"
              class="keycap compact"
              data-testid="btn-download-road-graph"
              ?disabled=${busy}
              @click=${() => this.#triggerMapSync(false)}
            >
              ${busy ? 'Downloading…' : 'Download (~8 MB)'}
            </button>
          </div>
        </div>
        ${errText ? html`<p class="routes-map-download-err" role="alert">${errText}</p>` : null}
      </div>
    `;
  }

  #renderRoutingControls() {
    const r = normalizeRoutingOptions(this.draft.routing);
    const isDefault = isDefaultRoutingOptions(r);
    const summary = summarizeRoutingOptions(r);

    /** @type {readonly SegmentOption[]} */
    const surfaces = [
      { value: 'balanced', label: 'Balanced' },
      { value: 'prefer_paved', label: 'Paved', tone: 'sky' },
      { value: 'prefer_dirt', label: 'Dirt', tone: 'sky' },
    ];

    /** @type {readonly SegmentOption[]} */
    const highwayOptions = HIGHWAY_PRESETS.map((preset) => ({
      value: preset.id,
      label: preset.label,
      tone: preset.id === 'allow' ? undefined : 'amber',
    }));
    const activeHighwayPreset = HIGHWAY_PRESETS.find(
      (preset) => Math.abs(r.highway_penalty - preset.value) < 0.01,
    );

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

    const routingBody = html`
      <div class="routing-body">
        <div class="routing-group">
          <span class="section-kicker">SURFACE</span>
          <gtb-segmented
            full
            size="compact"
            label="Routing surface preference"
            data-testid="seg-routing-surface"
            .value=${r.surface_preference}
            .options=${surfaces}
            @gtb-change=${(/** @type {CustomEvent<{ value: string }>} */ ev) => {
              const val = ev.detail.value;
              if (val === 'balanced' || val === 'prefer_paved' || val === 'prefer_dirt') {
                this.#setRoutingOptions({ surface_preference: val });
              }
            }}
          ></gtb-segmented>
        </div>

        <div class="routing-group">
          <span class="section-kicker">HIGHWAYS</span>
          <gtb-segmented
            full
            size="compact"
            label="Highway avoidance preset"
            data-testid="seg-routing-highways"
            .value=${activeHighwayPreset?.id ?? ''}
            .options=${highwayOptions}
            @gtb-change=${(/** @type {CustomEvent<{ value: string }>} */ ev) => {
              const preset = HIGHWAY_PRESETS.find((p) => p.id === ev.detail.value);
              if (preset) {
                this.#setRoutingOptions({ highway_penalty: preset.value });
              }
            }}
          ></gtb-segmented>
        </div>

        <button
          type="button"
          class="routing-switch-row"
          role="switch"
          aria-checked=${String(r.avoid_stunt_jumps !== false)}
          data-testid="toggle-avoid-stunt-jumps"
          @click=${() =>
            this.#setRoutingOptions({ avoid_stunt_jumps: r.avoid_stunt_jumps === false })}
        >
          <span class="routing-switch-label">Avoid stunt jumps / broken bridges</span>
          <span
            class="routing-switch-track ${r.avoid_stunt_jumps !== false ? 'is-on' : ''}"
            aria-hidden="true"
          >
            <span class="routing-switch-thumb"></span>
          </span>
        </button>

        <div class="routing-sliders">
          ${sliders.map((s) => {
            const val = r[s.field];
            return html`
              <gtb-slider-field
                density="compact"
                input-id=${s.testId}
                input-test-id=${s.testId}
                label=${s.label}
                .min=${s.min}
                .max=${s.max}
                .step=${s.step}
                .value=${val}
                display-value=${`${val.toFixed(s.digits)}${s.unit}`}
                @gtb-input=${(/** @type {CustomEvent<{ value: number }>} */ ev) => {
                  const parsed = ev.detail.value;
                  if (Number.isFinite(parsed)) {
                    this.#setRoutingOptions({ [s.field]: parsed });
                  }
                }}
              ></gtb-slider-field>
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
    `;

    return html`
      <gtb-collapsible-section
        class="routing-section"
        data-testid="routing-section"
        label="Routing"
        ?open=${this.routingOpen}
        summary=${summary}
        ?summary-accent=${!isDefault}
        toggle-test-id="btn-toggle-routing"
        summary-test-id="routing-summary-badge"
        body-test-id="routing-panel"
        .body=${routingBody}
        @gtb-toggle=${(/** @type {CustomEvent<{ open: boolean }>} */ ev) => {
          this.routingOpen = ev.detail.open;
        }}
      ></gtb-collapsible-section>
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
          <span class="section-kicker">ROUTE POINTS</span>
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
            const isHighlighted = this.highlightedAnchorIdx === idx;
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
                class="route-point-row ${isFocused ? 'is-focused' : ''} ${isHighlighted ? 'is-highlighted' : ''}"
                data-testid="route-point-${dispIdx}"
                data-point-index=${idx}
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
                    class="icon-btn is-xs"
                    data-testid="btn-point-up-${idx}"
                    title="Move point up"
                    aria-label="Move point ${dispIdx + 1} up"
                    ?disabled=${dispIdx === 0}
                    @click=${() => this.#moveAnchor(idx, rev ? 1 : -1)}
                  >
                    ${renderArrowUpIcon()}
                  </button>
                  <button
                    type="button"
                    class="icon-btn is-xs"
                    data-testid="btn-point-down-${idx}"
                    title="Move point down"
                    aria-label="Move point ${dispIdx + 1} down"
                    ?disabled=${dispIdx === effList.length - 1}
                    @click=${() => this.#moveAnchor(idx, rev ? -1 : 1)}
                  >
                    ${renderArrowDownIcon()}
                  </button>
                  <button
                    type="button"
                    class="icon-btn is-xs is-danger"
                    data-testid="btn-point-remove-${idx}"
                    title="Remove point"
                    aria-label="Remove point ${dispIdx + 1}"
                    @click=${() => this.#removeAnchor(idx)}
                  >
                    ${renderCloseIcon()}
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
        class="gtb-toast routes-feedback is-${this.feedback.tone}"
        role=${isErr ? 'alert' : 'status'}
        aria-live=${isErr ? 'assertive' : 'polite'}
        data-testid="routes-feedback"
        data-map-theme=${this.mapTheme}
      >
        <span class="gtb-toast-text">${this.feedback.text}</span>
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
            class="icon-btn is-sm"
            data-testid="btn-landmark-close"
            aria-label="Close landmark details"
            @click=${() => {
              this.selectedLandmark = null;
            }}
          >
            ${renderCloseIcon()}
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

  /** @param {RouteView} view */
  #renderRouteWarningPills(view) {
    const warnings = view.warnings;
    if (!Array.isArray(warnings) || warnings.length === 0) return null;
    const isImperial = this.isImperial;
    const ordered = this.draft.reverseRoute
      ? warnings
          .map((w) => ({
            ...w,
            displayStartM: Math.max(0, view.totalDistanceM - w.end_m),
          }))
          .sort((a, b) => a.displayStartM - b.displayStartM)
      : warnings
          .map((w) => ({
            ...w,
            displayStartM: Math.max(0, w.start_m),
          }))
          .sort((a, b) => a.displayStartM - b.displayStartM);
    const hasExtra = ordered.length > MAX_VISIBLE_WARNING_PILLS;
    const visible = this.showAllWarnings ? ordered : ordered.slice(0, MAX_VISIBLE_WARNING_PILLS);

    /** @param {RouteWarning['kind']} kind */
    const shortLabel = (kind) => {
      if (kind === 'derelict_bridge_gap') return 'Derelict gap';
      if (kind === 'drawbridge') return 'Drawbridge';
      return 'Stunt jump';
    };

    return html`
      <div class="route-warning-pills" data-testid="route-warning-pills" role="list">
        ${visible.map(
          (w) => html`
            <button
              type="button"
              class="route-warning-pill is-${w.kind}"
              role="listitem"
              data-testid="route-warning-pill"
              data-warning-kind=${w.kind}
              title=${`${w.label} — click to inspect on map`}
              @click=${() => {
                this.#stopFollowingRider();
                this.#mapCtrl.flyToAnchor(w.x, w.y);
              }}
            >
              ${renderWarningIcon()}
              <span class="route-warning-pill-text">
                ${shortLabel(w.kind)} · ${formatDistance(w.displayStartM, isImperial)}
              </span>
            </button>
          `,
        )}
        ${
          hasExtra
            ? html`
                <button
                  type="button"
                  class="route-warning-more-btn"
                  data-testid="btn-toggle-all-warnings"
                  @click=${() => {
                    this.showAllWarnings = !this.showAllWarnings;
                  }}
                >
                  ${
                    this.showAllWarnings
                      ? 'Show fewer'
                      : `+${ordered.length - MAX_VISIBLE_WARNING_PILLS} more`
                  }
                </button>
              `
            : null
        }
      </div>
    `;
  }

  /** @param {string | null} routeId @param {boolean} floating */
  #renderDerelictWarningBanner(routeId, floating) {
    const busy = this.snapping;
    return html`
      <div
        class="derelict-warning-banner ${floating ? 'routes-card is-floating' : ''}"
        data-testid="derelict-warning-banner"
        role="status"
      >
        <div class="derelict-warning-copy">
          ${renderWarningIcon()}
          <span>This route crosses a derelict or broken bridge span.</span>
        </div>
        <button
          type="button"
          class="keycap compact derelict-resnap-btn"
          data-testid="btn-resnap-around-gaps"
          ?disabled=${busy}
          @click=${() => this.#resnapAroundGaps(routeId)}
        >
          ${busy ? 'Re-snapping…' : 'Re-snap around gaps'}
        </button>
      </div>
    `;
  }

  #renderHazardTooltip() {
    const tip = this.hazardTooltip;
    if (!tip) return null;
    const frame = this.querySelector('.routes-map-frame');
    const fw = frame ? frame.clientWidth : 960;
    const left = Math.max(12, Math.min(fw - 180, Math.round(tip.x)));
    const top = Math.max(36, Math.round(tip.y - 16));
    return html`
      <div
        class="hazard-tooltip ${tip.pinned ? 'is-pinned' : ''}"
        data-testid="hazard-tooltip"
        data-map-theme=${this.mapTheme}
        style="--hz-x: ${left}px; --hz-y: ${top}px;"
        role="tooltip"
      >
        ${tip.label}
      </div>
    `;
  }

  #renderBikeLegend() {
    if (!this.bikeEnabled) return null;
    const primary = BIKE_COLORS[this.mapTheme].primary;
    const downhill = BIKE_COLORS[this.mapTheme].downhill;
    const bike = this.roadsData?.bike;
    const hazards = this.roadsData?.hazards;
    const hasBikeData = Boolean(
      bike &&
        ((bike.bike_lane?.length ?? 0) > 0 ||
          (bike.paved_path?.length ?? 0) > 0 ||
          (bike.unpaved_trail?.length ?? 0) > 0 ||
          (bike.downhill_routes?.length ?? 0) > 0),
    );
    const hasHazards = Boolean(
      hazards &&
        ((hazards.stunt_jumps?.length ?? 0) > 0 ||
          (hazards.drawbridges?.length ?? 0) > 0 ||
          (hazards.derelict_spans?.length ?? 0) > 0),
    );

    return html`
      <div
        class="roads-legend bike-legend-in-popover is-in-popover"
        aria-label="Bike and hazard legend"
        data-testid="bike-legend"
        data-map-theme=${this.mapTheme}
      >
        <div class="roads-legend-item" data-bike-legend="bike_lane">
          <svg class="roads-legend-swatch" viewBox="0 0 20 8" width="20" height="8" aria-hidden="true">
            <line x1="0" y1="1.6" x2="20" y2="1.6" stroke=${primary} stroke-width="1.6" stroke-linecap="round" />
            <line x1="0" y1="6.4" x2="20" y2="6.4" stroke=${primary} stroke-width="1.6" stroke-linecap="round" />
          </svg>
          <span class="roads-legend-label">Bike lane</span>
        </div>
        <div class="roads-legend-item" data-bike-legend="paved_path">
          <svg class="roads-legend-swatch" viewBox="0 0 20 6" width="20" height="6" aria-hidden="true">
            <line x1="0" y1="3" x2="20" y2="3" stroke=${primary} stroke-width="2.6" stroke-linecap="round" />
          </svg>
          <span class="roads-legend-label">Paved path</span>
        </div>
        <div class="roads-legend-item" data-bike-legend="unpaved_trail">
          <svg class="roads-legend-swatch" viewBox="0 0 20 6" width="20" height="6" aria-hidden="true">
            <line x1="0" y1="3" x2="20" y2="3" stroke=${primary} stroke-width="2.4" stroke-dasharray="4 3" />
          </svg>
          <span class="roads-legend-label">Unpaved trail</span>
        </div>
        <div class="roads-legend-item" data-bike-legend="downhill">
          <svg class="roads-legend-swatch" viewBox="0 0 20 8" width="20" height="8" aria-hidden="true">
            <line x1="0" y1="4" x2="18.5" y2="4" stroke=${downhill} stroke-width="3.2" stroke-linecap="round" />
            <path d="M8.4 1.7 12.6 4 8.4 6.3" fill="none" stroke=${this.mapTheme === 'day' ? '#ecfdf5' : '#052e16'} stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
          <span class="roads-legend-label">Downhill MTB</span>
        </div>
        <div class="bike-hazard-legend-row">
          <span class="bike-hazard-chip" title="Stunt jump">
            <svg viewBox="0 0 14 14" width="13" height="13" aria-hidden="true">
              <polygon points="7,1 13,7 7,13 1,7" fill="#1c1409" stroke="#f97316" stroke-width="1.3" />
              <polygon points="3.5,9 7.2,9 7.2,6.8" fill="#fb923c" />
              <path d="M7.5 6.4Q9.3 4.4 10.6 7.5" fill="none" stroke="#fef3c7" stroke-width="1" stroke-linecap="round" />
            </svg>
            Jump
          </span>
          <span class="bike-hazard-chip" title="Drawbridge">
            <svg viewBox="0 0 14 14" width="13" height="13" aria-hidden="true">
              <rect x="1.2" y="1.2" width="11.6" height="11.6" rx="2.6" fill="#17140d" stroke="#f59e0b" stroke-width="1.3" />
              <path d="M2.8 8.7h1.7l1.8-3.6M11.2 8.7H9.5L7.7 5.1" fill="none" stroke="#f8fafc" stroke-width="1.2" stroke-linecap="round" />
              <line x1="3.8" y1="10.6" x2="10.2" y2="10.6" stroke="#f59e0b" stroke-width="1.1" />
            </svg>
            Bridge
          </span>
          <span class="bike-hazard-chip" title="Derelict bridge span">
            <svg viewBox="0 0 14 14" width="13" height="13" aria-hidden="true">
              <polygon points="7,1.4 12.8,12 1.2,12" fill="#1b1012" stroke="#ef4444" stroke-width="1.3" stroke-linejoin="round" />
              <path d="M3.6 8.8h2.2M8.2 8.8h2.2" stroke="#f8fafc" stroke-width="1.3" stroke-linecap="round" />
              <path d="M5.9 9.2l.5 1.3M8.1 9.2l-.5 1.3" stroke="#f59e0b" stroke-width="1" />
            </svg>
            Derelict
          </span>
        </div>
        ${
          this.roadsFetchState === 'loading'
            ? html`<span class="roads-legend-note">Loading…</span>`
            : this.roadsFetchState === 'error' && this.roadsError
              ? html`<span class="roads-legend-note is-err">${this.roadsError}</span>`
              : this.mapConfig && !this.mapConfig.graph_loaded
                ? html`<span class="roads-legend-note is-wrap">Download or build road graph first</span>`
                : this.mapConfig?.graph_loaded &&
                    !this.mapConfig.has_bike_meta &&
                    !hasBikeData &&
                    !hasHazards
                  ? html`<span class="roads-legend-note is-wrap">No local bike/hazard metadata</span>`
                  : null
        }
      </div>
    `;
  }

  #renderLayersPopover() {
    if (!this.layersPopoverOpen) return null;
    const cfg = this.mapConfig;
    const busy = this.mapSyncing || cfg?.map_sync_status === 'syncing';
    const isLocalRpf = cfg?.graph_source === 'local_rpf';
    const sourceLabel = isLocalRpf
      ? 'Local RPF'
      : cfg?.graph_source === 'gtavimap'
        ? 'GTAVIMap fallback'
        : 'Not loaded';
    const nodeText =
      cfg?.graph_loaded && cfg.graph_nodes > 0
        ? ` · ${cfg.graph_nodes.toLocaleString()} nodes`
        : '';

    return html`
      <aside
        id="map-layers-popover"
        class="map-layers-popover"
        data-testid="map-layers-popover"
        data-map-theme=${this.mapTheme}
        role="dialog"
        aria-label="Map layers and legend"
        @pointerdown=${(/** @type {PointerEvent} */ e) => e.stopPropagation()}
        @click=${(/** @type {MouseEvent} */ e) => e.stopPropagation()}
      >
        <div class="layers-pop-section">
          <span class="layers-pop-kicker">Basemap</span>
          <gtb-segmented
            full
            size="compact"
            label="Map tile theme"
            data-testid="seg-map-theme"
            .value=${this.mapTheme}
            .options=${[{ value: 'night', label: 'Night' }, { value: 'day', label: 'Day' }]}
            @gtb-change=${(/** @type {CustomEvent<{ value: string }>} */ ev) => {
              const next = ev.detail.value === 'day' ? 'day' : 'night';
              this.#setMapTheme(next);
            }}
          ></gtb-segmented>
        </div>

        <div class="layers-pop-section">
          <span class="layers-pop-kicker">Overlays</span>

          <div class="layers-pop-group">
            <button
              type="button"
              class="layers-toggle-row ${this.bikeEnabled ? 'is-on' : ''}"
              data-testid="toggle-bike-layer"
              aria-pressed=${String(this.bikeEnabled)}
              @click=${() => this.#toggleBike()}
            >
              <span class="layers-toggle-name">Bike &amp; Hazards</span>
              <span class="layers-toggle-state">${this.bikeEnabled ? 'ON' : 'OFF'}</span>
            </button>
            ${this.#renderBikeLegend()}
          </div>

          <div class="layers-pop-group">
            <button
              type="button"
              class="layers-toggle-row ${this.roadsEnabled ? 'is-on' : ''}"
              data-testid="toggle-roads-layer"
              aria-pressed=${String(this.roadsEnabled)}
              @click=${() => this.#toggleRoads()}
            >
              <span class="layers-toggle-name">Roads</span>
              <span class="layers-toggle-state">${this.roadsEnabled ? 'ON' : 'OFF'}</span>
            </button>
            ${this.#renderRoadsLegend()}
          </div>

          <div class="layers-pop-group">
            <button
              type="button"
              class="layers-toggle-row ${this.#landmarksVisible() ? 'is-on' : ''}"
              data-testid="toggle-landmarks-layer"
              aria-pressed=${String(this.#landmarksVisible())}
              @click=${() => this.#toggleLandmarks()}
            >
              <span class="layers-toggle-name">Landmarks</span>
              <span class="layers-toggle-state">${this.#landmarksVisible() ? 'ON' : 'OFF'}</span>
            </button>
            ${this.#renderLandmarksLegend()}
          </div>
        </div>

        <div class="layers-pop-footer">
          <div class="layers-source-meta" data-testid="map-graph-source">
            <span>Graph: <strong>${sourceLabel}</strong>${nodeText}</span>
          </div>
          ${
            cfg?.can_build_local_graph
              ? html`
                  <button
                    type="button"
                    class="keycap compact layers-build-btn"
                    data-testid="btn-build-local-graph"
                    ?disabled=${busy}
                    @click=${() => this.#triggerMapSync(true, 'local')}
                  >
                    ${busy ? 'Building…' : isLocalRpf ? 'Rebuild Local Graph' : 'Build Local Graph'}
                  </button>
                `
              : null
          }
          ${
            this.mapSyncError
              ? html`<p class="layers-sync-err" role="alert">${this.mapSyncError}</p>`
              : null
          }
        </div>
      </aside>
    `;
  }

  #renderLandmarksLegend() {
    if (!this.#landmarksVisible()) return null;
    return html`
      <div
        class="roads-legend landmarks-legend is-in-popover"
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
      </div>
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
    if (!this.roadsEnabled) return null;
    const lines = this.roadsData?.lines;
    const hasLines = Boolean(
      lines &&
        ROAD_LAYER_SPECS.some(
          (spec) => Array.isArray(lines[spec.key]) && lines[spec.key].length > 0,
        ),
    );
    return html`
      <div
        class="roads-legend is-in-popover"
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
          this.roadsFetchState === 'loading'
            ? html`<span class="roads-legend-note">Loading…</span>`
            : this.roadsFetchState === 'error' && this.roadsError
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
      </div>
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
              : html`
                  <div class="map-webgl-notice" data-testid="map-webgl-notice" role="status">
                    WebGL is required to display the map.
                  </div>
                `
          }

          <div class="routes-map-top-right">
            <div
              class="routes-map-tools"
              role="toolbar"
              aria-label="Map tools"
              data-testid="routes-map-tools"
              data-map-theme=${this.mapTheme}
            >
              <button
                type="button"
                class="routes-tool-btn ${this.layersPopoverOpen ? 'is-selected' : ''} ${this.roadsFetchState === 'loading' || this.landmarksState === 'loading' ? 'is-loading' : ''}"
                data-testid="btn-map-layers"
                aria-label="Map layers"
                aria-expanded=${String(this.layersPopoverOpen)}
                aria-controls="map-layers-popover"
                title="Map layers and legend"
                @click=${() => this.#toggleLayersPopover()}
              >
                ${renderLayersIcon()}
              </button>
              <span class="routes-tool-sep" aria-hidden="true"></span>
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

            ${this.#renderLayersPopover()}
          </div>

          ${renderElevationProfile({
            view,
            viewMode: this.viewMode,
            reverseDraft: this.draft.reverseRoute,
            activeRoute,
            activeRouteDef: this.activeRouteDef,
            activeGeom,
            warnings: this.#displayedRouteWarnings(),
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
          ${this.#renderHazardTooltip()}
          ${this.#renderLandmarkPopover()}
          ${this.#renderMapAttribution()}
        </div>

        <div class="routes-sheet-chrome">
          ${
            isEdit
              ? html`
                  <div class="routes-sheet-tabs">
                    <gtb-segmented
                      role-mode="tablist"
                      full
                      label="Route tools"
                      .value=${this.mobileTab}
                      .options=${[
                        {
                          value: 'builder',
                          label: `Builder${pointCount > 0 ? ` (${pointCount})` : ''}`,
                          testId: 'tab-mobile-builder',
                        },
                        {
                          value: 'saved',
                          label: `Saved (${this.savedRoutes.length})`,
                          testId: 'tab-mobile-saved',
                        },
                      ]}
                      @gtb-change=${(/** @type {CustomEvent<{ value: string }>} */ ev) => {
                        this.mobileTab = ev.detail.value === 'saved' ? 'saved' : 'builder';
                        this.mobileSheetCollapsed = false;
                      }}
                    ></gtb-segmented>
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
                      class="icon-btn is-outlined routes-sheet-collapse-btn"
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
                      class="icon-btn is-outlined routes-sheet-collapse-btn routes-view-sheet-collapse"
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
                  ${
                    activeRoute && this.#activeRouteHasDerelictWarning()
                      ? this.#renderDerelictWarningBanner(activeRoute.id, true)
                      : null
                  }
                `
          }

          ${
            isEdit
              ? html`
                  <gtb-floating-card
                    class="routes-card routes-float-builder ${this.builderCollapsed ? 'is-collapsed' : ''}"
                    card-label="Route builder"
                    header-class="routes-builder-head"
                    ?collapsible=${true}
                    ?collapsed=${this.builderCollapsed}
                    collapse-test-id="btn-toggle-builder"
                    collapse-label=${this.builderCollapsed ? 'Expand route builder' : 'Collapse route builder'}
                    .headerContent=${html`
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
                    `}
                    .headerActions=${
                      this.snapping
                        ? html`<span class="status-token is-warn">SNAPPING</span>`
                        : graphUnavailable && this.builderCollapsed
                          ? html`<span class="status-token is-nominal" title="Road graph unavailable — using direct chords">Chord</span>`
                          : hasUnsnappedLegs
                            ? html`<span class="status-token is-warn" data-testid="routes-unsnapped-badge" title="Some off-road segments fell back to straight lines">Off-road</span>`
                            : null
                    }
                    .body=${html`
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
                        <gtb-segmented
                          full
                          size="compact"
                          label="Route loop mode"
                          data-testid="seg-route-loop"
                          .value=${this.draft.loopRoute ? 'loop' : 'one-way'}
                          .options=${[
                            { value: 'one-way', label: 'One-Way' },
                            { value: 'loop', label: 'Loop', tone: 'sky' },
                          ]}
                          @gtb-change=${(/** @type {CustomEvent<{ value: string }>} */ ev) => {
                            this.#setLoopRoute(ev.detail.value === 'loop');
                          }}
                        ></gtb-segmented>

                        <gtb-segmented
                          full
                          size="compact"
                          label="Route direction"
                          data-testid="seg-route-reverse"
                          .value=${this.draft.reverseRoute ? 'reverse' : 'forward'}
                          .options=${[
                            { value: 'forward', label: 'Forward' },
                            { value: 'reverse', label: 'Reverse', tone: 'amber' },
                          ]}
                          @gtb-change=${(/** @type {CustomEvent<{ value: string }>} */ ev) => {
                            this.#setReverseRoute(ev.detail.value === 'reverse');
                          }}
                        ></gtb-segmented>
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
                                  <span class="section-kicker">CONVERT RIDE TO ROUTE</span>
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

                      ${
                        this.#draftHasDerelictWarning()
                          ? this.#renderDerelictWarningBanner(this.draft.editingRouteId, false)
                          : null
                      }

                      ${this.#renderRouteWarningPills(view)}

                      ${this.#renderRoutePointsList(view)}

                      ${
                        pointCount === 0 && !this.recordingsOpen
                          ? html`<p class="routes-builder-hint">Click map to plot route</p>`
                          : null
                      }
                    `}
                    @gtb-toggle=${(/** @type {CustomEvent<{ collapsed: boolean }>} */ ev) => {
                      this.builderCollapsed = ev.detail.collapsed;
                    }}
                  ></gtb-floating-card>
                `
              : null
          }

          <gtb-floating-card
            class="routes-card routes-float-saved ${this.savedCollapsed ? 'is-collapsed' : ''}"
            card-label="Saved routes"
            heading="Saved Routes"
            count=${`(${this.savedRoutes.length})`}
            ?collapsible=${true}
            ?collapsed=${this.savedCollapsed}
            collapse-test-id="btn-toggle-saved"
            collapse-label=${this.savedCollapsed ? 'Expand saved routes' : 'Collapse saved routes'}
            .body=${html`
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
                                    ${
                                      r.has_derelict_warning
                                        ? html`<span
                                            class="route-card-warn-tag"
                                            data-testid="route-derelict-badge-${r.id}"
                                            title="Crosses a derelict or broken bridge span"
                                          >
                                            ${renderWarningIcon()}
                                            Gap
                                          </span>`
                                        : null
                                    }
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
                                              class="icon-btn is-sm"
                                              data-testid="btn-start-choice-cancel"
                                              aria-label="Cancel start choice"
                                              title="Cancel"
                                              @click=${() => {
                                                this.startChoice = null;
                                              }}
                                            >
                                              ${renderCloseIcon()}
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
                                            class="icon-btn is-sm route-export-link"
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
                                            class="icon-btn is-sm is-danger"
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
            `}
            @gtb-toggle=${(/** @type {CustomEvent<{ collapsed: boolean }>} */ ev) => {
              this.savedCollapsed = ev.detail.collapsed;
            }}
          ></gtb-floating-card>
        </div>
      </div>
    `;
  }
}

customElements.define('gtb-routes-view', GtbRoutesView);
