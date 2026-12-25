/**
 * Single source for sensor status tokens, quiet-dark HUD cues, presets, and aggregate health.
 */

/**
 * @typedef {import('./client.js').DeviceStatus} DeviceStatus
 * @typedef {import('./client.js').UiSnapshot} UiSnapshot
 * @typedef {import('./webbt.js').SensorKind} SensorKind
 * @typedef {import('./webbt.js').WebBtDeviceState} WebBtDeviceState
 */

/** @type {ReadonlyArray<{ index: number; id: 'full' | 'compact' | 'minimal' | 'off'; label: string }>} */
export const HUD_MODES = Object.freeze([
  { index: 0, id: 'full', label: 'Full' },
  { index: 1, id: 'compact', label: 'Comp' },
  { index: 2, id: 'minimal', label: 'Min' },
  { index: 3, id: 'off', label: 'Off' },
]);

/** @type {ReadonlyArray<{ watts: number; cadence: number; label: string }>} */
export const POWER_PRESETS = Object.freeze([
  { watts: 0, cadence: 0, label: 'Coast 0W' },
  { watts: 150, cadence: 82, label: '150W' },
  { watts: 250, cadence: 90, label: '250W' },
  { watts: 450, cadence: 105, label: 'Sprint 450W' },
]);

/** @type {ReadonlyArray<{ bpm: number; label: string }>} */
export const HR_PRESETS = Object.freeze([
  { bpm: 110, label: '110 BPM' },
  { bpm: 145, label: '145 BPM' },
  { bpm: 175, label: '175 BPM' },
]);

/** @type {ReadonlyArray<{ deg: number; label: string }>} */
export const STEER_PRESETS = Object.freeze([
  { deg: -18, label: 'Left -18°' },
  { deg: 0, label: 'Center 0°' },
  { deg: 18, label: 'Right +18°' },
]);

/** @type {ReadonlyArray<{ grade: number; label: string }>} */
export const GRADE_PRESETS = Object.freeze([
  { grade: -4, label: '-4%' },
  { grade: 0, label: '0%' },
  { grade: 5, label: '+5%' },
  { grade: 10, label: '+10%' },
]);

/** @param {SensorKind} sensor */
export function sensorShortLabel(sensor) {
  if (sensor === 'ftms') return 'FTMS';
  if (sensor === 'hrm') return 'HRM';
  return 'Sterzo';
}

/** @returns {WebBtDeviceState} */
export function idleBt() {
  return { status: 'idle', deviceName: null, canReconnect: false, error: null, notice: null };
}

/**
 * Borderless inline sensor source status token for `#settings`.
 * @param {DeviceStatus | undefined} status
 * @param {boolean} mocked
 */
export function formatSourceToken(status, mocked) {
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
export function formatHudSensorToken(status, mocked, sensorName, isHrm = false) {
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
export function formatSteeringModeToken(snap, mockSterzo) {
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

/**
 * @param {DeviceStatus | undefined} status
 * @param {string} deviceName
 */
export function isNativeDeviceConnected(status, deviceName) {
  return Boolean(
    status?.source === 'native' && status.connected && status.device_name === deviceName,
  );
}

/**
 * Quiet-dark aggregate sensor health LED on the Settings nav tab.
 * Nominal live sensors stay quiet dark (no dot); only errors, scanning, mock/override, or idle surface a dot.
 * @param {UiSnapshot | null} snap
 * @param {Record<SensorKind, WebBtDeviceState>} webbtStates
 * @param {boolean} desktopMode
 * @param {boolean} mockFtms
 * @param {boolean} mockHrm
 * @param {boolean} mockSterzo
 * @param {boolean} mockGradeOverride
 */
export function aggregateSensorHealth(
  snap,
  webbtStates,
  desktopMode,
  mockFtms,
  mockHrm,
  mockSterzo,
  mockGradeOverride,
) {
  const ftms = snap?.ftms_status;
  const hrm = snap?.hrm_status;
  const sterzo = snap?.sterzo_status;
  const scan = snap?.ble_scan;
  const hasError = Boolean(
    (!desktopMode &&
      (webbtStates.ftms.error || webbtStates.hrm.error || webbtStates.sterzo.error)) ||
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
 * Returns only unique, non-redundant metadata for a sensor row (empty when status token already says it).
 * @param {SensorKind} sensor
 * @param {DeviceStatus | undefined} status
 * @param {boolean} mocked
 * @param {string} mockNote
 * @param {boolean} desktopMode
 * @param {number | null} clientId
 */
export function sensorSubtitle(sensor, status, mocked, mockNote, desktopMode, clientId) {
  if (mocked) {
    return mockNote;
  }
  if (status?.source === 'webbt') {
    if (desktopMode) {
      return status.device_name?.trim() || '';
    }
    const ownerTag =
      clientId !== null && status.owner_client_id === clientId ? 'this tab' : 'another tab';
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
export function hrHudSubtitle(status, mocked) {
  if (mocked || status?.source === 'mock') return '';
  if (status?.source === 'native' || status?.source === 'webbt') {
    return status.device_name ?? '';
  }
  if (status?.source === 'ftms') {
    return status.device_name ? `Via ${status.device_name}` : 'Via FTMS';
  }
  return '';
}
