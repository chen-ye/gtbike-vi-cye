import assert from 'node:assert/strict';
import test from 'node:test';
import {
  SPEED_DIV_ENTER_DWELL_MS,
  SPEED_DIV_EXIT_DWELL_MS,
  createSpeedDivergenceGate,
  stepSpeedDivergenceGate,
} from '../src/telemetry-format.js';

test('rejects short flicker below 1000 ms enter dwell and resets on sub-threshold sample', () => {
  let gate = createSpeedDivergenceGate();

  gate = stepSpeedDivergenceGate(gate, 30, 28, true, 0);
  assert.equal(gate.visible, false);
  assert.equal(gate.pendingSinceMs, 0);
  assert.equal(gate.nextCheckDelayMs, SPEED_DIV_ENTER_DWELL_MS);

  gate = stepSpeedDivergenceGate(gate, 30, 28, true, 999);
  assert.equal(gate.visible, false);
  assert.equal(gate.pendingSinceMs, 0);
  assert.equal(gate.nextCheckDelayMs, 1);

  // Brief dip below enter threshold (1.2 < 1.3) clears pending dwell.
  gate = stepSpeedDivergenceGate(gate, 30, 28.8, true, 1000);
  assert.deepEqual(gate, { visible: false, pendingSinceMs: null, nextCheckDelayMs: null });

  // New divergence restarts the full 1000 ms dwell from 1500 ms.
  gate = stepSpeedDivergenceGate(gate, 30, 28.7, true, 1500);
  assert.equal(gate.visible, false);
  assert.equal(gate.pendingSinceMs, 1500);
  assert.equal(gate.nextCheckDelayMs, SPEED_DIV_ENTER_DWELL_MS);

  gate = stepSpeedDivergenceGate(gate, 30, 28.7, true, 2499);
  assert.equal(gate.visible, false);
  assert.equal(gate.nextCheckDelayMs, 1);
});

test('enters at exactly 1000 ms when diff >= 1.3 km/h on bike', () => {
  let gate = createSpeedDivergenceGate();

  gate = stepSpeedDivergenceGate(gate, 25, 23.7, true, 100);
  assert.equal(gate.visible, false);

  gate = stepSpeedDivergenceGate(gate, 25, 23.7, true, 1100);
  assert.deepEqual(gate, { visible: true, pendingSinceMs: null, nextCheckDelayMs: null });
});

test('stays visible across hysteresis band (0.5 < diff < 1.3) and clears pending exit dwell', () => {
  /** @type {import('../src/telemetry-format.js').SpeedDivergenceGate} */
  let gate = { visible: true, pendingSinceMs: null, nextCheckDelayMs: null };

  // Diff = 0.8 km/h stays visible with no pending exit.
  gate = stepSpeedDivergenceGate(gate, 30, 29.2, true, 2000);
  assert.deepEqual(gate, { visible: true, pendingSinceMs: null, nextCheckDelayMs: null });

  // Start exit dwell at 0.5 km/h.
  gate = stepSpeedDivergenceGate(gate, 30, 29.5, true, 2500);
  assert.equal(gate.visible, true);
  assert.equal(gate.pendingSinceMs, 2500);
  assert.equal(gate.nextCheckDelayMs, SPEED_DIV_EXIT_DWELL_MS);

  // Rising back into hysteresis band (0.8 km/h) cancels exit dwell.
  gate = stepSpeedDivergenceGate(gate, 30, 29.2, true, 4000);
  assert.deepEqual(gate, { visible: true, pendingSinceMs: null, nextCheckDelayMs: null });
});

test('exits after 2000 ms at diff <= 0.5 km/h', () => {
  /** @type {import('../src/telemetry-format.js').SpeedDivergenceGate} */
  let gate = { visible: true, pendingSinceMs: null, nextCheckDelayMs: null };

  gate = stepSpeedDivergenceGate(gate, 20, 19.5, true, 5000);
  assert.equal(gate.visible, true);
  assert.equal(gate.pendingSinceMs, 5000);
  assert.equal(gate.nextCheckDelayMs, SPEED_DIV_EXIT_DWELL_MS);

  gate = stepSpeedDivergenceGate(gate, 20, 19.7, true, 6999);
  assert.equal(gate.visible, true);
  assert.equal(gate.pendingSinceMs, 5000);
  assert.equal(gate.nextCheckDelayMs, 1);

  gate = stepSpeedDivergenceGate(gate, 20, 19.7, true, 7000);
  assert.deepEqual(gate, { visible: false, pendingSinceMs: null, nextCheckDelayMs: null });
});

test('treats both speeds < 0.3 km/h as zero difference', () => {
  let gate = createSpeedDivergenceGate();
  gate = stepSpeedDivergenceGate(gate, 0.29, 0, true, 0);
  assert.deepEqual(gate, { visible: false, pendingSinceMs: null, nextCheckDelayMs: null });

  gate = { visible: true, pendingSinceMs: null, nextCheckDelayMs: null };
  gate = stepSpeedDivergenceGate(gate, 0.29, 0, true, 1000);
  assert.equal(gate.visible, true);
  assert.equal(gate.pendingSinceMs, 1000);
  gate = stepSpeedDivergenceGate(gate, 0.1, 0.25, true, 3000);
  assert.deepEqual(gate, { visible: false, pendingSinceMs: null, nextCheckDelayMs: null });
});

test('hides immediately when not on bike and never enters off bike', () => {
  let gate = createSpeedDivergenceGate();
  gate = stepSpeedDivergenceGate(gate, 40, 0, false, 0);
  assert.deepEqual(gate, { visible: false, pendingSinceMs: null, nextCheckDelayMs: null });
  gate = stepSpeedDivergenceGate(gate, 40, 0, false, 5000);
  assert.deepEqual(gate, { visible: false, pendingSinceMs: null, nextCheckDelayMs: null });

  gate = { visible: true, pendingSinceMs: null, nextCheckDelayMs: null };
  gate = stepSpeedDivergenceGate(gate, 40, 20, false, 5100);
  assert.deepEqual(gate, { visible: false, pendingSinceMs: null, nextCheckDelayMs: null });

  // Also cancels pending exit dwell immediately off-bike.
  gate = { visible: true, pendingSinceMs: 5000, nextCheckDelayMs: 1900 };
  gate = stepSpeedDivergenceGate(gate, 20, 20, false, 5100);
  assert.deepEqual(gate, { visible: false, pendingSinceMs: null, nextCheckDelayMs: null });
});

test('handles non-finite values safely without NaN leakage', () => {
  let gate = createSpeedDivergenceGate();
  gate = stepSpeedDivergenceGate(gate, Number.NaN, 10, true, 0);
  assert.equal(gate.visible, false);
  assert.equal(gate.pendingSinceMs, 0);
  gate = stepSpeedDivergenceGate(gate, Number.NaN, 10, true, 1000);
  assert.deepEqual(gate, { visible: true, pendingSinceMs: null, nextCheckDelayMs: null });

  gate = stepSpeedDivergenceGate(gate, Number.NaN, Number.POSITIVE_INFINITY, true, 2000);
  assert.equal(gate.visible, true);
  assert.equal(gate.pendingSinceMs, 2000);
});
