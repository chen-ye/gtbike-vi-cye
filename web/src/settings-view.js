/**
 * `<gtb-settings-view>`: Sensors deck, BLE scan tray, Remote Phone Access QR (memoized),
 * Game Plugin deploy card, Physics/Trainer, Preferences/Autosteer, and Advanced accordion.
 * Uses a `FieldDraftMap` (`Map<string, string>`) for in-progress edits — zero `querySelector()` in `render()`.
 */

import { LitElement, html, nothing } from 'lit';
import { encodeQr, qrToSvgPath } from './qr.js';
import {
  GRADE_PRESETS,
  HR_PRESETS,
  POWER_PRESETS,
  STEER_PRESETS,
  formatSourceToken,
  idleBt,
  isNativeDeviceConnected,
  sensorShortLabel,
  sensorSubtitle,
} from './sensor-tokens.js';
import {
  DEFAULT_BIKE_CATALOG,
  DEFAULT_FTP_W,
  KG_TO_LB,
  formatBikeFullName,
  formatBikeWeight,
  gradeClass,
  signed,
} from './telemetry-format.js';

/**
 * @typedef {import('./client.js').BridgeClient} BridgeClient
 * @typedef {import('./client.js').BleDiscoveredDevice} BleDiscoveredDevice
 * @typedef {import('./client.js').BleScanSnapshot} BleScanSnapshot
 * @typedef {import('./client.js').BikeCatalogEntry} BikeCatalogEntry
 * @typedef {import('./client.js').ControlPatch} ControlPatch
 * @typedef {import('./client.js').DeviceStatus} DeviceStatus
 * @typedef {import('./client.js').PluginStatus} PluginStatus
 * @typedef {import('./client.js').UiSnapshot} UiSnapshot
 * @typedef {import('./webbt.js').SensorKind} SensorKind
 * @typedef {import('./webbt.js').WebBtDeviceState} WebBtDeviceState
 * @typedef {import('./webbt.js').WebBtManager} WebBtManager
 */

/**
 * Render the shared PC in-game hotkeys table (also used by `<gtb-app>` modal dialog).
 * @param {UiSnapshot | null} snap
 */
export function renderHotkeyTable(snap) {
  const catalog =
    Array.isArray(snap?.bike_catalog) && snap.bike_catalog.length > 0
      ? snap.bike_catalog
      : DEFAULT_BIKE_CATALOG;
  const bikeNames = catalog.map((b) => formatBikeFullName(b.brand, b.name)).join(', ');
  return html`
    <table class="hotkey-table">
      <tbody>
        <tr><td><kbd>F11</kbd></td><td>Spawn selected bicycle &amp; mount</td></tr>
        <tr><td><kbd>F12</kbd></td><td>Toggle Bike Control (speed override ON/OFF)</td></tr>
        <tr><td><kbd>[</kbd></td><td>Cycle model (${bikeNames})</td></tr>
        <tr><td><kbd>]</kbd></td><td>Toggle autosteer (waypoint or road wander)</td></tr>
        <tr><td><kbd>\\</kbd></td><td>Cycle in-game HUD mode (Full / Compact / Minimal / Off)</td></tr>
        <tr><td><kbd>F4</kbd></td><td>Open / close ViceMenu</td></tr>
        <tr><td><kbd>Insert</kbd></td><td>Hot-reload ViceHook plugins</td></tr>
      </tbody>
    </table>
  `;
}

const PLUGIN_CUSTOM_DIR_VALUE = '__custom__';

export class GtbSettingsView extends LitElement {
  static properties = {
    client: { attribute: false },
    webbt: { attribute: false },
    snapshot: { attribute: false },
    webbtStates: { attribute: false },
    clientId: { attribute: false },
    isImperial: { type: Boolean },
    desktopMode: { type: Boolean },
    tunnelBusy: { state: true },
    tunnelError: { state: true },
    tunnelCopied: { state: true },
    pluginBusy: { state: true },
    pluginError: { state: true },
    pluginNotice: { state: true },
    pluginModsDirDraft: { state: true },
    pluginCustomMode: { state: true },
    pluginCardPickerOpen: { state: true },
    pluginAdvPickerOpen: { state: true },
    autostartBusy: { state: true },
    autostartError: { state: true },
  };

  /** @type {Map<string, string>} */
  #fieldDrafts = new Map();
  /** @type {Map<string, { value: number; until: number }>} */
  #localSliderOverrides = new Map();
  #pluginModsDirDirty = false;
  /** @type {number | null} */
  #tunnelCopyTimer = null;
  /** @type {string} */
  #qrCacheUrl = '';
  /** @type {{ path: string; viewSize: number }} */
  #qrCache = { path: '', viewSize: 0 };

  constructor() {
    super();
    /** @type {BridgeClient | null} */
    this.client = null;
    /** @type {WebBtManager | null} */
    this.webbt = null;
    /** @type {UiSnapshot | null} */
    this.snapshot = null;
    /** @type {Record<SensorKind, WebBtDeviceState>} */
    this.webbtStates = { ftms: idleBt(), hrm: idleBt(), sterzo: idleBt() };
    /** @type {number | null} */
    this.clientId = null;
    this.isImperial = false;
    this.desktopMode = false;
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
    this.pluginCustomMode = false;
    this.pluginCardPickerOpen = false;
    this.pluginAdvPickerOpen = false;
    this.autostartBusy = false;
    /** @type {string | null} */
    this.autostartError = null;
  }

