// Pure binary decoders/encoders matching crates/bridge/src/ble_ftms.rs and crates/physics/src/sterzo.rs.

export const FTMS_SERVICE_UUID = 0x1826;
export const FTMS_INDOOR_BIKE_DATA_UUID = 0x2ad2;
export const FTMS_CONTROL_POINT_UUID = 0x2ad9;

export const HRS_SERVICE_UUID = 0x180d;
export const HRS_MEASUREMENT_UUID = 0x2a37;

export const STERZO_SERVICE_UUID = '347b0001-7635-408b-8918-8ff3949ce592';
export const STERZO_MEASUREMENT_UUID = '347b0030-7635-408b-8918-8ff3949ce592';
export const STERZO_CP_WRITE_UUID = '347b0031-7635-408b-8918-8ff3949ce592';
export const STERZO_CP_READ_UUID = '347b0032-7635-408b-8918-8ff3949ce592';

/**
 * @typedef {Object} FtmsParsedReading
 * @property {number} [speedMps]
 * @property {number} [cadenceRpm]
 * @property {number} [powerW]
 * @property {number} [heartRateBpm]
 */

/**
 * Parse FTMS Indoor Bike Data (0x2AD2) notification per Bluetooth FTMS spec 4.9.
 * @param {DataView} view
 * @returns {FtmsParsedReading}
 */
export function parseFtmsIndoorBikeData(view) {
  /** @type {FtmsParsedReading} */
  const out = {};
  if (view.byteLength < 2) {
    return out;
  }

  const flags = view.getUint16(0, true);
  let off = 2;

  // Bit 0 == 0 ("More Data" == false) means Instantaneous Speed IS present (0.01 km/h).
  if ((flags & 0x0001) === 0) {
    if (off + 2 > view.byteLength) return out;
    out.speedMps = (view.getUint16(off, true) * 0.01) / 3.6;
    off += 2;
  }
  if ((flags & 0x0002) !== 0) {
    off += 2; // Average Speed
  }
  if ((flags & 0x0004) !== 0) {
    if (off + 2 > view.byteLength) return out;
    out.cadenceRpm = view.getUint16(off, true) * 0.5;
    off += 2;
  }
  if ((flags & 0x0008) !== 0) {
    off += 2; // Average Cadence
  }
  if ((flags & 0x0010) !== 0) {
    off += 3; // Total Distance (uint24)
  }
  if ((flags & 0x0020) !== 0) {
    off += 2; // Resistance Level
  }
  if ((flags & 0x0040) !== 0) {
    if (off + 2 > view.byteLength) return out;
    out.powerW = Math.max(0, view.getInt16(off, true));
    off += 2;
  }
  if ((flags & 0x0080) !== 0) {
    off += 2; // Average Power
  }
  if ((flags & 0x0100) !== 0) {
    off += 5; // Expended Energy (uint16 + uint16 + uint8)
  }
  if ((flags & 0x0200) !== 0 && off < view.byteLength) {
    out.heartRateBpm = view.getUint8(off);
  }

  return out;
}

/**
 * Clamp a number to [min, max].
 * @param {number} value
 * @param {number} min
 * @param {number} max
 */
function clamp(value, min, max) {
  return Math.min(max, Math.max(min, value));
}

/**
 * Encode FTMS Control Point opcode 0x11 (Set Indoor Bike Simulation Parameters).
 * @param {number} windMps
 * @param {number} gradePct
 * @param {number} crr
 * @param {number} cw
 * @returns {Uint8Array<ArrayBuffer>}
 */
export function encodeFtmsSimParams(windMps, gradePct, crr, cw) {
  const wind = Math.trunc(clamp(Math.round(windMps * 1000), -32768, 32767));
  const grade = Math.trunc(clamp(Math.round(gradePct * 100), -1500, 2000));
  const crrU8 = Math.trunc(clamp(Math.round(crr * 10_000), 0, 255));
  const cwU8 = Math.trunc(clamp(Math.round(cw * 100), 0, 255));

  const buf = new ArrayBuffer(7);
  const view = new DataView(buf);
  view.setUint8(0, 0x11);
  view.setInt16(1, wind, true);
  view.setInt16(3, grade, true);
  view.setUint8(5, crrU8);
  view.setUint8(6, cwU8);
  return new Uint8Array(buf);
}

/**
 * Parse BLE Heart Rate Measurement (0x2A37).
 * @param {DataView} view
 * @returns {number | null}
 */
export function parseHeartRateMeasurement(view) {
  if (view.byteLength < 2) {
    return null;
  }
  const flags = view.getUint8(0);
  let hr = 0;
  if ((flags & 0x01) === 0) {
    hr = view.getUint8(1);
  } else if (view.byteLength >= 3) {
    hr = view.getUint16(1, true);
  } else {
    return null;
  }
  return hr > 0 ? hr : null;
}

/**
 * Compute the 16-bit response to a Sterzo Smart handshake challenge ([0x03, 0x10, lo, hi]).
 * Matches gtbikevi_physics::sterzo_challenge_reply byte-for-byte.
 * @param {number} challenge
 * @returns {number}
 */
export function sterzoChallengeReply(challenge) {
  const c = challenge & 0xffff;
  const added = (c + 38_550) & 0xffff;
  const shift = c % 11;
  const rotated = shift === 0 ? c : ((c << shift) | (c >>> (16 - shift))) & 0xffff;
  return (added ^ rotated) % 65_336;
}

/**
 * Parse Elite Sterzo Smart steering measurement (float32 LE degrees).
 * @param {DataView} view
 * @returns {number | null}
 */
export function parseSterzoAngle(view) {
  if (view.byteLength < 4) {
    return null;
  }
  const angle = view.getFloat32(0, true);
  return Number.isFinite(angle) ? angle : null;
}
