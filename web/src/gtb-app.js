import { LitElement, html, nothing, svg } from 'lit';
import { BridgeClient } from './client.js';
import { encodeQr, qrToSvgPath } from './qr.js';
import './ride-minimap.js';
import './routes-view.js';
import { WebBtManager } from './webbt.js';

/**
 * @typedef {import('./webbt.js').SensorKind} SensorKind
 * @typedef {import('./webbt.js').WebBtDeviceState} WebBtDeviceState
 * @typedef {import('./client.js').DeviceStatus} DeviceStatus
 * @typedef {import('./client.js').BleDiscoveredDevice} BleDiscoveredDevice
 * @typedef {import('./client.js').BleScanSnapshot} BleScanSnapshot
 * @typedef {import('./client.js').HistorySample} HistorySample
 * @typedef {import('./client.js').ActiveRouteSummary} ActiveRouteSummary
 * @typedef {import('./client.js').BikeCatalogEntry} BikeCatalogEntry
 * @typedef {import('./client.js').PluginStatus} PluginStatus
 * @typedef {import('./client.js').UiSnapshot} UiSnapshot
 * @typedef {'ride' | 'routes' | 'settings'} NavTab
 */

const KMH_TO_MPH = 0.621371192;
const M_TO_MI = 1 / 1609.344;
const M_TO_FT = 3.2808399;
const KG_TO_LB = 2.20462262;
const DEFAULT_FTP_W = 250;
const HISTORY_CAPACITY = 300;
const RESET_CONFIRM_TIMEOUT_MS = 8000;

/** @type {ReadonlyArray<BikeCatalogEntry>} */
const DEFAULT_BIKE_CATALOG = Object.freeze([
  {
    index: 0,
    id: 'tribike',
    brand: 'Endurex',
    name: 'Aerobike',
    archetype: 'Road',
    weight_kg: 7.5,
    cda: 0.36,
    paved_crr_mult: 1.0,
    offroad_crr_mult: 1.5,
  },
  {
    index: 1,
    id: 'scorcher',
    brand: 'Del Perro',
    name: 'Scorcher',
    archetype: 'Classic MTB',
    weight_kg: 13.5,
    cda: 0.5,
    paved_crr_mult: 1.45,
    offroad_crr_mult: 0.72,
  },
  {
    index: 2,
    id: 'erode',
    brand: 'Del Perro',
    name: 'Erode',
    archetype: 'Modern MTB',
    weight_kg: 11.5,
    cda: 0.46,
    paved_crr_mult: 1.35,
    offroad_crr_mult: 0.7,
  },
  {
    index: 3,
    id: 'cruiser',
    brand: 'Walter',
    name: 'Cruiser',
    archetype: 'Beach Cruiser',
    weight_kg: 16.0,
    cda: 0.6,
    paved_crr_mult: 1.45,
    offroad_crr_mult: 0.8,
  },
  {
    index: 4,
    id: 'bmx',
    brand: 'Tuff',
    name: 'BMX',
    archetype: 'BMX',
    weight_kg: 11.0,
    cda: 0.54,
    paved_crr_mult: 1.25,
    offroad_crr_mult: 0.95,
  },
]);

/**
 * Format brand + model cleanly without duplicating a brand prefix.
 * @param {string | undefined} brand
 * @param {string | undefined} name
 */
function formatBikeFullName(brand, name) {
  const b = brand?.trim() || '';
  const n = name?.trim() || '';
  if (b && n && !n.toLowerCase().startsWith(b.toLowerCase())) {
    return `${b} ${n}`;
  }
  return n || b || 'Endurex Aerobike';
}

/**
 * Derive a concise, non-redundant terrain cue from bike profile physics.
 * @param {BikeCatalogEntry} bike
 */
function bikeTerrainCue(bike) {
  const id = bike.id?.trim().toLowerCase() || '';
  if (id === 'cruiser') return 'Soft sand & cruise';
  if (id === 'bmx') return 'Street & park';
  const paved = Number.isFinite(bike.paved_crr_mult) ? bike.paved_crr_mult : 1;
  const offroad = Number.isFinite(bike.offroad_crr_mult) ? bike.offroad_crr_mult : 1;
  if (paved <= 1.05 && offroad >= 1.3) return 'Fast on pavement';
  if (offroad <= 0.75) return 'Fast on dirt';
  if (offroad + 0.05 < paved) return 'Loose & mixed';
  if (paved + 0.05 < offroad) return 'Fast on pavement';
  return 'All-surface';
}

/**
 * @param {number} weightKg
 * @param {boolean} isImperial
 */
function formatBikeWeight(weightKg, isImperial) {
  const val = isImperial ? weightKg * KG_TO_LB : weightKg;
  return `${val.toFixed(1)} ${isImperial ? 'lb' : 'kg'}`;
}

/** @type {ReadonlyArray<{ index: number; id: 'full' | 'compact' | 'minimal' | 'off'; label: string }>} */
const HUD_MODES = [
  { index: 0, id: 'full', label: 'Full' },
  { index: 1, id: 'compact', label: 'Comp' },
  { index: 2, id: 'minimal', label: 'Min' },
  { index: 3, id: 'off', label: 'Off' },
];

/** @type {ReadonlyArray<{ watts: number; cadence: number; label: string }>} */
const POWER_PRESETS = [
  { watts: 0, cadence: 0, label: 'Coast 0W' },
  { watts: 150, cadence: 82, label: '150W' },
  { watts: 250, cadence: 90, label: '250W' },
  { watts: 450, cadence: 105, label: 'Sprint 450W' },
];

/** @type {ReadonlyArray<{ bpm: number; label: string }>} */
const HR_PRESETS = [
  { bpm: 110, label: '110 BPM' },
  { bpm: 145, label: '145 BPM' },
  { bpm: 175, label: '175 BPM' },
];

/** @type {ReadonlyArray<{ deg: number; label: string }>} */
const STEER_PRESETS = [
  { deg: -18, label: 'Left -18°' },
  { deg: 0, label: 'Center 0°' },
  { deg: 18, label: 'Right +18°' },
];

/** @type {ReadonlyArray<{ grade: number; label: string }>} */
const GRADE_PRESETS = [
  { grade: -4, label: '-4%' },
  { grade: 0, label: '0%' },
  { grade: 5, label: '+5%' },
  { grade: 10, label: '+10%' },
];

/**
 * Exact 7-zone Coggan FTP palette matching `crates/plugin/src/charts.rs`.
 * @type {ReadonlyArray<{ idx: number; short: string; tag: string; color: string }>}
 */
const ZONES = [
  { idx: 0, short: 'Z1', tag: 'Z1 RCV', color: '#94a3b8' },
  { idx: 1, short: 'Z2', tag: 'Z2 END', color: '#38bdf8' },
  { idx: 2, short: 'Z3', tag: 'Z3 TMP', color: '#22c55e' },
  { idx: 3, short: 'Z4', tag: 'Z4 THR', color: '#facc15' },
  { idx: 4, short: 'Z5', tag: 'Z5 VO2', color: '#fb923c' },
  { idx: 5, short: 'Z6', tag: 'Z6 ANA', color: '#f43f5e' },
  { idx: 6, short: 'Z7', tag: 'Z7 NEU', color: '#c084fc' },
];

/** @returns {boolean} */
function isDesktopWebView() {
  const host = /** @type {{ __TAURI_INTERNALS__?: unknown }} */ (globalThis);
  if (host.__TAURI_INTERNALS__) return true;
  try {
    return new URLSearchParams(globalThis.location?.search ?? '').get('desktop') === '1';
  } catch {
    return false;
  }
}