  createRenderRoot() {
    return this;
  }

  disconnectedCallback() {
    if (this.#tunnelCopyTimer !== null) {
      window.clearTimeout(this.#tunnelCopyTimer);
      this.#tunnelCopyTimer = null;
    }
    super.disconnectedCallback();
  }

  /** @param {Map<string, unknown>} changed */
  willUpdate(changed) {
    if (changed.has('snapshot')) {
      const snap = this.snapshot;
      if (snap?.remote_tunnel?.state && snap.remote_tunnel.state !== 'error') {
        this.tunnelError = null;
      }
      if (!this.#pluginModsDirDirty && snap?.plugin_status) {
        const ps = snap.plugin_status;
        if (typeof ps.mods_dir === 'string' && ps.mods_dir.trim()) {
          this.pluginModsDirDraft = ps.mods_dir;
        } else {
          const candidates = this.#pluginCandidates(ps);
          this.pluginModsDirDraft = candidates[0] ?? '';
        }
      }
    }
  }

  /** @param {ControlPatch} patch */
  #patchControl(patch) {
    for (const key of Object.keys(patch)) {
      this.#localSliderOverrides.delete(key);
    }
    this.client?.sendPatch(patch);
  }

  /** @param {Event} event */
  #numValue(event) {
    return Number(/** @type {HTMLInputElement} */ (event.currentTarget).value);
  }

  /**
   * @param {string} field
   * @param {Event} event
   */
  #patchSlider(field, event) {
    const val = this.#numValue(event);
    this.#localSliderOverrides.set(field, { value: val, until: performance.now() + 250 });
    this.client?.sendPatch({ [field]: val });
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
   * Read draft value from `FieldDraftMap` if the user is actively editing, otherwise server value.
   * @param {string} field
   * @param {string} serverValue
   */
  #draftVal(field, serverValue) {
    const draft = this.#fieldDrafts.get(field);
    return draft !== undefined ? draft : serverValue;
  }

  /**
   * @param {string} field
   * @param {Event} ev
   */
  #trackDraft(field, ev) {
    const input = /** @type {HTMLInputElement} */ (ev.currentTarget);
    this.#fieldDrafts.set(field, input.value);
  }

  /**
   * @param {string} field
   * @param {number} serverValue
   * @param {Event} event
   * @param {number} [scaleToServer]
   */
  #commitNumber(field, serverValue, event, scaleToServer = 1) {
    this.#fieldDrafts.delete(field);
    const val = this.#numValue(event);
    if (Number.isFinite(val)) {
      const nextVal = val * scaleToServer;
      if (Math.abs(nextVal - serverValue) > 1e-4) {
        this.#patchControl({ [field]: nextVal });
      }
    }
  }

  /**
   * @param {string} field
   * @param {string} serverValue
   * @param {Event} event
   * @param {boolean} [allowEmpty]
   */
  #commitText(field, serverValue, event, allowEmpty = true) {
    this.#fieldDrafts.delete(field);
    const input = /** @type {HTMLInputElement} */ (event.currentTarget);
    const nextVal = input.value.trim();
    if (!allowEmpty && nextVal === '') {
      input.value = serverValue;
      return;
    }
    this.#patchControl({ [field]: nextVal });
  }

  /** @param {SensorKind} sensor */
  #pairSensor(sensor) {
    this.webbt?.pair(sensor, {
      onClaim: (s, claimed, deviceName) => this.client?.sendSensorClaim(s, claimed, deviceName),
    });
  }

  /** @param {SensorKind} sensor */
  #reconnectSensor(sensor) {
    this.webbt?.reconnect(sensor, {
      onClaim: (s, claimed, deviceName) => this.client?.sendSensorClaim(s, claimed, deviceName),
    });
  }

  /** @param {SensorKind} sensor */
  #disconnectSensor(sensor) {
    this.webbt?.disconnect(sensor);
  }

  /** @param {PluginStatus | undefined} ps @returns {string[]} */
  #pluginCandidates(ps) {
    if (!Array.isArray(ps?.candidates)) return [];
    /** @type {string[]} */
    const out = [];
    for (const c of ps.candidates) {
      const trimmed = typeof c === 'string' ? c.trim() : '';
      if (trimmed && !out.includes(trimmed)) out.push(trimmed);
    }
    return out;
  }

  /** @param {PluginStatus | undefined} ps @returns {string} */
  #resolvedPluginModsDir(ps) {
    const draft = this.pluginModsDirDraft.trim();
    if (this.pluginCustomMode) return draft;
    if (draft) return draft;
    if (typeof ps?.mods_dir === 'string' && ps.mods_dir.trim()) return ps.mods_dir.trim();
    return this.#pluginCandidates(ps)[0] ?? '';
  }

  async #installPlugin() {
    if (this.pluginBusy || !this.client) return;
    this.pluginBusy = true;
    this.pluginError = null;
    this.pluginNotice = null;
    const modsDir = this.#resolvedPluginModsDir(this.snapshot?.plugin_status);
    try {
      const res = await this.client.installPlugin(modsDir || undefined);
      if (res?.error) {
        this.pluginError = res.error;
        return;
      }
      const nextStatus = res?.plugin_status ?? null;
      if (this.snapshot && nextStatus) {
        this.dispatchEvent(
          new CustomEvent('gtb-plugin-status', {
            detail: nextStatus,
            bubbles: true,
            composed: true,
          }),
        );
      } else if (this.snapshot && res?.status) {
        const prev = this.snapshot.plugin_status ?? {
          embedded_available: true,
          status: res.status,
          vicehook_present: res.vicehook_present ?? false,
        };
        /** @type {PluginStatus} */
        const patched = {
          ...prev,
          status: res.status,
          ...(res.mods_dir !== undefined ? { mods_dir: res.mods_dir } : {}),
          ...(res.installed_path !== undefined ? { installed_path: res.installed_path } : {}),
          ...(res.vicehook_present !== undefined ? { vicehook_present: res.vicehook_present } : {}),
          ...(res.candidates !== undefined ? { candidates: res.candidates } : {}),
        };
        this.dispatchEvent(
          new CustomEvent('gtb-plugin-status', {
            detail: patched,
            bubbles: true,
            composed: true,
          }),
        );
      }
      const dest = res?.installed_path || nextStatus?.installed_path || modsDir;
      this.#pluginModsDirDirty = false;
      this.pluginCustomMode = false;
      this.pluginCardPickerOpen = false;
      this.pluginAdvPickerOpen = false;
      this.pluginNotice = dest ? `Installed to ${dest}` : 'Plugin installed.';
    } catch (err) {
      this.pluginError = err instanceof Error ? err.message : 'Plugin install failed.';
    } finally {
      this.pluginBusy = false;
    }
  }

  async #toggleTunnel() {
    if (this.tunnelBusy || !this.client) return;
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

  /** @param {UiSnapshot | null} snap @returns {ReadonlyArray<BikeCatalogEntry>} */
  #bikeCatalog(snap) {
    return Array.isArray(snap?.bike_catalog) && snap.bike_catalog.length > 0
      ? snap.bike_catalog
      : DEFAULT_BIKE_CATALOG;
  }

  /**
   * @param {SensorKind} sensor
   * @param {DeviceStatus | undefined} status
   */
  #renderHardwareActions(sensor, status) {
    const bt = this.webbtStates[sensor];
    const supported = this.webbt?.support.supported ?? false;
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
                    @click=${() => this.client?.sendBleScan('start', sensor)}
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
            @click=${() => this.client?.sendNativeDisconnect(sensor)}
          >
            Disconnect
          </button>
        </div>
      `;
    }

    if (status?.source === 'webbt') {
      if (this.desktopMode) {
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
                    @click=${() => this.client?.sendReleaseWebbt(sensor)}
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
    const showWebbt = !this.desktopMode;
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
                  @click=${() => this.client?.sendNativeAuto(sensor)}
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
                  @click=${() => this.client?.sendBleScan('start', sensor)}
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
                      @click=${() => this.client?.sendBleScan('stop')}
                    >
                      Stop
                    </button>
                  `
                : html`
                    <button
                      type="button"
                      class="keycap compact"
                      @click=${() => this.client?.sendBleScan('start', scan.filter)}
                    >
                      Rescan
                    </button>
                  `
            }
            <button
              type="button"
              class="keycap compact"
              data-testid="btn-clear-scan"
              @click=${() => this.client?.sendBleScan('clear')}
            >
              Clear
            </button>
          </div>
        </div>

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
                            const isConn = isNativeDeviceConnected(statusFor(svc), dev.name);
                            return html`
                              <button
                                type="button"
                                class="keycap compact"
                                data-testid="btn-connect-native-${svc}-${dev.id}"
                                ?disabled=${isConn}
                                @click=${() => this.client?.sendNativeConnect(svc, dev.id, dev.name)}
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

  /** @param {UiSnapshot | null} snap */
  #renderSensorsCard(snap) {
    const ctrl = snap?.control;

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
    const btSupport = this.webbt?.support ?? { supported: false, message: '' };
    const scan = snap?.ble_scan;
    const nativeAvailable = scan?.native_ble_available ?? true;

    const ftmsSubtitle = sensorSubtitle(
      'ftms',
      snap?.ftms_status,
      mockFtms,
      'Trainer held at 0% grade',
      this.desktopMode,
      this.clientId,
    );
    const hrmSubtitle = sensorSubtitle(
      'hrm',
      snap?.hrm_status,
      mockHrm,
      '',
      this.desktopMode,
      this.clientId,
    );
    const sterzoSubtitle = sensorSubtitle(
      'sterzo',
      snap?.sterzo_status,
      mockSterzo,
      '',
      this.desktopMode,
      this.clientId,
    );

    const mockWatts = this.#sliderVal('mock_watts', ctrl?.mock_watts ?? 0);
    const mockCadence = this.#sliderVal('mock_cadence', ctrl?.mock_cadence ?? 0);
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
                  this.desktopMode
                    ? 'Bridge native Windows BLE & simulator inputs'
                    : 'Bridge native BLE, browser Web Bluetooth & simulator inputs'
                }
              </span>
            </div>
            <div class="header-actions">
              <button
                type="button"
                class="keycap compact settings-scan-btn ${scan?.scanning ? 'is-selected' : ''}"
                data-testid="btn-scan-ble"
                ?disabled=${!nativeAvailable}
                @click=${() => this.client?.sendBleScan(scan?.scanning ? 'stop' : 'start', null)}
              >
                ${scan?.scanning ? 'Stop Scan' : 'Find Devices'}
              </button>
              <button
                type="button"
                class="keycap compact"
                data-testid="btn-live-all"
                @click=${() =>
                  this.#patchControl({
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
                  this.#patchControl({ mock_ftms: true, mock_hrm: true, mock_sterzo: true })}
              >
                Mock All
              </button>
            </div>
          </div>
          ${
            !this.desktopMode && !btSupport.supported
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
                    if (mockFtms) this.#patchControl({ mock_ftms: false });
                  }}
                >
                  Hardware
                </button>
                <button
                  type="button"
                  class="seg-btn tone-sky"
                  aria-pressed=${String(mockFtms)}
                  @click=${() => {
                    if (!mockFtms) this.#patchControl({ mock_ftms: true });
                  }}
                >
                  Mock
                </button>
              </div>
            </div>
          </div>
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
                                this.#patchControl({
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
                        @input=${(/** @type {Event} */ e) => this.#patchSlider('mock_cadence', e)}
                      />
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
                    if (mockHrm) this.#patchControl({ mock_hrm: false });
                  }}
                >
                  Hardware
                </button>
                <button
                  type="button"
                  class="seg-btn tone-sky"
                  aria-pressed=${String(mockHrm)}
                  @click=${() => {
                    if (!mockHrm) this.#patchControl({ mock_hrm: true });
                  }}
                >
                  Mock
                </button>
              </div>
            </div>
          </div>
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
                              @click=${() => this.#patchControl({ mock_hr: p.bpm })}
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
                    if (mockSterzo) this.#patchControl({ mock_sterzo: false });
                  }}
                >
                  Hardware
                </button>
                <button
                  type="button"
                  class="seg-btn tone-sky"
                  aria-pressed=${String(mockSterzo)}
                  @click=${() => {
                    if (!mockSterzo) this.#patchControl({ mock_sterzo: true });
                  }}
                >
                  Mock
                </button>
              </div>
            </div>
          </div>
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
                        @input=${(/** @type {Event} */ e) => this.#patchSlider('mock_steer_deg', e)}
                      />
                      <div class="preset-row">
                        ${STEER_PRESETS.map((p) => {
                          const active = Math.abs(mockSteer - p.deg) < 0.25;
                          return html`
                            <button
                              type="button"
                              class="keycap compact ${active ? 'is-selected' : ''}"
                              aria-pressed=${String(active)}
                              @click=${() => this.#patchControl({ mock_steer_deg: p.deg })}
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
                            @click=${() => this.#patchControl({ steer_mode: 'native' })}
                          >
                            Direct
                          </button>
                          <button
                            type="button"
                            class="seg-btn"
                            aria-pressed=${String(steerMode === 'pipe')}
                            @click=${() => this.#patchControl({ steer_mode: 'pipe' })}
                          >
                            Pipe
                          </button>
                          <button
                            type="button"
                            class="seg-btn"
                            aria-pressed=${String(steerMode === 'both')}
                            @click=${() => this.#patchControl({ steer_mode: 'both' })}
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
                            @click=${() => this.#patchControl({ invert_steer: false })}
                          >
                            Normal
                          </button>
                          <button
                            type="button"
                            class="seg-btn"
                            aria-pressed=${String(invertSteer)}
                            @click=${() => this.#patchControl({ invert_steer: true })}
                          >
                            Invert
                          </button>
                        </div>
                      </div>

                      <button
                        type="button"
                        class="keycap compact"
                        @click=${() => this.client?.sendAction('zero_sterzo')}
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
                          @input=${(/** @type {Event} */ e) => this.#patchSlider('steer_scale', e)}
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
                    if (mockGradeOverride) this.#patchControl({ mock_grade_override: false });
                  }}
                >
                  Live
                </button>
                <button
                  type="button"
                  class="seg-btn tone-amber"
                  aria-pressed=${String(mockGradeOverride)}
                  @click=${() => {
                    if (!mockGradeOverride) this.#patchControl({ mock_grade_override: true });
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
                        @input=${(/** @type {Event} */ e) => this.#patchSlider('mock_grade_pct', e)}
                      />
                      <div class="preset-row">
                        ${GRADE_PRESETS.map((p) => {
                          const active = Math.abs(mockGrade - p.grade) < 0.25;
                          return html`
                            <button
                              type="button"
                              class="keycap compact ${active ? 'is-selected' : ''}"
                              aria-pressed=${String(active)}
                              @click=${() => this.#patchControl({ mock_grade_pct: p.grade })}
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

  /** @param {boolean} enabled */
  async #setAutostart(enabled) {
    if (this.autostartBusy || !this.client) return;
    const current = Boolean(this.snapshot?.autostart_enabled);
    if (current === enabled) return;
    this.autostartBusy = true;
    this.autostartError = null;
    try {
      const res = await this.client.setAutostart(enabled);
      if (this.snapshot) {
        this.dispatchEvent(
          new CustomEvent('gtb-autostart-status', {
            detail: res,
            bubbles: true,
            composed: true,
          }),
        );
      }
    } catch (err) {
      this.autostartError =
        err instanceof Error ? err.message : 'Failed to update launch-at-login setting.';
    } finally {
      this.autostartBusy = false;
    }
  }

  /**
   * Render a compact `<select>` of detected mods folders + "Custom path…" text input.
   * @param {PluginStatus | undefined} ps
   * @param {{ idPrefix: string; testIdPrefix: string; showVicehookNote?: boolean }} opts
   */
  #renderPluginFolderPicker(ps, opts) {
    const candidates = this.#pluginCandidates(ps);
    const draft = this.pluginModsDirDraft;
    const isCustom =
      this.pluginCustomMode ||
      candidates.length === 0 ||
      (draft.trim().length > 0 && !candidates.includes(draft));
    const selectVal = isCustom
      ? PLUGIN_CUSTOM_DIR_VALUE
      : candidates.includes(draft)
        ? draft
        : (candidates[0] ?? PLUGIN_CUSTOM_DIR_VALUE);
    const vicehookMissing = opts.showVicehookNote && ps?.vicehook_present === false;
    const showNote = Boolean(
      opts.showVicehookNote && (vicehookMissing || this.#pluginModsDirDirty),
    );
    const warningId = `${opts.idPrefix}-vicehook-warning`;

    return html`
      <div class="plugin-folder-picker">
        <select
          id="${opts.idPrefix}-mods-select"
          class="plugin-mods-select"
          data-testid="${opts.testIdPrefix}select-plugin-mods-dir"
          aria-label="GTA VI mods folder"
          .value=${selectVal}
          @change=${(/** @type {Event} */ e) => {
            const val = /** @type {HTMLSelectElement} */ (e.currentTarget).value;
            this.#pluginModsDirDirty = true;
            if (val === PLUGIN_CUSTOM_DIR_VALUE) {
              this.pluginCustomMode = true;
            } else {
              this.pluginCustomMode = false;
              this.pluginModsDirDraft = val;
            }
          }}
        >
          ${candidates.map(
            (dir) => html`<option value=${dir} ?selected=${selectVal === dir}>${dir}</option>`,
          )}
          <option
            value=${PLUGIN_CUSTOM_DIR_VALUE}
            ?selected=${selectVal === PLUGIN_CUSTOM_DIR_VALUE}
          >
            Custom path…
          </option>
        </select>
        ${
          isCustom
            ? html`
                <input
                  id="${opts.idPrefix}-mods-dir"
                  type="text"
                  class="plugin-mods-input"
                  data-testid="${opts.testIdPrefix}input-plugin-mods-dir"
                  placeholder="Path to GTA VI mods folder"
                  aria-describedby=${showNote ? warningId : nothing}
                  .value=${draft}
                  @input=${(/** @type {Event} */ e) => {
                    this.#pluginModsDirDirty = true;
                    this.pluginCustomMode = true;
                    this.pluginModsDirDraft = /** @type {HTMLInputElement} */ (
                      e.currentTarget
                    ).value;
                  }}
                />
              `
            : null
        }
        ${
          showNote
            ? html`<p
                id=${warningId}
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
    `;
  }

  /** @param {UiSnapshot | null} snap */
  #renderPluginDeployCard(snap) {
    const ps = snap?.plugin_status;
    const embedded = ps?.embedded_available === true;
    const status = ps?.status;
    const candidates = this.#pluginCandidates(ps);
    const hasMultipleCandidates = candidates.length > 1;
    const needsAction = Boolean(
      embedded && (status === 'missing' || status === 'outdated' || status === 'disabled'),
    );
    const showMultiFolderCard = Boolean(embedded && hasMultipleCandidates);

    if (!needsAction && !showMultiFolderCard) {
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

    const isOutdated = status === 'outdated';
    const isDisabled = status === 'disabled';
    const isUpToDate = status === 'up_to_date';
    const tokenLabel = isDisabled
      ? 'DISABLED'
      : isOutdated
        ? 'UPDATE AVAILABLE'
        : isUpToDate
          ? 'UP TO DATE'
          : 'NOT INSTALLED';
    const tokenTone = isDisabled ? 'is-nominal' : isUpToDate ? 'is-ok' : 'is-warn';
    const btnLabel = this.pluginBusy
      ? 'Installing…'
      : isOutdated
        ? 'Update Plugin'
        : isUpToDate
          ? 'Install'
          : 'Install Plugin';
    const btnPrimary = !isDisabled && !isUpToDate;
    const subText = isDisabled
      ? 'GTBikeVI.asi is installed in a disabled state.'
      : isOutdated
        ? 'A newer embedded GTBikeVI.asi build is available for GTA VI.'
        : isUpToDate
          ? 'Multiple GTA VI mods folders detected. Choose where to install GTBikeVI.asi.'
          : 'Deploy the embedded GTBikeVI.asi plugin into your GTA VI mods folder.';

    const showPicker = hasMultipleCandidates || this.pluginCardPickerOpen;
    const showDirectInput = !showPicker && !isDisabled && !isUpToDate;
    const showChangeToggle = !hasMultipleCandidates && (isDisabled || candidates.length === 1);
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
              <span class="status-token ${tokenTone}" data-testid="plugin-status-token">
                ${tokenLabel}
              </span>
            </div>
            <span class="panel-sub">${subText}</span>
          </div>
        </div>

        ${
          isDisabled
            ? html`<p class="control-caption plugin-disabled-note" data-testid="plugin-disabled-note">
                GTBikeVI.asi is disabled (<code>.off</code> / <code>.disabled</code>) in your launcher.
              </p>`
            : null
        }

        ${
          showPicker
            ? html`
                <div class="control-row">
                  <div class="plugin-folder-label-row">
                    <label for="plugin-mods-select">Mods Folder</label>
                    ${
                      !hasMultipleCandidates
                        ? html`
                            <button
                              type="button"
                              class="plugin-change-toggle"
                              data-testid="btn-change-plugin-folder"
                              @click=${() => {
                                this.pluginCardPickerOpen = false;
                                this.pluginCustomMode = false;
                              }}
                            >
                              Cancel
                            </button>
                          `
                        : null
                    }
                  </div>
                  ${this.#renderPluginFolderPicker(ps, {
                    idPrefix: 'plugin',
                    testIdPrefix: '',
                    showVicehookNote: !isUpToDate,
                  })}
                </div>
              `
            : showDirectInput
              ? html`
                  <div class="control-row">
                    <div class="plugin-folder-label-row">
                      <label for="plugin-mods-dir">Mods Folder</label>
                      ${
                        showChangeToggle
                          ? html`
                              <button
                                type="button"
                                class="plugin-change-toggle"
                                data-testid="btn-change-plugin-folder"
                                @click=${() => {
                                  this.pluginCardPickerOpen = true;
                                }}
                              >
                                Change folder
                              </button>
                            `
                          : null
                      }
                    </div>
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
                        this.pluginModsDirDraft = /** @type {HTMLInputElement} */ (
                          e.currentTarget
                        ).value;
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
                `
              : null
        }

        ${
          this.pluginNotice && showMultiFolderCard
            ? html`<p class="sensor-notice" role="status" data-testid="plugin-deploy-notice">
                ${this.pluginNotice}
              </p>`
            : null
        }

        <div class="plugin-deploy-actions">
          <button
            type="button"
            class="keycap ${btnPrimary ? 'primary' : ''} settings-plugin-btn"
            data-testid="btn-install-plugin"
            ?disabled=${this.pluginBusy}
            @click=${() => void this.#installPlugin()}
          >
            ${btnLabel}
          </button>
          ${
            !showPicker && !showDirectInput && showChangeToggle
              ? html`
                  <button
                    type="button"
                    class="keycap compact"
                    data-testid="btn-change-plugin-folder"
                    @click=${() => {
                      this.pluginCardPickerOpen = true;
                    }}
                  >
                    Change folder
                  </button>
                `
              : null
          }
        </div>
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
                    class="keycap primary remote-copy-btn"
                    data-testid="btn-copy-tunnel-url"
                    @click=${() => this.#copyTunnelUrl(connectUrl)}
                  >
                    ${this.tunnelCopied ? 'Copied' : 'Copy Link'}
                  </button>
                  <button
                    type="button"
                    class="keycap danger remote-toggle-btn"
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
                    class="keycap primary remote-toggle-btn"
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

  /** @param {UiSnapshot | null} snap */
  #renderSettingsToastStack(snap) {
    /** @type {Array<{ id: string; tone: 'ok' | 'err' | 'info'; text: string; testId?: string; onDismiss?: () => void }>} */
    const toasts = [];
    const scanError = snap?.ble_scan?.error;
    if (scanError) {
      toasts.push({ id: 'ble-scan-err', tone: 'err', text: scanError });
    }
    if (!this.desktopMode) {
      /** @type {ReadonlyArray<{ key: SensorKind; label: string }>} */
      const sensors = [
        { key: 'ftms', label: 'FTMS' },
        { key: 'hrm', label: 'HRM' },
        { key: 'sterzo', label: 'Sterzo' },
      ];
      for (const s of sensors) {
        const bt = this.webbtStates[s.key];
        if (bt.error) {
          toasts.push({
            id: `${s.key}-err`,
            tone: 'err',
            text: `${s.label}: ${bt.error}`,
          });
        }
        if (bt.notice) {
          toasts.push({
            id: `${s.key}-notice`,
            tone: 'info',
            text: bt.notice,
            testId: `notice-${s.key}`,
          });
        }
      }
    }
    const tunnelErr =
      this.tunnelError ??
      (snap?.remote_tunnel?.state === 'error'
        ? (snap.remote_tunnel.error ?? 'Quick tunnel error.')
        : null);
    if (tunnelErr) {
      toasts.push({
        id: 'tunnel-err',
        tone: 'err',
        text: tunnelErr,
        testId: 'remote-tunnel-error',
        ...(this.tunnelError
          ? {
              onDismiss: () => {
                this.tunnelError = null;
              },
            }
          : {}),
      });
    }
    const ps = snap?.plugin_status;
    const hasMultipleCandidates = this.#pluginCandidates(ps).length > 1;
    const pluginNeedsAction = Boolean(
      ps?.embedded_available === true &&
        (ps.status === 'missing' || ps.status === 'outdated' || ps.status === 'disabled'),
    );
    const cardShowsNotice = Boolean(
      this.pluginNotice && (!pluginNeedsAction || hasMultipleCandidates),
    );
    if (this.pluginError) {
      toasts.push({
        id: 'plugin-err',
        tone: 'err',
        text: this.pluginError,
        testId: 'plugin-deploy-error',
        onDismiss: () => {
          this.pluginError = null;
        },
      });
    }
    if (this.pluginNotice && !cardShowsNotice) {
      toasts.push({
        id: 'plugin-notice',
        tone: 'ok',
        text: this.pluginNotice,
        testId: 'plugin-deploy-notice',
        onDismiss: () => {
          this.pluginNotice = null;
        },
      });
    }
    if (this.autostartError) {
      toasts.push({
        id: 'autostart-err',
        tone: 'err',
        text: this.autostartError,
        testId: 'autostart-error',
        onDismiss: () => {
          this.autostartError = null;
        },
      });
    }
    if (toasts.length === 0) return null;
    return html`
      <div class="settings-toast-stack" aria-live="polite">
        ${toasts.map(
          (t) => html`
            <div
              class="settings-toast is-${t.tone}"
              role=${t.tone === 'err' ? 'alert' : 'status'}
              data-testid=${t.testId ?? nothing}
            >
              <span class="settings-toast-text">${t.text}</span>
              ${
                t.onDismiss
                  ? html`
                      <button
                        type="button"
                        class="toast-close-btn"
                        aria-label="Dismiss message"
                        @click=${t.onDismiss}
                      >
                        ×
                      </button>
                    `
                  : null
              }
            </div>
          `,
        )}
      </div>
    `;
  }

  render() {
    const snap = this.snapshot;
    const isImperial = this.isImperial;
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
    const equipCyclingKit = Boolean(ctrl?.equip_cycling_kit);
    const autostartSupported = snap?.autostart_supported === true;
    const autostartEnabled = Boolean(snap?.autostart_enabled);
    const trainerFilter = ctrl?.trainer_filter ?? '';
    const hrmFilter = ctrl?.hrm_filter ?? '';
    const sterzoFilter = ctrl?.sterzo_filter ?? '';
    const outDir = ctrl?.out_dir ?? '';
    const minDistanceM = ctrl?.min_distance_m ?? 0;
    const webAddr = ctrl?.web_addr ?? '';
    const webClients = snap?.web_clients ?? 0;
    const mockBrake = this.#sliderVal('mock_brake', ctrl?.mock_brake ?? 0);

    return html`
      <div class="subpage-stack">
        <h1 class="view-heading">Settings</h1>
        <div class="settings-layout">
          <div class="settings-main-stack">
            ${this.#renderSensorsCard(snap)}
            ${this.#renderRemoteAccessCard(snap)}
            ${
              autostartSupported
                ? html`
                    <section
                      class="panel"
                      aria-label="Desktop app settings"
                      data-testid="settings-desktop-app"
                    >
                      <div class="panel-header">
                        <div class="panel-title-group">
                          <h2>Desktop App</h2>
                          <span class="panel-sub">Windows tray &amp; startup behavior</span>
                        </div>
                      </div>
                      <div class="control-row">
                        <span class="control-label" id="lbl-autostart">Start at Windows Login</span>
                        <div
                          class="seg-control is-full"
                          role="group"
                          aria-labelledby="lbl-autostart"
                          data-testid="toggle-autostart"
                        >
                          <button
                            type="button"
                            class="seg-btn"
                            ?disabled=${this.autostartBusy}
                            aria-pressed=${String(!autostartEnabled)}
                            @click=${() => void this.#setAutostart(false)}
                          >
                            Off
                          </button>
                          <button
                            type="button"
                            class="seg-btn tone-sky"
                            ?disabled=${this.autostartBusy}
                            aria-pressed=${String(autostartEnabled)}
                            @click=${() => void this.#setAutostart(true)}
                          >
                            On
                          </button>
                        </div>
                        <p class="control-caption">
                          Launch GTBikeVI minimized in the system tray at login.
                        </p>
                      </div>
                    </section>
                  `
                : null
            }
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
                    .value=${this.#draftVal('rider_weight_kg', String(riderDisplayWeight))}
                    @input=${(/** @type {Event} */ e) => this.#trackDraft('rider_weight_kg', e)}
                    @blur=${() => {
                      this.#fieldDrafts.delete('rider_weight_kg');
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
                    .value=${this.#draftVal('ftp_w', String(ftpW))}
                    @input=${(/** @type {Event} */ e) => this.#trackDraft('ftp_w', e)}
                    @blur=${() => {
                      this.#fieldDrafts.delete('ftp_w');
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
                  <span class="panel-sub">Display units, autosteer, and rider kit</span>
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
                    @click=${() => this.#patchControl({ units: 'metric' })}
                  >
                    Metric
                  </button>
                  <button
                    type="button"
                    class="seg-btn"
                    aria-pressed=${String(isImperial)}
                    @click=${() => this.#patchControl({ units: 'imperial' })}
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
                    @click=${() => this.#patchControl({ autopilot_mode: 'native_ai' })}
                  >
                    Native AI
                  </button>
                  <button
                    type="button"
                    class="seg-btn"
                    aria-pressed=${String(autosteerMode === 'road_follower')}
                    @click=${() => this.#patchControl({ autopilot_mode: 'road_follower' })}
                  >
                    Road Follower
                  </button>
                </div>
                <p class="control-caption">
                  Native AI follows GTA road paths &amp; waypoints; Road Follower applies steer bias directly.
                </p>
              </div>

              <div class="control-row">
                <span class="control-label" id="lbl-cycling-kit">Equip Cycling Kit</span>
                <div
                  class="seg-control is-full"
                  role="group"
                  aria-labelledby="lbl-cycling-kit"
                  data-testid="toggle-cycling-kit"
                >
                  <button
                    type="button"
                    class="seg-btn"
                    aria-pressed=${String(!equipCyclingKit)}
                    @click=${() => this.#patchControl({ equip_cycling_kit: false })}
                  >
                    Off
                  </button>
                  <button
                    type="button"
                    class="seg-btn tone-sky"
                    aria-pressed=${String(equipCyclingKit)}
                    @click=${() => this.#patchControl({ equip_cycling_kit: true })}
                  >
                    On
                  </button>
                </div>
                <p class="control-caption">
                  Equip cycling helmet and kit when mounting a bike; restores your outfit on dismount.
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
                  .value=${this.#draftVal(
                    'bike_weight_override_kg',
                    bikeOverrideDisplay !== null ? String(bikeOverrideDisplay) : '',
                  )}
                  @input=${(/** @type {Event} */ e) =>
                    this.#trackDraft('bike_weight_override_kg', e)}
                  @blur=${() => {
                    this.#fieldDrafts.delete('bike_weight_override_kg');
                  }}
                  @change=${(/** @type {Event} */ e) => {
                    this.#fieldDrafts.delete('bike_weight_override_kg');
                    const input = /** @type {HTMLInputElement} */ (e.currentTarget);
                    const raw = input.value.trim();
                    if (raw === '') {
                      this.#patchControl({ bike_weight_override_kg: null });
                      return;
                    }
                    const val = Number(raw);
                    if (!Number.isFinite(val)) return;
                    if (val <= 0) {
                      this.#patchControl({ bike_weight_override_kg: null });
                      return;
                    }
                    const nextKg = isImperial ? val / KG_TO_LB : val;
                    this.#patchControl({ bike_weight_override_kg: Number(nextKg.toFixed(2)) });
                  }}
                />
              </div>
            </div>

            <div class="settings-advanced-group">
              <div class="settings-advanced-head">
                <h3>Manual Brake Override</h3>
                <p class="control-caption">
                  Manual braking override for testing deceleration (independent of FTMS mode).
                </p>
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
                    .value=${this.#draftVal('trainer_filter', trainerFilter)}
                    @input=${(/** @type {Event} */ e) => this.#trackDraft('trainer_filter', e)}
                    @blur=${() => {
                      this.#fieldDrafts.delete('trainer_filter');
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
                    .value=${this.#draftVal('hrm_filter', hrmFilter)}
                    @input=${(/** @type {Event} */ e) => this.#trackDraft('hrm_filter', e)}
                    @blur=${() => {
                      this.#fieldDrafts.delete('hrm_filter');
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
                    .value=${this.#draftVal('sterzo_filter', sterzoFilter)}
                    @input=${(/** @type {Event} */ e) => this.#trackDraft('sterzo_filter', e)}
                    @blur=${() => {
                      this.#fieldDrafts.delete('sterzo_filter');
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
                    .value=${this.#draftVal('out_dir', outDir)}
                    @input=${(/** @type {Event} */ e) => this.#trackDraft('out_dir', e)}
                    @blur=${() => {
                      this.#fieldDrafts.delete('out_dir');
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
                    .value=${this.#draftVal('min_distance_m', String(minDistanceM))}
                    @input=${(/** @type {Event} */ e) => this.#trackDraft('min_distance_m', e)}
                    @blur=${() => {
                      this.#fieldDrafts.delete('min_distance_m');
                    }}
                    @change=${(/** @type {Event} */ e) => {
                      this.#fieldDrafts.delete('min_distance_m');
                      const val = this.#numValue(e);
                      if (Number.isFinite(val)) {
                        const clamped = Math.max(0, val);
                        if (Math.abs(clamped - minDistanceM) > 1e-4) {
                          this.#patchControl({ min_distance_m: clamped });
                        }
                      }
                    }}
                  />
                </div>
              </div>
            </div>

            ${
              snap?.plugin_status?.embedded_available === true
                ? html`
                    <div class="settings-advanced-group" data-testid="adv-plugin-folder-group">
                      <h3>Game Plugin Folder</h3>
                      <div class="settings-plugin-adv-row">
                        <span class="settings-plugin-adv-path" data-testid="adv-plugin-mods-path">
                          ${snap.plugin_status.mods_dir || 'Not detected'}
                        </span>
                        <button
                          type="button"
                          class="keycap compact"
                          data-testid="btn-adv-change-plugin-folder"
                          @click=${() => {
                            this.pluginAdvPickerOpen = !this.pluginAdvPickerOpen;
                            if (!this.pluginAdvPickerOpen) {
                              this.pluginCustomMode = false;
                            }
                          }}
                        >
                          ${this.pluginAdvPickerOpen ? 'Cancel' : 'Change folder'}
                        </button>
                      </div>
                      ${
                        this.pluginAdvPickerOpen
                          ? html`
                              <div class="settings-plugin-adv-picker">
                                ${this.#renderPluginFolderPicker(snap.plugin_status, {
                                  idPrefix: 'adv-plugin',
                                  testIdPrefix: 'adv-',
                                })}
                                <div class="plugin-deploy-actions">
                                  <button
                                    type="button"
                                    class="keycap compact primary"
                                    data-testid="btn-adv-install-plugin"
                                    ?disabled=${this.pluginBusy}
                                    @click=${() => void this.#installPlugin()}
                                  >
                                    ${this.pluginBusy ? 'Installing…' : 'Install'}
                                  </button>
                                </div>
                              </div>
                            `
                          : null
                      }
                    </div>
                  `
                : null
            }

            <div class="settings-advanced-group">
              <h3>Bridge Server</h3>
              <div class="control-row">
                <label for="adv-web-addr">Web Bind Address</label>
                <input
                  id="adv-web-addr"
                  type="text"
                  data-testid="input-web-addr"
                  .value=${this.#draftVal('web_addr', webAddr)}
                  @input=${(/** @type {Event} */ e) => this.#trackDraft('web_addr', e)}
                  @blur=${() => {
                    this.#fieldDrafts.delete('web_addr');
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
          ${renderHotkeyTable(snap)}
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
        ${this.#renderSettingsToastStack(snap)}
      </div>
    `;
  }
}

customElements.define('gtb-settings-view', GtbSettingsView);
