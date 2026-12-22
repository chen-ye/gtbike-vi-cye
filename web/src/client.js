/**
 * @typedef {Object} ControlState
 * @property {boolean} mock_enabled
 * @property {boolean} mock_ftms
 * @property {boolean} mock_hrm
 * @property {boolean} mock_sterzo
 * @property {number} mock_watts
 * @property {number} mock_cadence
 * @property {number} mock_hr
 * @property {number} mock_steer_deg
 * @property {number} mock_brake
 * @property {boolean} mock_grade_override
 * @property {number} mock_grade_pct
 * @property {number} rider_weight_kg
 * @property {number} bike_weight_kg
 * @property {number} trainer_difficulty_pct
 * @property {number} slope_scale
 * @property {'native' | 'pipe' | 'both'} steer_mode
 * @property {boolean} invert_steer
 * @property {number} steer_deadband_deg
 * @property {number} steer_scale
 * @property {'road_follower' | 'native_ai'} autopilot_mode
 * @property {'metric' | 'imperial'} units
 */

/**
 * @typedef {Partial<ControlState>} ControlPatch
 */

/**
 * @typedef {'mock' | 'webbt' | 'native' | 'ftms' | 'none'} SensorSource
 */

/**
 * @typedef {Object} DeviceStatus
 * @property {SensorSource} source
 * @property {boolean} connected
 * @property {string | null} device_name
 * @property {boolean} native_scanning
 * @property {number | null} owner_client_id
 * @property {'auto' | 'pinned' | 'disconnected'} native_target
 * @property {string | null} pinned_device_name
 */

/**
 * @typedef {Object} BleDiscoveredDevice
 * @property {string} id
 * @property {string} address
 * @property {string} name
 * @property {number | null} rssi
 * @property {Array<'ftms' | 'hrm' | 'sterzo'>} services
 */

/**
 * @typedef {Object} BleScanSnapshot
 * @property {boolean} scanning
 * @property {'ftms' | 'hrm' | 'sterzo' | null} filter
 * @property {BleDiscoveredDevice[]} devices
 * @property {string | null} error
 * @property {boolean} native_ble_available
 */

/**
 * @typedef {Object} SimTargetSnapshot
 * @property {number} wind_mps
 * @property {number} grade_pct
 * @property {number} crr
 * @property {number} cw
 */

/**
 * @typedef {Object} UiSnapshot
 * @property {string} game_state
 * @property {boolean} on_bike
 * @property {boolean} in_air
 * @property {boolean} override_enabled
 * @property {boolean} autopilot
 * @property {boolean} show_hud
 * @property {string} bike_model
 * @property {number} bike_index
 * @property {boolean} pipe_connected
 * @property {boolean} trainer_connected
 * @property {boolean} sterzo_connected
 * @property {boolean} hr_connected
 * @property {DeviceStatus} ftms_status
 * @property {DeviceStatus} hrm_status
 * @property {DeviceStatus} sterzo_status
 * @property {SimTargetSnapshot} sim_target
 * @property {number} web_clients
 * @property {BleScanSnapshot} ble_scan
 * @property {boolean} recording
 * @property {number} power_w
 * @property {number} cadence_rpm
 * @property {number} heart_rate_bpm
 * @property {number} target_speed_kmh
 * @property {number} actual_speed_kmh
 * @property {number} raw_grade_pct
 * @property {number} trainer_grade_pct
 * @property {number} steer_angle_deg
 * @property {number} steer_norm
 * @property {number} distance_m
 * @property {number} elapsed_s
 * @property {number} trackpoints
 * @property {string | null} last_saved_gpx
 * @property {ControlState} control
 */

/**
 * @typedef {'save_gpx' | 'reset_ride' | 'zero_sterzo' | 'spawn_bike' | 'cycle_bike' | 'select_bike' | 'toggle_override' | 'toggle_autopilot' | 'toggle_hud'} BridgeAction
 */

export class BridgeClient extends EventTarget {
  /** @type {WebSocket | null} */
  #ws = null;
  #retryMs = 400;
  #closed = false;
  /** @type {number | null} */
  #timer = null;
  /** @type {number | null} */
  clientId = null;

  connect() {
    this.#closed = false;
    this.#openSocket();
  }

  disconnect() {
    this.#closed = true;
    if (this.#timer !== null) {
      window.clearTimeout(this.#timer);
      this.#timer = null;
    }
    this.#ws?.close();
    this.#ws = null;
  }

  /** @param {ControlPatch} patch */
  sendPatch(patch) {
    if (this.#ws?.readyState === WebSocket.OPEN) {
      this.#ws.send(JSON.stringify({ type: 'patch', patch }));
    } else {
      fetch('/api/control', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify(patch),
      }).catch(() => {});
    }
  }

