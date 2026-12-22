import { LitElement, html } from 'lit';
import { BridgeClient } from './client.js';
import { WebBtManager } from './webbt.js';

/**
 * @typedef {import('./webbt.js').SensorKind} SensorKind
 * @typedef {import('./webbt.js').WebBtDeviceState} WebBtDeviceState
 * @typedef {import('./client.js').DeviceStatus} DeviceStatus
 */

/**
 * @param {number} seconds
 */
function formatDuration(seconds) {
  const s = Math.max(0, Math.floor(seconds));
  const hrs = Math.floor(s / 3600);
  const mins = Math.floor((s % 3600) / 60);
  const secs = s % 60;
  const pad = (/** @type {number} */ n) => String(n).padStart(2, '0');
  return hrs > 0 ? `${hrs}:${pad(mins)}:${pad(secs)}` : `${pad(mins)}:${pad(secs)}`;
}

/**
 * @param {number} grade
 */
function gradeClass(grade) {
  if (grade >= 8) return 'grade-steep';
  if (grade >= 3) return 'grade-up';
  if (grade <= -1) return 'grade-down';
  return '';
}

/**
 * @param {DeviceStatus | undefined} status
 * @param {boolean} mocked
 */
function formatSourceBadge(status, mocked) {
  if (mocked || status?.source === 'mock') {
    return { label: 'MOCK', cls: 'mock' };
  }
  if (status?.source === 'webbt') {
    return { label: 'WEBBT', cls: 'ok' };
  }
  if (status?.source === 'native') {
    return { label: 'NATIVE', cls: 'ok' };
  }
  if (status?.source === 'ftms') {
    return { label: 'VIA FTMS', cls: 'ok' };
  }
  if (status?.native_scanning) {
    return { label: 'SCANNING', cls: 'warn' };
  }
  return { label: 'IDLE', cls: '' };
}

/** @returns {WebBtDeviceState} */
function idleBt() {
  return { status: 'idle', deviceName: null, canReconnect: false, error: null };
}

export class GtbApp extends LitElement {
  static properties = {
    connected: { state: true },
    snapshot: { state: true },
    webbtStates: { state: true },
  };

