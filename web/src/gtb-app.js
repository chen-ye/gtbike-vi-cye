/**
 * `<gtb-app>`: Lean application shell, hash router, `RideSessionStore` owner,
 * `WebBtManager` owner, hotkeys modal dialog, and explicit `SetupFlow` FSM.
 * Keeps `<gtb-routes-view>` mounted via `[hidden]` after first visit so tab switches
 * never tear down MapLibre or reset the camera.
 */

import { LitElement, html } from 'lit';
import { BridgeClient } from './client.js';
import { parseHashViewName } from './map-url-state.js';
import { RideSessionStore } from './ride-store.js';
import './ride-view.js';
import './routes-view.js';
import {
  aggregateSensorHealth,
  formatHudSensorToken,
  formatSteeringModeToken,
  idleBt,
} from './sensor-tokens.js';
import { renderHotkeyTable } from './settings-view.js';
import { DEFAULT_FTP_W, KG_TO_LB } from './telemetry-format.js';
import { WebBtManager } from './webbt.js';

/**
 * @typedef {import('./webbt.js').SensorKind} SensorKind
 * @typedef {import('./webbt.js').WebBtDeviceState} WebBtDeviceState
 * @typedef {import('./client.js').ControlPatch} ControlPatch
 * @typedef {import('./client.js').PluginStatus} PluginStatus
 * @typedef {import('./client.js').UiSnapshot} UiSnapshot
 * @typedef {'ride' | 'routes' | 'settings'} NavTab
 * @typedef {{ kind: 'hidden' } | { kind: 'editing'; units: 'metric' | 'imperial'; riderWeightKg: number; ftpW: number; saving: boolean; error: string | null }} SetupFlow
 */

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
  const raw = parseHashViewName(window.location.hash);
  if (raw === 'routes') return 'routes';
  if (raw === 'settings' || raw === 'sensors') return 'settings';
  return 'ride';
}

export class GtbApp extends LitElement {
  static properties = {
    connected: { state: true },
    clientId: { state: true },
    snapshot: { state: true },
    webbtStates: { state: true },
    activeTab: { state: true },
    routesMounted: { state: true },
    isDualPane: { state: true },
    setupFlow: { state: true },
  };

  /** @type {MediaQueryList | null} */
  #dualPaneMq = null;
  /** @type {((ev: MediaQueryListEvent) => void) | null} */
  #onDualPaneChange = null;
  /** @type {boolean} */
  #desktopMode = false;
  /** @type {boolean} */
  #setupDismissed = false;
  /** @type {string} */
  #lastRoutesHash = '#routes';
  /** @type {() => void} */
  #onBeforeUnload;
  /** @type {() => void} */
  #onHashChange;
  /** @type {(ev: Event) => void} */
  #onNavigateEvent;
  /** @type {(ev: Event) => void} */
  #onPluginStatusEvent;
  /** @type {(ev: Event) => void} */
  #onAutostartStatusEvent;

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
    if (this.activeTab === 'routes') {
      this.#rememberRoutesHash();
    }
    this.routesMounted = this.activeTab === 'routes';
    this.isDualPane = false;
    /** @type {SetupFlow} */
    this.setupFlow = { kind: 'hidden' };
    this.#desktopMode = isDesktopWebView();

