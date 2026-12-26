/**
 * `<gtb-ride-view>`: Dual-pane & single-pane bike computer head unit.
 * Uses an explicit `RideMenuPanel` discriminated-union FSM so `closed`, `root`,
 * `respawn`, and `reset-armed` panels are mutually exclusive by construction.
 */

import { LitElement, html } from 'lit';
import {
  computeSplitElevFrame,
  createElevRangeTracker,
  renderElevGradeChart,
  renderPowerHrChart,
  renderRouteSparkline,
  stepElevRangeTracker,
} from './ride-charts.js';
import './ride-minimap.js';
import { HUD_MODES, formatHudSensorToken, formatSteeringModeToken } from './sensor-tokens.js';
import {
  DEFAULT_BIKE_CATALOG,
  DEFAULT_FTP_W,
  KMH_TO_MPH,
  M_TO_FT,
  M_TO_MI,
  ZONES,
  basename,
  bikeTerrainCue,
  classifyZone,
  createSpeedDivergenceGate,
  formatBikeFullName,
  formatBikeWeight,
  formatDuration,
  gradeClass,
  isRideReset,
  signed,
  stepSpeedDivergenceGate,
} from './telemetry-format.js';
import './ui/gtb-segmented.js';

/**
 * @typedef {{ kind: 'closed' } | { kind: 'root' } | { kind: 'respawn'; bikeIndex: number } | { kind: 'reset-armed'; paused: boolean }} RideMenuPanel
 * @typedef {import('./client.js').BridgeClient} BridgeClient
 * @typedef {import('./client.js').BikeCatalogEntry} BikeCatalogEntry
 * @typedef {import('./client.js').UiSnapshot} UiSnapshot
 * @typedef {import('./client.js').HistorySample} HistorySample
 * @typedef {import('./ride-store.js').RideSessionStore} RideSessionStore
 * @typedef {import('./ride-charts.js').ElevRangeTracker} ElevRangeTracker
 * @typedef {import('./telemetry-format.js').SpeedDivergenceGate} SpeedDivergenceGate
 */

const RESET_CONFIRM_TIMEOUT_MS = 8000;
const HUD_MODE_OPTIONS = Object.freeze(HUD_MODES.map((m) => ({ value: m.id, label: m.label })));

export class GtbRideView extends LitElement {
  static properties = {
    client: { attribute: false },
    store: { attribute: false },
    snapshot: { attribute: false },
    isImperial: { type: Boolean },
    isDualPane: { type: Boolean },
    active: { type: Boolean },
    ridePage: { state: true },
    menuPanel: { state: true },
  };

  /** @type {'data' | 'map'} */
  #prevRidePage = 'data';
  /** @type {number | null} */
  #resetTimer = null;
  /** @type {SpeedDivergenceGate} */
  #speedGate = createSpeedDivergenceGate();
  /** @type {number | null} */
  #speedGateTimer = null;
  /** @type {ElevRangeTracker} */
  #elevRangeTracker = createElevRangeTracker();
  /** @type {{ active: boolean; id: string | null; reverse: boolean; loopRoute: boolean; totalDistanceM: number; distanceDoneM: number } | null} */
  #lastElevRouteKey = null;
  /** @type {number | null} */
  #lastElevElapsedS = null;
  /** @type {number | null} */
  #lastElevDistanceM = null;
  /** @type {(ev: KeyboardEvent) => void} */
  #onKeyDown;