  /**
   * @param {BridgeAction} action
   * @param {number} [arg]
   */
  sendAction(action, arg = 0) {
    if (this.#ws?.readyState === WebSocket.OPEN) {
      this.#ws.send(JSON.stringify({ type: 'action', action, arg }));
    } else {
      fetch('/api/action', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ action, arg }),
      }).catch(() => {});
    }
  }

  /**
   * Synchronously claim/release a sensor over WebSocket so native BLE drops it immediately.
   * @param {'ftms' | 'hrm' | 'sterzo'} sensor
   * @param {boolean} claimed
   * @param {string | null} [deviceName]
   */
  sendSensorClaim(sensor, claimed, deviceName = null) {
    if (this.#ws?.readyState === WebSocket.OPEN) {
      this.#ws.send(
        JSON.stringify({
          type: 'sensor_claim',
          sensor,
          claimed,
          ...(deviceName ? { device_name: deviceName } : {}),
        }),
      );
    }
  }

  /**
   * @param {import('./webbt.js').WebBtReadingPayload} payload
   */
  sendSensorReading(payload) {
    if (this.#ws?.readyState === WebSocket.OPEN) {
      this.#ws.send(
        JSON.stringify({
          type: 'sensor_reading',
          ...payload,
        }),
      );
    }
  }

  /**
   * @param {'start' | 'stop' | 'clear'} action
   * @param {'ftms' | 'hrm' | 'sterzo' | null} [filter]
   */
  sendBleScan(action, filter = null) {
    if (this.#ws?.readyState === WebSocket.OPEN) {
      this.#ws.send(
        JSON.stringify({
          type: 'ble_scan',
          action,
          filter,
        }),
      );
    }
  }

  /**
   * @param {'ftms' | 'hrm' | 'sterzo'} sensor
   * @param {string} deviceId
   * @param {string} deviceName
   */
  sendNativeConnect(sensor, deviceId, deviceName) {
    if (this.#ws?.readyState === WebSocket.OPEN) {
      this.#ws.send(
        JSON.stringify({
          type: 'native_connect',
          sensor,
          device_id: deviceId,
          device_name: deviceName,
        }),
      );
    }
  }

  /** @param {'ftms' | 'hrm' | 'sterzo'} sensor */
  sendNativeDisconnect(sensor) {
    if (this.#ws?.readyState === WebSocket.OPEN) {
      this.#ws.send(JSON.stringify({ type: 'native_disconnect', sensor }));
    }
  }

  /** @param {'ftms' | 'hrm' | 'sterzo'} sensor */
  sendNativeAuto(sensor) {
    if (this.#ws?.readyState === WebSocket.OPEN) {
      this.#ws.send(JSON.stringify({ type: 'native_auto', sensor }));
    }
  }

  /** @param {'ftms' | 'hrm' | 'sterzo'} sensor */
  sendReleaseWebbt(sensor) {
    if (this.#ws?.readyState === WebSocket.OPEN) {
      this.#ws.send(JSON.stringify({ type: 'release_webbt', sensor }));
    }
  }

  #openSocket() {
    const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
    const ws = new WebSocket(`${proto}//${location.host}/ws`);
    this.#ws = ws;

    ws.addEventListener('open', () => {
      this.#retryMs = 400;
      this.dispatchEvent(new CustomEvent('status', { detail: true }));
    });

    ws.addEventListener('message', (event) => {
      try {
        const parsed = JSON.parse(String(event.data));
        if (parsed?.type === 'welcome' && typeof parsed.client_id === 'number') {
          this.clientId = parsed.client_id;
          this.dispatchEvent(new CustomEvent('welcome', { detail: parsed.client_id }));
        } else if (parsed?.type === 'sensor_released') {
          this.dispatchEvent(
            new CustomEvent('sensor_released', {
              detail: { sensor: parsed.sensor, reason: String(parsed.reason ?? '') },
            }),
          );
        } else {
          this.dispatchEvent(
            new CustomEvent('snapshot', { detail: /** @type {UiSnapshot} */ (parsed) }),
          );
        }
      } catch {
        // Ignore malformed messages.
      }
    });

    ws.addEventListener('close', () => {
      this.clientId = null;
      this.dispatchEvent(new CustomEvent('status', { detail: false }));
      if (!this.#closed) {
        const wait = this.#retryMs;
        this.#retryMs = Math.min(this.#retryMs * 1.5, 4000);
        this.#timer = window.setTimeout(() => this.#openSocket(), wait);
      }
    });
  }
}