  constructor() {
    super();
    this.connected = false;
    /** @type {import('./client.js').UiSnapshot | null} */
    this.snapshot = null;
    /** @type {Record<SensorKind, WebBtDeviceState>} */
    this.webbtStates = {
      ftms: idleBt(),
      hrm: idleBt(),
      sterzo: idleBt(),
    };

    this.client = new BridgeClient();
    this.webbt = new WebBtManager();

    this.client.addEventListener('status', (ev) => {
      const isUp = /** @type {CustomEvent<boolean>} */ (ev).detail;
      this.connected = isUp;
      if (isUp) {
        this.webbt.resyncActiveSessions(
          (sensor, claimed, deviceName) => this.client.sendSensorClaim(sensor, claimed, deviceName),
          (payload) => this.client.sendSensorReading(payload),
        );
      }
    });

    this.client.addEventListener('snapshot', (ev) => {
      const snap = /** @type {CustomEvent<import('./client.js').UiSnapshot>} */ (ev).detail;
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
  }

  /** @type {() => void} */
  #onBeforeUnload;

  // Render in light DOM so styles.css tokens apply cleanly without duplicating CSS.
  createRenderRoot() {
    return this;
  }

  connectedCallback() {
    super.connectedCallback();
    this.client.connect();
    window.addEventListener('beforeunload', this.#onBeforeUnload);
  }

  disconnectedCallback() {
    window.removeEventListener('beforeunload', this.#onBeforeUnload);
    this.webbt.dispose();
    this.client.disconnect();
    super.disconnectedCallback();
  }

  /** @param {import('./client.js').ControlPatch} patch */
  patchControl(patch) {
    this.client.sendPatch(patch);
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

  /** @param {Event} event */
  #numValue(event) {
    return Number(/** @type {HTMLInputElement} */ (event.currentTarget).value);
  }

  /** @param {Event} event */
  #boolValue(event) {
    return Boolean(/** @type {HTMLInputElement} */ (event.currentTarget).checked);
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
   * @param {SensorKind} sensor
   */
  #renderBtActions(sensor) {
    const bt = this.webbtStates[sensor];
    const supported = this.webbt.support.supported;
    const busy = bt.status === 'pairing' || bt.status === 'connecting';

    if (bt.status === 'connected') {
      return html`
        <button
          type="button"
          class="compact ghost"
          data-testid="btn-disconnect-${sensor}"
          @click=${() => this.#disconnectSensor(sensor)}
        >
          Disconnect
        </button>
      `;
    }

    return html`
      ${
        bt.canReconnect && bt.status === 'disconnected'
          ? html`
              <button
                type="button"
                class="compact primary"
                ?disabled=${!supported || busy}
                @click=${() => this.#reconnectSensor(sensor)}
              >
                Reconnect
              </button>
            `
          : null
      }
      <button
        type="button"
        class="compact ${bt.status === 'disconnected' ? 'ghost' : ''}"
        data-testid="btn-pair-${sensor}"
        ?disabled=${!supported || busy}
        @click=${() => this.#pairSensor(sensor)}
      >
        ${busy ? 'Pairing…' : 'Pair WebBT'}
      </button>
    `;
  }

  /**
   * @param {number} angleDeg
   * @param {number} steerNorm
   */
  #renderSteerSvg(angleDeg = 0, steerNorm = 0) {
    const clamped = Math.max(-34, Math.min(34, angleDeg));
    const signed = (/** @type {number} */ v, d = 1) => `${v >= 0 ? '+' : ''}${v.toFixed(d)}`;
    return html`
      <div class="steer-gauge" aria-label="Sterzo steering angle gauge">
        <svg viewBox="0 0 200 106" role="img" aria-label="Steering angle">
          <path
            class="gauge-track"
            d="M 22 92 A 78 78 0 0 1 178 92"
            fill="none"
            stroke-width="8"
            stroke-linecap="round"
          />
          <line class="gauge-center" x1="100" y1="6" x2="100" y2="20" stroke-width="2" />
          <g transform="rotate(${clamped * 1.45} 100 92)">
            <line
              class="gauge-needle"
              x1="100"
              y1="92"
              x2="100"
              y2="24"
              stroke-width="4"
              stroke-linecap="round"
            />
            <circle class="gauge-hub" cx="100" cy="92" r="7" stroke-width="2.5" />
          </g>
        </svg>
        <span class="gauge-readout">${signed(angleDeg)}° · LX ${signed(steerNorm, 2)}</span>
      </div>
    `;
  }

  render() {
    const snap = this.snapshot;
    const ctrl = snap?.control;
    const signed = (/** @type {number} */ v, d = 1) => `${v >= 0 ? '+' : ''}${v.toFixed(d)}`;

    const mockFtms = ctrl?.mock_ftms ?? false;
    const mockHrm = ctrl?.mock_hrm ?? false;
    const mockSterzo = ctrl?.mock_sterzo ?? false;

    const ftmsBadge = formatSourceBadge(snap?.ftms_status, mockFtms);
    const hrmBadge = formatSourceBadge(snap?.hrm_status, mockHrm);
    const sterzoBadge = formatSourceBadge(snap?.sterzo_status, mockSterzo);

    const ftmsBt = this.webbtStates.ftms;
    const hrmBt = this.webbtStates.hrm;
    const sterzoBt = this.webbtStates.sterzo;

    const wsClass = this.connected ? 'ok' : 'err';
    const gameClass =
      snap?.game_state === 'BIKE' ? 'ok' : snap?.game_state === 'FOOT' ? 'warn' : '';

    const btSupport = this.webbt.support;

    const ftmsSubtitle = mockFtms
      ? 'Simulated output · physical trainer held at 0%'
      : snap?.ftms_status?.device_name
        ? snap.ftms_status.device_name
        : snap?.ftms_status?.native_scanning
          ? 'Scanning via native BLE…'
          : 'No trainer connected';

    const hrmSubtitle = mockHrm
      ? 'Simulated heart rate'
      : snap?.hrm_status?.source === 'ftms'
        ? `From ${snap.hrm_status.device_name ?? 'FTMS trainer'}`
        : snap?.hrm_status?.device_name
          ? snap.hrm_status.device_name
          : snap?.hrm_status?.native_scanning
            ? 'Scanning via native BLE…'
            : 'No HRM connected';

    const sterzoSubtitle = mockSterzo
      ? 'Simulated steering angle'
      : snap?.sterzo_status?.device_name
        ? snap.sterzo_status.device_name
        : snap?.sterzo_status?.native_scanning
          ? 'Scanning via native BLE…'
          : 'Keyboard steering active';

    return html`
      <div class="shell">
        <header class="topbar">
          <div class="brand">
            <div class="brand-icon" aria-hidden="true">
              <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                <circle cx="5.5" cy="17.5" r="3.5"></circle>
                <circle cx="18.5" cy="17.5" r="3.5"></circle>
                <path d="M15 6a1 1 0 1 0 0-2 1 1 0 0 0 0 2Z"></path>
                <path d="m12 17.5-3-6.5h6l3.5 6.5"></path>
                <path d="m15 11-2-4-4 1"></path>
              </svg>
            </div>
            <div>
              <h1 class="brand-title">GTBikeVI</h1>
              <p class="brand-sub">Indoor cycling control deck · VODKA / ViceHook</p>
            </div>
          </div>

          <div class="topbar-status">
            <span class="badge ${wsClass}" data-testid="ws-status">
              ${this.connected ? 'CONNECTED' : 'RECONNECTING'}
            </span>
            <span class="badge ${gameClass}" data-testid="game-status">
              GAME: ${snap?.game_state ?? 'WAIT'}
            </span>
            ${snap?.recording ? html`<span class="badge ok">REC</span>` : null}
            <button type="button" class="compact ghost" @click=${this.#openHelp}>Hotkeys</button>
          </div>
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

        <section class="telemetry-band" aria-label="Live telemetry">
          <div class="telemetry-primary">
            <article class="telemetry-cell primary">
              <span class="metric-label">Power</span>
              <div class="metric-value" data-testid="val-power">
                ${(snap?.power_w ?? 0).toFixed(0)}<span class="metric-unit">W</span>
              </div>
              <span class="metric-sub">
                ${(snap?.power_w && ctrl ? snap.power_w / ctrl.rider_weight_kg : 0).toFixed(2)} W/kg
              </span>
            </article>

            <article class="telemetry-cell primary">
              <span class="metric-label">Virtual Speed</span>
              <div class="metric-value" data-testid="val-speed">
                ${(snap?.target_speed_kmh ?? 0).toFixed(1)}<span class="metric-unit">km/h</span>
              </div>
              <span class="metric-sub">
                In-game: ${(snap?.actual_speed_kmh ?? 0).toFixed(1)} km/h
              </span>
            </article>
          </div>

          <div class="telemetry-secondary">
            <article class="telemetry-cell">
              <span class="metric-label">Cadence</span>
              <div class="metric-value" data-testid="val-cadence">
                ${(snap?.cadence_rpm ?? 0).toFixed(0)}<span class="metric-unit">RPM</span>
              </div>
              <span class="metric-sub">Target drive input</span>
            </article>

            <article class="telemetry-cell">
              <span class="metric-label">Heart Rate</span>
              <div class="metric-value" data-testid="val-hr">
                ${(snap?.heart_rate_bpm ?? 0) > 0 ? snap?.heart_rate_bpm.toFixed(0) : '--'}<span class="metric-unit">BPM</span>
              </div>
              <span class="metric-sub">Source: ${hrmBadge.label}</span>
            </article>

            <article class="telemetry-cell">
              <span class="metric-label">Road Grade</span>
              <div
                class="metric-value ${gradeClass(snap?.raw_grade_pct ?? 0)}"
                data-testid="val-grade"
              >
                ${signed(snap?.raw_grade_pct ?? 0)}<span class="metric-unit">%</span>
              </div>
              <span class="metric-sub" data-testid="val-trainer-grade">
                Trainer: ${signed(snap?.trainer_grade_pct ?? 0)}%
              </span>
            </article>

            <article class="telemetry-cell">
              <span class="metric-label">Ride</span>
              <div class="metric-value" data-testid="val-distance">
                ${((snap?.distance_m ?? 0) / 1000).toFixed(2)}<span class="metric-unit">km</span>
              </div>
              <span class="metric-sub">
                ${formatDuration(snap?.elapsed_s ?? 0)} · ${snap?.trackpoints ?? 0} pts
              </span>
            </article>
          </div>
        </section>

        <div class="workspace">
          <section class="panel sensors-deck" aria-label="Sensors and signal sources">
            <div class="deck-header">
              <div class="panel-header">
                <h2>Sensors</h2>
                <div class="header-actions">
                  <button
                    type="button"
                    class="compact ghost"
                    data-testid="btn-live-all"
                    @click=${() => this.patchControl({ mock_ftms: false, mock_hrm: false, mock_sterzo: false })}
                  >
                    Live All
                  </button>
                  <button
                    type="button"
                    class="compact"
                    data-testid="btn-mock-all"
                    @click=${() => this.patchControl({ mock_ftms: true, mock_hrm: true, mock_sterzo: true })}
                  >
                    Mock All
                  </button>
                </div>
              </div>
              ${
                !btSupport.supported
                  ? html`
                      <div class="notice-banner info" data-testid="webbt-notice">
                        ${btSupport.message}
                      </div>
                    `
                  : null
              }
            </div>

            <!-- FTMS Smart Trainer -->
            <div class="sensor-row">
              <div class="sensor-head">
                <div class="sensor-identity">
                  <div class="sensor-title-line">
                    <h3>FTMS Smart Trainer</h3>
                    <span class="badge ${ftmsBadge.cls}" data-testid="source-ftms">
                      ${ftmsBadge.label}
                    </span>
                  </div>
                  <span class="sensor-meta">${ftmsSubtitle}</span>
                </div>
                <div class="sensor-controls">
                  ${this.#renderBtActions('ftms')}
                  <label class="switch ${mockFtms ? 'switch-label-active' : ''}">
                    <input
                      type="checkbox"
                      role="switch"
                      aria-checked=${String(mockFtms)}
                      data-testid="toggle-mock-ftms"
                      .checked=${mockFtms}
                      @change=${(/** @type {Event} */ e) =>
                        this.patchControl({ mock_ftms: this.#boolValue(e) })}
                    />
                    <span>Mock</span>
                  </label>
                </div>
              </div>
              ${
                ftmsBt.error ? html`<p class="sensor-error" role="alert">${ftmsBt.error}</p>` : null
              }
              ${
                mockFtms
                  ? html`
                      <div class="mock-drawer" data-testid="drawer-mock-ftms">
                        <div class="control-row">
                          <div class="control-head">
                            <label for="mock-watts">Mock Power</label>
                            <span class="control-readout">${(ctrl?.mock_watts ?? 0).toFixed(0)} W</span>
                          </div>
                          <input
                            id="mock-watts"
                            type="range"
                            min="0"
                            max="800"
                            step="5"
                            .value=${String(ctrl?.mock_watts ?? 0)}
                            @input=${(/** @type {Event} */ e) =>
                              this.patchControl({ mock_watts: this.#numValue(e) })}
                          />
                          <div class="preset-row">
                            <button
                              type="button"
                              class="compact"
                              @click=${() => this.patchControl({ mock_watts: 0, mock_cadence: 0 })}
                            >
                              Coast 0W
                            </button>
                            <button
                              type="button"
                              class="compact"
                              @click=${() => this.patchControl({ mock_watts: 150, mock_cadence: 82 })}
                            >
                              150W
                            </button>
                            <button
                              type="button"
                              class="compact"
                              @click=${() => this.patchControl({ mock_watts: 250, mock_cadence: 90 })}
                            >
                              250W
                            </button>
                            <button
                              type="button"
                              class="compact primary"
                              @click=${() => this.patchControl({ mock_watts: 450, mock_cadence: 105 })}
                            >
                              Sprint 450W
                            </button>
                          </div>
                        </div>

                        <div class="fields-2col">
                          <div class="control-row">
                            <div class="control-head">
                              <label for="mock-cadence">Cadence</label>
                              <span class="control-readout">${(ctrl?.mock_cadence ?? 0).toFixed(0)} RPM</span>
                            </div>
                            <input
                              id="mock-cadence"
                              type="range"
                              min="0"
                              max="130"
                              step="1"
                              .value=${String(ctrl?.mock_cadence ?? 0)}
                              @input=${(/** @type {Event} */ e) =>
                                this.patchControl({ mock_cadence: this.#numValue(e) })}
                            />
                          </div>

                          <div class="control-row">
                            <div class="control-head">
                              <label for="mock-brake">Brake</label>
                              <span class="control-readout">${((ctrl?.mock_brake ?? 0) * 100).toFixed(0)}%</span>
                            </div>
                            <input
                              id="mock-brake"
                              type="range"
                              min="0"
                              max="1"
                              step="0.05"
                              .value=${String(ctrl?.mock_brake ?? 0)}
                              @input=${(/** @type {Event} */ e) =>
                                this.patchControl({ mock_brake: this.#numValue(e) })}
                            />
                          </div>
                        </div>
                      </div>
                    `
                  : null
              }
            </div>

            <!-- Heart Rate Monitor -->
            <div class="sensor-row">
              <div class="sensor-head">
                <div class="sensor-identity">
                  <div class="sensor-title-line">
                    <h3>Heart Rate Monitor</h3>
                    <span class="badge ${hrmBadge.cls}" data-testid="source-hrm">
                      ${hrmBadge.label}
                    </span>
                  </div>
                  <span class="sensor-meta">${hrmSubtitle}</span>
                </div>
                <div class="sensor-controls">
                  ${this.#renderBtActions('hrm')}
                  <label class="switch ${mockHrm ? 'switch-label-active' : ''}">
                    <input
                      type="checkbox"
                      role="switch"
                      aria-checked=${String(mockHrm)}
                      data-testid="toggle-mock-hrm"
                      .checked=${mockHrm}
                      @change=${(/** @type {Event} */ e) =>
                        this.patchControl({ mock_hrm: this.#boolValue(e) })}
                    />
                    <span>Mock</span>
                  </label>
                </div>
              </div>
              ${hrmBt.error ? html`<p class="sensor-error" role="alert">${hrmBt.error}</p>` : null}
              ${
                mockHrm
                  ? html`
                      <div class="mock-drawer" data-testid="drawer-mock-hrm">
                        <div class="control-row">
                          <div class="control-head">
                            <label for="mock-hr">Mock Heart Rate</label>
                            <span class="control-readout">${(ctrl?.mock_hr ?? 0).toFixed(0)} BPM</span>
                          </div>
                          <input
                            id="mock-hr"
                            type="range"
                            min="0"
                            max="210"
                            step="1"
                            .value=${String(ctrl?.mock_hr ?? 0)}
                            @input=${(/** @type {Event} */ e) =>
                              this.patchControl({ mock_hr: this.#numValue(e) })}
                          />
                          <div class="preset-row">
                            <button
                              type="button"
                              class="compact"
                              @click=${() => this.patchControl({ mock_hr: 110 })}
                            >
                              110 BPM
                            </button>
                            <button
                              type="button"
                              class="compact"
                              @click=${() => this.patchControl({ mock_hr: 145 })}
                            >
                              145 BPM
                            </button>
                            <button
                              type="button"
                              class="compact"
                              @click=${() => this.patchControl({ mock_hr: 175 })}
                            >
                              175 BPM
                            </button>
                          </div>
                        </div>
                      </div>
                    `
                  : null
              }
            </div>

            <!-- Elite Sterzo Smart -->
            <div class="sensor-row">
              <div class="sensor-head">
                <div class="sensor-identity">
                  <div class="sensor-title-line">
                    <h3>Elite Sterzo Smart</h3>
                    <span class="badge ${sterzoBadge.cls}" data-testid="source-sterzo">
                      ${sterzoBadge.label}
                    </span>
                  </div>
                  <span class="sensor-meta">${sterzoSubtitle}</span>
                </div>
                <div class="sensor-controls">
                  ${this.#renderBtActions('sterzo')}
                  <label class="switch ${mockSterzo ? 'switch-label-active' : ''}">
                    <input
                      type="checkbox"
                      role="switch"
                      aria-checked=${String(mockSterzo)}
                      data-testid="toggle-mock-sterzo"
                      .checked=${mockSterzo}
                      @change=${(/** @type {Event} */ e) =>
                        this.patchControl({ mock_sterzo: this.#boolValue(e) })}
                    />
                    <span>Mock</span>
                  </label>
                </div>
              </div>
              ${
                sterzoBt.error
                  ? html`<p class="sensor-error" role="alert">${sterzoBt.error}</p>`
                  : null
              }

              <div class="sterzo-live">
                <div data-testid="val-steer">
                  ${this.#renderSteerSvg(snap?.steer_angle_deg ?? 0, snap?.steer_norm ?? 0)}
                </div>

                <div class="sterzo-meta-controls">
                  <div class="control-row">
                    <div class="control-head">
                      <label for="steer-mode">Steering Method</label>
                      <label class="toggle">
                        <input
                          id="invert-steer"
                          type="checkbox"
                          .checked=${ctrl?.invert_steer ?? false}
                          @change=${(/** @type {Event} */ e) =>
                            this.patchControl({ invert_steer: this.#boolValue(e) })}
                        />
                        <span>Invert</span>
                      </label>
                    </div>
                    <select
                      id="steer-mode"
                      .value=${ctrl?.steer_mode ?? 'native'}
                      @change=${(/** @type {Event} */ e) =>
                        this.patchControl({
                          steer_mode: /** @type {'native' | 'pipe' | 'both'} */ (
                            /** @type {HTMLSelectElement} */ (e.currentTarget).value
                          ),
                        })}
                    >
                      <option value="native">Native Steer Bias</option>
                      <option value="pipe">ViceHook Pipe (pad LX)</option>
                      <option value="both">Both</option>
                    </select>
                  </div>

                  <div class="btn-row-spread">
                    <button
                      type="button"
                      class="compact"
                      @click=${() => this.client.sendAction('zero_sterzo')}
                    >
                      Zero Center
                    </button>
                    <p class="sterzo-hint">
                      ${
                        (ctrl?.steer_mode ?? 'native') === 'native'
                          ? html`<code>SET_VEHICLE_STEER_BIAS</code>`
                          : html`Pipe: ${snap?.pipe_connected ? 'CONNECTED' : 'OFFLINE'}`
                      }
                    </p>
                  </div>
                </div>
              </div>

              ${
                mockSterzo
                  ? html`
                      <div class="mock-drawer" data-testid="drawer-mock-sterzo">
                        <div class="control-row">
                          <div class="control-head">
                            <label for="mock-steer">Mock Steering Angle</label>
                            <span class="control-readout">${signed(ctrl?.mock_steer_deg ?? 0)}°</span>
                          </div>
                          <input
                            id="mock-steer"
                            type="range"
                            min="-34"
                            max="34"
                            step="0.5"
                            .value=${String(ctrl?.mock_steer_deg ?? 0)}
                            @input=${(/** @type {Event} */ e) =>
                              this.patchControl({ mock_steer_deg: this.#numValue(e) })}
                          />
                          <div class="preset-row">
                            <button
                              type="button"
                              class="compact"
                              @click=${() => this.patchControl({ mock_steer_deg: -18 })}
                            >
                              Left -18°
                            </button>
                            <button
                              type="button"
                              class="compact"
                              @click=${() => this.patchControl({ mock_steer_deg: 0 })}
                            >
                              Center 0°
                            </button>
                            <button
                              type="button"
                              class="compact"
                              @click=${() => this.patchControl({ mock_steer_deg: 18 })}
                            >
                              Right +18°
                            </button>
                          </div>
                        </div>
                      </div>
                    `
                  : null
              }
            </div>

            <!-- Road Grade Override (independent of device mock state) -->
            <div class="grade-bar">
              <div class="control-head">
                <label class="toggle">
                  <input
                    id="mock-grade-override"
                    type="checkbox"
                    .checked=${ctrl?.mock_grade_override ?? false}
                    @change=${(/** @type {Event} */ e) =>
                      this.patchControl({ mock_grade_override: this.#boolValue(e) })}
                  />
                  <span>Override Road Grade</span>
                </label>
                <span class="control-readout ${ctrl?.mock_grade_override ? '' : 'muted'}">
                  ${
                    ctrl?.mock_grade_override
                      ? `${signed(ctrl.mock_grade_pct)}% (forced)`
                      : `Live ${signed(snap?.raw_grade_pct ?? 0)}%`
                  }
                </span>
              </div>
              <input
                id="mock-grade"
                type="range"
                min="-12"
                max="18"
                step="0.5"
                ?disabled=${!(ctrl?.mock_grade_override ?? false)}
                .value=${String(ctrl?.mock_grade_pct ?? 0)}
                @input=${(/** @type {Event} */ e) =>
                  this.patchControl({ mock_grade_pct: this.#numValue(e) })}
              />
            </div>
          </section>

          <div class="stack">
            <section class="panel" aria-label="In-game controls">
              <div class="panel-header">
                <h2>In-Game Controls</h2>
                <span class="badge ${snap?.on_bike ? 'ok' : ''}">
                  ${snap?.on_bike ? 'ON BIKE' : (snap?.game_state ?? 'WAIT')}
                </span>
              </div>

              <div class="btn-row">
                <button
                  type="button"
                  class="primary"
                  data-testid="btn-spawn-bike"
                  @click=${() => this.client.sendAction('spawn_bike', snap?.bike_index ?? 0)}
                >
                  Spawn Bike (F11)
                </button>
                <button
                  type="button"
                  data-testid="btn-cycle-bike"
                  @click=${() => this.client.sendAction('cycle_bike')}
                >
                  Cycle ([)
                </button>
              </div>

              <div class="control-row">
                <label for="bike-model">Bike Model</label>
                <select
                  id="bike-model"
                  .value=${String(snap?.bike_index ?? 0)}
                  @change=${(/** @type {Event} */ e) =>
                    this.client.sendAction('select_bike', this.#numValue(e))}
                >
                  <option value="0">tribike</option>
                  <option value="1">scorcher</option>
                  <option value="2">erode</option>
                  <option value="3">cruiser</option>
                  <option value="4">bmx</option>
                </select>
              </div>

              <div class="toggle-grid-3">
                <button
                  type="button"
                  class=${(snap?.override_enabled ?? true) ? 'primary' : ''}
                  data-testid="btn-toggle-override"
                  @click=${() => this.client.sendAction('toggle_override')}
                >
                  Override (F12): ${(snap?.override_enabled ?? true) ? 'ON' : 'OFF'}
                </button>
                <button
                  type="button"
                  class=${snap?.autopilot ? 'primary' : ''}
                  data-testid="btn-toggle-autopilot"
                  @click=${() => this.client.sendAction('toggle_autopilot')}
                >
                  Autopilot (]): ${snap?.autopilot ? 'ON' : 'OFF'}
                </button>
                <button
                  type="button"
                  class=${(snap?.show_hud ?? true) ? 'primary' : ''}
                  data-testid="btn-toggle-hud"
                  @click=${() => this.client.sendAction('toggle_hud')}
                >
                  HUD (\\): ${(snap?.show_hud ?? true) ? 'ON' : 'OFF'}
                </button>
              </div>
            </section>

            <section class="panel" aria-label="GPX recording">
              <div class="panel-header">
                <h2>GPX Recording</h2>
                <span class="badge ${snap?.recording ? 'ok' : ''}">
                  ${snap?.recording ? 'RECORDING' : 'IDLE'}
                </span>
              </div>
              <div class="btn-row">
                <button
                  type="button"
                  class="primary"
                  @click=${() => this.client.sendAction('save_gpx')}
                >
                  Save GPX Now
                </button>
                <button
                  type="button"
                  class="danger"
                  @click=${() => this.client.sendAction('reset_ride')}
                >
                  Reset Ride
                </button>
              </div>
              <div class="saved-slot" aria-live="polite">
                ${
                  snap?.last_saved_gpx
                    ? html`<div class="saved-pill">Saved: ${snap.last_saved_gpx}</div>`
                    : html`<p class="muted">
                        Also auto-saves on <code>Ctrl+C</code> in the bridge terminal.
                      </p>`
                }
              </div>
            </section>

            <details class="panel physics-panel" open>
              <summary>
                <span>Physics &amp; Trainer</span>
                <svg class="summary-chevron" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                  <path d="m6 9 6 6 6-6"></path>
                </svg>
              </summary>
              <div class="physics-body">
                <div class="fields-2col">
                  <div class="control-row">
                    <label for="rider-weight">Rider (kg)</label>
                    <input
                      id="rider-weight"
                      type="number"
                      min="30"
                      max="200"
                      step="0.5"
                      .value=${String(ctrl?.rider_weight_kg ?? 75)}
                      @change=${(/** @type {Event} */ e) =>
                        this.patchControl({ rider_weight_kg: this.#numValue(e) })}
                    />
                  </div>
                  <div class="control-row">
                    <label for="bike-weight">Bike (kg)</label>
                    <input
                      id="bike-weight"
                      type="number"
                      min="3"
                      max="40"
                      step="0.5"
                      .value=${String(ctrl?.bike_weight_kg ?? 7.5)}
                      @change=${(/** @type {Event} */ e) =>
                        this.patchControl({ bike_weight_kg: this.#numValue(e) })}
                    />
                  </div>
                </div>

                <div class="control-row">
                  <div class="control-head">
                    <label for="trainer-diff">Trainer Difficulty (uphill)</label>
                    <span class="control-readout">
                      ${(ctrl?.trainer_difficulty_pct ?? 100).toFixed(0)}%
                    </span>
                  </div>
                  <input
                    id="trainer-diff"
                    type="range"
                    min="0"
                    max="100"
                    step="5"
                    .value=${String(ctrl?.trainer_difficulty_pct ?? 100)}
                    @input=${(/** @type {Event} */ e) =>
                      this.patchControl({ trainer_difficulty_pct: this.#numValue(e) })}
                  />
                </div>

                <div class="control-row">
                  <div class="control-head">
                    <label for="slope-scale">Slope Scale</label>
                    <span class="control-readout">${(ctrl?.slope_scale ?? 0.5).toFixed(2)}×</span>
                  </div>
                  <input
                    id="slope-scale"
                    type="range"
                    min="0.1"
                    max="1.5"
                    step="0.05"
                    .value=${String(ctrl?.slope_scale ?? 0.5)}
                    @input=${(/** @type {Event} */ e) =>
                      this.patchControl({ slope_scale: this.#numValue(e) })}
                  />
                </div>
              </div>
            </details>
          </div>
        </div>

        <dialog aria-labelledby="hotkeys-title">
          <h3 id="hotkeys-title">In-Game Hotkeys (VODKA + ViceHook)</h3>
          <table class="hotkey-table">
            <tbody>
              <tr><td>F11</td><td>Spawn selected bicycle &amp; mount</td></tr>
              <tr><td>F12</td><td>Toggle GTBikeVI speed override ON/OFF</td></tr>
              <tr><td>[</td><td>Cycle model (tribike, scorcher, erode, cruiser, bmx)</td></tr>
              <tr><td>]</td><td>Toggle autopilot (waypoint or road wander)</td></tr>
              <tr><td>\\</td><td>Toggle in-game HUD overlay</td></tr>
              <tr><td>F4</td><td>Open / close ViceMenu</td></tr>
              <tr><td>Insert</td><td>Hot-reload ViceHook plugins</td></tr>
            </tbody>
          </table>
          <div class="dialog-actions">
            <button type="button" class="primary" @click=${this.#closeHelp}>Close</button>
          </div>
        </dialog>
      </div>
    `;
  }
}

customElements.define('gtb-app', GtbApp);