  constructor() {
    super();
    /** @type {BridgeClient | null} */
    this.client = null;
    /** @type {RideSessionStore | null} */
    this.store = null;
    /** @type {UiSnapshot | null} */
    this.snapshot = null;
    this.isImperial = false;
    this.isDualPane = false;
    this.active = true;
    /** @type {'data' | 'map'} */
    this.ridePage = 'data';
    /** @type {RideMenuPanel} */
    this.menuPanel = { kind: 'closed' };

    this.#onKeyDown = (ev) => {
      if (!this.active || ev.key !== 'Escape') return;
      if (this.menuPanel.kind === 'reset-armed') {
        this.#disarmReset();
      } else if (this.menuPanel.kind === 'respawn') {
        this.#cancelRespawn();
      } else if (this.menuPanel.kind === 'root') {
        this.#closeMenu();
      }
    };
  }

  createRenderRoot() {
    return this;
  }

  connectedCallback() {
    super.connectedCallback();
    window.addEventListener('keydown', this.#onKeyDown);
    if (this.hasUpdated && this.snapshot) {
      this.#syncSpeedGate(performance.now());
    }
  }

  disconnectedCallback() {
    window.removeEventListener('keydown', this.#onKeyDown);
    this.#pauseResetTimer();
    this.#clearSpeedGateTimer();
    super.disconnectedCallback();
  }

  /** @param {Map<string, unknown>} changed */
  willUpdate(changed) {
    if (changed.has('snapshot')) {
      this.#syncSpeedGate(performance.now());
      this.#syncElevRangeTracker();
    }
  }

  /** @param {Map<string, unknown>} changed */
  updated(changed) {
    if (changed.has('active') && !this.active && this.menuPanel.kind !== 'closed') {
      if (this.menuPanel.kind === 'respawn' || this.menuPanel.kind === 'reset-armed') {
        this.#pauseResetTimer();
        this.menuPanel = { kind: 'root' };
      }
    }
  }

  /**
   * @param {UiSnapshot | null} snap
   * @param {HistorySample[]} history
   * @returns {number}
   */
  #resolveLatestElevM(snap, history) {
    if (Number.isFinite(snap?.elev_m)) {
      return /** @type {number} */ (snap?.elev_m);
    }
    return history.at(-1)?.elev_m ?? this.store?.localElevM ?? 0;
  }

  #syncElevRangeTracker() {
    const snap = this.snapshot;
    if (!snap) {
      this.#elevRangeTracker = createElevRangeTracker();
      this.#lastElevRouteKey = null;
      this.#lastElevElapsedS = null;
      this.#lastElevDistanceM = null;
      return;
    }

    const elapsedS = Number.isFinite(snap.elapsed_s) ? snap.elapsed_s : 0;
    const distM = Number.isFinite(snap.distance_m) ? snap.distance_m : 0;
    const rideReset = isRideReset(this.#lastElevElapsedS, elapsedS, distM);
    const negCmdDistJump =
      this.#lastElevDistanceM !== null && distM < this.#lastElevDistanceM - 1.0;
    this.#lastElevElapsedS = elapsedS;
    this.#lastElevDistanceM = distM;

    const rt = snap.active_route ?? null;
    const key = rt
      ? {
          active: true,
          id: rt.id ?? null,
          reverse: Boolean(rt.reverse),
          loopRoute: Boolean(rt.loop_route),
          totalDistanceM: Number.isFinite(rt.total_distance_m) ? rt.total_distance_m : 0,
          distanceDoneM: Number.isFinite(rt.distance_done_m) ? rt.distance_done_m : 0,
        }
      : {
          active: false,
          id: null,
          reverse: false,
          loopRoute: false,
          totalDistanceM: 0,
          distanceDoneM: 0,
        };

    const prev = this.#lastElevRouteKey;
    const routeSwitched =
      prev !== null &&
      (prev.active !== key.active ||
        (key.active &&
          (prev.id !== key.id ||
            prev.reverse !== key.reverse ||
            prev.loopRoute !== key.loopRoute ||
            Math.abs(prev.totalDistanceM - key.totalDistanceM) > 1.0 ||
            key.distanceDoneM < prev.distanceDoneM - 1.0)));
    this.#lastElevRouteKey = key;

    if (rideReset || negCmdDistJump || routeSwitched || !key.active) {
      this.#elevRangeTracker = createElevRangeTracker();
      if (!key.active) return;
    }

    const history = this.store?.activeHistory() ?? snap.history ?? [];
    const currentElevM = this.#resolveLatestElevM(snap, history);
    const frame = computeSplitElevFrame(history, rt, {
      currentDistanceM: distM,
      currentElevM,
      currentGradePct: snap.raw_grade_pct,
    });
    if (!frame || !frame.hasElev) {
      this.#elevRangeTracker = createElevRangeTracker();
      return;
    }
    this.#elevRangeTracker = stepElevRangeTracker(
      this.#elevRangeTracker,
      frame.visMinE,
      frame.visMaxE,
    );
  }

  #clearSpeedGateTimer() {
    if (this.#speedGateTimer !== null) {
      window.clearTimeout(this.#speedGateTimer);
      this.#speedGateTimer = null;
    }
  }

  /** @param {number} nowMs */
  #syncSpeedGate(nowMs) {
    this.#clearSpeedGateTimer();
    const snap = this.snapshot;
    const next = stepSpeedDivergenceGate(
      this.#speedGate,
      snap?.target_speed_kmh ?? 0,
      snap?.actual_speed_kmh ?? 0,
      Boolean(snap?.on_bike),
      nowMs,
    );
    this.#speedGate = next;
    if (next.nextCheckDelayMs !== null) {
      const delayMs = Math.max(1, Math.ceil(next.nextCheckDelayMs) + 1);
      this.#speedGateTimer = window.setTimeout(() => {
        this.#speedGateTimer = null;
        const prevVisible = this.#speedGate.visible;
        this.#syncSpeedGate(performance.now());
        if (this.#speedGate.visible !== prevVisible) {
          this.requestUpdate();
        }
      }, delayMs);
    }
  }

  /**
   * @param {'routes' | 'settings'} tab
   * @param {Event} ev
   * @param {string} [scrollSelector]
   */
  #emitNavigate(tab, ev, scrollSelector) {
    ev.preventDefault();
    this.dispatchEvent(
      new CustomEvent('gtb-navigate', {
        detail: { tab, scrollSelector },
        bubbles: true,
        composed: true,
      }),
    );
  }

  #stopActiveRoute() {
    this.client?.stopRoute().catch(() => {});
  }

  #toggleMapPage() {
    this.#pauseResetTimer();
    const next = this.ridePage === 'map' ? 'data' : 'map';
    this.ridePage = next;
    this.#prevRidePage = next;
    this.menuPanel = { kind: 'closed' };
  }

  #toggleMenuPage() {
    if (this.menuPanel.kind !== 'closed') {
      this.#closeMenu();
      return;
    }
    this.#prevRidePage = !this.isDualPane && this.ridePage === 'map' ? 'map' : 'data';
    this.menuPanel = { kind: 'root' };
  }

  #closeMenu() {
    this.#pauseResetTimer();
    this.ridePage = this.isDualPane && this.#prevRidePage === 'map' ? 'data' : this.#prevRidePage;
    this.menuPanel = { kind: 'closed' };
  }

  /** @param {UiSnapshot | null} snap @returns {ReadonlyArray<BikeCatalogEntry>} */
  #bikeCatalog(snap) {
    return Array.isArray(snap?.bike_catalog) && snap.bike_catalog.length > 0
      ? snap.bike_catalog
      : DEFAULT_BIKE_CATALOG;
  }

  #openRespawn() {
    this.#pauseResetTimer();
    this.menuPanel = { kind: 'respawn', bikeIndex: this.snapshot?.bike_index ?? 0 };
  }

  /** @param {number} index */
  #selectBike(index) {
    if (this.menuPanel.kind !== 'respawn') return;
    this.menuPanel = { kind: 'respawn', bikeIndex: index };
  }

  #cancelRespawn() {
    if (this.menuPanel.kind === 'respawn') {
      this.menuPanel = { kind: 'root' };
    }
  }

  #confirmRespawn() {
    if (this.menuPanel.kind !== 'respawn' || !this.client) return;
    const { bikeIndex } = this.menuPanel;
    this.client.sendAction('select_bike', bikeIndex);
    this.client.sendAction('spawn_bike', bikeIndex);
    this.menuPanel = { kind: 'root' };
  }

  #confirmRespawnAtLastPos() {
    if (this.menuPanel.kind !== 'respawn' || !this.client) return;
    const { bikeIndex } = this.menuPanel;
    this.client.sendAction('select_bike', bikeIndex);
    this.client.respawnAtLastPos(bikeIndex);
    this.menuPanel = { kind: 'root' };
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

  #startResetTimer() {
    this.#pauseResetTimer();
    this.#resetTimer = window.setTimeout(() => {
      this.#resetTimer = null;
      if (this.menuPanel.kind === 'reset-armed') {
        this.menuPanel = { kind: 'root' };
      }
    }, RESET_CONFIRM_TIMEOUT_MS);
  }

  #pauseResetTimer() {
    if (this.#resetTimer !== null) {
      window.clearTimeout(this.#resetTimer);
      this.#resetTimer = null;
    }
  }

  #onResetFocusIn() {
    if (this.menuPanel.kind !== 'reset-armed') return;
    this.#pauseResetTimer();
    if (!this.menuPanel.paused) {
      this.menuPanel = { kind: 'reset-armed', paused: true };
    }
  }

  /** @param {FocusEvent} ev */
  #resumeResetTimerIfLeft(ev) {
    if (this.menuPanel.kind !== 'reset-armed') return;
    const container = /** @type {HTMLElement} */ (ev.currentTarget);
    const next = ev.relatedTarget;
    if (!(next instanceof Node) || !container.contains(next)) {
      this.menuPanel = { kind: 'reset-armed', paused: false };
      this.#startResetTimer();
    }
  }

  #armReset() {
    this.menuPanel = { kind: 'reset-armed', paused: false };
    this.#startResetTimer();
  }

  #disarmReset() {
    this.#pauseResetTimer();
    if (this.menuPanel.kind === 'reset-armed') {
      this.menuPanel = { kind: 'root' };
    }
  }

  #confirmReset() {
    this.#disarmReset();
    this.client?.sendAction('reset_ride');
  }

  render() {
    const snap = this.snapshot;
    const isImperial = this.isImperial;
    const ctrl = snap?.control;

    const mockFtms = ctrl?.mock_ftms ?? false;
    const mockHrm = ctrl?.mock_hrm ?? false;
    const mockSterzo = ctrl?.mock_sterzo ?? false;
    const mockGradeOverride = ctrl?.mock_grade_override ?? false;
    const mockBrake = ctrl?.mock_brake ?? 0;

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
    const bikeCatalog = this.#bikeCatalog(snap);

    const history = this.store?.activeHistory() ?? snap?.history ?? [];
    const latestElevM = this.#resolveLatestElevM(snap, history);
    const elevRounded = Math.round(latestElevM * (isImperial ? M_TO_FT : 1));
    const elevDisplay = String(elevRounded === 0 ? 0 : elevRounded);
    const elevUnit = isImperial ? 'ft' : 'm';

    const trainerGradePct = snap?.trainer_grade_pct ?? 0;
    const showTrainerGrade = mockGradeOverride || Math.abs(trainerGradePct - rawGrade) >= 0.25;

    const steerDeg = snap?.steer_angle_deg ?? 0;
    const steerNorm = snap?.steer_norm ?? 0;
    const braking = mockBrake > 0.05;
    const steerPct = Math.min(50, Math.abs(steerNorm) * 50);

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
    const dualPane = this.isDualPane;
    const effectivePage =
      this.menuPanel.kind !== 'closed'
        ? 'menu'
        : dualPane && this.ridePage === 'map'
          ? 'data'
          : this.ridePage;
    const virtualSpeed = (snap?.target_speed_kmh ?? 0) * speedFactor;
    const actualSpeed = (snap?.actual_speed_kmh ?? 0) * speedFactor;
    const speedDisplay = virtualSpeed.toFixed(1);
    const actualSpeedDisplay = actualSpeed.toFixed(1);
    const showActualSpeed = this.#speedGate.visible;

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

    const savedGpx = snap?.last_saved_gpx ?? null;
    const hasLastRidePos = Array.isArray(snap?.last_ride_pos) && snap.last_ride_pos.length === 3;
    const sessionResumed = Boolean(snap?.session_resumed && (snap?.trackpoints ?? 0) > 0);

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
                <span class="led-label r-tag">${z.short}</span>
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
                        <span class="r-label">POWER</span>
                        ${
                          ftmsToken
                            ? html`
                                <a
                                  href="#settings"
                                  class="hud-token r-tag ${ftmsToken.cls}"
                                  data-testid="hud-sensor-ftms"
                                  title=${ftmsToken.title}
                                  @click=${(/** @type {Event} */ e) => this.#emitNavigate('settings', e, '#sensors-section')}
                                ><span class="hw-tok-txt">${ftmsToken.label}</span></a>
                              `
                            : null
                        }
                      </div>
                      <div class="hw-hero-split">
                        <span class="hw-metric" data-testid="val-power">
                          <span class="r-hero hw-num">${powerW.toFixed(0)}</span><span class="hw-unit">W</span>
                        </span>
                        <div class="hw-sub-stack" data-testid="val-power-sub">
                          <span class="r-sub"><span class="v-pri">${powerWkg.toFixed(2)}</span> W/kg</span>
                          <span class="r-sub"><span class="v-pri">${powerPctFtp.toFixed(0)}</span>% FTP</span>
                        </div>
                      </div>
                    </div>

                    <div class="band-secondary">
                      <div class="band-label-row band-label-right">
                        ${
                          hrmToken
                            ? html`
                                <a
                                  href="#settings"
                                  class="hud-token r-tag ${hrmToken.cls}"
                                  data-testid="hud-sensor-hrm"
                                  title=${hrmToken.title}
                                  @click=${(/** @type {Event} */ e) => this.#emitNavigate('settings', e, '#sensors-section')}
                                ><span class="hw-tok-txt">${hrmToken.label}</span></a>
                              `
                            : null
                        }
                        <span class="r-label">HEART</span>
                      </div>
                      <span class="hw-metric" data-testid="val-hr">
                        <span class="r-hero hw-num ${hasHr ? '' : 'is-empty'}">${hasHr ? hrBpm.toFixed(0) : '--'}</span><span class="hw-unit">bpm</span>
                      </span>
                    </div>
                  </div>

                  ${renderPowerHrChart(history, ftpW)}
                </article>

                <article class="lcd-band">
                  <div class="band-head">
                    <div class="band-primary">
                      <div class="band-label-row">
                        <span class="r-label">GRADE</span>
                        ${
                          gradeToken
                            ? html`
                                <a
                                  href="#settings"
                                  class="hud-token r-tag ${gradeToken.cls}"
                                  data-testid="hud-sensor-grade"
                                  title=${gradeToken.title}
                                  @click=${(/** @type {Event} */ e) => this.#emitNavigate('settings', e, '#sensors-section')}
                                ><span class="hw-tok-txt">${gradeToken.label}</span></a>
                              `
                            : null
                        }
                      </div>
                      <div class="hw-hero-row">
                        <span class="hw-metric" data-testid="val-grade">
                          <span class="r-val hw-num ${gradeClass(rawGrade)}">${signed(rawGrade)}</span><span class="hw-unit is-tight">%</span>
                        </span>
                        ${
                          showTrainerGrade
                            ? html`
                                <span class="r-sub" data-testid="val-trainer-grade">
                                  <span class="v-pri">${signed(trainerGradePct)}</span>% TRAINER
                                </span>
                              `
                            : null
                        }
                      </div>
                    </div>

                    <div class="band-secondary">
                      <div class="band-label-row band-label-right">
                        <span class="r-label">ELEV</span>
                      </div>
                      <span class="hw-metric" data-testid="val-elev">
                        <span class="r-val is-soft hw-num">${elevDisplay}</span><span class="hw-unit">${elevUnit}</span>
                      </span>
                    </div>
                  </div>

                  ${renderElevGradeChart(history, isImperial, activeRoute, {
                    elevRange: this.#elevRangeTracker.initialized ? this.#elevRangeTracker : null,
                    currentDistanceM: snap?.distance_m,
                    currentElevM: latestElevM,
                    currentGradePct: rawGrade,
                  })}
                </article>
              </div>

              <div class="lcd-riding-strip">
                <article class="lcd-cell">
                  <div class="cell-label-row">
                    <span class="r-label">SPEED</span>
                  </div>
                  <div class="hw-val-row">
                    <span class="hw-metric" data-testid="val-speed">
                      <span class="r-val hw-num">${speedDisplay}</span><span class="hw-unit">${speedUnit}</span>
                    </span>
                    ${
                      showActualSpeed
                        ? html`
                            <span class="r-sub" data-testid="val-speed-actual">
                              <span class="v-pri">${actualSpeedDisplay}</span> IN-GAME
                            </span>
                          `
                        : null
                    }
                  </div>
                </article>

                <article class="lcd-cell">
                  <div class="cell-label-row">
                    <span class="r-label">CADENCE</span>
                  </div>
                  <div class="hw-val-row">
                    <span class="hw-metric" data-testid="val-cadence">
                      <span class="r-val hw-num">${(snap?.cadence_rpm ?? 0).toFixed(0)}</span><span class="hw-unit">rpm</span>
                    </span>
                  </div>
                </article>

                ${
                  activeRoute
                    ? html`
                        <article class="lcd-cell is-route" data-testid="cell-distance">
                          ${renderRouteSparkline(activeRoute.profile_samples, routeProgress)}
                          <div class="cell-label-row route-fg">
                            <span class="hw-route-title">
                              <span class="r-label hw-route-prefix">DIST ·</span><a
                                href="#routes"
                                class="route-name-link r-label"
                                data-testid="hud-route-name"
                                title=${`${activeRoute.name} — open Routes`}
                                @click=${(/** @type {Event} */ e) => this.#emitNavigate('routes', e)}
                              >${activeRoute.name}</a>
                            </span>
                            <button
                              type="button"
                              class="hud-route-stop"
                              data-testid="btn-hud-stop-route"
                              title="Stop active route"
                              @click=${() => this.#stopActiveRoute()}
                            >
                              <span class="r-tag hw-stop-txt">STOP</span>
                            </button>
                          </div>
                          <div class="hw-val-row route-fg">
                            <span class="hw-metric" data-testid="val-distance">
                              <span class="r-val hw-num">${routeDoneVal.toFixed(1)}</span><span class="hw-unit">${distUnit}</span>
                            </span>
                            <span class="r-sub" data-testid="val-distance-left">
                              ${
                                activeRoute.finished
                                  ? 'DONE'
                                  : html`<span class="v-pri">${routeRemVal.toFixed(1)}</span> LEFT`
                              }
                            </span>
                          </div>
                        </article>
                      `
                    : html`
                        <article class="lcd-cell" data-testid="cell-distance">
                          <div class="cell-label-row">
                            <span class="r-label">DIST</span>
                          </div>
                          <div class="hw-val-row">
                            <span class="hw-metric" data-testid="val-distance">
                              <span class="r-val hw-num">${distVal.toFixed(2)}</span><span class="hw-unit">${distUnit}</span>
                            </span>
                          </div>
                        </article>
                      `
                }

                <article class="lcd-cell" data-testid="cell-time">
                  <div class="cell-label-row">
                    <span class="r-label">TIME</span>
                  </div>
                  <div class="hw-val-row">
                    <span class="hw-metric" data-testid="val-duration">
                      <span class="r-val is-soft hw-num">${formatDuration(snap?.elapsed_s ?? 0)}</span>
                    </span>
                  </div>
                </article>
              </div>

              <div class="lcd-steer-band" data-testid="band-steer">
                <span class="r-label">${braking ? 'BRAKE' : 'STEER'}</span>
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
                <span
                  class="hw-steer-angle"
                  data-testid="val-steer"
                  data-steer-norm=${steerNorm.toFixed(2)}
                >
                  ${
                    braking
                      ? html`<span class="r-sub grade-steep">${(mockBrake * 100).toFixed(0)}</span><span class="hw-unit is-tight">%</span>`
                      : html`<span class="r-sub hw-steer-num">${signed(steerDeg)}</span><span class="hw-deg-full">°</span>`
                  }
                </span>
                ${
                  sterzoToken
                    ? html`
                        <a
                          href="#settings"
                          class="hud-token r-tag ${sterzoToken.cls}"
                          data-testid="hud-sensor-sterzo"
                          title=${sterzoToken.title}
                          @click=${(/** @type {Event} */ e) => this.#emitNavigate('settings', e, '#sensors-section')}
                        ><span class="hw-tok-txt">${sterzoToken.label}</span></a>
                      `
                    : null
                }
              </div>
            </div>

            ${
              !dualPane && effectivePage === 'map'
                ? html`
                    <div class="lcd-page-map" data-testid="lcd-map-page">
                      <gtb-ride-minimap
                        .client=${this.client}
                        .store=${this.store}
                        .snapshot=${snap}
                        .embedded=${true}
                      ></gtb-ride-minimap>
                      <div
                        class="lcd-map-hud-strip ${activeRoute ? 'is-4col' : 'is-3col'}"
                        data-testid="lcd-map-hud-strip"
                      >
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
                                    ${activeRoute.finished ? 'DONE' : `${routeRemVal.toFixed(1)}`}
                                    ${activeRoute.finished ? null : html`<span class="map-hud-unit">${distUnit}</span>`}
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
                          this.menuPanel.kind === 'respawn'
                            ? (
                                () => {
                                  const bikeIndex = this.menuPanel.bikeIndex;
                                  const hasBikeMatch = bikeCatalog.some(
                                    (m) => m.index === bikeIndex,
                                  );
                                  return html`
                                  <div class="menu-respawn-panel" data-testid="respawn-panel">
                                    <div class="menu-respawn-head">
                                      <span class="section-kicker">CHOOSE BICYCLE</span>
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
                                              <span class="bike-card-spec">${formatBikeWeight(m.weight_kg, isImperial)} · CdA ${m.cda.toFixed(2)} m²</span><span class="bike-card-sep" aria-hidden="true"> · </span><span class="bike-card-cue">${bikeTerrainCue(m)}</span>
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
                                `;
                                }
                              )()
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
                                      @click=${() => this.client?.sendAction('save_gpx')}
                                    >
                                      Save GPX
                                    </button>
                                  </div>

                                  <div class="menu-row">
                                    <button
                                      type="button"
                                      class="keycap menu-btn"
                                      data-testid="btn-spawn-bike"
                                      @click=${() => this.#openRespawn()}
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
                                      this.menuPanel.kind === 'reset-armed'
                                        ? html`
                                            <div
                                              class="menu-inline-confirm"
                                              role="group"
                                              aria-label="Confirm ride reset"
                                              @focusin=${() => this.#onResetFocusIn()}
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
                      </div>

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
                      .store=${this.store}
                      .snapshot=${snap}
                      .embedded=${true}
                    ></gtb-ride-minimap>
                  </div>
                `
              : null
          }
        </div>

        <div class="bezel-controls" aria-label="Hardware bike computer controls">
          <div
            class="bezel-btn-row ${dualPane ? 'is-3col' : ''}"
            role="group"
            aria-label="Primary ride switches"
          >
            <button
              type="button"
              class="bezel-btn r-label tone-green"
              data-testid="btn-toggle-drive"
              aria-pressed=${String(overrideOn)}
              @click=${() => this.client?.sendAction('toggle_override')}
            >
              BIKE CONTROL
            </button>
            <button
              type="button"
              class="bezel-btn r-label tone-amber"
              data-testid="btn-toggle-autosteer"
              aria-pressed=${String(autosteerOn)}
              @click=${() => this.client?.sendAction('toggle_autopilot')}
            >
              AUTOSTEER
            </button>
            ${
              !dualPane
                ? html`
                    <button
                      type="button"
                      class="bezel-btn r-label tone-sky"
                      data-testid="btn-toggle-page"
                      aria-pressed=${String(effectivePage === 'map')}
                      aria-label="Toggle map page"
                      @click=${() => this.#toggleMapPage()}
                    >
                      MAP
                    </button>
                  `
                : null
            }
            <button
              type="button"
              class="bezel-btn r-label tone-amber"
              data-testid="btn-toggle-menu"
              aria-pressed=${String(effectivePage === 'menu')}
              @click=${() => this.#toggleMenuPage()}
            >
              MENU
            </button>
          </div>

          <div class="bezel-hud-rail">
            <span class="switch-group-label r-tag" id="lbl-hud">IN-GAME HUD</span>
            <gtb-segmented
              size="compact"
              data-testid="seg-hud"
              labelled-by="lbl-hud"
              .options=${HUD_MODE_OPTIONS}
              .value=${hudMode}
              @gtb-change=${(/** @type {CustomEvent<{ value: string }>} */ ev) => {
                const mode = HUD_MODES.find((m) => m.id === ev.detail.value);
                if (mode) this.client?.sendAction('set_hud_mode', mode.index);
              }}
            ></gtb-segmented>
          </div>
        </div>
      </section>
    `;
  }
}

customElements.define('gtb-ride-view', GtbRideView);
