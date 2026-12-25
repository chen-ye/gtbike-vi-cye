import {
  FTMS_CONTROL_POINT_UUID,
  FTMS_INDOOR_BIKE_DATA_UUID,
  FTMS_SERVICE_UUID,
  HRS_MEASUREMENT_UUID,
  HRS_SERVICE_UUID,
  STERZO_CP_READ_UUID,
  STERZO_CP_WRITE_UUID,
  STERZO_MEASUREMENT_UUID,
  STERZO_SERVICE_UUID,
  encodeFtmsSimParams,
  parseFtmsIndoorBikeData,
  parseHeartRateMeasurement,
  parseSterzoAngle,
  sterzoChallengeReply,
} from './ble-parsers.js';

/** @typedef {'ftms' | 'hrm' | 'sterzo'} SensorKind */
/** @typedef {'idle' | 'pairing' | 'connecting' | 'connected' | 'disconnected' | 'error'} WebBtStatus */

/**
 * @typedef {Object} WebBtDeviceState
 * @property {WebBtStatus} status
 * @property {string | null} deviceName
 * @property {boolean} canReconnect
 * @property {string | null} error
 * @property {string | null} notice
 */

/**
 * @typedef {Object} WebBtReadingPayload
 * @property {SensorKind} sensor
 * @property {boolean} connected
 * @property {string | null} [device_name]
 * @property {number} [power_w]
 * @property {number} [cadence_rpm]
 * @property {number} [speed_mps]
 * @property {number} [heart_rate_bpm]
 * @property {number} [angle_deg]
 */

/**
 * @typedef {Object} SimTarget
 * @property {number} wind_mps
 * @property {number} grade_pct
 * @property {number} crr
 * @property {number} cw
 */

/**
 * @typedef {Object} SensorSession
 * @property {BluetoothDevice | null} device
 * @property {BluetoothRemoteGATTCharacteristic | null} controlPoint
 * @property {BluetoothRemoteGATTCharacteristic | null} sterzoCpWrite
 * @property {Array<() => void>} cleanupFns
 * @property {number | null} keepaliveTimer
 * @property {Promise<void>} writeChain
 * @property {number} lastSimWriteMs
 * @property {number} lastSimGradePct
 * @property {boolean} manualDisconnect
 * @property {WebBtReadingPayload | null} lastReading
 */

const MIN_SIM_WRITE_INTERVAL_MS = 350;
const SIM_KEEPALIVE_INTERVAL_MS = 2000;
const KEEPALIVE_MS = 1000;

/** @returns {SensorSession} */
function createSession() {
  return {
    device: null,
    controlPoint: null,
    sterzoCpWrite: null,
    cleanupFns: [],
    keepaliveTimer: null,
    writeChain: Promise.resolve(),
    lastSimWriteMs: 0,
    lastSimGradePct: Number.NaN,
    manualDisconnect: false,
    lastReading: null,
  };
}

/** @returns {WebBtDeviceState} */
function createIdleState() {
  return {
    status: 'idle',
    deviceName: null,
    canReconnect: false,
    error: null,
    notice: null,
  };
}

/** @param {BluetoothRemoteGATTCharacteristic} ch @param {Uint8Array<ArrayBuffer>} bytes */
function writeCharacteristic(ch, bytes) {
  if (typeof ch.writeValueWithResponse === 'function') {
    return ch.writeValueWithResponse(bytes);
  }
  return ch.writeValue(bytes);
}

/** @param {number[]} bytes @returns {Uint8Array<ArrayBuffer>} */
function u8(bytes) {
  const buf = new ArrayBuffer(bytes.length);
  const arr = new Uint8Array(buf);
  arr.set(bytes);
  return arr;
}

