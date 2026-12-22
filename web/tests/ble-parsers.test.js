import assert from 'node:assert/strict';
import test from 'node:test';
import {
  encodeFtmsSimParams,
  parseFtmsIndoorBikeData,
  parseHeartRateMeasurement,
  parseSterzoAngle,
  sterzoChallengeReply,
} from '../src/ble-parsers.js';

/** @param {number[]} bytes */
function viewFrom(bytes) {
  return new DataView(new Uint8Array(bytes).buffer);
}

test('parses FTMS indoor bike data with speed, cadence, power, and HR', () => {
  // flags: bit0=0 (speed present), bit2 (cadence), bit6 (power), bit9 (hr)
  const flags = 0x0004 | 0x0040 | 0x0200;
  const bytes = [
    flags & 0xff,
    (flags >>> 8) & 0xff,
    0x10,
    0x0e, // 3600 = 36.00 km/h = 10.0 m/s
    0xb0,
    0x00, // 176 = 88.0 rpm
    0xf5,
    0x00, // 245 W
    151, // 151 bpm
    0,
  ];
  const parsed = parseFtmsIndoorBikeData(viewFrom(bytes));
  assert.ok(parsed.speedMps !== undefined && Math.abs(parsed.speedMps - 10.0) < 1e-4);
  assert.ok(parsed.cadenceRpm !== undefined && Math.abs(parsed.cadenceRpm - 88.0) < 1e-4);
  assert.equal(parsed.powerW, 245);
  assert.equal(parsed.heartRateBpm, 151);
});

test('parses FTMS without speed, clamps negative power, handles energy + HR', () => {
  const flags = 0x0001 | 0x0040 | 0x0100 | 0x0200;
  const bytes = [
    flags & 0xff,
    (flags >>> 8) & 0xff,
    0xf6,
    0xff, // -10 W -> clamped to 0
    1,
    0,
    2,
    0,
    3, // expended energy
    138,
  ];
  const parsed = parseFtmsIndoorBikeData(viewFrom(bytes));
  assert.equal(parsed.speedMps, undefined);
  assert.equal(parsed.powerW, 0);
  assert.equal(parsed.heartRateBpm, 138);
});

test('returns empty object on truncated FTMS packet', () => {
  assert.deepEqual(parseFtmsIndoorBikeData(viewFrom([0x00])), {});
  assert.deepEqual(parseFtmsIndoorBikeData(viewFrom([0x00, 0x00, 0x10])), {});
});

test('encodes FTMS sim params exact 7-byte layout', () => {
  const frame = encodeFtmsSimParams(1.5, 5.25, 0.004, 0.49);
  assert.equal(frame.byteLength, 7);
  const view = new DataView(frame.buffer);
  assert.equal(view.getUint8(0), 0x11);
  assert.equal(view.getInt16(1, true), 1500);
  assert.equal(view.getInt16(3, true), 525);
  assert.equal(view.getUint8(5), 40);
  assert.equal(view.getUint8(6), 49);
});

test('encodes FTMS sim params clamps negative grade and zero', () => {
  const frame = encodeFtmsSimParams(-2, -25, 0.004, 0.49);
  const view = new DataView(frame.buffer);
  assert.equal(view.getInt16(1, true), -2000);
  assert.equal(view.getInt16(3, true), -1500);
});

test('parses BLE heart rate 8-bit, 16-bit, zero, and truncated', () => {
  assert.equal(parseHeartRateMeasurement(viewFrom([0x00, 142])), 142);
  assert.equal(parseHeartRateMeasurement(viewFrom([0x01, 0xa0, 0x00])), 160);
  assert.equal(parseHeartRateMeasurement(viewFrom([0x00, 0])), null);
  assert.equal(parseHeartRateMeasurement(viewFrom([0x01, 0xa0])), null);
  assert.equal(parseHeartRateMeasurement(viewFrom([0x00])), null);
});

test('computes Sterzo challenge reply matching Rust u16 math', () => {
  // shift = 0 case (challenge = 0, 11)
  assert.equal(sterzoChallengeReply(0), (38_550 ^ 0) % 65_336);
  // shift = 5 case (challenge = 0x1234 = 4660, 4660 % 11 = 7)
  const c = 0x1234;
  const added = (c + 38_550) & 0xffff;
  const rot = ((c << 7) | (c >>> 9)) & 0xffff;
  assert.equal(sterzoChallengeReply(c), (added ^ rot) % 65_336);
  // High challenge that wraps around mod 65336 (not 65536)
  const hi = 65_500;
  const hiAdded = (hi + 38_550) & 0xffff;
  const hiShift = hi % 11;
  const hiRot = hiShift === 0 ? hi : ((hi << hiShift) | (hi >>> (16 - hiShift))) & 0xffff;
  assert.equal(sterzoChallengeReply(hi), (hiAdded ^ hiRot) % 65_336);
});

test('parses Sterzo float32 angle LE', () => {
  const buf = new ArrayBuffer(4);
  const view = new DataView(buf);
  view.setFloat32(0, -14.5, true);
  assert.equal(parseSterzoAngle(view), -14.5);
  assert.equal(parseSterzoAngle(viewFrom([0, 1, 2])), null);
});