/** @returns {NavTab} */
function parseHashTab() {
  const raw = window.location.hash.replace(/^#\/?/, '').toLowerCase();
  if (raw === 'routes') return 'routes';
  if (raw === 'settings' || raw === 'sensors') return 'settings';
  return 'ride';
}

/**
 * Compact distance to next waypoint (e.g. `0.4 mi`, `320 ft`, `420 m`, `1.2 km`).
 * @param {number} meters
 * @param {boolean} isImperial
 */
function formatNextWpDist(meters, isImperial) {
  const m = Number.isFinite(meters) ? Math.max(0, meters) : 0;
  if (isImperial) {
    const mi = m * M_TO_MI;
    return mi >= 0.1 ? `${mi.toFixed(1)} mi` : `${Math.round(m * M_TO_FT)} ft`;
  }
  return m >= 1000 ? `${(m / 1000).toFixed(1)} km` : `${Math.round(m)} m`;
}

/** @param {string} filePath */
function basename(filePath) {
  const parts = filePath.split(/[\\/]/);
  return parts.at(-1) || filePath;
}

/** @param {number} ftpW */
function effectiveFtp(ftpW) {
  return Number.isFinite(ftpW) && ftpW > 0 ? ftpW : DEFAULT_FTP_W;
}

/**
 * @param {number} powerW
 * @param {number} ftpW
 */
function classifyZone(powerW, ftpW) {
  const ftp = effectiveFtp(ftpW);
  const p = Number.isFinite(powerW) ? Math.max(0, powerW) : 0;
  const ratio = p / ftp;
  if (ratio <= 0.55) return ZONES[0];
  if (ratio <= 0.75) return ZONES[1];
  if (ratio <= 0.9) return ZONES[2];
  if (ratio <= 1.05) return ZONES[3];
  if (ratio <= 1.2) return ZONES[4];
  if (ratio <= 1.5) return ZONES[5];
  return ZONES[6];
}

/**
 * Exact slope grade palette matching `crates/plugin/src/charts.rs`.
 * @param {number} gradePct
 */
function gradeColor(gradePct) {
  if (!Number.isFinite(gradePct)) return '#cbd5e1';
  if (gradePct >= 8) return '#ef4444';
  if (gradePct >= 3) return '#f59e0b';
  if (gradePct <= -1) return '#22c55e';
  return '#cbd5e1';
}

/** @param {number} seconds */
function formatDuration(seconds) {
  const s = Math.max(0, Math.floor(seconds));
  const hrs = Math.floor(s / 3600);
  const mins = Math.floor((s % 3600) / 60);
  const secs = s % 60;
  const pad = (/** @type {number} */ n) => String(n).padStart(2, '0');
  return hrs > 0 ? `${hrs}:${pad(mins)}:${pad(secs)}` : `${pad(mins)}:${pad(secs)}`;
}

/** @param {number} grade */
function gradeClass(grade) {
  if (grade >= 8) return 'grade-steep';
  if (grade >= 3) return 'grade-up';
  if (grade <= -1) return 'grade-down';
  return '';
}

/**
 * Borderless inline sensor source status token for `#sensors`.
 * @param {DeviceStatus | undefined} status
 * @param {boolean} mocked
 */
function formatSourceToken(status, mocked) {
  if (mocked || status?.source === 'mock') {
    return { label: 'MOCK', cls: 'is-mock' };
  }
  if (status?.source === 'webbt') {
    return { label: 'WEBBT', cls: 'is-ok' };
  }
  if (status?.source === 'native') {
    return { label: 'NATIVE', cls: 'is-ok' };
  }
  if (status?.source === 'ftms') {
    return { label: 'VIA FTMS', cls: 'is-ok' };
  }
  if (status?.native_scanning) {
    return { label: 'AUTO-SCAN', cls: 'is-warn' };
  }
  return { label: 'IDLE', cls: 'is-nominal' };
}

/**
 * Quiet-dark HUD sensor status token: returns `null` when nominal live,
 * and a compact borderless dot + short token ONLY when non-nominal.
 * @param {DeviceStatus | undefined} status
 * @param {boolean} mocked
 * @param {string} sensorName
 * @param {boolean} [isHrm]
 */
function formatHudSensorToken(status, mocked, sensorName, isHrm = false) {
  if (mocked || status?.source === 'mock') {
    return { label: 'MOCK', cls: 'is-mock', title: `${sensorName}: simulated — open Settings` };
  }
  if (status?.source === 'native' || status?.source === 'webbt') {
    return null;
  }
  if (isHrm && status?.source === 'ftms') {
    return null;
  }
  if (status?.native_scanning) {
    return { label: 'SCAN', cls: 'is-warn', title: `${sensorName}: scanning — open Settings` };
  }
  return { label: 'OFF', cls: 'is-off', title: `${sensorName}: offline — open Settings to pair` };
}

/**
 * Quiet-dark HUD steering token: returns `null` when Sterzo is live or Manual is idle,
 * and a short non-wrapping token when Autosteer, Mock, or Scan is active.
 * @param {UiSnapshot | null} snap
 * @param {boolean} mockSterzo
 */
function formatSteeringModeToken(snap, mockSterzo) {
  if (snap?.autopilot) {
    const modeTag = (snap.control?.autopilot_mode ?? 'native_ai') === 'native_ai' ? 'AI' : 'ROAD';
    return {
      label: `AUTO · ${modeTag}`,
      cls: 'is-warn',
      title: `Autosteer active (${modeTag === 'AI' ? 'Native AI' : 'Road Follower'}) — open Settings`,
    };
  }
  const status = snap?.sterzo_status;
  if (mockSterzo || status?.source === 'mock') {
    return { label: 'MOCK', cls: 'is-mock', title: 'Sterzo simulated — open Settings' };
  }
  if (status?.source === 'native' || status?.source === 'webbt') {
    return null;
  }
  if (status?.native_scanning) {
    return { label: 'SCAN', cls: 'is-warn', title: 'Scanning for Sterzo — open Settings' };
  }
  return null;
}

/** @param {SensorKind} sensor */
function sensorShortLabel(sensor) {
  if (sensor === 'ftms') return 'FTMS';
  if (sensor === 'hrm') return 'HRM';
  return 'Sterzo';
}

/** @returns {WebBtDeviceState} */
function idleBt() {
  return { status: 'idle', deviceName: null, canReconnect: false, error: null, notice: null };
}

/**
 * Groups consecutive line segments by color into seamless area+stroke SVG path descriptors.
 * @param {Array<{ x: number; y: number }>} pts
 * @param {(i: number) => string} colorAtSeg
 * @param {number} yBase
 * @returns {Array<{ color: string; lineD: string; areaD: string }>}
 */
function buildColoredRuns(pts, colorAtSeg, yBase) {
  const n = pts.length;
  if (n < 2) return [];
  /** @type {Array<{ color: string; lineD: string; areaD: string }>} */
  const runs = [];
  let start = 0;
  let curColor = colorAtSeg(0);

  /**
   * @param {number} s
   * @param {number} e
   * @param {string} color
   */
  const pushRun = (s, e, color) => {
    const first = pts[s];
    const last = pts[e];
    let lineD = `M ${first.x.toFixed(1)} ${first.y.toFixed(1)}`;
    for (let k = s + 1; k <= e; k += 1) {
      lineD += ` L ${pts[k].x.toFixed(1)} ${pts[k].y.toFixed(1)}`;
    }
    const areaD = `${lineD} L ${last.x.toFixed(1)} ${yBase.toFixed(1)} L ${first.x.toFixed(1)} ${yBase.toFixed(1)} Z`;
    runs.push({ color, lineD, areaD });
  };

  for (let i = 1; i < n - 1; i += 1) {
    const nextColor = colorAtSeg(i);
    if (nextColor !== curColor) {
      pushRun(start, i, curColor);
      start = i;
      curColor = nextColor;
    }
  }
  pushRun(start, n - 1, curColor);
  return runs;
}

export class GtbApp extends LitElement {
  static properties = {
    connected: { state: true },
    clientId: { state: true },
    snapshot: { state: true },
    webbtStates: { state: true },
    activeTab: { state: true },
    resetArmed: { state: true },
    respawnOpen: { state: true },
    selectedBikeIndex: { state: true },
    ridePage: { state: true },
    isDualPane: { state: true },
    riderSetupDismissed: { state: true },
    setupUnits: { state: true },
    setupRiderWeightKg: { state: true },
    setupFtpW: { state: true },
    tunnelBusy: { state: true },
    tunnelError: { state: true },
    tunnelCopied: { state: true },
    pluginBusy: { state: true },
    pluginError: { state: true },
    pluginNotice: { state: true },
    pluginModsDirDraft: { state: true },
  };

  /** @type {boolean} */
  #pluginModsDirDirty = false;

  /** @type {MediaQueryList | null} */
  #dualPaneMq = null;
  /** @type {((ev: MediaQueryListEvent) => void) | null} */
  #onDualPaneChange = null;
  /** @type {string | null} */
  #editingNumberField = null;
  /** @type {string | null} */
  #editingTextField = null;
  /** @type {boolean} */
  #setupInitialized = false;
  /** @type {number | null} */
  #tunnelCopyTimer = null;
  /** @type {boolean} */
  #desktopMode = false;
  /** @type {string} */
  #qrCacheUrl = '';
  /** @type {{ path: string; viewSize: number }} */
  #qrCache = { path: '', viewSize: 0 };
  /** @type {Map<string, { value: number; until: number }>} */
  #localSliderOverrides = new Map();
  /** @type {HistorySample[]} */
  #localHistory = [];
  #lastLocalSampleAt = 0;
  #lastElevTickAt = 0;
  #localElevM = 0;
  /** @type {number | null} */
  #lastElapsedS = null;
  /** @type {number | null} */
  #lastServerBikeIndex = null;
  /** @type {'data' | 'map'} */
  #prevRidePage = 'data';
  /** @type {number | null} */
  #resetTimer = null;
  /** @type {() => void} */
  #onBeforeUnload;
  /** @type {() => void} */
  #onHashChange;
  /** @type {(ev: KeyboardEvent) => void} */
  #onKeyDown;

  constructor() {
    super();
    this.connected = false;
    /** @type {number | null} */
    this.clientId = null;
    /** @type {UiSnapshot | null} */
    this.snapshot = null;
    /** @type {Record<SensorKind, WebBtDeviceState>} */
    this.webbtStates = {
      ftms: idleBt(),
      hrm: idleBt(),
      sterzo: idleBt(),
    };
    /** @type {NavTab} */
    this.activeTab = parseHashTab();
    this.resetArmed = false;
    this.respawnOpen = false;
    this.selectedBikeIndex = 0;
    /** @type {'data' | 'map' | 'menu'} */
    this.ridePage = 'data';
    this.isDualPane = false;
    this.riderSetupDismissed = false;
    /** @type {'metric' | 'imperial'} */
    this.setupUnits = 'metric';
    this.setupRiderWeightKg = 75;
    this.setupFtpW = DEFAULT_FTP_W;
    this.tunnelBusy = false;
    /** @type {string | null} */
    this.tunnelError = null;
    this.tunnelCopied = false;
    this.pluginBusy = false;
    /** @type {string | null} */
    this.pluginError = null;
    /** @type {string | null} */
    this.pluginNotice = null;
    this.pluginModsDirDraft = '';
    this.#desktopMode = isDesktopWebView();

    this.client = new BridgeClient();
    this.webbt = new WebBtManager();

    this.client.addEventListener('welcome', (ev) => {
      this.clientId = /** @type {CustomEvent<number>} */ (ev).detail;
    });

    this.client.addEventListener('sensor_released', (ev) => {
      const { sensor, reason } =
        /** @type {CustomEvent<{ sensor: SensorKind; reason: string }>} */ (ev).detail;
      this.webbt.forceReleaseLocal(sensor, reason);
    });

    this.client.addEventListener('status', (ev) => {
      const isUp = /** @type {CustomEvent<boolean>} */ (ev).detail;
      this.connected = isUp;
      if (!isUp) {
        this.clientId = null;
      } else {
        this.webbt.resyncActiveSessions(
          (sensor, claimed, deviceName) => this.client.sendSensorClaim(sensor, claimed, deviceName),
          (payload) => this.client.sendSensorReading(payload),
        );
      }
    });

    this.client.addEventListener('snapshot', (ev) => {
      const snap = /** @type {CustomEvent<UiSnapshot>} */ (ev).detail;
      this.#updateLocalHistory(snap);
      if (snap.bike_index !== this.#lastServerBikeIndex) {
        this.#lastServerBikeIndex = snap.bike_index;
        this.selectedBikeIndex = snap.bike_index;
      }
      if (snap.config_exists === false && !this.#setupInitialized) {
        this.#setupInitialized = true;
        this.setupUnits = snap.control?.units === 'imperial' ? 'imperial' : 'metric';
        this.setupRiderWeightKg = snap.control?.rider_weight_kg ?? 75;
        this.setupFtpW = snap.control?.ftp_w ?? DEFAULT_FTP_W;
      } else if (snap.config_exists === true) {
        this.#setupInitialized = false;
      }
      if (snap.remote_tunnel?.state && snap.remote_tunnel.state !== 'error') {
        this.tunnelError = null;
      }
      if (!this.#pluginModsDirDirty && typeof snap.plugin_status?.mods_dir === 'string') {
        this.pluginModsDirDraft = snap.plugin_status.mods_dir;
      }
      this.snapshot = snap;
      if (snap.sim_target) {
        this.webbt.updateSimTarget(snap.sim_target);
      }
    });

    this.webbt.addEventListener('statechange', (ev) => {
      this.webbtStates = /** @type {CustomEvent<Record<SensorKind, WebBtDeviceState>>} */ (
        ev
      ).detail;
    });

    this.webbt.addEventListener('reading', (ev) => {
      const payload = /** @type {CustomEvent<import('./webbt.js').WebBtReadingPayload>} */ (ev)
        .detail;
      this.client.sendSensorReading(payload);
    });

    this.webbt.addEventListener('paired', (ev) => {
      const { sensor } = /** @type {CustomEvent<{ sensor: SensorKind }>} */ (ev).detail;
      if (sensor === 'ftms') this.patchControl({ mock_ftms: false });
      if (sensor === 'hrm') this.patchControl({ mock_hrm: false });
      if (sensor === 'sterzo') this.patchControl({ mock_sterzo: false });
    });

    this.#onBeforeUnload = () => {
      this.webbt.dispose();
    };

    this.#onHashChange = () => {
      this.activeTab = parseHashTab();
      this.#cancelRespawn();
      this.#disarmReset();
    };

    this.#onKeyDown = (ev) => {
      if (ev.key === 'Escape') {
        if (this.resetArmed) {
          this.#disarmReset();
        } else if (this.respawnOpen) {
          this.#cancelRespawn();
        } else if (this.activeTab === 'ride' && this.ridePage === 'menu') {
          this.#closeMenu();
        }
      }
    };
  }

  // Render in light DOM so styles.css tokens apply cleanly without duplicating CSS.
  createRenderRoot() {
    return this;
  }

  connectedCallback() {
    super.connectedCallback();
    this.activeTab = parseHashTab();
    if (typeof window.matchMedia === 'function') {
      const mq = window.matchMedia('(min-width: 1440px)');
      this.isDualPane = mq.matches;
      this.#dualPaneMq = mq;
      this.#onDualPaneChange = (ev) => {
        this.isDualPane = ev.matches;
      };
      mq.addEventListener('change', this.#onDualPaneChange);
    }
    this.client.connect();
    window.addEventListener('beforeunload', this.#onBeforeUnload);
    window.addEventListener('hashchange', this.#onHashChange);
    window.addEventListener('keydown', this.#onKeyDown);
  }

  disconnectedCallback() {
    if (this.#dualPaneMq && this.#onDualPaneChange) {
      this.#dualPaneMq.removeEventListener('change', this.#onDualPaneChange);
    }
    this.#dualPaneMq = null;
    this.#onDualPaneChange = null;
    window.removeEventListener('beforeunload', this.#onBeforeUnload);
    window.removeEventListener('hashchange', this.#onHashChange);
    window.removeEventListener('keydown', this.#onKeyDown);
    this.#disarmReset();
    if (this.#tunnelCopyTimer !== null) {
      window.clearTimeout(this.#tunnelCopyTimer);
      this.#tunnelCopyTimer = null;
    }
    this.webbt.dispose();
    this.client.disconnect();
    super.disconnectedCallback();
  }

  /**
   * Navigates via URL hash state (bookmarkable, reload-safe, isolated per tab; no localStorage).
   * @param {NavTab} tab
   * @param {Event} [ev]
   * @param {string} [scrollSelector]
   */
  #navigate(tab, ev, scrollSelector) {
    if (ev) ev.preventDefault();
    const targetHash = `#${tab}`;
    if (window.location.hash !== targetHash) {
      window.location.hash = targetHash;
    }
    this.activeTab = tab;
    this.#cancelRespawn();
    this.#disarmReset();
    if (scrollSelector) {
      void this.updateComplete.then(() => {
        const el = this.querySelector(scrollSelector);
        if (el instanceof HTMLElement) {
          el.scrollIntoView({ behavior: 'smooth', block: 'start' });
        }
      });
    }
  }

  #stopActiveRoute() {
    this.client.stopRoute().catch(() => {});
  }

  #toggleMapPage() {
    this.#cancelRespawn();
    this.#disarmReset();
    const next = this.ridePage === 'map' ? 'data' : 'map';
    this.ridePage = next;
    this.#prevRidePage = next;
  }

  #toggleMenuPage() {
    if (this.ridePage === 'menu') {
      this.#closeMenu();
      return;
    }
    this.#prevRidePage = !this.isDualPane && this.ridePage === 'map' ? 'map' : 'data';
    this.ridePage = 'menu';
  }

  #closeMenu() {
    this.ridePage = this.isDualPane && this.#prevRidePage === 'map' ? 'data' : this.#prevRidePage;
    this.#cancelRespawn();
    this.#disarmReset();
  }

  /** @param {UiSnapshot | null} snap @returns {ReadonlyArray<BikeCatalogEntry>} */
  #bikeCatalog(snap) {
    return Array.isArray(snap?.bike_catalog) && snap.bike_catalog.length > 0
      ? snap.bike_catalog
      : DEFAULT_BIKE_CATALOG;
  }

  /** @param {number} index */
  #selectBike(index) {
    this.selectedBikeIndex = index;
  }

  #cancelRespawn() {
    this.respawnOpen = false;
    this.selectedBikeIndex = this.snapshot?.bike_index ?? this.#lastServerBikeIndex ?? 0;
  }

  /**
   * WAI-ARIA radiogroup keyboard navigation for bike selection cards.
   * @param {KeyboardEvent} ev
   * @param {ReadonlyArray<BikeCatalogEntry>} catalog
   * @param {number} currentPos
   */
  #onBikeRadioKeyDown(ev, catalog, currentPos) {
    if (catalog.length === 0) return;
    let nextPos = -1;
    if (ev.key === 'ArrowDown' || ev.key === 'ArrowRight') {
      nextPos = (currentPos + 1) % catalog.length;
    } else if (ev.key === 'ArrowUp' || ev.key === 'ArrowLeft') {
      nextPos = (currentPos - 1 + catalog.length) % catalog.length;
    } else if (ev.key === 'Home') {
      nextPos = 0;
    } else if (ev.key === 'End') {
      nextPos = catalog.length - 1;
    } else if (ev.key === ' ' || ev.key === 'Enter') {
      ev.preventDefault();
      this.#selectBike(catalog[currentPos].index);
      return;
    } else {
      return;
    }
    ev.preventDefault();
    const target = catalog[nextPos];
    this.#selectBike(target.index);
    const group = /** @type {HTMLElement | null} */ (ev.currentTarget)?.closest(
      '[role="radiogroup"]',
    );
    const btn = group?.querySelector(`[data-bike-model="${target.index}"]`);
    if (btn instanceof HTMLElement) {
      btn.focus();
    }
  }

  async #installPlugin() {
    if (this.pluginBusy) return;
    this.pluginBusy = true;
    this.pluginError = null;
    this.pluginNotice = null;
    const modsDir = this.pluginModsDirDraft.trim();
    try {
      const res = await this.client.installPlugin(modsDir || undefined);
      if (res?.error) {
        this.pluginError = res.error;
        return;
      }
      const nextStatus = res?.plugin_status ?? null;
      if (this.snapshot && nextStatus) {
        this.snapshot = { ...this.snapshot, plugin_status: nextStatus };
      } else if (this.snapshot && res?.status) {
        const prev = this.snapshot.plugin_status ?? {
          embedded_available: true,
          status: res.status,
          vicehook_present: res.vicehook_present ?? false,
        };
        this.snapshot = {
          ...this.snapshot,
          plugin_status: {
            ...prev,
            status: res.status,
            ...(res.mods_dir !== undefined ? { mods_dir: res.mods_dir } : {}),
            ...(res.installed_path !== undefined ? { installed_path: res.installed_path } : {}),
            ...(res.vicehook_present !== undefined
              ? { vicehook_present: res.vicehook_present }
              : {}),
          },
        };
      }
      const dest = res?.installed_path || nextStatus?.installed_path || modsDir;
      this.pluginNotice = dest ? `Installed to ${dest}` : 'Plugin installed.';
    } catch (err) {
      this.pluginError = err instanceof Error ? err.message : 'Plugin install failed.';
    } finally {
      this.pluginBusy = false;
    }
  }

  #confirmRespawn() {
    this.client.sendAction('select_bike', this.selectedBikeIndex);
    this.client.sendAction('spawn_bike', this.selectedBikeIndex);
    this.respawnOpen = false;
  }

  #confirmRespawnAtLastPos() {
    this.client.sendAction('select_bike', this.selectedBikeIndex);
    this.client.respawnAtLastPos(this.selectedBikeIndex);
    this.respawnOpen = false;
  }

  #startResetTimer() {
    this.#pauseResetTimer();
    this.#resetTimer = window.setTimeout(() => {
      this.resetArmed = false;
      this.#resetTimer = null;
    }, RESET_CONFIRM_TIMEOUT_MS);
  }

  #pauseResetTimer() {
    if (this.#resetTimer !== null) {
      window.clearTimeout(this.#resetTimer);
      this.#resetTimer = null;
    }
  }

  /** @param {FocusEvent} ev */
  #resumeResetTimerIfLeft(ev) {
    if (!this.resetArmed) return;
    const container = /** @type {HTMLElement} */ (ev.currentTarget);
    const next = ev.relatedTarget;
    if (!(next instanceof Node) || !container.contains(next)) {
      this.#startResetTimer();
    }
  }

  #armReset() {
    this.#cancelRespawn();
    this.resetArmed = true;
    this.#startResetTimer();
  }

  #disarmReset() {
    this.#pauseResetTimer();
    this.resetArmed = false;
  }

  #confirmReset() {
    this.#disarmReset();
    this.client.sendAction('reset_ride');
  }

  /**
   * Maintains a lightweight local ring buffer fallback when `snap.history` is absent/empty.
   * @param {UiSnapshot} snap
   */
  #updateLocalHistory(snap) {
    const now = performance.now();
    const prevElapsed = this.#lastElapsedS;
    const rideReset =
      prevElapsed !== null &&
      ((snap.elapsed_s + 5 < prevElapsed && snap.elapsed_s <= 5) ||
        (snap.distance_m === 0 && prevElapsed > 0 && snap.elapsed_s === 0));
    this.#lastElapsedS = snap.elapsed_s;

    if (rideReset) {
      this.#localHistory = [];
      this.#localElevM = 0;
      this.#lastLocalSampleAt = 0;
      this.#lastElevTickAt = now;
    }

    if (Array.isArray(snap.history) && snap.history.length > 0) {
      return;
    }

    if (this.#lastElevTickAt > 0) {
      const dtS = Math.min(1.5, Math.max(0, (now - this.#lastElevTickAt) / 1000));
      const speedKmh = snap.on_bike ? snap.actual_speed_kmh : snap.target_speed_kmh;
      const speedMps = Number.isFinite(speedKmh) ? Math.max(0, speedKmh) / 3.6 : 0;
      const grade = Number.isFinite(snap.raw_grade_pct) ? snap.raw_grade_pct : 0;
      this.#localElevM += speedMps * dtS * (grade / 100);
    }
    this.#lastElevTickAt = now;

    const prev = this.#localHistory.at(-1);
    const powerW = Number.isFinite(snap.power_w) ? Math.max(0, snap.power_w) : 0;
    const hrBpm = Number.isFinite(snap.heart_rate_bpm) ? Math.max(0, snap.heart_rate_bpm) : 0;
    const gradePct = Number.isFinite(snap.raw_grade_pct) ? snap.raw_grade_pct : 0;

    const elapsedMs = now - this.#lastLocalSampleAt;
    const significantDelta =
      prev !== undefined &&
      elapsedMs >= 120 &&
      (Math.abs(powerW - prev.power_w) >= 10 ||
        Math.abs(gradePct - prev.grade_pct) >= 0.5 ||
        Math.abs(hrBpm - prev.hr_bpm) >= 4);

    if (this.#localHistory.length === 0 || elapsedMs >= 1000 || significantDelta) {
      this.#localHistory.push({
        power_w: powerW,
        hr_bpm: hrBpm,
        elev_m: this.#localElevM,
        grade_pct: gradePct,
      });
      if (this.#localHistory.length > HISTORY_CAPACITY) {
        this.#localHistory.shift();
      }
      this.#lastLocalSampleAt = now;
    }
  }

  /** @returns {HistorySample[]} */
  #activeHistory() {
    const serverHistory = this.snapshot?.history;
    if (Array.isArray(serverHistory) && serverHistory.length > 0) {
      return serverHistory;
    }
    return this.#localHistory;
  }

  /** @param {import('./client.js').ControlPatch} patch */
  patchControl(patch) {
    // Preset clicks clear temporary local slider guards immediately.
    for (const key of Object.keys(patch)) {
      this.#localSliderOverrides.delete(key);
    }
    this.client.sendPatch(patch);
  }

  /**
   * Patch a slider with a brief 250 ms local value hold so 10 Hz server snapshots
   * never jitter the thumb backward mid-drag while other clients still mirror live.
   * @param {string} field
   * @param {Event} event
   */
  #patchSlider(field, event) {
    const val = this.#numValue(event);
    this.#localSliderOverrides.set(field, { value: val, until: performance.now() + 250 });
    this.client.sendPatch({ [field]: val });
  }

  /**
   * @param {string} field
   * @param {number} serverValue
   */
  #sliderVal(field, serverValue) {
    const entry = this.#localSliderOverrides.get(field);
    if (entry && performance.now() < entry.until) {
      return entry.value;
    }
    if (entry) {
      this.#localSliderOverrides.delete(field);
    }
    return serverValue;
  }

  /**
   * @param {string} field
   * @param {string} selector
   * @param {number} serverValue
   */
  #numberVal(field, selector, serverValue) {
    if (this.#editingNumberField === field) {
      const el = this.querySelector(selector);
      if (el instanceof HTMLInputElement) {
        return el.value;
      }
    }
    return String(serverValue);
  }

  /**
   * @param {string} field
   * @param {number} serverValue
   * @param {Event} event
   * @param {number} [scaleToServer]
   */
  #commitNumber(field, serverValue, event, scaleToServer = 1) {
    this.#editingNumberField = null;
    const val = this.#numValue(event);
    if (Number.isFinite(val)) {
      const nextVal = val * scaleToServer;
      if (Math.abs(nextVal - serverValue) > 1e-4) {
        this.patchControl({ [field]: nextVal });
      }
    }
  }

  /**
   * @param {string} field
   * @param {string} selector
   * @param {string} serverValue
   */
  #textVal(field, selector, serverValue) {
    if (this.#editingTextField === field) {
      const el = this.querySelector(selector);
      if (el instanceof HTMLInputElement) {
        return el.value;
      }
    }
    return serverValue;
  }

  /**
   * @param {string} field
   * @param {string} serverValue
   * @param {Event} event
   * @param {boolean} [allowEmpty]
   */
  #commitText(field, serverValue, event, allowEmpty = true) {
    this.#editingTextField = null;
    const input = /** @type {HTMLInputElement} */ (event.currentTarget);
    const nextVal = input.value.trim();
    if (!allowEmpty && nextVal === '') {
      input.value = serverValue;
      return;
    }
    this.patchControl({ [field]: nextVal });
  }

  /** @param {SensorKind} sensor */
  #pairSensor(sensor) {
    // Must stay synchronous to preserve Chromium's user-gesture requirement.
    this.webbt.pair(sensor, {
      onClaim: (s, claimed, deviceName) => this.client.sendSensorClaim(s, claimed, deviceName),
    });
  }

  /** @param {SensorKind} sensor */
  #reconnectSensor(sensor) {
    this.webbt.reconnect(sensor, {
      onClaim: (s, claimed, deviceName) => this.client.sendSensorClaim(s, claimed, deviceName),
    });
  }

  /** @param {SensorKind} sensor */
  #disconnectSensor(sensor) {
    this.webbt.disconnect(sensor);
  }

  async #saveRiderSetup() {
    const ctrl = this.snapshot?.control;
    /** @type {import('./client.js').ControlPatch} */
    const patch = {};
    const clampedWeightKg = Math.max(30, Math.min(200, this.setupRiderWeightKg));
    const clampedFtpW = Math.max(50, Math.min(1000, this.setupFtpW));
    if (!ctrl || ctrl.units !== this.setupUnits) {
      patch.units = this.setupUnits;
    }
    if (!ctrl || Math.abs(clampedWeightKg - ctrl.rider_weight_kg) > 1e-4) {
      patch.rider_weight_kg = Number(clampedWeightKg.toFixed(1));
    }
    if (!ctrl || Math.abs(clampedFtpW - ctrl.ftp_w) > 1e-4) {
      patch.ftp_w = Math.round(clampedFtpW);
    }
    if (Object.keys(patch).length > 0) {
      this.patchControl(patch);
    }
    try {
      await this.client.confirmProfile();
    } catch {
      // Proceed locally so user isn't trapped on setup if confirm hits a transient error.
    }
    this.riderSetupDismissed = true;
    this.#navigate('ride');
  }

  async #toggleTunnel() {
    if (this.tunnelBusy) return;
    const state = this.snapshot?.remote_tunnel?.state ?? 'off';
    if (state === 'installing' || state === 'starting') return;
    this.tunnelBusy = true;
    this.tunnelError = null;
    try {
      if (state === 'running') {
        await this.client.stopTunnel();
      } else {
        const res = await this.client.startTunnel();
        if (res?.state === 'error') {
          this.tunnelError = res.error ?? 'Failed to start quick tunnel.';
        }
      }
    } catch (err) {
      this.tunnelError = err instanceof Error ? err.message : 'Quick tunnel request failed.';
    } finally {
      this.tunnelBusy = false;
    }
  }

  /** @param {string} url */
  async #copyTunnelUrl(url) {
    let ok = false;
    try {
      if (navigator.clipboard && typeof navigator.clipboard.writeText === 'function') {
        await navigator.clipboard.writeText(url);
        ok = true;
      }
    } catch {
      ok = false;
    }
    if (!ok) {
      try {
        const ta = document.createElement('textarea');
        ta.value = url;
        ta.setAttribute('readonly', '');
        ta.style.position = 'fixed';
        ta.style.opacity = '0';
        ta.style.pointerEvents = 'none';
        document.body.appendChild(ta);
        ta.select();
        ok = document.execCommand('copy');
        ta.remove();
      } catch {
        ok = false;
      }
    }
    if (ok) {
      this.tunnelCopied = true;
      if (this.#tunnelCopyTimer !== null) {
        window.clearTimeout(this.#tunnelCopyTimer);
      }
      this.#tunnelCopyTimer = window.setTimeout(() => {
        this.tunnelCopied = false;
        this.#tunnelCopyTimer = null;
      }, 2000);
    }
  }

  /** @param {Event} event */
  #numValue(event) {
    return Number(/** @type {HTMLInputElement} */ (event.currentTarget).value);
  }

  #openHelp() {
    const dialog = this.querySelector('dialog');
    if (dialog instanceof HTMLDialogElement) {
      dialog.showModal();
    }
  }

  #closeHelp() {
    const dialog = this.querySelector('dialog');
    if (dialog instanceof HTMLDialogElement) {
      dialog.close();
    }
  }

  /**
   * @param {DeviceStatus | undefined} status
   * @param {string} deviceName
   */
  #isNativeDeviceConnected(status, deviceName) {
    return Boolean(
      status?.source === 'native' && status.connected && status.device_name === deviceName,
    );
  }

  /**
   * Quiet-dark aggregate sensor health LED on the Sensors nav tab.
   * Nominal live sensors stay quiet dark (no dot); only errors, scanning, mock/override, or idle surface a dot.
   * @param {UiSnapshot | null} snap
   * @param {boolean} mockFtms
   * @param {boolean} mockHrm
   * @param {boolean} mockSterzo
   * @param {boolean} mockGradeOverride
   */
  #aggregateSensorHealth(snap, mockFtms, mockHrm, mockSterzo, mockGradeOverride) {
    const ftms = snap?.ftms_status;
    const hrm = snap?.hrm_status;
    const sterzo = snap?.sterzo_status;
    const scan = snap?.ble_scan;
    const hasError = Boolean(
      (!this.#desktopMode &&
        (this.webbtStates.ftms.error ||
          this.webbtStates.hrm.error ||
          this.webbtStates.sterzo.error)) ||
        scan?.error,
    );
    if (hasError) {
      return { cls: 'err', state: 'err', title: 'Sensor error — inspect Sensors' };
    }
    const isScanning = Boolean(
      scan?.scanning || ftms?.native_scanning || hrm?.native_scanning || sterzo?.native_scanning,
    );
    const hasMock = mockFtms || mockHrm || mockSterzo || mockGradeOverride;
    if (isScanning || hasMock) {
      return {
        cls: 'warn',
        state: 'warn',
        title: isScanning ? 'Scanning Bluetooth sensors' : 'Mock or grade override active',
      };
    }
    const isLive = (/** @type {DeviceStatus | undefined} */ s) =>
      s?.source === 'native' || s?.source === 'webbt' || s?.source === 'ftms';
    if (isLive(ftms) || isLive(hrm) || isLive(sterzo)) {
      return { cls: 'nominal', state: 'nominal', title: 'Active sensors connected' };
    }
    return { cls: 'idle', state: 'idle', title: 'Sensors idle' };
  }

  /**
   * Inline SVG 5-minute Power + HR chart mirroring `crates/plugin/src/charts.rs`.
   * Right margin is inset to `W - 7` so the live dot never clips or collides with `FTP`.
   * @param {HistorySample[]} samples
   * @param {number} ftpW
   */
  #renderPowerHrChart(samples, ftpW) {
    const W = 420;
    const H = 96;
    const padTop = 24;
    const padBot = 6;
    const padLeft = 4;
    const padRight = 7;
    const plotH = H - padTop - padBot;
    const yBase = H - padBot;
    const ftp = effectiveFtp(ftpW);
    const n = samples.length;

    let maxP = ftp * 1.3;
    let minHr = Number.POSITIVE_INFINITY;
    let maxHr = Number.NEGATIVE_INFINITY;
    for (const s of samples) {
      if (s.power_w * 1.08 > maxP) maxP = s.power_w * 1.08;
      if (s.hr_bpm > 0) {
        if (s.hr_bpm < minHr) minHr = s.hr_bpm;
        if (s.hr_bpm > maxHr) maxHr = s.hr_bpm;
      }
    }
    maxP = Math.max(maxP, ftp * 1.25, 50);

    /** @param {number} p */
    const yForPower = (p) => padTop + plotH * (1 - Math.max(0, Math.min(1, p / maxP)));
    const ftpY = yForPower(ftp);

    const windowSlots = Math.min(HISTORY_CAPACITY, Math.max(n, 24));
    const xStep = (W - padLeft - padRight) / Math.max(1, windowSlots - 1);
    /** @param {number} i */
    const xForIdx = (i) => W - padRight - (n - 1 - i) * xStep;

    /** @type {Array<{ x: number; y: number }>} */
    const pwrPts = [];
    for (let i = 0; i < n; i += 1) {
      pwrPts.push({ x: xForIdx(i), y: yForPower(samples[i].power_w) });
    }

    const runs = buildColoredRuns(
      pwrPts,
      (i) => classifyZone((samples[i].power_w + samples[i + 1].power_w) * 0.5, ftp).color,
      yBase,
    );

    const singlePwr = n === 1 ? samples[0] : null;
    const singleZone = singlePwr ? classifyZone(singlePwr.power_w, ftp) : null;
    const singleY = singlePwr ? yForPower(singlePwr.power_w) : yBase;

    /** @type {string[]} */
    const hrPaths = [];
    /** @type {{ x: number; y: number } | null} */
    let hrLastPt = null;
    if (Number.isFinite(minHr) && Number.isFinite(maxHr)) {
      const hrLo = Math.max(30, Math.min(minHr - 10, 100));
      const hrHi = Math.max(hrLo + 10, Math.max(maxHr + 10, 185));
      const hrSpan = hrHi - hrLo;
      /** @param {number} hr */
      const yForHr = (hr) => padTop + plotH * (1 - Math.max(0, Math.min(1, (hr - hrLo) / hrSpan)));

      if (n === 1 && samples[0].hr_bpm > 0) {
        const y = yForHr(samples[0].hr_bpm);
        hrPaths.push(
          `M ${(W - padRight - 21).toFixed(1)} ${y.toFixed(1)} L ${(W - padRight).toFixed(1)} ${y.toFixed(1)}`,
        );
        hrLastPt = { x: W - padRight, y };
      } else {
        let cur = '';
        for (let i = 0; i < n; i += 1) {
          const hr = samples[i].hr_bpm;
          if (hr > 0) {
            const x = xForIdx(i);
            const y = yForHr(hr);
            cur +=
              cur === ''
                ? `M ${x.toFixed(1)} ${y.toFixed(1)}`
                : ` L ${x.toFixed(1)} ${y.toFixed(1)}`;
            hrLastPt = { x, y };
          } else if (cur !== '') {
            hrPaths.push(cur);
            cur = '';
          }
        }
        if (cur !== '') hrPaths.push(cur);
      }
    }

    const lastPwrPt = n > 0 ? pwrPts[n - 1] : null;
    const lastPwrZone = n > 0 ? classifyZone(samples[n - 1].power_w, ftp) : null;

    return html`
      <div class="chart-well" data-testid="chart-power-hr">
        <svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="none" role="img" aria-label="5-minute power and heart rate chart">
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
          <line
            class="chart-ftp-line"
            x1="0"
            y1=${ftpY.toFixed(1)}
            x2=${W}
            y2=${ftpY.toFixed(1)}
          />
          ${
            singlePwr && singleZone
              ? svg`
                  <rect
                    x=${W - padRight - 21}
                    y=${singleY.toFixed(1)}
                    width="21"
                    height=${Math.max(1, yBase - singleY).toFixed(1)}
                    fill=${singleZone.color}
                    fill-opacity="0.24"
                  />
                  <line
                    class="chart-stroke"
                    x1=${W - padRight - 21}
                    y1=${singleY.toFixed(1)}
                    x2=${W - padRight}
                    y2=${singleY.toFixed(1)}
                    stroke=${singleZone.color}
                  />
                `
              : runs.map(
                  (run) => svg`
                    <path d=${run.areaD} fill=${run.color} fill-opacity="0.22" />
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
          ${hrPaths.map(
            (d) => svg`
              <path
                class="chart-hr-stroke"
                d=${d}
                fill="none"
                stroke="#fb7185"
                stroke-opacity="0.92"
                stroke-linejoin="round"
                stroke-linecap="round"
              />
            `,
          )}
        </svg>
        ${
          lastPwrPt && lastPwrZone
            ? html`<span
                class="chart-dot"
                style="left: ${((lastPwrPt.x / W) * 100).toFixed(2)}%; top: ${((lastPwrPt.y / H) * 100).toFixed(2)}%; --dot-color: ${lastPwrZone.color}"
                aria-hidden="true"
              ></span>`
            : null
        }
        ${
          hrLastPt
            ? html`<span
                class="chart-dot is-hr"
                style="left: ${((hrLastPt.x / W) * 100).toFixed(2)}%; top: ${((hrLastPt.y / H) * 100).toFixed(2)}%; --dot-color: #fb7185"
                aria-hidden="true"
              ></span>`
            : null
        }
        <span class="chart-tag chart-tag-tl">5M PWR / HR</span>
        <span class="chart-tag chart-tag-tr">FTP ${ftp.toFixed(0)}W</span>
      </div>
    `;
  }

  /**
   * Inline SVG Elevation + Grade profile.
   * When an active route supplies `upcoming_elev_m` + `upcoming_step_m`, splits at `NOW_X`
   * (40% recent ridden history on the left, 60% upcoming 2 km terrain on the right) using one
   * shared Y elevation range so there is zero jump at `NOW_X`.
   * Otherwise renders the classic 5-minute past profile mirroring `crates/plugin/src/charts.rs`.
   * @param {HistorySample[]} samples
   * @param {boolean} isImperial
   * @param {ActiveRouteSummary | null} [activeRoute]
   */
  #renderElevGradeChart(samples, isImperial, activeRoute = null) {
    const W = 420;
    const H = 96;
    const padTop = 28;
    const padBot = 6;
    const padLeft = 4;
    const padRight = 7;
    const plotH = H - padTop - padBot;
    const yBase = H - padBot;
    const n = samples.length;
    const elevUnit = isImperial ? 'ft' : 'm';

    const rawUpcoming = activeRoute?.upcoming_elev_m;
    const upcomingStepM = activeRoute?.upcoming_step_m ?? 0;
    const hasUpcoming =
      Boolean(activeRoute) &&
      Array.isArray(rawUpcoming) &&
      rawUpcoming.length >= 2 &&
      Number.isFinite(upcomingStepM) &&
      upcomingStepM > 0;

    if (hasUpcoming && rawUpcoming) {
      const windowM = 2000;
      const nowX = Math.round(padLeft + 0.4 * (W - padLeft - padRight));
      const leftW = nowX - padLeft;
      const rightW = W - padRight - nowX;

      /** @type {Array<{ d: number; elev: number }>} */
      const upcomingSamples = [];
      for (let i = 0; i < rawUpcoming.length; i += 1) {
        const e = rawUpcoming[i];
        if (!Number.isFinite(e)) continue;
        const d = i * upcomingStepM;
        if (d > windowM) {
          const prev = upcomingSamples.at(-1);
          if (prev && prev.d < windowM && d > prev.d) {
            const t = (windowM - prev.d) / (d - prev.d);
            upcomingSamples.push({ d: windowM, elev: prev.elev + (e - prev.elev) * t });
          }
          break;
        }
        upcomingSamples.push({ d, elev: e });
      }

      if (upcomingSamples.length >= 2) {
        let minE = Number.POSITIVE_INFINITY;
        let maxE = Number.NEGATIVE_INFINITY;
        for (const s of samples) {
          if (Number.isFinite(s.elev_m)) {
            if (s.elev_m < minE) minE = s.elev_m;
            if (s.elev_m > maxE) maxE = s.elev_m;
          }
        }
        for (const u of upcomingSamples) {
          if (u.elev < minE) minE = u.elev;
          if (u.elev > maxE) maxE = u.elev;
        }

        const hasElev = Number.isFinite(minE) && Number.isFinite(maxE);
        const rawSpan = hasElev ? maxE - minE : 0;
        let eLo = -5;
        let eHi = 5;
        if (hasElev) {
          if (rawSpan < 10) {
            const mid = (minE + maxE) * 0.5;
            eLo = mid - 5;
            eHi = mid + 5;
          } else {
            const pad = rawSpan * 0.14;
            eLo = minE - pad;
            eHi = maxE + pad;
          }
        }
        const eSpan = Math.max(10, eHi - eLo);
        /** @param {number} e */
        const yForElev = (e) => padTop + plotH * (1 - Math.max(0, Math.min(1, (e - eLo) / eSpan)));

        const pastSlots = Math.min(HISTORY_CAPACITY, Math.max(n, 24));
        const pastStep = leftW / Math.max(1, pastSlots - 1);
        /** @param {number} i */
        const xForPastIdx = (i) => nowX - (n - 1 - i) * pastStep;
        /** @type {Array<{ x: number; y: number }>} */
        const pastPts = [];
        for (let i = 0; i < n; i += 1) {
          pastPts.push({ x: xForPastIdx(i), y: yForElev(samples[i].elev_m) });
        }
        const pastRuns = buildColoredRuns(
          pastPts,
          (i) => gradeColor((samples[i].grade_pct + samples[i + 1].grade_pct) * 0.5),
          yBase,
        );

        const upcomingPts = upcomingSamples.map((u) => ({
          x: nowX + (u.d / windowM) * rightW,
          y: yForElev(u.elev),
        }));
        const upcomingRuns = buildColoredRuns(
          upcomingPts,
          (i) => {
            const dd = Math.max(1, upcomingSamples[i + 1].d - upcomingSamples[i].d);
            const dz = upcomingSamples[i + 1].elev - upcomingSamples[i].elev;
            return gradeColor((dz / dd) * 100);
          },
          yBase,
        );

        const upcomingEndD = upcomingSamples[upcomingSamples.length - 1].d;
        const stopsBeforeWindow = upcomingEndD < windowM - 1;
        const finishX = nowX + (upcomingEndD / windowM) * rightW;

        const nowY = yForElev(upcomingSamples[0].elev);
        const nowDd = Math.max(1, upcomingSamples[1].d - upcomingSamples[0].d);
        const nowDz = upcomingSamples[1].elev - upcomingSamples[0].elev;
        const nowCol = gradeColor((nowDz / nowDd) * 100);

        const shownWindowM = Math.min(windowM, upcomingEndD);
        const distLabel = isImperial
          ? `${(shownWindowM * M_TO_MI).toFixed(1)} mi`
          : `${(shownWindowM / 1000).toFixed(1)} km`;
        const spanVal = rawSpan * (isImperial ? M_TO_FT : 1);

        return html`
          <div class="chart-well" data-testid="chart-elev-grade" data-has-upcoming="true">
            <svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="none" role="img" aria-label="Recent and upcoming 2 km elevation and slope grade profile">
              <defs>
                <clipPath id="elev-past-clip">
                  <rect x=${padLeft} y="0" width=${Math.max(0, nowX - padLeft)} height=${H} />
                </clipPath>
              </defs>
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
              <g clip-path="url(#elev-past-clip)">
                ${pastRuns.map(
                  (run) => svg`
                    <path d=${run.areaD} fill=${run.color} fill-opacity="0.14" />
                    <path
                      class="chart-stroke"
                      d=${run.lineD}
                      fill="none"
                      stroke=${run.color}
                      stroke-opacity="0.55"
                      stroke-linejoin="round"
                      stroke-linecap="round"
                    />
                  `,
                )}
              </g>
              ${upcomingRuns.map(
                (run) => svg`
                  <path d=${run.areaD} fill=${run.color} fill-opacity="0.28" />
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
              ${
                stopsBeforeWindow
                  ? svg`
                      <line
                        x1=${finishX.toFixed(1)}
                        y1=${padTop}
                        x2=${finishX.toFixed(1)}
                        y2=${yBase}
                        stroke="rgba(245, 158, 11, 0.58)"
                        stroke-width="1"
                        stroke-dasharray="3 2"
                        vector-effect="non-scaling-stroke"
                      />
                    `
                  : null
              }
              <line
                x1=${nowX}
                y1=${padTop}
                x2=${nowX}
                y2=${yBase}
                stroke="rgba(226, 232, 240, 0.52)"
                stroke-width="1"
                vector-effect="non-scaling-stroke"
              />
            </svg>
            <span
              class="chart-dot"
              style="left: ${((nowX / W) * 100).toFixed(2)}%; top: ${((nowY / H) * 100).toFixed(2)}%; --dot-color: ${nowCol}"
              aria-hidden="true"
            ></span>
            <span
              class="chart-now-tag"
              style="left: ${((nowX / W) * 100).toFixed(2)}%"
              aria-hidden="true"
            >NOW</span>
            <span class="chart-tag chart-tag-tl">ELEV / GRADE</span>
            <span class="chart-tag chart-tag-tr" data-testid="elev-chart-upcoming">NEXT ${distLabel} · Δ ${spanVal.toFixed(0)} ${elevUnit}</span>
          </div>
        `;
      }
    }

    let minE = Number.POSITIVE_INFINITY;
    let maxE = Number.NEGATIVE_INFINITY;
    for (const s of samples) {
      if (s.elev_m < minE) minE = s.elev_m;
      if (s.elev_m > maxE) maxE = s.elev_m;
    }

    const hasElev = n > 0 && Number.isFinite(minE) && Number.isFinite(maxE);
    const rawSpan = hasElev ? maxE - minE : 0;
    let eLo = -5;
    let eHi = 5;
    if (hasElev) {
      if (rawSpan < 10) {
        const mid = (minE + maxE) * 0.5;
        eLo = mid - 5;
        eHi = mid + 5;
      } else {
        const pad = rawSpan * 0.14;
        eLo = minE - pad;
        eHi = maxE + pad;
      }
    }
    const eSpan = Math.max(10, eHi - eLo);
    /** @param {number} e */
    const yForElev = (e) => padTop + plotH * (1 - Math.max(0, Math.min(1, (e - eLo) / eSpan)));

    const windowSlots = Math.min(HISTORY_CAPACITY, Math.max(n, 24));
    const xStep = (W - padLeft - padRight) / Math.max(1, windowSlots - 1);
    /** @param {number} i */
    const xForIdx = (i) => W - padRight - (n - 1 - i) * xStep;

    /** @type {Array<{ x: number; y: number }>} */
    const elevPts = [];
    for (let i = 0; i < n; i += 1) {
      elevPts.push({ x: xForIdx(i), y: yForElev(samples[i].elev_m) });
    }

    const runs = buildColoredRuns(
      elevPts,
      (i) => gradeColor((samples[i].grade_pct + samples[i + 1].grade_pct) * 0.5),
      yBase,
    );

    const single = n === 1 ? samples[0] : null;
    const singleCol = single ? gradeColor(single.grade_pct) : '#cbd5e1';
    const singleY = single ? yForElev(single.elev_m) : yBase;

    const lastPt = n > 0 ? elevPts[n - 1] : null;
    const lastCol = n > 0 ? gradeColor(samples[n - 1].grade_pct) : '#cbd5e1';

    const spanVal = rawSpan * (isImperial ? M_TO_FT : 1);

    return html`
      <div class="chart-well" data-testid="chart-elev-grade">
        <svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="none" role="img" aria-label="5-minute elevation and slope grade profile">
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
            single
              ? svg`
                  <rect
                    x=${W - padRight - 21}
                    y=${singleY.toFixed(1)}
                    width="21"
                    height=${Math.max(1, yBase - singleY).toFixed(1)}
                    fill=${singleCol}
                    fill-opacity="0.24"
                  />
                  <line
                    class="chart-stroke"
                    x1=${W - padRight - 21}
                    y1=${singleY.toFixed(1)}
                    x2=${W - padRight}
                    y2=${singleY.toFixed(1)}
                    stroke=${singleCol}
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
        </svg>
        ${
          lastPt
            ? html`<span
                class="chart-dot"
                style="left: ${((lastPt.x / W) * 100).toFixed(2)}%; top: ${((lastPt.y / H) * 100).toFixed(2)}%; --dot-color: ${lastCol}"
                aria-hidden="true"
              ></span>`
            : null
        }
        <span class="chart-tag chart-tag-tl">ELEV / GRADE</span>
        <span class="chart-tag chart-tag-tr">Δ ${spanVal.toFixed(0)} ${elevUnit}</span>
      </div>
    `;
  }

  /**
   * Hardware-mode pairing/disconnect controls for a sensor row (hidden when Mock is active).
   * @param {SensorKind} sensor
   * @param {DeviceStatus | undefined} status
   */
  #renderHardwareActions(sensor, status) {
    const bt = this.webbtStates[sensor];
    const supported = this.webbt.support.supported;
    const busy = bt.status === 'pairing' || bt.status === 'connecting';
    const nativeAvailable = this.snapshot?.ble_scan?.native_ble_available ?? true;

    if (status?.source === 'native') {
      return html`
        <div class="sensor-hw-actions">
          ${
            nativeAvailable
              ? html`
                  <button
                    type="button"
                    class="keycap compact"
                    data-testid="btn-switch-native-${sensor}"
                    @click=${() => this.client.sendBleScan('start', sensor)}
                  >
                    Switch Device
                  </button>
                `
              : null
          }
          <button
            type="button"
            class="keycap compact"
            data-testid="btn-disconnect-native-${sensor}"
            @click=${() => this.client.sendNativeDisconnect(sensor)}
          >
            Disconnect
          </button>
        </div>
      `;
    }

    if (status?.source === 'webbt') {
      if (this.#desktopMode) {
        return null;
      }
      const ownedByMe = this.clientId !== null && status.owner_client_id === this.clientId;
      return html`
        <div class="sensor-hw-actions">
          ${
            ownedByMe
              ? html`
                  <button
                    type="button"
                    class="keycap compact"
                    data-testid="btn-disconnect-${sensor}"
                    @click=${() => this.#disconnectSensor(sensor)}
                  >
                    Disconnect
                  </button>
                `
              : html`
                  <button
                    type="button"
                    class="keycap compact"
                    data-testid="btn-release-webbt-${sensor}"
                    @click=${() => this.client.sendReleaseWebbt(sensor)}
                  >
                    Release
                  </button>
                `
          }
        </div>
      `;
    }

    const isInlineFtmsHrm = sensor === 'hrm' && status?.source === 'ftms';
    const showAutoScan = status?.native_target === 'disconnected' && nativeAvailable;
    const showWebbt = !this.#desktopMode;
    if (!showAutoScan && !nativeAvailable && !showWebbt) {
      return null;
    }

    return html`
      <div class="sensor-hw-actions">
        ${
          showAutoScan
            ? html`
                <button
                  type="button"
                  class="keycap compact"
                  data-testid="btn-native-auto-${sensor}"
                  @click=${() => this.client.sendNativeAuto(sensor)}
                >
                  Auto-Scan
                </button>
              `
            : null
        }
        ${
          nativeAvailable
            ? html`
                <button
                  type="button"
                  class="keycap compact"
                  data-testid="btn-scan-${sensor}"
                  @click=${() => this.client.sendBleScan('start', sensor)}
                >
                  ${isInlineFtmsHrm ? 'Find Separate HRM' : 'Find Device'}
                </button>
              `
            : null
        }
        ${
          showWebbt && bt.canReconnect && bt.status === 'disconnected'
            ? html`
                <button
                  type="button"
                  class="keycap compact primary"
                  ?disabled=${!supported || busy}
                  @click=${() => this.#reconnectSensor(sensor)}
                >
                  Reconnect
                </button>
              `
            : null
        }
        ${
          showWebbt
            ? html`
                <button
                  type="button"
                  class="keycap compact"
                  data-testid="btn-pair-${sensor}"
                  ?disabled=${!supported || busy}
                  @click=${() => this.#pairSensor(sensor)}
                >
                  ${busy ? 'Pairing…' : isInlineFtmsHrm ? 'Pair Separate HRM' : 'Pair WebBT'}
                </button>
              `
            : null
        }
      </div>
    `;
  }

  /** @param {BleScanSnapshot | undefined} scan */
  #renderBleScanTray(scan) {
    if (!scan) return null;
    if (!scan.scanning && scan.devices.length === 0 && !scan.error) {
      return null;
    }

    const snap = this.snapshot;
    /** @param {SensorKind} s */
    const statusFor = (s) =>
      s === 'ftms' ? snap?.ftms_status : s === 'hrm' ? snap?.hrm_status : snap?.sterzo_status;

    const filterLabel = scan.filter ? ` (${sensorShortLabel(scan.filter)})` : '';

    return html`
      <div class="ble-scan-tray" data-testid="ble-scan-tray">
        <div class="ble-scan-head">
          <div class="ble-scan-title">
            <span class="status-token ${scan.scanning ? 'is-warn' : 'is-nominal'}">
              ${scan.scanning ? 'SCANNING' : 'READY'}
            </span>
            <span>
              ${
                scan.scanning
                  ? `Bridge Bluetooth${filterLabel}…`
                  : `Nearby Bridge BLE${filterLabel} (${scan.devices.length})`
              }
            </span>
          </div>
          <div class="header-actions">
            ${
              scan.scanning
                ? html`
                    <button
                      type="button"
                      class="keycap compact"
                      @click=${() => this.client.sendBleScan('stop')}
                    >
                      Stop
                    </button>
                  `
                : html`
                    <button
                      type="button"
                      class="keycap compact"
                      @click=${() => this.client.sendBleScan('start', scan.filter)}
                    >
                      Rescan
                    </button>
                  `
            }
            <button
              type="button"
              class="keycap compact"
              data-testid="btn-clear-scan"
              @click=${() => this.client.sendBleScan('clear')}
            >
              Clear
            </button>
          </div>
        </div>

        ${scan.error ? html`<p class="sensor-error" role="alert">${scan.error}</p>` : null}

        ${
          scan.devices.length > 0
            ? html`
                <div class="ble-device-list">
                  ${scan.devices.map(
                    (/** @type {BleDiscoveredDevice} */ dev) => html`
                      <div class="ble-device-row" data-testid="ble-device-${dev.id}">
                        <div class="ble-device-info">
                          <span class="ble-device-name">${dev.name}</span>
                          <span class="ble-device-meta">
                            ${dev.address}${dev.rssi !== null ? ` · ${dev.rssi} dBm` : ''}
                          </span>
                        </div>
                        <div class="ble-device-actions">
                          ${dev.services.map((svc) => {
                            const isConn = this.#isNativeDeviceConnected(statusFor(svc), dev.name);
                            return html`
                              <button
                                type="button"
                                class="keycap compact"
                                data-testid="btn-connect-native-${svc}-${dev.id}"
                                ?disabled=${isConn}
                                @click=${() => this.client.sendNativeConnect(svc, dev.id, dev.name)}
                              >
                                ${isConn ? `Connected (${sensorShortLabel(svc)})` : `Connect ${sensorShortLabel(svc)}`}
                              </button>
                            `;
                          })}
                        </div>
                      </div>
                    `,
                  )}
                </div>
              `
            : !scan.scanning && !scan.error
              ? html`
                  <p class="muted">
                    No FTMS, HRM, or Sterzo sensors found. Wake your sensor and scan again.
                  </p>
                `
              : null
        }
      </div>
    `;
  }

  /**
   * Returns only unique, non-redundant metadata for a sensor row (empty when status token already says it).
   * @param {SensorKind} sensor
   * @param {DeviceStatus | undefined} status
   * @param {boolean} mocked
   * @param {string} mockNote
   */
  #sensorSubtitle(sensor, status, mocked, mockNote) {
    if (mocked) {
      return mockNote;
    }
    if (status?.source === 'webbt') {
      if (this.#desktopMode) {
        return status.device_name?.trim() || '';
      }
      const ownerTag =
        this.clientId !== null && status.owner_client_id === this.clientId
          ? 'this tab'
          : 'another tab';
      return `${status.device_name ?? 'WebBT sensor'} · ${ownerTag}`;
    }
    if (status?.source === 'native') {
      const name = status.device_name?.trim() ?? '';
      if (!name) return '';
      if (sensor === 'sterzo' && /^(elite\s+)?sterzo(\s+smart)?$/i.test(name)) {
        return '';
      }
      return name;
    }
    if (sensor === 'hrm' && status?.source === 'ftms') {
      return `Using inline HR from ${status.device_name ?? 'FTMS trainer'} — pair a separate HRM to override`;
    }
    if (status?.native_target === 'disconnected') {
      return 'Native BLE paused';
    }
    if (status?.native_scanning && status.pinned_device_name) {
      return `Waiting for ${status.pinned_device_name}…`;
    }
    return '';
  }

  /**
   * Compact contextual subtitle under Heart Rate readout on the Head Unit.
   * Only returns unique info (connected device name or via FTMS); otherwise empty.
   * @param {DeviceStatus | undefined} status
   * @param {boolean} mocked
   */
  #hrHudSubtitle(status, mocked) {
    if (mocked || status?.source === 'mock') return '';
    if (status?.source === 'native' || status?.source === 'webbt') {
      return status.device_name ?? '';
    }
    if (status?.source === 'ftms') {
      return status.device_name ? `Via ${status.device_name}` : 'Via FTMS';
    }
    return '';
  }

  /**
   * Background SVG elevation & progress sparkline behind the Route-Mode Distance cell.
   * Brighter sky-cyan on completed `0..progress`, muted slate on remaining `progress..1`.
   * @param {number[]} samples
   * @param {number} progress
   */
  #renderRouteSparkline(samples, progress) {
    const W = 240;
    const H = 64;
    const yTop = 30;
    const yBot = 62;
    const spanY = yBot - yTop;
    const clampedP = Math.max(0, Math.min(1, Number.isFinite(progress) ? progress : 0));
    const splitX = clampedP * W;

    const pts = Array.isArray(samples) && samples.length >= 2 ? samples : [128, 128];
    const n = pts.length;
    let lineD = '';
    for (let i = 0; i < n; i += 1) {
      const x = (i / (n - 1)) * W;
      const norm = Math.max(0, Math.min(1, pts[i] / 255));
      const y = yBot - norm * spanY;
      lineD += i === 0 ? `M ${x.toFixed(1)} ${y.toFixed(1)}` : ` L ${x.toFixed(1)} ${y.toFixed(1)}`;
    }
    const areaD = `${lineD} L ${W} ${H} L 0 ${H} Z`;

    return html`
      <svg
        class="route-sparkline"
        data-testid="route-sparkline"
        viewBox="0 0 ${W} ${H}"
        preserveAspectRatio="none"
        aria-hidden="true"
      >
        <defs>
          <clipPath id="route-done-clip">
            <rect x="0" y="0" width=${splitX.toFixed(1)} height=${H} />
          </clipPath>
          <clipPath id="route-rem-clip">
            <rect x=${splitX.toFixed(1)} y="0" width=${(W - splitX).toFixed(1)} height=${H} />
          </clipPath>
        </defs>
        <g clip-path="url(#route-done-clip)">
          <path d=${areaD} fill="#38bdf8" fill-opacity="0.22" />
          <path
            d=${lineD}
            fill="none"
            stroke="#38bdf8"
            stroke-opacity="0.68"
            stroke-width="1.75"
            vector-effect="non-scaling-stroke"
          />
        </g>
        <g clip-path="url(#route-rem-clip)">
          <path d=${areaD} fill="#64748b" fill-opacity="0.14" />
          <path
            d=${lineD}
            fill="none"
            stroke="#94a3b8"
            stroke-opacity="0.34"
            stroke-width="1.5"
            vector-effect="non-scaling-stroke"
          />
        </g>
        ${
          clampedP > 0.01 && clampedP < 0.99
            ? svg`
                <line
                  x1=${splitX.toFixed(1)}
                  y1=${yTop}
                  x2=${splitX.toFixed(1)}
                  y2=${H}
                  stroke="#7dd3fc"
                  stroke-opacity="0.52"
                  stroke-width="1"
                  vector-effect="non-scaling-stroke"
                />
              `
            : null
        }
      </svg>
    `;
  }

  /**
   * @param {UiSnapshot | null} snap
   * @param {boolean} isImperial
   */
  #renderRideView(snap, isImperial) {
    const ctrl = snap?.control;
    const signed = (/** @type {number} */ v, d = 1) => `${v >= 0 ? '+' : ''}${v.toFixed(d)}`;

    const mockFtms = ctrl?.mock_ftms ?? false;
    const mockHrm = ctrl?.mock_hrm ?? false;
    const mockSterzo = ctrl?.mock_sterzo ?? false;
    const mockGradeOverride = ctrl?.mock_grade_override ?? false;
    const mockBrake = this.#sliderVal('mock_brake', ctrl?.mock_brake ?? 0);

    const speedFactor = isImperial ? KMH_TO_MPH : 1;
    const speedUnit = isImperial ? 'mph' : 'km/h';
    const distVal = isImperial ? (snap?.distance_m ?? 0) * M_TO_MI : (snap?.distance_m ?? 0) / 1000;
    const distUnit = isImperial ? 'mi' : 'km';
    const riderWeightKg = ctrl?.rider_weight_kg ?? 75;
    const ftpW = ctrl?.ftp_w ?? DEFAULT_FTP_W;

    const powerW = snap?.power_w ?? 0;
    const hasPower = powerW > 0.5;
    const zone = classifyZone(powerW, ftpW);
    const activeZoneIdx = hasPower ? zone.idx : -1;
    const powerWkg = powerW > 0 && riderWeightKg > 0 ? powerW / riderWeightKg : 0;
    const powerPctFtp = powerW > 0 && ftpW > 0 ? (powerW / ftpW) * 100 : 0;
    const hrBpm = snap?.heart_rate_bpm ?? 0;
    const hasHr = hrBpm >= 1;
    const rawGrade = snap?.raw_grade_pct ?? 0;
    const hudMode = snap?.hud_mode ?? ((snap?.show_hud ?? true) ? 'full' : 'off');
    const bikeIndex = this.selectedBikeIndex;
    const bikeCatalog = this.#bikeCatalog(snap);
    const hasBikeMatch = bikeCatalog.some((m) => m.index === bikeIndex);

    const history = this.#activeHistory();
    const latestElevM = history.at(-1)?.elev_m ?? this.#localElevM;
    const elevDisplay = (latestElevM * (isImperial ? M_TO_FT : 1)).toFixed(0);
    const elevUnit = isImperial ? 'ft' : 'm';

    const steerDeg = snap?.steer_angle_deg ?? 0;
    const steerNorm = snap?.steer_norm ?? 0;
    const braking = mockFtms && mockBrake > 0.05;
    const steerPct = Math.min(50, Math.abs(steerNorm) * 50);

    // Quiet-dark cockpit sensor tokens: null (silent) when nominal live; compact bare dot + token only when non-nominal.
    // When >= 2 sensors are simultaneously scanning, collapse the repeated cell SCAN tags into one topbar BLE SCAN token.
    const ftmsTokenRaw = formatHudSensorToken(snap?.ftms_status, mockFtms, 'FTMS Trainer');
    const hrmTokenRaw = formatHudSensorToken(snap?.hrm_status, mockHrm, 'Heart Rate Monitor', true);
    const sterzoTokenRaw = formatSteeringModeToken(snap, mockSterzo);
    const scanningCount =
      (ftmsTokenRaw?.label === 'SCAN' ? 1 : 0) +
      (hrmTokenRaw?.label === 'SCAN' ? 1 : 0) +
      (sterzoTokenRaw?.label === 'SCAN' ? 1 : 0);
    const suppressCellScan = scanningCount >= 2;
    const ftmsToken = suppressCellScan && ftmsTokenRaw?.label === 'SCAN' ? null : ftmsTokenRaw;
    const hrmToken = suppressCellScan && hrmTokenRaw?.label === 'SCAN' ? null : hrmTokenRaw;
    const sterzoToken =
      suppressCellScan && sterzoTokenRaw?.label === 'SCAN' ? null : sterzoTokenRaw;
    const gradeToken = mockGradeOverride
      ? { label: 'OVERRIDE', cls: 'is-warn', title: 'Road grade overridden — open Settings' }
      : null;

    const overrideOn = snap?.override_enabled ?? true;
    const autosteerOn = snap?.autopilot ?? false;
    const activeRoute = snap?.active_route ?? null;
    const page = this.ridePage;
    const dualPane = this.isDualPane;
    const effectivePage = dualPane && page === 'map' ? 'data' : page;
    const speedDisplay = ((snap?.target_speed_kmh ?? 0) * speedFactor).toFixed(1);

    const routeTotalM = Math.max(1, activeRoute?.total_distance_m ?? 0);
    const routeDoneM = Math.max(0, activeRoute?.distance_done_m ?? 0);
    const routeRemM = Math.max(0, activeRoute?.distance_remaining_m ?? 0);
    const routeProgress = activeRoute
      ? activeRoute.finished
        ? 1
        : Math.max(
            0,
            Math.min(1, (routeDoneM % routeTotalM) / routeTotalM || (routeDoneM > 0 ? 1 : 0)),
          )
      : 0;
    const routeDoneVal = isImperial ? routeDoneM * M_TO_MI : routeDoneM / 1000;
    const routeRemVal = isImperial ? routeRemM * M_TO_MI : routeRemM / 1000;
    const routeTotalWps = activeRoute?.total_wps ?? 0;
    const routeCurWp =
      routeTotalWps > 0 ? Math.min(routeTotalWps, (activeRoute?.current_wp ?? 0) + 1) : 0;
    const routeNextStr = activeRoute
      ? formatNextWpDist(activeRoute.distance_to_next_m, isImperial)
      : '';

    const savedGpx = snap?.last_saved_gpx ?? null;
    const hasLastRidePos = Array.isArray(snap?.last_ride_pos) && snap.last_ride_pos.length === 3;
    const sessionResumed = Boolean(snap?.session_resumed && (snap?.trackpoints ?? 0) > 0);
    const hrSub = this.#hrHudSubtitle(snap?.hrm_status, mockHrm);

    return html`
      <h1 class="sr-only">Live Ride Telemetry</h1>
      <section
        class="head-unit ${dualPane ? 'is-dual-pane' : ''}"
        aria-label="Live bike computer telemetry"
      >
        <div class="head-unit-brow" aria-label="7-zone Coggan FTP LED bar">
          ${ZONES.map((z) => {
            const lit = z.idx <= activeZoneIdx;
            return html`
              <div class="led-slot ${lit ? 'is-lit' : ''}" style="--led-color: ${z.color}">
                <span class="led-bar" aria-hidden="true"></span>
                <span class="led-label">${z.short}</span>
              </div>
            `;
          })}
        </div>

        <div
          class="head-unit-lcd ${dualPane ? 'is-dual-pane' : ''}"
          data-testid="head-unit-lcd"
          data-page=${effectivePage}
        >
          <div class="lcd-screen-stage">
            <div
              class="lcd-page-data ${effectivePage !== 'data' ? 'is-obscured' : ''}"
              ?inert=${effectivePage !== 'data'}
              aria-hidden=${String(effectivePage !== 'data')}
            >
              <div class="lcd-bands">
            <article class="lcd-band">
              <div class="band-head">
                <div class="band-primary">
                  <div class="band-label-row">
                    <span class="lcd-label">POWER</span>
                    ${
                      hasPower
                        ? html`<span
                            class="zone-tag"
                            data-testid="zone-tag"
                            style="--zone-color: ${zone.color}"
                          >${zone.tag}</span>`
                        : null
                    }
                    ${
                      ftmsToken
                        ? html`
                            <a
                              href="#settings"
                              class="hud-token ${ftmsToken.cls}"
                              data-testid="hud-sensor-ftms"
                              title=${ftmsToken.title}
                              @click=${(/** @type {Event} */ e) => this.#navigate('settings', e, '#sensors-section')}
                            >${ftmsToken.label}</a>
                          `
                        : null
                    }
                  </div>
                  <div class="lcd-hero" data-testid="val-power">
                    ${powerW.toFixed(0)}<span class="lcd-unit">W</span>
                  </div>
                  <span class="lcd-sub" data-testid="val-power-sub">
                    ${powerWkg.toFixed(2)} W/kg · ${powerPctFtp.toFixed(0)}% FTP
                  </span>
                </div>

                <div class="band-secondary">
                  <div class="band-label-row band-label-right">
                    <span class="lcd-label">HEART RATE</span>
                    ${
                      hrmToken
                        ? html`
                            <a
                              href="#settings"
                              class="hud-token ${hrmToken.cls}"
                              data-testid="hud-sensor-hrm"
                              title=${hrmToken.title}
                              @click=${(/** @type {Event} */ e) => this.#navigate('settings', e, '#sensors-section')}
                            >${hrmToken.label}</a>
                          `
                        : null
                    }
                  </div>
                  <div class="lcd-hero lcd-hr ${hasHr ? '' : 'is-empty'}" data-testid="val-hr">
                    ${hasHr ? hrBpm.toFixed(0) : '--'}<span class="lcd-unit">BPM</span>
                  </div>
                  ${hrSub ? html`<span class="lcd-sub">${hrSub}</span>` : null}
                </div>
              </div>

              ${this.#renderPowerHrChart(history, ftpW)}
            </article>

            <article class="lcd-band">
              <div class="band-head">
                <div class="band-primary">
                  <div class="band-label-row">
                    <span class="lcd-label">ROAD GRADE</span>
                    ${
                      gradeToken
                        ? html`
                            <a
                              href="#settings"
                              class="hud-token ${gradeToken.cls}"
                              data-testid="hud-sensor-grade"
                              title=${gradeToken.title}
                              @click=${(/** @type {Event} */ e) => this.#navigate('settings', e, '#sensors-section')}
                            >${gradeToken.label}</a>
                          `
                        : null
                    }
                  </div>
                  <div class="lcd-hero ${gradeClass(rawGrade)}" data-testid="val-grade">
                    ${signed(rawGrade)}<span class="lcd-unit is-tight">%</span>
                  </div>
                  <span class="lcd-sub" data-testid="val-trainer-grade">
                    Trainer: ${signed(snap?.trainer_grade_pct ?? 0)}%
                  </span>
                </div>

                <div class="band-secondary">
                  <div class="band-label-row band-label-right">
                    <span class="lcd-label">ELEVATION</span>
                  </div>
                  <div class="lcd-hero lcd-elev">
                    ${elevDisplay}<span class="lcd-unit">${elevUnit}</span>
                  </div>
                </div>
              </div>

              ${this.#renderElevGradeChart(history, isImperial, activeRoute)}
            </article>
          </div>

          <div class="lcd-riding-strip">
            <article class="lcd-cell">
              <div class="cell-label-row">
                <span class="lcd-label">VIRTUAL SPEED</span>
              </div>
              <div class="lcd-val" data-testid="val-speed">
                ${((snap?.target_speed_kmh ?? 0) * speedFactor).toFixed(1)}<span class="lcd-unit">${speedUnit}</span>
              </div>
              <span class="lcd-sub">
                In-game: ${((snap?.actual_speed_kmh ?? 0) * speedFactor).toFixed(1)} ${speedUnit}
              </span>
            </article>

            <article class="lcd-cell">
              <div class="cell-label-row">
                <span class="lcd-label">CADENCE</span>
              </div>
              <div class="lcd-val" data-testid="val-cadence">
                ${(snap?.cadence_rpm ?? 0).toFixed(0)}<span class="lcd-unit">RPM</span>
              </div>
            </article>

            ${
              activeRoute
                ? html`
                    <article class="lcd-cell is-route" data-testid="cell-distance">
                      ${this.#renderRouteSparkline(activeRoute.profile_samples, routeProgress)}
                      <div class="cell-label-row route-fg">
                        <a
                          href="#routes"
                          class="route-name-link"
                          data-testid="hud-route-name"
                          title=${`${activeRoute.name} — open Routes`}
                          @click=${(/** @type {Event} */ e) => this.#navigate('routes', e)}
                        >${activeRoute.name}</a>
                        <button
                          type="button"
                          class="hud-route-stop"
                          data-testid="btn-hud-stop-route"
                          title="Stop active route"
                          @click=${() => this.#stopActiveRoute()}
                        >
                          STOP
                        </button>
                      </div>
                      <div class="lcd-val lcd-val-route route-fg" data-testid="val-distance">
                        <span>${routeDoneVal.toFixed(1)}<span class="lcd-unit">${distUnit}</span></span>
                        <span class="route-rem" data-testid="val-distance-left">
                          ${activeRoute.finished ? 'DONE' : `${routeRemVal.toFixed(1)} left`}
                        </span>
                      </div>
                      <div class="route-sub-row route-fg">
                        <span class="lcd-sub route-wp" data-testid="val-route-wp">
                          ${
                            routeTotalWps > 0
                              ? `WP ${routeCurWp}/${routeTotalWps} · ${routeNextStr}${activeRoute.loop_route ? ' · LOOP' : ''}`
                              : activeRoute.loop_route
                                ? 'LOOP'
                                : 'ROUTE'
                          }
                        </span>
                        <span class="lcd-sub route-time" data-testid="val-duration">
                          ${formatDuration(snap?.elapsed_s ?? 0)}
                        </span>
                      </div>
                    </article>
                  `
                : html`
                    <article class="lcd-cell" data-testid="cell-distance">
                      <div class="cell-label-row">
                        <span class="lcd-label">RIDE</span>
                      </div>
                      <div class="lcd-val" data-testid="val-distance">
                        ${distVal.toFixed(2)}<span class="lcd-unit">${distUnit}</span>
                      </div>
                      <span class="lcd-sub" data-testid="val-duration">
                        ${formatDuration(snap?.elapsed_s ?? 0)}
                      </span>
                    </article>
                  `
            }

            <article class="lcd-cell">
              <div class="cell-label-row">
                <span class="lcd-label">${braking ? 'BRAKE' : 'STEERING'}</span>
                ${
                  sterzoToken
                    ? html`
                        <a
                          href="#settings"
                          class="hud-token ${sterzoToken.cls}"
                          data-testid="hud-sensor-sterzo"
                          title=${sterzoToken.title}
                          @click=${(/** @type {Event} */ e) => this.#navigate('settings', e, '#sensors-section')}
                        >${sterzoToken.label}</a>
                      `
                    : null
                }
              </div>
              <div
                class="lcd-val ${braking ? 'grade-steep' : ''}"
                data-testid="val-steer"
                data-steer-norm=${steerNorm.toFixed(2)}
              >
                ${
                  braking
                    ? html`${(mockBrake * 100).toFixed(0)}<span class="lcd-unit is-tight">%</span>`
                    : html`${signed(steerDeg)}<span class="lcd-unit is-deg">°</span>`
                }
              </div>
              <div class="mini-str-bar" aria-hidden="true">
                <span class="mini-str-center"></span>
                ${
                  braking
                    ? html`<span class="mini-str-fill is-brake" style="left: ${(50 - mockBrake * 50).toFixed(1)}%; width: ${(mockBrake * 100).toFixed(1)}%"></span>`
                    : Math.abs(steerNorm) > 0.02
                      ? html`<span class="mini-str-fill" style="left: ${(steerNorm < 0 ? 50 - steerPct : 50).toFixed(1)}%; width: ${steerPct.toFixed(1)}%"></span>`
                      : null
                }
              </div>
            </article>
              </div>
            </div>

            ${
              !dualPane && effectivePage === 'map'
                ? html`
                    <div class="lcd-page-map" data-testid="lcd-map-page">
                      <gtb-ride-minimap
                        .client=${this.client}
                        .snapshot=${snap}
                        .embedded=${true}
                      ></gtb-ride-minimap>
                      <div class="lcd-map-hud-strip" data-testid="lcd-map-hud-strip">
                        <div class="map-hud-cell">
                          <span class="map-hud-lbl">PWR</span>
                          <span class="map-hud-val">${powerW.toFixed(0)}<span class="map-hud-unit">W</span></span>
                        </div>
                        <div class="map-hud-cell">
                          <span class="map-hud-lbl">SPD</span>
                          <span class="map-hud-val">${speedDisplay}<span class="map-hud-unit">${speedUnit}</span></span>
                        </div>
                        <div class="map-hud-cell">
                          <span class="map-hud-lbl">GRD</span>
                          <span class="map-hud-val ${gradeClass(rawGrade)}">${signed(rawGrade)}<span class="map-hud-unit">%</span></span>
                        </div>
                        ${
                          activeRoute
                            ? html`
                                <div class="map-hud-cell is-route">
                                  <span class="map-hud-lbl">ROUTE</span>
                                  <span class="map-hud-val">
                                    ${activeRoute.finished ? 'DONE' : `${routeRemVal.toFixed(1)} ${distUnit}`}
                                    ${routeTotalWps > 0 ? html`<span class="map-hud-unit">· WP ${routeCurWp}/${routeTotalWps}</span>` : null}
                                  </span>
                                </div>
                              `
                            : null
                        }
                      </div>
                    </div>
                  `
                : null
            }

            ${
              effectivePage === 'menu'
                ? html`
                    <div
                      class="lcd-page-menu"
                      data-testid="lcd-menu"
                      role="region"
                      aria-label="Ride menu"
                    >
                      <div class="menu-head">
                        <div class="menu-head-left">
                          <span class="menu-head-title">RIDE MENU</span>
                        </div>
                        <div class="menu-head-meta" data-testid="menu-head-meta">
                          <span>${distVal.toFixed(2)} ${distUnit} · ${formatDuration(snap?.elapsed_s ?? 0)}${sessionResumed ? ' · Restored' : ''}</span>
                        </div>
                      </div>

                      <div class="menu-stack">
                        ${
                          this.respawnOpen
                            ? html`
                                <div class="menu-respawn-panel" data-testid="respawn-panel">
                                  <div class="menu-respawn-head">
                                    <span class="lcd-label">CHOOSE BICYCLE</span>
                                  </div>
                                  <div
                                    class="bike-radio-group"
                                    role="radiogroup"
                                    aria-label="Choose bicycle"
                                    data-testid="respawn-bike-radiogroup"
                                  >
                                    ${bikeCatalog.map((m, idx) => {
                                      const isSelected = hasBikeMatch
                                        ? bikeIndex === m.index
                                        : idx === 0;
                                      const cardId = m.id?.trim() || String(m.index);
                                      return html`
                                        <button
                                          type="button"
                                          role="radio"
                                          class="bike-radio-card ${isSelected ? 'is-selected' : ''}"
                                          data-testid="bike-card-${cardId}"
                                          data-bike-model=${String(m.index)}
                                          aria-checked=${String(isSelected)}
                                          tabindex=${isSelected ? '0' : '-1'}
                                          @click=${() => this.#selectBike(m.index)}
                                          @keydown=${(/** @type {KeyboardEvent} */ e) =>
                                            this.#onBikeRadioKeyDown(e, bikeCatalog, idx)}
                                        >
                                          <span class="bike-card-top">
                                            <span class="bike-card-name">
                                              <span class="bike-radio-dot" aria-hidden="true"></span>
                                              <span class="bike-card-title">${formatBikeFullName(m.brand, m.name)}</span>
                                            </span>
                                            <span class="bike-card-arch">${m.archetype}</span>
                                          </span>
                                          <span class="bike-card-meta">
                                            ${formatBikeWeight(m.weight_kg, isImperial)} · CdA ${m.cda.toFixed(2)} m² · ${bikeTerrainCue(m)}
                                          </span>
                                        </button>
                                      `;
                                    })}
                                  </div>
                                  <div class=${hasLastRidePos ? 'menu-respawn-actions' : 'menu-inline-confirm'}>
                                    <button
                                      type="button"
                                      class="keycap primary"
                                      data-testid="btn-spawn-bike-confirm"
                                      @click=${() => this.#confirmRespawn()}
                                    >
                                      ${hasLastRidePos ? 'Respawn Here' : 'Confirm Respawn'}
                                    </button>
                                    ${
                                      hasLastRidePos
                                        ? html`
                                            <button
                                              type="button"
                                              class="keycap"
                                              data-testid="btn-respawn-last-pos"
                                              @click=${() => this.#confirmRespawnAtLastPos()}
                                            >
                                              At Last Ride Pos
                                            </button>
                                          `
                                        : null
                                    }
                                    <button
                                      type="button"
                                      class="keycap ${hasLastRidePos ? 'menu-respawn-cancel' : ''}"
                                      data-testid="btn-spawn-bike-cancel"
                                      @click=${() => this.#cancelRespawn()}
                                    >
                                      Cancel
                                    </button>
                                  </div>
                                </div>
                              `
                            : html`
                                <div class="menu-list">
                                  <div class="menu-row">
                                    <button
                                      type="button"
                                      class="keycap primary menu-btn"
                                      data-testid="btn-menu-back"
                                      @click=${() => this.#closeMenu()}
                                    >
                                      Back to Ride
                                    </button>
                                  </div>

                                  <div class="menu-row">
                                    <button
                                      type="button"
                                      class="keycap menu-btn"
                                      data-testid="btn-save-gpx"
                                      title="Active ride checkpoints automatically to ~/.config/gtbikevi/active-session.jsonl"
                                      @click=${() => this.client.sendAction('save_gpx')}
                                    >
                                      Save GPX
                                    </button>
                                  </div>

                                  <div class="menu-row">
                                    <button
                                      type="button"
                                      class="keycap menu-btn"
                                      data-testid="btn-spawn-bike"
                                      @click=${() => {
                                        this.#disarmReset();
                                        this.selectedBikeIndex =
                                          this.snapshot?.bike_index ??
                                          this.#lastServerBikeIndex ??
                                          0;
                                        this.respawnOpen = true;
                                      }}
                                    >
                                      Respawn Bike
                                    </button>
                                  </div>

                                  ${
                                    activeRoute
                                      ? html`
                                          <div class="menu-row">
                                            <button
                                              type="button"
                                              class="keycap menu-btn"
                                              data-testid="btn-menu-stop-route"
                                              @click=${() => this.#stopActiveRoute()}
                                            >
                                              Stop Route (${activeRoute.name})
                                            </button>
                                          </div>
                                        `
                                      : null
                                  }

                                  <div class="menu-row menu-reset-row" data-testid="menu-reset-row">
                                    ${
                                      this.resetArmed
                                        ? html`
                                            <div
                                              class="menu-inline-confirm"
                                              role="group"
                                              aria-label="Confirm ride reset"
                                              @focusin=${() => this.#pauseResetTimer()}
                                              @focusout=${(/** @type {FocusEvent} */ e) => this.#resumeResetTimerIfLeft(e)}
                                            >
                                              <button
                                                type="button"
                                                class="keycap danger-armed menu-confirm-reset-btn"
                                                data-testid="btn-reset-ride-confirm"
                                                @click=${() => this.#confirmReset()}
                                              >
                                                <span class="menu-confirm-reset-label">
                                                  ${
                                                    (snap?.distance_m ?? 0) > 0
                                                      ? `Confirm Reset · ${distVal.toFixed(2)} ${distUnit} · ${formatDuration(snap?.elapsed_s ?? 0)}`
                                                      : 'Confirm Reset'
                                                  }
                                                </span>
                                              </button>
                                              <button
                                                type="button"
                                                class="keycap"
                                                data-testid="btn-reset-ride-cancel"
                                                @click=${() => this.#disarmReset()}
                                              >
                                                Cancel
                                              </button>
                                            </div>
                                          `
                                        : html`
                                            <button
                                              type="button"
                                              class="keycap danger menu-btn"
                                              data-testid="btn-reset-ride"
                                              @click=${() => this.#armReset()}
                                            >
                                              Reset Ride
                                            </button>
                                          `
                                    }
                                  </div>
                                </div>
                              `
                        }

                        ${
                          savedGpx
                            ? html`
                                <p
                                  class="console-status-note is-saved menu-feedback"
                                  data-testid="saved-gpx-note"
                                  title=${savedGpx}
                                  aria-live="polite"
                                >
                                  Saved ${basename(savedGpx)}
                                </p>
                              `
                            : null
                        }
                      </div>
                    </div>
                  `
                : null
            }
          </div>

          ${
            dualPane
              ? html`
                  <div class="lcd-side-map" data-testid="lcd-side-map">
                    <gtb-ride-minimap
                      .client=${this.client}
                      .snapshot=${snap}
                      .embedded=${true}
                    ></gtb-ride-minimap>
                  </div>
                `
              : null
          }
        </div>

        <!-- Physical tactile hardware buttons docked onto the outer lower bezel -->
        <div class="bezel-controls" aria-label="Hardware bike computer controls">
          <div
            class="bezel-btn-row ${dualPane ? 'is-3col' : ''}"
            role="group"
            aria-label="Primary ride switches"
          >
            <button
              type="button"
              class="bezel-btn tone-green"
              data-testid="btn-toggle-drive"
              aria-pressed=${String(overrideOn)}
              @click=${() => this.client.sendAction('toggle_override')}
            >
              Drive
            </button>
            <button
              type="button"
              class="bezel-btn tone-amber"
              data-testid="btn-toggle-autosteer"
              aria-pressed=${String(autosteerOn)}
              @click=${() => this.client.sendAction('toggle_autopilot')}
            >
              Autosteer
            </button>
            ${
              !dualPane
                ? html`
                    <button
                      type="button"
                      class="bezel-btn tone-sky"
                      data-testid="btn-toggle-page"
                      aria-pressed=${String(effectivePage === 'map')}
                      aria-label="Toggle map page"
                      @click=${() => this.#toggleMapPage()}
                    >
                      Map
                    </button>
                  `
                : null
            }
            <button
              type="button"
              class="bezel-btn tone-amber"
              data-testid="btn-toggle-menu"
              aria-pressed=${String(effectivePage === 'menu')}
              @click=${() => this.#toggleMenuPage()}
            >
              Menu
            </button>
          </div>

          <div class="bezel-hud-rail">
            <span class="switch-group-label" id="lbl-hud">In-Game HUD</span>
            <div class="seg-control" role="group" aria-labelledby="lbl-hud" data-testid="seg-hud">
              ${HUD_MODES.map(
                (m) => html`
                  <button
                    type="button"
                    class="seg-btn"
                    data-hud-mode=${m.id}
                    aria-pressed=${String(hudMode === m.id)}
                    @click=${() => this.client.sendAction('set_hud_mode', m.index)}
                  >
                    ${m.label}
                  </button>
                `,
              )}
            </div>
          </div>
        </div>
      </section>
    `;
  }

  /** @param {UiSnapshot | null} snap */
  #renderSensorsCard(snap) {
    const ctrl = snap?.control;
    const signed = (/** @type {number} */ v, d = 1) => `${v >= 0 ? '+' : ''}${v.toFixed(d)}`;

    const mockFtms = ctrl?.mock_ftms ?? false;
    const mockHrm = ctrl?.mock_hrm ?? false;
    const mockSterzo = ctrl?.mock_sterzo ?? false;
    const mockGradeOverride = ctrl?.mock_grade_override ?? false;

    const ftmsToken = formatSourceToken(snap?.ftms_status, mockFtms);
    const hrmToken = formatSourceToken(snap?.hrm_status, mockHrm);
    const sterzoToken = formatSourceToken(snap?.sterzo_status, mockSterzo);

    const ftmsBt = this.webbtStates.ftms;
    const hrmBt = this.webbtStates.hrm;
    const sterzoBt = this.webbtStates.sterzo;
    const btSupport = this.webbt.support;
    const scan = snap?.ble_scan;
    const nativeAvailable = scan?.native_ble_available ?? true;

    const ftmsSubtitle = this.#sensorSubtitle(
      'ftms',
      snap?.ftms_status,
      mockFtms,
      'Trainer held at 0% grade',
    );
    const hrmSubtitle = this.#sensorSubtitle('hrm', snap?.hrm_status, mockHrm, '');
    const sterzoSubtitle = this.#sensorSubtitle('sterzo', snap?.sterzo_status, mockSterzo, '');

    const mockWatts = this.#sliderVal('mock_watts', ctrl?.mock_watts ?? 0);
    const mockCadence = this.#sliderVal('mock_cadence', ctrl?.mock_cadence ?? 0);
    const mockBrake = this.#sliderVal('mock_brake', ctrl?.mock_brake ?? 0);
    const mockHr = this.#sliderVal('mock_hr', ctrl?.mock_hr ?? 0);
    const mockSteer = this.#sliderVal('mock_steer_deg', ctrl?.mock_steer_deg ?? 0);
    const steerDeadband = this.#sliderVal('steer_deadband_deg', ctrl?.steer_deadband_deg ?? 1.5);
    const steerScale = this.#sliderVal('steer_scale', ctrl?.steer_scale ?? 1.0);
    const mockGrade = this.#sliderVal('mock_grade_pct', ctrl?.mock_grade_pct ?? 0);
    const steerMode = ctrl?.steer_mode ?? 'native';
    const invertSteer = ctrl?.invert_steer ?? false;

    const powerW = snap?.power_w ?? 0;
    const cadenceRpm = snap?.cadence_rpm ?? 0;
    const hrBpm = snap?.heart_rate_bpm ?? 0;
    const steerDeg = snap?.steer_angle_deg ?? 0;
    const rawGrade = snap?.raw_grade_pct ?? 0;

    const ftmsLive = powerW > 0.5 || cadenceRpm > 0.5;
    const hrmLive = hrBpm >= 1;
    const sterzoPresent = mockSterzo || Boolean(snap?.sterzo_connected) || steerMode !== 'native';
    const displayedGrade = mockGradeOverride ? mockGrade : rawGrade;

    return html`
      <section id="sensors-section" class="panel sensors-deck" aria-label="Sensors and signal sources">
          <div class="deck-header">
            <div class="panel-header">
              <div class="panel-title-group">
                <h2>Sensors &amp; Inputs</h2>
                <span class="panel-sub">
                  ${
                    this.#desktopMode
                      ? 'Bridge native Windows BLE & simulator inputs'
                      : 'Bridge native BLE, browser Web Bluetooth & simulator inputs'
                  }
                </span>
              </div>
              <div class="header-actions">
                <button
                  type="button"
                  class="keycap compact ${scan?.scanning ? 'is-selected' : ''}"
                  data-testid="btn-scan-ble"
                  ?disabled=${!nativeAvailable}
                  @click=${() => this.client.sendBleScan(scan?.scanning ? 'stop' : 'start', null)}
                >
                  ${scan?.scanning ? 'Stop Scan' : 'Find Devices'}
                </button>
                <button
                  type="button"
                  class="keycap compact"
                  data-testid="btn-live-all"
                  @click=${() =>
                    this.patchControl({
                      mock_ftms: false,
                      mock_hrm: false,
                      mock_sterzo: false,
                      mock_grade_override: false,
                    })}
                >
                  Live All
                </button>
                <span class="header-sep" aria-hidden="true"></span>
                <button
                  type="button"
                  class="keycap compact"
                  data-testid="btn-mock-all"
                  @click=${() =>
                    this.patchControl({ mock_ftms: true, mock_hrm: true, mock_sterzo: true })}
                >
                  Mock All
                </button>
              </div>
            </div>
            ${
              !this.#desktopMode && !btSupport.supported
                ? html`
                    <div class="notice-banner info" data-testid="webbt-notice">
                      ${btSupport.message}
                    </div>
                  `
                : null
            }
          </div>

          ${this.#renderBleScanTray(scan)}

          <!-- 1. FTMS Smart Trainer -->
          <div class="sensor-row">
            <div class="sensor-head">
              <div class="sensor-identity">
                <div class="sensor-title-line">
                  <h3>FTMS Smart Trainer</h3>
                  ${
                    !mockFtms
                      ? html`<span class="status-token ${ftmsToken.cls}" data-testid="source-ftms">
                          ${ftmsToken.label}
                        </span>`
                      : null
                  }
                </div>
                ${ftmsSubtitle ? html`<span class="sensor-meta" data-testid="meta-ftms">${ftmsSubtitle}</span>` : null}
              </div>
              <div class="sensor-right-rail">
                <span class="sensor-live-val ${ftmsLive ? '' : 'is-empty'}">
                  ${ftmsLive ? `${powerW.toFixed(0)} W · ${cadenceRpm.toFixed(0)} RPM` : '—'}
                </span>
                <div
                  class="seg-control"
                  role="group"
                  aria-label="FTMS Smart Trainer input mode"
                  data-testid="seg-mode-ftms"
                >
                  <button
                    type="button"
                    class="seg-btn"
                    aria-pressed=${String(!mockFtms)}
                    @click=${() => {
                      if (mockFtms) this.patchControl({ mock_ftms: false });
                    }}
                  >
                    Hardware
                  </button>
                  <button
                    type="button"
                    class="seg-btn tone-sky"
                    aria-pressed=${String(mockFtms)}
                    @click=${() => {
                      if (!mockFtms) this.patchControl({ mock_ftms: true });
                    }}
                  >
                    Mock
                  </button>
                </div>
              </div>
            </div>
            ${!this.#desktopMode && ftmsBt.error ? html`<p class="sensor-error" role="alert">${ftmsBt.error}</p>` : null}
            ${
              !this.#desktopMode && ftmsBt.notice
                ? html`<p class="sensor-notice" data-testid="notice-ftms">${ftmsBt.notice}</p>`
                : null
            }
            ${
              mockFtms
                ? html`
                    <div class="mock-drawer" data-testid="drawer-mock-ftms">
                      <div class="control-row">
                        <div class="control-head">
                          <label for="mock-watts">Power</label>
                          <span class="control-readout">${mockWatts.toFixed(0)} W</span>
                        </div>
                        <input
                          id="mock-watts"
                          type="range"
                          min="0"
                          max="800"
                          step="5"
                          .value=${String(mockWatts)}
                          @input=${(/** @type {Event} */ e) => this.#patchSlider('mock_watts', e)}
                        />
                        <div class="preset-row">
                          ${POWER_PRESETS.map((p) => {
                            const active = Math.abs(mockWatts - p.watts) < 1;
                            return html`
                              <button
                                type="button"
                                class="keycap compact ${active ? 'is-selected' : ''}"
                                aria-pressed=${String(active)}
                                @click=${() =>
                                  this.patchControl({
                                    mock_watts: p.watts,
                                    mock_cadence: p.cadence,
                                  })}
                              >
                                ${p.label}
                              </button>
                            `;
                          })}
                        </div>
                      </div>

                      <div class="fields-2col">
                        <div class="control-row">
                          <div class="control-head">
                            <label for="mock-cadence">Cadence</label>
                            <span class="control-readout">${mockCadence.toFixed(0)} RPM</span>
                          </div>
                          <input
                            id="mock-cadence"
                            type="range"
                            min="0"
                            max="130"
                            step="1"
                            .value=${String(mockCadence)}
                            @input=${(/** @type {Event} */ e) =>
                              this.#patchSlider('mock_cadence', e)}
                          />
                        </div>

                        <div class="control-row">
                          <div class="control-head">
                            <label for="mock-brake">Brake</label>
                            <span class="control-readout">${(mockBrake * 100).toFixed(0)}%</span>
                          </div>
                          <input
                            id="mock-brake"
                            type="range"
                            min="0"
                            max="1"
                            step="0.05"
                            .value=${String(mockBrake)}
                            @input=${(/** @type {Event} */ e) => this.#patchSlider('mock_brake', e)}
                          />
                        </div>
                      </div>
                    </div>
                  `
                : this.#renderHardwareActions('ftms', snap?.ftms_status)
            }
          </div>

          <!-- 2. Heart Rate Monitor -->
          <div class="sensor-row">
            <div class="sensor-head">
              <div class="sensor-identity">
                <div class="sensor-title-line">
                  <h3>Heart Rate Monitor</h3>
                  ${
                    !mockHrm
                      ? html`<span class="status-token ${hrmToken.cls}" data-testid="source-hrm">
                          ${hrmToken.label}
                        </span>`
                      : null
                  }
                </div>
                ${hrmSubtitle ? html`<span class="sensor-meta" data-testid="meta-hrm">${hrmSubtitle}</span>` : null}
              </div>
              <div class="sensor-right-rail">
                <span class="sensor-live-val ${hrmLive ? 'is-hr' : 'is-empty'}">
                  ${hrmLive ? `${hrBpm.toFixed(0)} BPM` : '—'}
                </span>
                <div
                  class="seg-control"
                  role="group"
                  aria-label="Heart Rate Monitor input mode"
                  data-testid="seg-mode-hrm"
                >
                  <button
                    type="button"
                    class="seg-btn"
                    aria-pressed=${String(!mockHrm)}
                    @click=${() => {
                      if (mockHrm) this.patchControl({ mock_hrm: false });
                    }}
                  >
                    Hardware
                  </button>
                  <button
                    type="button"
                    class="seg-btn tone-sky"
                    aria-pressed=${String(mockHrm)}
                    @click=${() => {
                      if (!mockHrm) this.patchControl({ mock_hrm: true });
                    }}
                  >
                    Mock
                  </button>
                </div>
              </div>
            </div>
            ${!this.#desktopMode && hrmBt.error ? html`<p class="sensor-error" role="alert">${hrmBt.error}</p>` : null}
            ${
              !this.#desktopMode && hrmBt.notice
                ? html`<p class="sensor-notice" data-testid="notice-hrm">${hrmBt.notice}</p>`
                : null
            }
            ${
              mockHrm
                ? html`
                    <div class="mock-drawer" data-testid="drawer-mock-hrm">
                      <div class="control-row">
                        <div class="control-head">
                          <label for="mock-hr">Heart Rate</label>
                          <span class="control-readout">${mockHr.toFixed(0)} BPM</span>
                        </div>
                        <input
                          id="mock-hr"
                          type="range"
                          min="0"
                          max="210"
                          step="1"
                          .value=${String(mockHr)}
                          @input=${(/** @type {Event} */ e) => this.#patchSlider('mock_hr', e)}
                        />
                        <div class="preset-row">
                          ${HR_PRESETS.map((p) => {
                            const active = Math.abs(mockHr - p.bpm) < 1;
                            return html`
                              <button
                                type="button"
                                class="keycap compact ${active ? 'is-selected' : ''}"
                                aria-pressed=${String(active)}
                                @click=${() => this.patchControl({ mock_hr: p.bpm })}
                              >
                                ${p.label}
                              </button>
                            `;
                          })}
                        </div>
                      </div>
                    </div>
                  `
                : this.#renderHardwareActions('hrm', snap?.hrm_status)
            }
          </div>

          <!-- 3. Elite Sterzo Smart -->
          <div class="sensor-row">
            <div class="sensor-head">
              <div class="sensor-identity">
                <div class="sensor-title-line">
                  <h3>Elite Sterzo Smart</h3>
                  ${
                    !mockSterzo
                      ? html`<span class="status-token ${sterzoToken.cls}" data-testid="source-sterzo">
                          ${sterzoToken.label}
                        </span>`
                      : null
                  }
                </div>
                ${sterzoSubtitle ? html`<span class="sensor-meta" data-testid="meta-sterzo">${sterzoSubtitle}</span>` : null}
              </div>
              <div class="sensor-right-rail">
                <span class="sensor-live-val ${mockSterzo || snap?.sterzo_connected ? '' : 'is-empty'}">
                  ${mockSterzo || snap?.sterzo_connected ? `${signed(steerDeg)}°` : '—'}
                </span>
                <div
                  class="seg-control"
                  role="group"
                  aria-label="Elite Sterzo Smart input mode"
                  data-testid="seg-mode-sterzo"
                >
                  <button
                    type="button"
                    class="seg-btn"
                    aria-pressed=${String(!mockSterzo)}
                    @click=${() => {
                      if (mockSterzo) this.patchControl({ mock_sterzo: false });
                    }}
                  >
                    Hardware
                  </button>
                  <button
                    type="button"
                    class="seg-btn tone-sky"
                    aria-pressed=${String(mockSterzo)}
                    @click=${() => {
                      if (!mockSterzo) this.patchControl({ mock_sterzo: true });
                    }}
                  >
                    Mock
                  </button>
                </div>
              </div>
            </div>
            ${
              !this.#desktopMode && sterzoBt.error
                ? html`<p class="sensor-error" role="alert">${sterzoBt.error}</p>`
                : null
            }
            ${
              !this.#desktopMode && sterzoBt.notice
                ? html`<p class="sensor-notice" data-testid="notice-sterzo">${sterzoBt.notice}</p>`
                : null
            }
            ${
              mockSterzo
                ? html`
                    <div class="mock-drawer" data-testid="drawer-mock-sterzo">
                      <div class="control-row">
                        <div class="control-head">
                          <label for="mock-steer">Steering Angle</label>
                          <span class="control-readout">${signed(mockSteer)}°</span>
                        </div>
                        <input
                          id="mock-steer"
                          type="range"
                          min="-34"
                          max="34"
                          step="0.5"
                          .value=${String(mockSteer)}
                          @input=${(/** @type {Event} */ e) =>
                            this.#patchSlider('mock_steer_deg', e)}
                        />
                        <div class="preset-row">
                          ${STEER_PRESETS.map((p) => {
                            const active = Math.abs(mockSteer - p.deg) < 0.25;
                            return html`
                              <button
                                type="button"
                                class="keycap compact ${active ? 'is-selected' : ''}"
                                aria-pressed=${String(active)}
                                @click=${() => this.patchControl({ mock_steer_deg: p.deg })}
                              >
                                ${p.label}
                              </button>
                            `;
                          })}
                        </div>
                      </div>
                    </div>
                  `
                : this.#renderHardwareActions('sterzo', snap?.sterzo_status)
            }
            ${
              sterzoPresent
                ? html`
                    <div class="sterzo-cal-block" data-testid="sterzo-calibration">
                      <div class="sterzo-cal-top">
                        <div class="sterzo-cal-group">
                          <div class="control-head">
                            <span class="control-label" id="lbl-steer-mode">Steering Method</span>
                            ${
                              steerMode !== 'native'
                                ? html`<span class="sterzo-hint" data-testid="pipe-status">
                                    Pipe: ${snap?.pipe_connected ? 'Connected' : 'Offline'}
                                  </span>`
                                : null
                            }
                          </div>
                          <div
                            class="seg-control"
                            role="group"
                            aria-labelledby="lbl-steer-mode"
                            data-testid="seg-steer-mode"
                          >
                            <button
                              type="button"
                              class="seg-btn"
                              aria-pressed=${String(steerMode === 'native')}
                              @click=${() => this.patchControl({ steer_mode: 'native' })}
                            >
                              Direct
                            </button>
                            <button
                              type="button"
                              class="seg-btn"
                              aria-pressed=${String(steerMode === 'pipe')}
                              @click=${() => this.patchControl({ steer_mode: 'pipe' })}
                            >
                              Pipe
                            </button>
                            <button
                              type="button"
                              class="seg-btn"
                              aria-pressed=${String(steerMode === 'both')}
                              @click=${() => this.patchControl({ steer_mode: 'both' })}
                            >
                              Both
                            </button>
                          </div>
                        </div>

                        <div class="sterzo-cal-group">
                          <span class="control-label" id="lbl-steer-invert">Steering Direction</span>
                          <div
                            class="seg-control"
                            role="group"
                            aria-labelledby="lbl-steer-invert"
                            data-testid="seg-steer-invert"
                          >
                            <button
                              type="button"
                              class="seg-btn"
                              aria-pressed=${String(!invertSteer)}
                              @click=${() => this.patchControl({ invert_steer: false })}
                            >
                              Normal
                            </button>
                            <button
                              type="button"
                              class="seg-btn"
                              aria-pressed=${String(invertSteer)}
                              @click=${() => this.patchControl({ invert_steer: true })}
                            >
                              Invert
                            </button>
                          </div>
                        </div>

                        <button
                          type="button"
                          class="keycap compact"
                          @click=${() => this.client.sendAction('zero_sterzo')}
                        >
                          Zero Center
                        </button>
                      </div>

                      <div class="fields-2col">
                        <div class="control-row">
                          <div class="control-head">
                            <label for="steer-deadband">Deadband</label>
                            <span class="control-readout">${steerDeadband.toFixed(1)}°</span>
                          </div>
                          <input
                            id="steer-deadband"
                            type="range"
                            min="0"
                            max="15"
                            step="0.5"
                            .value=${String(steerDeadband)}
                            @input=${(/** @type {Event} */ e) =>
                              this.#patchSlider('steer_deadband_deg', e)}
                          />
                        </div>

                        <div class="control-row">
                          <div class="control-head">
                            <label for="steer-scale">Scale</label>
                            <span class="control-readout">${steerScale.toFixed(2)}×</span>
                          </div>
                          <input
                            id="steer-scale"
                            type="range"
                            min="0.1"
                            max="3"
                            step="0.05"
                            .value=${String(steerScale)}
                            @input=${(/** @type {Event} */ e) =>
                              this.#patchSlider('steer_scale', e)}
                          />
                        </div>
                      </div>
                    </div>
                  `
                : null
            }
          </div>

          <!-- 4. Road Grade (Live | Override) -->
          <div class="sensor-row" data-testid="sensor-row-grade">
            <div class="sensor-head">
              <div class="sensor-identity">
                <div class="sensor-title-line">
                  <h3>Road Grade</h3>
                  ${
                    mockGradeOverride
                      ? html`<span class="status-token is-warn" data-testid="source-grade">
                          OVERRIDE
                        </span>`
                      : null
                  }
                </div>
                ${
                  mockGradeOverride
                    ? html`<span class="sensor-meta">Trainer resistance scales by difficulty</span>`
                    : null
                }
              </div>
              <div class="sensor-right-rail">
                <span class="sensor-live-val ${gradeClass(displayedGrade)}">
                  ${signed(displayedGrade)}%
                </span>
                <div
                  class="seg-control"
                  role="group"
                  aria-label="Road Grade input mode"
                  data-testid="seg-grade-mode"
                >
                  <button
                    type="button"
                    class="seg-btn"
                    aria-pressed=${String(!mockGradeOverride)}
                    @click=${() => {
                      if (mockGradeOverride) this.patchControl({ mock_grade_override: false });
                    }}
                  >
                    Live
                  </button>
                  <button
                    type="button"
                    class="seg-btn tone-amber"
                    aria-pressed=${String(mockGradeOverride)}
                    @click=${() => {
                      if (!mockGradeOverride) this.patchControl({ mock_grade_override: true });
                    }}
                  >
                    Override
                  </button>
                </div>
              </div>
            </div>

            ${
              mockGradeOverride
                ? html`
                    <div class="mock-drawer" data-testid="drawer-mock-grade">
                      <div class="control-row">
                        <div class="control-head">
                          <label for="mock-grade">Forced Road Grade</label>
                          <span class="control-readout ${gradeClass(mockGrade)}">
                            ${signed(mockGrade)}%
                          </span>
                        </div>
                        <input
                          id="mock-grade"
                          type="range"
                          min="-12"
                          max="18"
                          step="0.5"
                          .value=${String(mockGrade)}
                          @input=${(/** @type {Event} */ e) =>
                            this.#patchSlider('mock_grade_pct', e)}
                        />
                        <div class="preset-row">
                          ${GRADE_PRESETS.map((p) => {
                            const active = Math.abs(mockGrade - p.grade) < 0.25;
                            return html`
                              <button
                                type="button"
                                class="keycap compact ${active ? 'is-selected' : ''}"
                                aria-pressed=${String(active)}
                                @click=${() => this.patchControl({ mock_grade_pct: p.grade })}
                              >
                                ${p.label}
                              </button>
                            `;
                          })}
                        </div>
                      </div>
                    </div>
                  `
                : null
            }
          </div>
      </section>
    `;
  }

  #renderHotkeyTable() {
    const bikeNames = this.#bikeCatalog(this.snapshot)
      .map((b) => formatBikeFullName(b.brand, b.name))
      .join(', ');
    return html`
      <table class="hotkey-table">
        <tbody>
          <tr><td><kbd>F11</kbd></td><td>Spawn selected bicycle &amp; mount</td></tr>
          <tr><td><kbd>F12</kbd></td><td>Toggle GTBikeVI speed override ON/OFF</td></tr>
          <tr><td><kbd>[</kbd></td><td>Cycle model (${bikeNames})</td></tr>
          <tr><td><kbd>]</kbd></td><td>Toggle autosteer (waypoint or road wander)</td></tr>
          <tr><td><kbd>\\</kbd></td><td>Cycle in-game HUD mode (Full / Compact / Minimal / Off)</td></tr>
          <tr><td><kbd>F4</kbd></td><td>Open / close ViceMenu</td></tr>
          <tr><td><kbd>Insert</kbd></td><td>Hot-reload ViceHook plugins</td></tr>
        </tbody>
      </table>
    `;
  }

  /** @param {UiSnapshot | null} snap */
  #renderPluginDeployCard(snap) {
    const ps = snap?.plugin_status;
    const needsAction = Boolean(
      ps?.embedded_available === true && (ps.status === 'missing' || ps.status === 'outdated'),
    );
    if (!needsAction) {
      if (this.pluginNotice) {
        return html`
          <section
            class="panel plugin-deploy-panel is-done"
            aria-label="Game plugin status"
            data-testid="plugin-deploy-success"
          >
            <div class="panel-title-line">
              <h2>Game Plugin</h2>
              <span class="status-token is-ok">UP TO DATE</span>
            </div>
            <p class="sensor-notice" role="status">${this.pluginNotice}</p>
          </section>
        `;
      }
      return null;
    }

    const isOutdated = ps?.status === 'outdated';
    const tokenLabel = isOutdated ? 'UPDATE AVAILABLE' : 'NOT INSTALLED';
    const btnLabel = this.pluginBusy
      ? 'Installing…'
      : isOutdated
        ? 'Update Plugin'
        : 'Install Plugin';
    const vicehookMissing = ps?.vicehook_present === false;
    const showPluginPathNote = vicehookMissing || this.#pluginModsDirDirty;
    const modsDirVal = this.pluginModsDirDraft;

    return html`
      <section
        class="panel plugin-deploy-panel"
        aria-label="Game plugin installation"
        data-testid="plugin-deploy-card"
      >
        <div class="panel-header">
          <div class="panel-title-group">
            <div class="panel-title-line">
              <h2>Game Plugin</h2>
              <span class="status-token is-warn" data-testid="plugin-status-token">
                ${tokenLabel}
              </span>
            </div>
            <span class="panel-sub">
              ${
                isOutdated
                  ? 'A newer embedded GTBikeVI.asi build is available for GTA VI.'
                  : 'Deploy the embedded GTBikeVI.asi plugin into your GTA VI mods folder.'
              }
            </span>
          </div>
        </div>

        <div class="control-row">
          <label for="plugin-mods-dir">Mods Folder</label>
          <input
            id="plugin-mods-dir"
            type="text"
            class="plugin-mods-input"
            data-testid="input-plugin-mods-dir"
            placeholder="Path to GTA VI mods folder"
            aria-describedby=${showPluginPathNote ? 'plugin-vicehook-warning' : nothing}
            .value=${modsDirVal}
            @input=${(/** @type {Event} */ e) => {
              this.#pluginModsDirDirty = true;
              this.pluginModsDirDraft = /** @type {HTMLInputElement} */ (e.currentTarget).value;
            }}
          />
          ${
            showPluginPathNote
              ? html`<p
                  id="plugin-vicehook-warning"
                  class="plugin-vicehook-warning"
                  role="status"
                  data-testid="plugin-vicehook-warning"
                >
                  ${
                    this.#pluginModsDirDirty
                      ? 'Path edited. Click Install Plugin to verify and install.'
                      : 'ViceHook.dll not found in this folder. Verify your VODKA mods path or install ViceHook first.'
                  }
                </p>`
              : null
          }
        </div>

        <div class="plugin-deploy-actions">
          <button
            type="button"
            class="keycap primary"
            data-testid="btn-install-plugin"
            ?disabled=${this.pluginBusy}
            @click=${() => void this.#installPlugin()}
          >
            ${btnLabel}
          </button>
        </div>

        ${
          this.pluginError
            ? html`<p class="sensor-error" role="alert" data-testid="plugin-deploy-error">${this.pluginError}</p>`
            : null
        }
        ${
          this.pluginNotice
            ? html`<p class="sensor-notice" role="status" data-testid="plugin-deploy-notice">${this.pluginNotice}</p>`
            : null
        }
      </section>
    `;
  }

  /** @param {UiSnapshot | null} snap */
  #renderRemoteAccessCard(snap) {
    const tunnel = snap?.remote_tunnel;
    const state = tunnel?.state ?? 'off';
    const connectUrl = tunnel?.connect_url ?? '';
    const publicUrl = tunnel?.public_url?.trim() || '';
    const isRunning = state === 'running' && Boolean(connectUrl);
    const isBusy = this.tunnelBusy || state === 'installing' || state === 'starting';
    const errText =
      this.tunnelError ?? (state === 'error' ? (tunnel?.error ?? 'Quick tunnel error.') : null);

    let btnLabel = 'Start Quick Tunnel';
    if (state === 'installing') btnLabel = 'Installing cloudflared…';
    else if (state === 'starting' || (this.tunnelBusy && state !== 'running')) {
      btnLabel = 'Starting…';
    } else if (state === 'running') {
      btnLabel = this.tunnelBusy ? 'Stopping…' : 'Stop Tunnel';
    }

    let qrPath = '';
    let qrViewSize = 0;
    if (isRunning) {
      if (this.#qrCacheUrl !== connectUrl) {
        try {
          const quietZone = 4;
          const qr = encodeQr(connectUrl, 'M');
          this.#qrCache = {
            path: qrToSvgPath(qr, { quietZone }),
            viewSize: qr.size + quietZone * 2,
          };
          this.#qrCacheUrl = connectUrl;
        } catch {
          this.#qrCache = { path: '', viewSize: 0 };
          this.#qrCacheUrl = connectUrl;
        }
      }
      qrPath = this.#qrCache.path;
      qrViewSize = this.#qrCache.viewSize;
    }

    return html`
      <section
        class="panel"
        aria-label="Remote phone access"
        data-testid="settings-remote-access"
      >
        <div class="panel-header">
          <div class="panel-title-group">
            <div class="panel-title-line">
              <h2>Remote Phone Access</h2>
              ${isRunning ? html`<span class="status-token is-ok" data-testid="remote-tunnel-live">LIVE</span>` : null}
            </div>
            <span class="panel-sub">
              Pair sensors from a phone or tablet over HTTPS (required for Web Bluetooth).
            </span>
          </div>
        </div>

        <div class="remote-access-actions">
          ${
            isRunning
              ? html`
                  <button
                    type="button"
                    class="keycap primary"
                    data-testid="btn-copy-tunnel-url"
                    @click=${() => this.#copyTunnelUrl(connectUrl)}
                  >
                    ${this.tunnelCopied ? 'Copied' : 'Copy Link'}
                  </button>
                  <button
                    type="button"
                    class="keycap danger"
                    data-testid="btn-tunnel-toggle"
                    ?disabled=${isBusy}
                    @click=${() => this.#toggleTunnel()}
                  >
                    ${btnLabel}
                  </button>
                `
              : html`
                  <button
                    type="button"
                    class="keycap primary"
                    data-testid="btn-tunnel-toggle"
                    ?disabled=${isBusy}
                    @click=${() => this.#toggleTunnel()}
                  >
                    ${btnLabel}
                  </button>
                `
          }
        </div>

        ${
          errText
            ? html`<p class="sensor-error" role="alert" data-testid="remote-tunnel-error">${errText}</p>`
            : null
        }

        ${
          isRunning && qrPath
            ? html`
                <div class="remote-qr-block">
                  <div class="remote-qr-frame" data-testid="remote-tunnel-qr">
                    <svg
                      class="remote-qr-svg"
                      viewBox="0 0 ${qrViewSize} ${qrViewSize}"
                      width="160"
                      height="160"
                      shape-rendering="crispEdges"
                      role="img"
                      aria-label="QR code for remote HTTPS phone access"
                    >
                      <path d=${qrPath} fill="currentColor" />
                    </svg>
                  </div>
                  <div class="remote-qr-meta">
                    ${
                      publicUrl
                        ? html`<code class="remote-tunnel-url" data-testid="remote-tunnel-url">${publicUrl}</code>`
                        : null
                    }
                    <p class="control-caption">
                      Protected by a per-session token; resets when stopped.
                    </p>
                  </div>
                </div>
              `
            : null
        }
      </section>
    `;
  }

  #renderRiderSetupView() {
    const isImperial = this.setupUnits === 'imperial';
    const displayWeight = isImperial
      ? Number((this.setupRiderWeightKg * KG_TO_LB).toFixed(1))
      : Number(this.setupRiderWeightKg.toFixed(1));
    const ftpWkg = this.setupRiderWeightKg > 0 ? this.setupFtpW / this.setupRiderWeightKg : 0;
    const rangeHint = isImperial ? '66–440 lb · 50–1000 W' : '30–200 kg · 50–1000 W';

    return html`
      <div class="rider-setup-stage">
        <form
          class="panel rider-setup-card"
          data-testid="rider-setup-screen"
          aria-labelledby="rider-setup-title"
          @submit=${(/** @type {SubmitEvent} */ e) => {
            e.preventDefault();
            void this.#saveRiderSetup();
          }}
        >
          <div class="rider-setup-head">
            <h1 id="rider-setup-title" class="view-heading">Rider Setup</h1>
            <p class="panel-sub">
              Set your units, weight, and FTP for accurate speed and trainer resistance.
            </p>
          </div>

          <div class="control-row">
            <span class="control-label" id="lbl-setup-units">Display Units</span>
            <div
              class="seg-control is-full"
              role="group"
              aria-labelledby="lbl-setup-units"
              data-testid="setup-seg-units"
            >
              <button
                type="button"
                class="seg-btn"
                aria-pressed=${String(!isImperial)}
                @click=${() => {
                  this.setupUnits = 'metric';
                }}
              >
                Metric
              </button>
              <button
                type="button"
                class="seg-btn"
                aria-pressed=${String(isImperial)}
                @click=${() => {
                  this.setupUnits = 'imperial';
                }}
              >
                Imperial
              </button>
            </div>
          </div>

          <div class="fields-2col">
            <div class="control-row">
              <label for="setup-rider-weight">Rider Weight (${isImperial ? 'lb' : 'kg'})</label>
              <input
                id="setup-rider-weight"
                type="number"
                data-testid="input-setup-rider-weight"
                min=${isImperial ? '66' : '30'}
                max=${isImperial ? '440' : '200'}
                step=${isImperial ? '0.1' : '0.5'}
                .value=${String(displayWeight)}
                @input=${(/** @type {Event} */ e) => {
                  const val = this.#numValue(e);
                  if (Number.isFinite(val) && val > 0) {
                    this.setupRiderWeightKg = isImperial ? val / KG_TO_LB : val;
                  }
                }}
              />
            </div>

            <div class="control-row">
              <div class="control-head">
                <label for="setup-ftp-w">FTP (W)</label>
                <span class="control-readout muted" data-testid="setup-ftp-wkg">
                  ${ftpWkg.toFixed(2)} W/kg
                </span>
              </div>
              <input
                id="setup-ftp-w"
                type="number"
                data-testid="input-setup-ftp-w"
                min="50"
                max="1000"
                step="5"
                .value=${String(this.setupFtpW)}
                @input=${(/** @type {Event} */ e) => {
                  const val = this.#numValue(e);
                  if (Number.isFinite(val) && val > 0) {
                    this.setupFtpW = val;
                  }
                }}
              />
            </div>
          </div>

          <p class="control-caption rider-setup-hint">${rangeHint}</p>

          <button
            type="submit"
            class="keycap primary rider-setup-cta"
            data-testid="btn-save-rider-setup"
          >
            Save &amp; Start Riding
          </button>
        </form>
      </div>
    `;
  }

  /**
   * @param {UiSnapshot | null} snap
   * @param {boolean} isImperial
   */
  #renderSettingsView(snap, isImperial) {
    const ctrl = snap?.control;
    const riderDisplayWeight = isImperial
      ? Number(((ctrl?.rider_weight_kg ?? 75) * KG_TO_LB).toFixed(1))
      : Number((ctrl?.rider_weight_kg ?? 75).toFixed(1));
    const bikeOverrideKg =
      ctrl?.bike_weight_override_kg != null && ctrl.bike_weight_override_kg > 0
        ? ctrl.bike_weight_override_kg
        : null;
    const bikeCatalog = this.#bikeCatalog(snap);
    const activeBikeEntry =
      bikeCatalog.find((b) => b.index === (snap?.bike_index ?? 0)) ??
      bikeCatalog[0] ??
      DEFAULT_BIKE_CATALOG[0];
    const effectiveBikeKg =
      snap?.effective_bike_weight_kg ?? bikeOverrideKg ?? activeBikeEntry.weight_kg;
    const effectiveBikeCda =
      typeof snap?.effective_bike_cda === 'number' && Number.isFinite(snap.effective_bike_cda)
        ? snap.effective_bike_cda
        : activeBikeEntry.cda;
    const activeBikeFullName = formatBikeFullName(
      snap?.active_bike_brand?.trim() || activeBikeEntry.brand,
      snap?.active_bike_name?.trim() || activeBikeEntry.name,
    );
    const activeBikeSpec = `${activeBikeFullName} · ${formatBikeWeight(effectiveBikeKg, isImperial)}${bikeOverrideKg !== null ? ' (override)' : ''} · CdA ${effectiveBikeCda.toFixed(2)} m²`;
    const bikeOverrideDisplay =
      bikeOverrideKg !== null
        ? isImperial
          ? Number((bikeOverrideKg * KG_TO_LB).toFixed(1))
          : Number(bikeOverrideKg.toFixed(1))
        : null;
    const riderWeightKg = ctrl?.rider_weight_kg ?? 75;
    const ftpW = ctrl?.ftp_w ?? DEFAULT_FTP_W;
    const ftpWkg = riderWeightKg > 0 ? ftpW / riderWeightKg : 0;
    const trainerDiff = this.#sliderVal(
      'trainer_difficulty_pct',
      ctrl?.trainer_difficulty_pct ?? 100,
    );
    const slopeScale = this.#sliderVal('slope_scale', ctrl?.slope_scale ?? 0.5);
    const autosteerMode = ctrl?.autopilot_mode ?? 'native_ai';
    const trainerFilter = ctrl?.trainer_filter ?? '';
    const hrmFilter = ctrl?.hrm_filter ?? '';
    const sterzoFilter = ctrl?.sterzo_filter ?? '';
    const outDir = ctrl?.out_dir ?? '';
    const minDistanceM = ctrl?.min_distance_m ?? 0;
    const webAddr = ctrl?.web_addr ?? '';
    const webClients = snap?.web_clients ?? 0;

    return html`
      <div class="subpage-stack">
        <h1 class="view-heading">Settings</h1>
        <div class="settings-layout">
          <div class="settings-main-stack">
            ${this.#renderSensorsCard(snap)}
            ${this.#renderRemoteAccessCard(snap)}
          </div>

          <div class="settings-side-stack">
            ${this.#renderPluginDeployCard(snap)}
            <section class="panel" aria-label="Physics and trainer settings">
          <div class="panel-header">
            <div class="panel-title-group">
              <h2>Physics &amp; Trainer</h2>
              <span class="panel-sub">Rider mass, FTP zones, and virtual resistance curve</span>
            </div>
          </div>

          <div class="fields-2col">
            <div class="control-row">
              <label for="rider-weight">Rider (${isImperial ? 'lb' : 'kg'})</label>
              <input
                id="rider-weight"
                type="number"
                min=${isImperial ? '66' : '30'}
                max=${isImperial ? '440' : '200'}
                step=${isImperial ? '0.1' : '0.5'}
                .value=${this.#numberVal('rider_weight_kg', '#rider-weight', riderDisplayWeight)}
                @focus=${() => {
                  this.#editingNumberField = 'rider_weight_kg';
                }}
                @blur=${() => {
                  this.#editingNumberField = null;
                }}
                @change=${(/** @type {Event} */ e) =>
                  this.#commitNumber(
                    'rider_weight_kg',
                    ctrl?.rider_weight_kg ?? 75,
                    e,
                    isImperial ? 1 / KG_TO_LB : 1,
                  )}
              />
            </div>

            <div class="control-row">
              <div class="control-head">
                <label for="ftp-w">FTP (W)</label>
                <span class="control-readout muted" data-testid="val-ftp-wkg">
                  ${ftpWkg.toFixed(2)} W/kg
                </span>
              </div>
              <input
                id="ftp-w"
                type="number"
                min="50"
                max="1000"
                step="5"
                .value=${this.#numberVal('ftp_w', '#ftp-w', ftpW)}
                @focus=${() => {
                  this.#editingNumberField = 'ftp_w';
                }}
                @blur=${() => {
                  this.#editingNumberField = null;
                }}
                @change=${(/** @type {Event} */ e) =>
                  this.#commitNumber('ftp_w', ctrl?.ftp_w ?? DEFAULT_FTP_W, e)}
              />
            </div>
          </div>

          <div class="control-row">
            <span class="control-label">Active Bike</span>
            <div class="bike-weight-readout" data-testid="active-bike-weight">
              <span>${activeBikeSpec}</span>
            </div>
            <p class="control-caption">
              Switch bike in Ride → Menu or press [ · Override weight in Advanced.
            </p>
          </div>

          <div class="control-row">
            <div class="control-head">
              <label for="trainer-diff">Trainer Difficulty</label>
              <span class="control-readout">${trainerDiff.toFixed(0)}%</span>
            </div>
            <input
              id="trainer-diff"
              type="range"
              min="0"
              max="100"
              step="5"
              .value=${String(trainerDiff)}
              @input=${(/** @type {Event} */ e) => this.#patchSlider('trainer_difficulty_pct', e)}
            />
            <p class="control-caption">Scales uphill resistance sent to your smart trainer.</p>
          </div>

          <div class="control-row">
            <div class="control-head">
              <label for="slope-scale">Slope Scale</label>
              <span class="control-readout">${slopeScale.toFixed(2)}×</span>
            </div>
            <input
              id="slope-scale"
              type="range"
              min="0.1"
              max="1.5"
              step="0.05"
              .value=${String(slopeScale)}
              @input=${(/** @type {Event} */ e) => this.#patchSlider('slope_scale', e)}
            />
            <p class="control-caption">Scales GTA VI road gradient before physics and resistance.</p>
          </div>
        </section>

        <section class="panel" aria-label="Preferences and autosteer settings">
          <div class="panel-header">
            <div class="panel-title-group">
              <h2>Preferences &amp; Autosteer</h2>
              <span class="panel-sub">Display units and in-game navigation mode</span>
            </div>
          </div>

          <div class="control-row">
            <span class="control-label" id="lbl-units">Display Units</span>
            <div
              class="seg-control is-full"
              role="group"
              aria-labelledby="lbl-units"
              data-testid="seg-units"
            >
              <button
                type="button"
                class="seg-btn"
                aria-pressed=${String(!isImperial)}
                @click=${() => this.patchControl({ units: 'metric' })}
              >
                Metric
              </button>
              <button
                type="button"
                class="seg-btn"
                aria-pressed=${String(isImperial)}
                @click=${() => this.patchControl({ units: 'imperial' })}
              >
                Imperial
              </button>
            </div>
            <p class="control-caption">Speed, distance, elevation, and rider/bike weights.</p>
          </div>

          <div class="control-row">
            <span class="control-label" id="lbl-autosteer-mode">Autosteer Mode</span>
            <div
              class="seg-control is-full"
              role="group"
              aria-labelledby="lbl-autosteer-mode"
              data-testid="seg-autosteer-mode"
            >
              <button
                type="button"
                class="seg-btn"
                aria-pressed=${String(autosteerMode === 'native_ai')}
                @click=${() => this.patchControl({ autopilot_mode: 'native_ai' })}
              >
                Native AI
              </button>
              <button
                type="button"
                class="seg-btn"
                aria-pressed=${String(autosteerMode === 'road_follower')}
                @click=${() => this.patchControl({ autopilot_mode: 'road_follower' })}
              >
                Road Follower
              </button>
            </div>
            <p class="control-caption">
              Native AI follows GTA road paths &amp; waypoints; Road Follower applies steer bias directly.
            </p>
          </div>
        </section>
          </div>
        </div>
        <details class="panel settings-advanced-disclosure" data-testid="settings-advanced">
          <summary>Advanced</summary>
          <div class="settings-advanced-body">
            <h2 class="sr-only">Advanced Settings</h2>
            <div class="settings-advanced-group">
              <div class="settings-advanced-head">
                <h3>Physics</h3>
                <p class="control-caption">
                  Leave blank to use the active bike model's default weight.
                </p>
              </div>
              <div class="control-row">
                <label for="adv-bike-weight-override">Bike Weight Override (${isImperial ? 'lb' : 'kg'})</label>
                <input
                  id="adv-bike-weight-override"
                  type="number"
                  data-testid="input-bike-weight-override"
                  placeholder="Auto by bike"
                  min=${isImperial ? '7' : '3'}
                  max=${isImperial ? '88' : '40'}
                  step=${isImperial ? '0.1' : '0.5'}
                  .value=${
                    this.#editingNumberField === 'bike_weight_override_kg'
                      ? (
                          () => {
                            const el = this.querySelector('#adv-bike-weight-override');
                            return el instanceof HTMLInputElement
                              ? el.value
                              : bikeOverrideDisplay !== null
                                ? String(bikeOverrideDisplay)
                                : '';
                          }
                        )()
                      : bikeOverrideDisplay !== null
                        ? String(bikeOverrideDisplay)
                        : ''
                  }
                  @focus=${() => {
                    this.#editingNumberField = 'bike_weight_override_kg';
                  }}
                  @blur=${() => {
                    this.#editingNumberField = null;
                  }}
                  @change=${(/** @type {Event} */ e) => {
                    this.#editingNumberField = null;
                    const input = /** @type {HTMLInputElement} */ (e.currentTarget);
                    const raw = input.value.trim();
                    if (raw === '') {
                      this.patchControl({ bike_weight_override_kg: null });
                      return;
                    }
                    const val = Number(raw);
                    if (!Number.isFinite(val)) return;
                    if (val <= 0) {
                      this.patchControl({ bike_weight_override_kg: null });
                      return;
                    }
                    const nextKg = isImperial ? val / KG_TO_LB : val;
                    this.patchControl({ bike_weight_override_kg: Number(nextKg.toFixed(2)) });
                  }}
                />
              </div>
            </div>

            <div class="settings-advanced-group">
              <div class="settings-advanced-head">
                <h3>BLE Name Filters</h3>
                <p class="control-caption">
                  Optional substring match for native Windows BLE auto-connect. Leave blank to accept any device.
                </p>
              </div>
              <div class="fields-3col">
                <div class="control-row">
                  <label for="adv-trainer-filter">Trainer</label>
                  <input
                    id="adv-trainer-filter"
                    type="text"
                    data-testid="input-trainer-filter"
                    placeholder="Any trainer"
                    .value=${this.#textVal('trainer_filter', '#adv-trainer-filter', trainerFilter)}
                    @focus=${() => {
                      this.#editingTextField = 'trainer_filter';
                    }}
                    @blur=${() => {
                      this.#editingTextField = null;
                    }}
                    @change=${(/** @type {Event} */ e) =>
                      this.#commitText('trainer_filter', trainerFilter, e)}
                  />
                </div>
                <div class="control-row">
                  <label for="adv-hrm-filter">HRM</label>
                  <input
                    id="adv-hrm-filter"
                    type="text"
                    data-testid="input-hrm-filter"
                    placeholder="Any HRM"
                    .value=${this.#textVal('hrm_filter', '#adv-hrm-filter', hrmFilter)}
                    @focus=${() => {
                      this.#editingTextField = 'hrm_filter';
                    }}
                    @blur=${() => {
                      this.#editingTextField = null;
                    }}
                    @change=${(/** @type {Event} */ e) =>
                      this.#commitText('hrm_filter', hrmFilter, e)}
                  />
                </div>
                <div class="control-row">
                  <label for="adv-sterzo-filter">Sterzo</label>
                  <input
                    id="adv-sterzo-filter"
                    type="text"
                    data-testid="input-sterzo-filter"
                    placeholder="Any Sterzo"
                    .value=${this.#textVal('sterzo_filter', '#adv-sterzo-filter', sterzoFilter)}
                    @focus=${() => {
                      this.#editingTextField = 'sterzo_filter';
                    }}
                    @blur=${() => {
                      this.#editingTextField = null;
                    }}
                    @change=${(/** @type {Event} */ e) =>
                      this.#commitText('sterzo_filter', sterzoFilter, e)}
                  />
                </div>
              </div>
            </div>

            <div class="settings-advanced-group">
              <h3>Recordings</h3>
              <div class="fields-2col">
                <div class="control-row">
                  <label for="adv-out-dir">Output Folder</label>
                  <input
                    id="adv-out-dir"
                    type="text"
                    data-testid="input-out-dir"
                    .value=${this.#textVal('out_dir', '#adv-out-dir', outDir)}
                    @focus=${() => {
                      this.#editingTextField = 'out_dir';
                    }}
                    @blur=${() => {
                      this.#editingTextField = null;
                    }}
                    @change=${(/** @type {Event} */ e) =>
                      this.#commitText('out_dir', outDir, e, false)}
                  />
                </div>
                <div class="control-row">
                  <label for="adv-min-distance">Auto-Save Min Distance (m)</label>
                  <input
                    id="adv-min-distance"
                    type="number"
                    data-testid="input-min-distance"
                    min="0"
                    step="10"
                    .value=${this.#numberVal('min_distance_m', '#adv-min-distance', minDistanceM)}
                    @focus=${() => {
                      this.#editingNumberField = 'min_distance_m';
                    }}
                    @blur=${() => {
                      this.#editingNumberField = null;
                    }}
                    @change=${(/** @type {Event} */ e) => {
                      this.#editingNumberField = null;
                      const val = this.#numValue(e);
                      if (Number.isFinite(val)) {
                        const clamped = Math.max(0, val);
                        if (Math.abs(clamped - minDistanceM) > 1e-4) {
                          this.patchControl({ min_distance_m: clamped });
                        }
                      }
                    }}
                  />
                </div>
              </div>
            </div>

            <div class="settings-advanced-group">
              <h3>Bridge Server</h3>
              <div class="control-row">
                <label for="adv-web-addr">Web Bind Address</label>
                <input
                  id="adv-web-addr"
                  type="text"
                  data-testid="input-web-addr"
                  .value=${this.#textVal('web_addr', '#adv-web-addr', webAddr)}
                  @focus=${() => {
                    this.#editingTextField = 'web_addr';
                  }}
                  @blur=${() => {
                    this.#editingTextField = null;
                  }}
                  @change=${(/** @type {Event} */ e) =>
                    this.#commitText('web_addr', webAddr, e, false)}
                />
                <p class="control-caption">Takes effect after restarting the bridge.</p>
              </div>
            </div>
          </div>
        </details>
        <details class="panel settings-hotkeys-disclosure">
          <summary>In-Game Hotkeys (PC)</summary>
          ${this.#renderHotkeyTable()}
        </details>
        ${
          snap?.config_path || webClients > 1
            ? html`
                <div class="settings-footer-row">
                  ${
                    snap?.config_path
                      ? html`
                          <p class="settings-footer-note" data-testid="config-path">
                            Config: <code>${snap.config_path}</code>
                          </p>
                        `
                      : null
                  }
                  ${
                    webClients > 1
                      ? html`
                          <span class="status-token is-nominal settings-footer-clients" data-testid="client-count">
                            ${webClients} CLIENTS
                          </span>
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

  render() {
    const snap = this.snapshot;
    const ctrl = snap?.control;

    const mockFtms = ctrl?.mock_ftms ?? false;
    const mockHrm = ctrl?.mock_hrm ?? false;
    const mockSterzo = ctrl?.mock_sterzo ?? false;
    const mockGradeOverride = ctrl?.mock_grade_override ?? false;
    const isImperial = (ctrl?.units ?? 'metric') === 'imperial';

    const gameState = snap?.game_state ?? 'WAIT';

    const sensorHealth = this.#aggregateSensorHealth(
      snap,
      mockFtms,
      mockHrm,
      mockSterzo,
      mockGradeOverride,
    );

    const gameStatusToken =
      gameState === 'BIKE'
        ? null
        : gameState === 'FOOT'
          ? { label: 'ON FOOT', cls: 'is-warn' }
          : { label: 'GAME OFFLINE', cls: 'is-nominal' };

    /** @type {Array<import('lit').TemplateResult>} */
    const visibleStatusTokens = [];
    if (!this.connected) {
      visibleStatusTokens.push(html`
        <span class="status-token is-err" data-testid="ws-status">RECONNECTING</span>
      `);
    }
    if (gameStatusToken) {
      visibleStatusTokens.push(html`
        <span
          class="status-token ${gameStatusToken.cls}"
          data-testid="game-status"
          title="In-game state"
        >
          ${gameStatusToken.label}
        </span>
      `);
    }
    const ftmsTokenTop = formatHudSensorToken(snap?.ftms_status, mockFtms, 'FTMS Trainer');
    const hrmTokenTop = formatHudSensorToken(snap?.hrm_status, mockHrm, 'Heart Rate Monitor', true);
    const sterzoTokenTop = formatSteeringModeToken(snap, mockSterzo);
    const multiBleScanning =
      (ftmsTokenTop?.label === 'SCAN' ? 1 : 0) +
        (hrmTokenTop?.label === 'SCAN' ? 1 : 0) +
        (sterzoTokenTop?.label === 'SCAN' ? 1 : 0) >=
      2;

    if (snap?.recording) {
      visibleStatusTokens.push(
        html`<span class="status-token is-rec" data-testid="rec-status">REC</span>`,
      );
    }
    if (this.activeTab === 'ride' && multiBleScanning) {
      visibleStatusTokens.push(
        html`<span class="status-token is-warn" data-testid="ble-scan-status" title="Multiple sensors scanning — open Settings">BLE SCAN</span>`,
      );
    }

    const showRiderSetup =
      snap !== null && snap.config_exists === false && !this.riderSetupDismissed;

    const shellClass = showRiderSetup
      ? 'shell is-setup-view'
      : this.activeTab === 'routes'
        ? 'shell is-routes-immersive'
        : this.activeTab === 'ride'
          ? 'shell is-ride-view'
          : 'shell';

    if (showRiderSetup) {
      return html`
        <div class=${shellClass}>
          <header class="topbar is-minimal">
            <div class="topbar-row">
              <span class="brand-title">GTBikeVI</span>
              <div class="topbar-status">
                ${
                  this.connected
                    ? html`<span class="sr-only" data-testid="ws-status">CONNECTED</span>`
                    : html`<span class="status-token is-err" data-testid="ws-status">RECONNECTING</span>`
                }
              </div>
            </div>
          </header>
          <main class="view-stage">
            ${this.#renderRiderSetupView()}
          </main>
        </div>
      `;
    }

    return html`
      <div class=${shellClass}>
        <header class="topbar">
          <div class="topbar-row">
            <a
              href="#ride"
              class="brand-title"
              @click=${(/** @type {Event} */ e) => this.#navigate('ride', e)}
            >
              GTBikeVI
            </a>

            <div class="topbar-status">
              ${
                this.connected
                  ? html`<span class="sr-only" data-testid="ws-status">CONNECTED</span>`
                  : null
              }
              ${visibleStatusTokens.map((tok, idx) =>
                idx > 0 ? html`<span class="status-sep" aria-hidden="true"></span>${tok}` : tok,
              )}
              <button
                type="button"
                class="keycap compact topbar-hotkeys hide-narrow"
                @click=${this.#openHelp}
              >
                Hotkeys
              </button>
            </div>
          </div>

          <nav class="segmented-nav" aria-label="Companion views">
            <a
              href="#ride"
              class="nav-item ${this.activeTab === 'ride' ? 'is-active' : ''}"
              aria-current=${this.activeTab === 'ride' ? 'page' : 'false'}
              data-testid="nav-ride"
              @click=${(/** @type {Event} */ e) => this.#navigate('ride', e)}
            >
              Ride
            </a>
            <a
              href="#routes"
              class="nav-item ${this.activeTab === 'routes' ? 'is-active' : ''}"
              aria-current=${this.activeTab === 'routes' ? 'page' : 'false'}
              data-testid="nav-routes"
              title=${snap?.active_route ? `Active route: ${snap.active_route.name}` : 'Leonida route builder'}
              @click=${(/** @type {Event} */ e) => this.#navigate('routes', e)}
            >
              ${
                snap?.active_route
                  ? html`<span
                      class="nav-led route-active"
                      data-testid="nav-routes-led"
                      aria-hidden="true"
                    ></span>`
                  : null
              }
              Routes
            </a>
            <a
              href="#settings"
              class="nav-item ${this.activeTab === 'settings' ? 'is-active' : ''}"
              aria-current=${this.activeTab === 'settings' ? 'page' : 'false'}
              data-testid="nav-settings"
              title=${sensorHealth.title}
              @click=${(/** @type {Event} */ e) => this.#navigate('settings', e)}
            >
              <span
                class="nav-led ${sensorHealth.cls}"
                data-state=${sensorHealth.state}
                data-testid="nav-sensors-led"
                aria-hidden="true"
              ></span>
              Settings
            </a>
          </nav>
        </header>

        ${
          !this.connected
            ? html`
                <div class="notice-banner err" role="alert">
                  Bridge WebSocket offline — retrying automatically. Controls resume once connected.
                </div>
              `
            : null
        }

        <main class="view-stage">
          ${
            this.activeTab === 'routes'
              ? html`
                  <gtb-routes-view
                    .client=${this.client}
                    .snapshot=${snap}
                    .isImperial=${isImperial}
                    .connected=${this.connected}
                  ></gtb-routes-view>
                `
              : this.activeTab === 'settings'
                ? this.#renderSettingsView(snap, isImperial)
                : this.#renderRideView(snap, isImperial)
          }
        </main>

        <dialog aria-labelledby="hotkeys-title">
          <h3 id="hotkeys-title">In-Game Hotkeys (VODKA + ViceHook)</h3>
          ${this.#renderHotkeyTable()}
          <div class="dialog-actions">
            <button type="button" class="keycap primary" @click=${this.#closeHelp}>Close</button>
          </div>
        </dialog>
      </div>
    `;
  }
}

customElements.define('gtb-app', GtbApp);