export class WebBtManager extends EventTarget {
  /** @type {Bluetooth | null} */
  #bluetooth;
  /** @type {boolean} */
  #isSecureContext;
  /** @type {Record<SensorKind, WebBtDeviceState>} */
  #states;
  /** @type {Record<SensorKind, SensorSession>} */
  #sessions;
  /** @type {((sensor: SensorKind, claimed: boolean, deviceName?: string | null) => void) | null} */
  #onClaim = null;

  /**
   * @param {{ bluetooth?: Bluetooth | null; isSecureContext?: boolean }} [options]
   */
  constructor(options = {}) {
    super();
    this.#bluetooth =
      options.bluetooth !== undefined
        ? options.bluetooth
        : (globalThis.navigator?.bluetooth ?? null);
    this.#isSecureContext =
      options.isSecureContext !== undefined
        ? options.isSecureContext
        : Boolean(globalThis.isSecureContext);
    this.#states = {
      ftms: createIdleState(),
      hrm: createIdleState(),
      sterzo: createIdleState(),
    };
    this.#sessions = {
      ftms: createSession(),
      hrm: createSession(),
      sterzo: createSession(),
    };
  }

  get support() {
    if (!this.#isSecureContext) {
      return {
        supported: false,
        reason: /** @type {const} */ ('insecure_context'),
        message: 'Web Bluetooth requires HTTPS or http://127.0.0.1:47612 (localhost).',
      };
    }
    if (!this.#bluetooth) {
      return {
        supported: false,
        reason: /** @type {const} */ ('unsupported_browser'),
        message:
          'This browser does not support Web Bluetooth. Use Chrome or Edge for direct pairing.',
      };
    }
    return {
      supported: true,
      reason: /** @type {const} */ ('ok'),
      message: '',
    };
  }

  /** @param {SensorKind} sensor */
  getState(sensor) {
    return this.#states[sensor];
  }

  /**
   * @param {Record<SensorKind, WebBtDeviceState>} next
   */
  #emitStates(next) {
    this.#states = next;
    this.dispatchEvent(new CustomEvent('statechange', { detail: { ...this.#states } }));
  }

  /**
   * @param {SensorKind} sensor
   * @param {Partial<WebBtDeviceState>} patch
   */
  #setState(sensor, patch) {
    this.#emitStates({
      ...this.#states,
      [sensor]: {
        ...this.#states[sensor],
        ...patch,
      },
    });
  }

  /** @param {SensorKind} sensor @param {() => Promise<void>} fn */
  #enqueueWrite(sensor, fn) {
    const session = this.#sessions[sensor];
    const next = session.writeChain.then(fn, fn);
    session.writeChain = next.catch(() => {});
    return next;
  }

  /** @param {SensorKind} sensor @param {WebBtReadingPayload} payload */
  #emitReading(sensor, payload) {
    this.#sessions[sensor].lastReading = payload.connected ? payload : null;
    this.dispatchEvent(new CustomEvent('reading', { detail: payload }));
  }

  /**
   * @param {SensorKind} sensor
   * @param {{ onClaim?: (sensor: SensorKind, claimed: boolean, deviceName?: string | null) => void }} [opts]
   */
  async pair(sensor, opts = {}) {
    if (opts.onClaim) {
      this.#onClaim = opts.onClaim;
    }
    const support = this.support;
    if (!support.supported || !this.#bluetooth) {
      this.#setState(sensor, { status: 'error', error: support.message });
      return;
    }

    const session = this.#sessions[sensor];
    session.manualDisconnect = false;

    // Claim synchronously BEFORE requestDevice to preserve Chromium's user-gesture requirement
    // while signaling the native Rust BLE task to drop any exclusive GATT connection.
    this.#onClaim?.(sensor, true, null);
    this.#setState(sensor, { status: 'pairing', error: null, notice: null });

    /** @type {BluetoothDevice} */
    let device;
    try {
      device = await this.#bluetooth.requestDevice(this.#deviceRequestOptions(sensor));
    } catch (err) {
      const name = err instanceof Error ? err.name : '';
      const isCancelled = name === 'NotFoundError' || name === 'AbortError';
      if (!session.device?.gatt?.connected) {
        this.#onClaim?.(sensor, false, null);
      }
      this.#setState(sensor, {
        status: session.device ? 'disconnected' : 'idle',
        canReconnect: Boolean(session.device),
        error: isCancelled ? null : err instanceof Error ? err.message : String(err),
      });
      return;
    }

    this.#cleanupSession(sensor);
    session.device = device;
    const deviceName = device.name?.trim() || this.#defaultLabel(sensor);
    this.#onClaim?.(sensor, true, deviceName);
    this.#setState(sensor, {
      status: 'connecting',
      deviceName,
      canReconnect: true,
      error: null,
      notice: null,
    });

    await this.#connectDevice(sensor, device, deviceName);
  }

  /**
   * @param {SensorKind} sensor
   * @param {{ onClaim?: (sensor: SensorKind, claimed: boolean, deviceName?: string | null) => void }} [opts]
   */
  async reconnect(sensor, opts = {}) {
    if (opts.onClaim) {
      this.#onClaim = opts.onClaim;
    }
    const session = this.#sessions[sensor];
    const device = session.device;
    if (!device) {
      return this.pair(sensor, opts);
    }
    session.manualDisconnect = false;
    const deviceName = device.name?.trim() || this.#defaultLabel(sensor);
    this.#onClaim?.(sensor, true, deviceName);
    this.#setState(sensor, {
      status: 'connecting',
      deviceName,
      canReconnect: true,
      error: null,
      notice: null,
    });
    await this.#connectDevice(sensor, device, deviceName);
  }

  /** @param {SensorKind} sensor */
  async disconnect(sensor) {
    const session = this.#sessions[sensor];
    session.manualDisconnect = true;

    if (sensor === 'ftms' && session.controlPoint && session.device?.gatt?.connected) {
      try {
        const zeroFrame = encodeFtmsSimParams(0, 0, 0.004, 0.49);
        await this.#enqueueWrite(sensor, () =>
          writeCharacteristic(
            /** @type {BluetoothRemoteGATTCharacteristic} */ (session.controlPoint),
            zeroFrame,
          ),
        );
      } catch {
        // Best-effort safety reset.
      }
    }

    this.#cleanupSession(sensor);
    if (session.device?.gatt?.connected) {
      session.device.gatt.disconnect();
    }

    this.#emitReading(sensor, {
      sensor,
      connected: false,
      device_name: this.#states[sensor].deviceName,
    });
    this.#onClaim?.(sensor, false, null);
    this.#setState(sensor, {
      status: session.device ? 'disconnected' : 'idle',
      canReconnect: Boolean(session.device),
      error: null,
      notice: null,
    });
  }

  /**
   * Cleanly drop a local WebBT GATT session when the server revokes ownership
   * (another client released it, took it over, or connected native bridge BLE).
   * Does NOT send claim(false) or reading(connected: false) back to the server.
   * @param {SensorKind} sensor
   * @param {string} reason
   */
  forceReleaseLocal(sensor, reason) {
    const session = this.#sessions[sensor];
    session.manualDisconnect = true;

    if (sensor === 'ftms' && session.controlPoint && session.device?.gatt?.connected) {
      const cp = session.controlPoint;
      const zeroFrame = encodeFtmsSimParams(0, 0, 0.004, 0.49);
      this.#enqueueWrite(sensor, () => writeCharacteristic(cp, zeroFrame)).catch(() => {});
    }

    this.#cleanupSession(sensor);
    if (session.device?.gatt?.connected) {
      session.device.gatt.disconnect();
    }

    const message =
      reason === 'native_takeover'
        ? 'Released — bridge BLE connected.'
        : reason === 'taken_over'
          ? 'Released — claimed by another client.'
          : 'Released by another client.';

    this.#setState(sensor, {
      status: session.device ? 'disconnected' : 'idle',
      canReconnect: Boolean(session.device),
      error: null,
      notice: message,
    });
  }

  /** @param {SimTarget} simTarget */
  updateSimTarget(simTarget) {
    const session = this.#sessions.ftms;
    const cp = session.controlPoint;
    if (!cp || !session.device?.gatt?.connected || this.#states.ftms.status !== 'connected') {
      return;
    }

    const now = performance.now();
    const elapsed = now - session.lastSimWriteMs;
    const gradeChanged =
      !Number.isFinite(session.lastSimGradePct) ||
      Math.abs(simTarget.grade_pct - session.lastSimGradePct) >= 0.1;

    if (
      elapsed >= MIN_SIM_WRITE_INTERVAL_MS &&
      (gradeChanged || elapsed >= SIM_KEEPALIVE_INTERVAL_MS)
    ) {
      session.lastSimWriteMs = now;
      session.lastSimGradePct = simTarget.grade_pct;
      const frame = encodeFtmsSimParams(
        simTarget.wind_mps,
        simTarget.grade_pct,
        simTarget.crr,
        simTarget.cw,
      );
      this.#enqueueWrite('ftms', () => writeCharacteristic(cp, frame)).catch(() => {
        // Errors are surfaced via disconnect / watchdog.
      });
    }
  }

  /**
   * Re-claim and re-emit connected sessions after a WebSocket reconnect.
   * @param {(sensor: SensorKind, claimed: boolean, deviceName?: string | null) => void} emitClaim
   * @param {(payload: WebBtReadingPayload) => void} emitReading
   */
  resyncActiveSessions(emitClaim, emitReading) {
    /** @type {SensorKind[]} */
    const kinds = ['ftms', 'hrm', 'sterzo'];
    for (const sensor of kinds) {
      const session = this.#sessions[sensor];
      const state = this.#states[sensor];
      if (state.status === 'connected' && session.device?.gatt?.connected) {
        emitClaim(sensor, true, state.deviceName);
        if (session.lastReading) {
          emitReading(session.lastReading);
        } else {
          emitReading({
            sensor,
            connected: true,
            device_name: state.deviceName,
          });
        }
      }
    }
  }

  dispose() {
    /** @type {SensorKind[]} */
    const kinds = ['ftms', 'hrm', 'sterzo'];
    for (const sensor of kinds) {
      const session = this.#sessions[sensor];
      if (sensor === 'ftms' && session.controlPoint && session.device?.gatt?.connected) {
        const zeroFrame = encodeFtmsSimParams(0, 0, 0.004, 0.49);
        writeCharacteristic(session.controlPoint, zeroFrame).catch(() => {});
      }
      this.#cleanupSession(sensor);
      if (session.device?.gatt?.connected) {
        session.device.gatt.disconnect();
      }
    }
  }

  /** @param {SensorKind} sensor @returns {RequestDeviceOptions} */
  #deviceRequestOptions(sensor) {
    if (sensor === 'ftms') {
      return { filters: [{ services: [FTMS_SERVICE_UUID] }] };
    }
    if (sensor === 'hrm') {
      return { filters: [{ services: [HRS_SERVICE_UUID] }] };
    }
    return { filters: [{ services: [STERZO_SERVICE_UUID] }] };
  }

  /** @param {SensorKind} sensor */
  #defaultLabel(sensor) {
    if (sensor === 'ftms') return 'FTMS Trainer';
    if (sensor === 'hrm') return 'Heart Rate Monitor';
    return 'Sterzo Smart';
  }

  /** @param {SensorKind} sensor */
  #cleanupSession(sensor) {
    const session = this.#sessions[sensor];
    if (session.keepaliveTimer !== null) {
      globalThis.clearInterval(session.keepaliveTimer);
      session.keepaliveTimer = null;
    }
    for (const fn of session.cleanupFns) {
      fn();
    }
    session.cleanupFns = [];
    session.controlPoint = null;
    session.sterzoCpWrite = null;
    session.lastSimWriteMs = 0;
    session.lastSimGradePct = Number.NaN;
  }

  /**
   * @param {SensorKind} sensor
   * @param {BluetoothDevice} device
   * @param {string} deviceName
   */
  async #connectDevice(sensor, device, deviceName) {
    const session = this.#sessions[sensor];
    const onDisconnected = () => {
      if (session.manualDisconnect) return;
      this.#cleanupSession(sensor);
      this.#emitReading(sensor, {
        sensor,
        connected: false,
        device_name: deviceName,
      });
      this.#onClaim?.(sensor, false, null);
      this.#setState(sensor, {
        status: 'disconnected',
        canReconnect: true,
        error: `${deviceName} disconnected.`,
      });
    };

    device.addEventListener('gattserverdisconnected', onDisconnected);
    session.cleanupFns.push(() => {
      device.removeEventListener('gattserverdisconnected', onDisconnected);
    });

    try {
      if (!device.gatt) {
        throw new Error('Selected device does not expose a GATT server.');
      }
      const server = await device.gatt.connect();

      if (sensor === 'ftms') {
        await this.#setupFtms(server, deviceName);
      } else if (sensor === 'hrm') {
        await this.#setupHrm(server, deviceName);
      } else {
        await this.#setupSterzo(server, deviceName);
      }

      session.keepaliveTimer = globalThis.setInterval(() => {
        if (!session.device?.gatt?.connected) return;
        this.#emitReading(sensor, {
          sensor,
          connected: true,
          device_name: deviceName,
        });
      }, KEEPALIVE_MS);

      this.#setState(sensor, {
        status: 'connected',
        deviceName,
        canReconnect: true,
        error: null,
        notice: null,
      });
      this.#emitReading(sensor, {
        sensor,
        connected: true,
        device_name: deviceName,
      });
      this.dispatchEvent(new CustomEvent('paired', { detail: { sensor, deviceName } }));
    } catch (err) {
      this.#cleanupSession(sensor);
      if (device.gatt?.connected) {
        device.gatt.disconnect();
      }
      this.#onClaim?.(sensor, false, null);
      this.#setState(sensor, {
        status: 'error',
        deviceName,
        canReconnect: true,
        error: err instanceof Error ? err.message : String(err),
      });
    }
  }

  /** @param {BluetoothRemoteGATTServer} server @param {string} deviceName */
  async #setupFtms(server, deviceName) {
    const session = this.#sessions.ftms;
    const service = await server.getPrimaryService(FTMS_SERVICE_UUID);
    const bikeData = await service.getCharacteristic(FTMS_INDOOR_BIKE_DATA_UUID);

    /** @param {Event} event */
    const onBikeData = (event) => {
      const ch = /** @type {BluetoothRemoteGATTCharacteristic} */ (event.target);
      if (!ch.value) return;
      const parsed = parseFtmsIndoorBikeData(ch.value);
      /** @type {WebBtReadingPayload} */
      const payload = {
        sensor: 'ftms',
        connected: true,
        device_name: deviceName,
      };
      if (parsed.powerW !== undefined) payload.power_w = parsed.powerW;
      if (parsed.cadenceRpm !== undefined) payload.cadence_rpm = parsed.cadenceRpm;
      if (parsed.speedMps !== undefined) payload.speed_mps = parsed.speedMps;
      if (parsed.heartRateBpm !== undefined) payload.heart_rate_bpm = parsed.heartRateBpm;
      this.#emitReading('ftms', payload);
    };

    bikeData.addEventListener('characteristicvaluechanged', onBikeData);
    session.cleanupFns.push(() => {
      bikeData.removeEventListener('characteristicvaluechanged', onBikeData);
    });
    await bikeData.startNotifications();

    try {
      const cp = await service.getCharacteristic(FTMS_CONTROL_POINT_UUID);
      session.controlPoint = cp;
      if (cp.properties.indicate || cp.properties.notify) {
        try {
          await cp.startNotifications();
        } catch {
          // Some trainers reject CP notifications while still accepting writes.
        }
      }
      for (const opcode of [0x00, 0x01, 0x00, 0x07]) {
        try {
          await this.#enqueueWrite('ftms', () => writeCharacteristic(cp, u8([opcode])));
        } catch {
          // Best-effort init matching native ble_ftms.rs.
        }
      }
    } catch {
      session.controlPoint = null;
    }
  }

  /** @param {BluetoothRemoteGATTServer} server @param {string} deviceName */
  async #setupHrm(server, deviceName) {
    const session = this.#sessions.hrm;
    const service = await server.getPrimaryService(HRS_SERVICE_UUID);
    const meas = await service.getCharacteristic(HRS_MEASUREMENT_UUID);

    /** @param {Event} event */
    const onHr = (event) => {
      const ch = /** @type {BluetoothRemoteGATTCharacteristic} */ (event.target);
      if (!ch.value) return;
      const bpm = parseHeartRateMeasurement(ch.value);
      if (bpm !== null) {
        this.#emitReading('hrm', {
          sensor: 'hrm',
          connected: true,
          device_name: deviceName,
          heart_rate_bpm: bpm,
        });
      }
    };

    meas.addEventListener('characteristicvaluechanged', onHr);
    session.cleanupFns.push(() => {
      meas.removeEventListener('characteristicvaluechanged', onHr);
    });
    await meas.startNotifications();
  }

  /** @param {BluetoothRemoteGATTServer} server @param {string} deviceName */
  async #setupSterzo(server, deviceName) {
    const session = this.#sessions.sterzo;
    const service = await server.getPrimaryService(STERZO_SERVICE_UUID);
    const meas = await service.getCharacteristic(STERZO_MEASUREMENT_UUID);
    const cpWrite = await service.getCharacteristic(STERZO_CP_WRITE_UUID);
    const cpRead = await service.getCharacteristic(STERZO_CP_READ_UUID);
    session.sterzoCpWrite = cpWrite;

    /** @param {Event} event */
    const onAngle = (event) => {
      const ch = /** @type {BluetoothRemoteGATTCharacteristic} */ (event.target);
      if (!ch.value) return;
      const angle = parseSterzoAngle(ch.value);
      if (angle !== null) {
        this.#emitReading('sterzo', {
          sensor: 'sterzo',
          connected: true,
          device_name: deviceName,
          angle_deg: angle,
        });
      }
    };

    /** @param {Event} event */
    const onCpRead = (event) => {
      const ch = /** @type {BluetoothRemoteGATTCharacteristic} */ (event.target);
      const val = ch.value;
      if (!val || val.byteLength < 2) return;
      const b0 = val.getUint8(0);
      const b1 = val.getUint8(1);
      if (b0 === 0x03 && b1 === 0x10 && val.byteLength >= 4) {
        const challenge = val.getUint16(2, true);
        const reply = sterzoChallengeReply(challenge);
        this.#enqueueWrite('sterzo', () =>
          writeCharacteristic(cpWrite, u8([0x03, 0x11, reply & 0xff, (reply >>> 8) & 0xff])),
        ).catch(() => {});
      } else if (b0 === 0x03 && b1 === 0x11) {
        this.#enqueueWrite('sterzo', () => writeCharacteristic(cpWrite, u8([0x02, 0x02]))).catch(
          () => {},
        );
      }
    };

    meas.addEventListener('characteristicvaluechanged', onAngle);
    cpRead.addEventListener('characteristicvaluechanged', onCpRead);
    session.cleanupFns.push(() => {
      meas.removeEventListener('characteristicvaluechanged', onAngle);
      cpRead.removeEventListener('characteristicvaluechanged', onCpRead);
    });

    await meas.startNotifications();
    await cpRead.startNotifications();
    await this.#enqueueWrite('sterzo', () => writeCharacteristic(cpWrite, u8([0x03, 0x10])));
  }
}