    this.client = new BridgeClient();
    this.store = new RideSessionStore(this.client);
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
      if (
        snap.config_exists === false &&
        !this.#setupDismissed &&
        this.setupFlow.kind === 'hidden'
      ) {
        this.setupFlow = {
          kind: 'editing',
          units: snap.control?.units === 'imperial' ? 'imperial' : 'metric',
          riderWeightKg: snap.control?.rider_weight_kg ?? 75,
          ftpW: snap.control?.ftp_w ?? DEFAULT_FTP_W,
          saving: false,
          error: null,
        };
      } else if (snap.config_exists === true) {
        this.#setupDismissed = false;
        if (this.setupFlow.kind !== 'hidden') {
          this.setupFlow = { kind: 'hidden' };
        }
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
      if (sensor === 'ftms') this.client.sendPatch({ mock_ftms: false });
      if (sensor === 'hrm') this.client.sendPatch({ mock_hrm: false });
      if (sensor === 'sterzo') this.client.sendPatch({ mock_sterzo: false });
    });

    this.#onBeforeUnload = () => {
      this.webbt.dispose();
    };

    this.#onHashChange = () => {
      const tab = parseHashTab();
      this.activeTab = tab;
      if (tab === 'routes') {
        this.#rememberRoutesHash();
        this.routesMounted = true;
      }
    };

    this.#onNavigateEvent = (ev) => {
      const { tab, scrollSelector } =
        /** @type {CustomEvent<{ tab: NavTab; scrollSelector?: string }>} */ (ev).detail;
      this.#navigate(tab, undefined, scrollSelector);
    };

    this.#onPluginStatusEvent = (ev) => {
      const nextStatus = /** @type {CustomEvent<PluginStatus>} */ (ev).detail;
      if (this.snapshot) {
        this.snapshot = { ...this.snapshot, plugin_status: nextStatus };
      }
    };

    this.#onAutostartStatusEvent = (ev) => {
      const next = /** @type {CustomEvent<import('./client.js').DesktopAutostartStatus>} */ (ev)
        .detail;
      if (this.snapshot) {
        this.snapshot = {
          ...this.snapshot,
          autostart_supported: next.supported,
          autostart_enabled: next.enabled,
        };
      }
    };
  }

  // Render in light DOM so styles.css tokens apply cleanly without duplicating CSS.
  createRenderRoot() {
    return this;
  }

  connectedCallback() {
    super.connectedCallback();
    const tab = parseHashTab();
    this.activeTab = tab;
    if (tab === 'routes') {
      this.routesMounted = true;
    }
    if (typeof window.matchMedia === 'function') {
      const mq = window.matchMedia('(min-width: 1440px)');
      this.isDualPane = mq.matches;
      this.#dualPaneMq = mq;
      this.#onDualPaneChange = (ev) => {
        this.isDualPane = ev.matches;
      };
      mq.addEventListener('change', this.#onDualPaneChange);
    }
    this.store.connect();
    this.client.connect();
    this.addEventListener('gtb-navigate', this.#onNavigateEvent);
    this.addEventListener('gtb-plugin-status', this.#onPluginStatusEvent);
    this.addEventListener('gtb-autostart-status', this.#onAutostartStatusEvent);
    window.addEventListener('beforeunload', this.#onBeforeUnload);
    window.addEventListener('hashchange', this.#onHashChange);
    if (!this.#desktopMode && 'serviceWorker' in navigator && window.isSecureContext) {
      navigator.serviceWorker.register('/sw.js', { scope: '/' }).catch(() => {
        // Ignore registration failures (e.g. insecure LAN HTTP or unsupported contexts).
      });
    }
  }

  disconnectedCallback() {
    if (this.#dualPaneMq && this.#onDualPaneChange) {
      this.#dualPaneMq.removeEventListener('change', this.#onDualPaneChange);
    }
    this.#dualPaneMq = null;
    this.#onDualPaneChange = null;
    this.removeEventListener('gtb-navigate', this.#onNavigateEvent);
    this.removeEventListener('gtb-plugin-status', this.#onPluginStatusEvent);
    this.removeEventListener('gtb-autostart-status', this.#onAutostartStatusEvent);
    window.removeEventListener('beforeunload', this.#onBeforeUnload);
    window.removeEventListener('hashchange', this.#onHashChange);
    this.webbt.dispose();
    this.store.dispose();
    this.client.disconnect();
    super.disconnectedCallback();
  }

  #rememberRoutesHash() {
    const hash = window.location.hash;
    if (parseHashViewName(hash) === 'routes') {
      this.#lastRoutesHash = hash.startsWith('#routes')
        ? hash
        : `#routes${hash.includes('?') ? hash.slice(hash.indexOf('?')) : ''}`;
    }
  }

  /**
   * Navigates via URL hash state (bookmarkable, reload-safe, isolated per tab; no localStorage).
   * @param {NavTab} tab
   * @param {Event} [ev]
   * @param {string} [scrollSelector]
   */
  #navigate(tab, ev, scrollSelector) {
    if (ev) ev.preventDefault();
    if (this.activeTab === 'routes' && tab !== 'routes') {
      this.#rememberRoutesHash();
    }
    const targetHash = tab === 'routes' ? this.#lastRoutesHash : `#${tab}`;
    if (window.location.hash !== targetHash) {
      window.location.hash = targetHash;
    }
    this.activeTab = tab;
    if (tab === 'routes') {
      this.routesMounted = true;
    }
    if (scrollSelector) {
      void this.updateComplete.then(() => {
        const el = this.querySelector(scrollSelector);
        if (el instanceof HTMLElement) {
          el.scrollIntoView({ behavior: 'smooth', block: 'start' });
        }
      });
    }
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

  async #saveRiderSetup() {
    if (this.setupFlow.kind !== 'editing' || this.setupFlow.saving) return;
    const flow = this.setupFlow;
    const ctrl = this.snapshot?.control;
    /** @type {ControlPatch} */
    const patch = {};
    const clampedWeightKg = Math.max(30, Math.min(200, flow.riderWeightKg));
    const clampedFtpW = Math.max(50, Math.min(1000, flow.ftpW));
    if (!ctrl || ctrl.units !== flow.units) {
      patch.units = flow.units;
    }
    if (!ctrl || Math.abs(clampedWeightKg - ctrl.rider_weight_kg) > 1e-4) {
      patch.rider_weight_kg = Number(clampedWeightKg.toFixed(1));
    }
    if (!ctrl || Math.abs(clampedFtpW - ctrl.ftp_w) > 1e-4) {
      patch.ftp_w = Math.round(clampedFtpW);
    }
    this.setupFlow = { ...flow, saving: true, error: null };
    if (Object.keys(patch).length > 0) {
      this.client.sendPatch(patch);
    }
    try {
      const res = await this.client.confirmProfile();
      if (res && res.ok === false) {
        this.setupFlow = {
          ...flow,
          saving: false,
          error: 'Could not save your profile. Check bridge connection and try again.',
        };
        return;
      }
      this.#setupDismissed = true;
      this.setupFlow = { kind: 'hidden' };
      this.#navigate('ride');
    } catch (err) {
      this.setupFlow = {
        ...flow,
        saving: false,
        error:
          err instanceof Error && err.message
            ? err.message
            : 'Could not save your profile. Check bridge connection and try again.',
      };
    }
  }

  #renderRiderSetupView() {
    if (this.setupFlow.kind !== 'editing') return null;
    const flow = this.setupFlow;
    const isImperial = flow.units === 'imperial';
    const displayWeight = isImperial
      ? Number((flow.riderWeightKg * KG_TO_LB).toFixed(1))
      : Number(flow.riderWeightKg.toFixed(1));
    const ftpWkg = flow.riderWeightKg > 0 ? flow.ftpW / flow.riderWeightKg : 0;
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
                  if (this.setupFlow.kind === 'editing') {
                    this.setupFlow = { ...this.setupFlow, units: 'metric' };
                  }
                }}
              >
                Metric
              </button>
              <button
                type="button"
                class="seg-btn"
                aria-pressed=${String(isImperial)}
                @click=${() => {
                  if (this.setupFlow.kind === 'editing') {
                    this.setupFlow = { ...this.setupFlow, units: 'imperial' };
                  }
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
                  const val = Number(/** @type {HTMLInputElement} */ (e.currentTarget).value);
                  if (Number.isFinite(val) && val > 0 && this.setupFlow.kind === 'editing') {
                    this.setupFlow = {
                      ...this.setupFlow,
                      riderWeightKg: isImperial ? val / KG_TO_LB : val,
                    };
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
                .value=${String(flow.ftpW)}
                @input=${(/** @type {Event} */ e) => {
                  const val = Number(/** @type {HTMLInputElement} */ (e.currentTarget).value);
                  if (Number.isFinite(val) && val > 0 && this.setupFlow.kind === 'editing') {
                    this.setupFlow = { ...this.setupFlow, ftpW: val };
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
            ?disabled=${flow.saving}
          >
            ${flow.saving ? 'Saving…' : 'Save & Start Riding'}
          </button>
        </form>
        ${
          flow.error
            ? html`<p class="sensor-error rider-setup-toast" role="alert" data-testid="rider-setup-error">${flow.error}</p>`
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
    const sensorHealth = aggregateSensorHealth(
      snap,
      this.webbtStates,
      this.#desktopMode,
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

    const showRiderSetup = this.setupFlow.kind === 'editing';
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
            this.routesMounted
              ? html`
                  <gtb-routes-view
                    ?hidden=${this.activeTab !== 'routes'}
                    .active=${this.activeTab === 'routes'}
                    .client=${this.client}
                    .store=${this.store}
                    .snapshot=${snap}
                    .isImperial=${isImperial}
                    .connected=${this.connected}
                  ></gtb-routes-view>
                `
              : null
          }
          ${
            this.activeTab === 'settings'
              ? html`
                  <gtb-settings-view
                    .client=${this.client}
                    .webbt=${this.webbt}
                    .snapshot=${snap}
                    .webbtStates=${this.webbtStates}
                    .clientId=${this.clientId}
                    .isImperial=${isImperial}
                    .desktopMode=${this.#desktopMode}
                  ></gtb-settings-view>
                `
              : this.activeTab === 'ride'
                ? html`
                    <gtb-ride-view
                      .active=${true}
                      .client=${this.client}
                      .store=${this.store}
                      .snapshot=${snap}
                      .isImperial=${isImperial}
                      .isDualPane=${this.isDualPane}
                    ></gtb-ride-view>
                  `
                : null
          }
        </main>

        <dialog aria-labelledby="hotkeys-title">
          <h3 id="hotkeys-title">In-Game Hotkeys (VODKA + ViceHook)</h3>
          ${renderHotkeyTable(snap)}
          <div class="dialog-actions">
            <button type="button" class="keycap primary" @click=${this.#closeHelp}>Close</button>
          </div>
        </dialog>
      </div>
    `;
  }
}

customElements.define('gtb-app', GtbApp);
