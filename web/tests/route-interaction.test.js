import assert from 'node:assert/strict';
import test from 'node:test';
import {
  COMMIT_COOLDOWN_MS,
  IDLE,
  SHAPE_DRAG_THRESHOLD_PX,
  canAppendOnClick,
  canShowLineHover,
  canSyncMarkers,
  cancelInteraction,
  commitInteraction,
  expireCooldown,
  isInteractiveDrag,
  moveAnchorDrag,
  moveLegShape,
  startAnchorDrag,
  startLegShape,
  startPan,
  updatePan,
} from '../src/route-interaction.js';

const A0 = { x: 0, y: 0 };
const A1 = { x: 100, y: 0 };
const A2 = { x: 200, y: 50 };

test('idle state allows marker sync, click append, and line hover', () => {
  assert.equal(IDLE.kind, 'idle');
  assert.equal(canSyncMarkers(IDLE), true);
  assert.equal(canAppendOnClick(IDLE, 1000), true);
  assert.equal(canShowLineHover(IDLE), true);
  assert.equal(isInteractiveDrag(IDLE), false);
});

test('anchor drag transitions through commit and auto-expires cooldown without timers', () => {
  const started = startAnchorDrag(IDLE, {
    index: 1,
    startX: 10,
    startY: 20,
    x: A1.x,
    y: A1.y,
    prev: A0,
    next: A2,
  });
  assert.equal(started.kind, 'dragging-anchor');
  assert.equal(canSyncMarkers(started), false);
  assert.equal(canAppendOnClick(started, 1000), false);
  assert.equal(canShowLineHover(started), false);
  assert.equal(isInteractiveDrag(started), true);

  const moved = moveAnchorDrag(started, { x: 120, y: 40, moved: true });
  assert.equal(moved.kind, 'dragging-anchor');
  if (moved.kind !== 'dragging-anchor') return;
  assert.equal(moved.x, 120);
  assert.equal(moved.y, 40);
  assert.equal(moved.moved, true);

  // Subsequent move with moved: false keeps moved latched true.
  const latched = moveAnchorDrag(moved, { x: 125, y: 45, moved: false });
  assert.equal(latched.kind, 'dragging-anchor');
  if (latched.kind !== 'dragging-anchor') return;
  assert.equal(latched.moved, true);

  const { state: committed, effect } = commitInteraction(latched, 1000);
  assert.deepEqual(effect, { type: 'move-anchor', index: 1, x: 125, y: 45 });
  assert.deepEqual(committed, { kind: 'just-committed', untilMs: 1000 + COMMIT_COOLDOWN_MS });

  assert.equal(canSyncMarkers(committed), true);
  assert.equal(canShowLineHover(committed), true);
  assert.equal(isInteractiveDrag(committed), false);
  assert.equal(canAppendOnClick(committed, 1000), false);
  assert.equal(canAppendOnClick(committed, 1000 + COMMIT_COOLDOWN_MS - 1), false);
  assert.equal(canAppendOnClick(committed, 1000 + COMMIT_COOLDOWN_MS), true);
});

test('unmoved anchor drag commits with no mutation effect and still suppresses trailing click', () => {
  const started = startAnchorDrag(IDLE, {
    index: 0,
    startX: 5,
    startY: 5,
    x: A0.x,
    y: A0.y,
    prev: null,
    next: A1,
  });
  const { state: committed, effect } = commitInteraction(started, 500);
  assert.deepEqual(effect, { type: 'none' });
  assert.equal(committed.kind, 'just-committed');
  assert.equal(canAppendOnClick(committed, 500 + COMMIT_COOLDOWN_MS - 1), false);
  assert.equal(canAppendOnClick(committed, 500 + COMMIT_COOLDOWN_MS), true);
});

test('mutual exclusion prevents shaping-leg while dragging-anchor and vice versa', () => {
  const dragging = startAnchorDrag(IDLE, {
    index: 0,
    startX: 0,
    startY: 0,
    x: 0,
    y: 0,
    prev: null,
    next: A1,
  });
  assert.equal(canSyncMarkers(dragging), false);
  assert.equal(
    startLegShape(dragging, {
      insertIndex: 1,
      prev: A0,
      next: A1,
      startX: 50,
      startY: 0,
      x: 50,
      y: 0,
    }),
    dragging,
  );
  assert.equal(startPan(dragging, { startX: 0, startY: 0, vx: 0, vy: 0 }, 1000), dragging);
  assert.equal(moveLegShape(dragging, { x: 10, y: 10, moved: true }), dragging);

  const shaping = startLegShape(IDLE, {
    insertIndex: 1,
    prev: A0,
    next: A1,
    startX: 50,
    startY: 0,
    x: 50,
    y: 0,
  });
  assert.equal(shaping.kind, 'shaping-leg');
  assert.equal(canSyncMarkers(shaping), false);
  assert.equal(
    startAnchorDrag(shaping, { index: 0, startX: 0, startY: 0, x: 0, y: 0, prev: null, next: A1 }),
    shaping,
  );
  assert.equal(startPan(shaping, { startX: 0, startY: 0, vx: 0, vy: 0 }, 1000), shaping);
  assert.equal(moveAnchorDrag(shaping, { x: 10, y: 10, moved: true }), shaping);
});

test('cancelInteraction returns cleanly to IDLE and restores guards (touchcancel / multi-touch pinch)', () => {
  const shaping = startLegShape(IDLE, {
    insertIndex: 1,
    prev: A0,
    next: A1,
    startX: 50,
    startY: 0,
    x: 50,
    y: 0,
  });
  const cancelled = cancelInteraction();
  assert.equal(shaping.kind, 'shaping-leg');
  assert.equal(cancelled, IDLE);
  assert.equal(canSyncMarkers(cancelled), true);
  assert.equal(canAppendOnClick(cancelled, 0), true);
  assert.equal(canShowLineHover(cancelled), true);
  assert.equal(isInteractiveDrag(cancelled), false);
});

test('SVG panning respects 6 px threshold and commit cooldown', () => {
  assert.equal(COMMIT_COOLDOWN_MS, 250);
  const pan = startPan(IDLE, { startX: 100, startY: 200, vx: 1000, vy: -500 }, 2000);
  assert.equal(pan.kind, 'panning');
  assert.equal(canSyncMarkers(pan), false);
  assert.equal(canShowLineHover(pan), false);

  const below = updatePan(pan, { clientX: 103, clientY: 204, scale: 2 }); // hypot = 5 < 6
  assert.equal(below.viewBox, null);
  assert.equal(below.state, pan);

  const atThreshold = updatePan(pan, { clientX: 106, clientY: 200, scale: 2 }); // hypot = 6 >= 6
  assert.deepEqual(atThreshold.viewBox, { x: 988, y: -500 });
  assert.equal(atThreshold.state.kind, 'panning');
  if (atThreshold.state.kind !== 'panning') return;
  assert.equal(atThreshold.state.moved, true);

  const continued = updatePan(atThreshold.state, { clientX: 101, clientY: 200, scale: 2 });
  assert.deepEqual(continued.viewBox, { x: 998, y: -500 });

  const { state: committed, effect } = commitInteraction(continued.state, 2000);
  assert.deepEqual(effect, { type: 'none' });
  assert.equal(committed.kind, 'just-committed');
  // Cooldown blocks starting a new pan until expired.
  assert.equal(
    startPan(committed, { startX: 0, startY: 0, vx: 0, vy: 0 }, 2000 + COMMIT_COOLDOWN_MS - 1),
    committed,
  );
  const restarted = startPan(
    committed,
    { startX: 0, startY: 0, vx: 0, vy: 0 },
    2000 + COMMIT_COOLDOWN_MS,
  );
  assert.equal(restarted.kind, 'panning');
});

test('leg shaping requires >= 5 px movement before committing insert-anchor', () => {
  assert.equal(SHAPE_DRAG_THRESHOLD_PX, 5);
  const started = startLegShape(IDLE, {
    insertIndex: 2,
    prev: A1,
    next: A2,
    startX: 100,
    startY: 200,
    x: 150,
    y: 25,
  });
  assert.equal(started.kind, 'shaping-leg');
  if (started.kind !== 'shaping-leg') return;
  assert.equal(started.moved, false);

  // Sub-threshold click / tap commits with no insert-anchor effect and suppresses trailing click.
  const subMove = moveLegShape(started, { x: 151, y: 26, moved: false });
  assert.equal(subMove.kind, 'shaping-leg');
  if (subMove.kind !== 'shaping-leg') return;
  assert.equal(subMove.moved, false);
  const { state: unmovedCommitted, effect: unmovedEffect } = commitInteraction(subMove, 3000);
  assert.deepEqual(unmovedEffect, { type: 'none' });
  assert.deepEqual(unmovedCommitted, {
    kind: 'just-committed',
    untilMs: 3000 + COMMIT_COOLDOWN_MS,
  });
  assert.equal(canAppendOnClick(unmovedCommitted, 3000 + COMMIT_COOLDOWN_MS - 1), false);
  assert.equal(canAppendOnClick(unmovedCommitted, 3000 + COMMIT_COOLDOWN_MS), true);
  assert.equal(expireCooldown(unmovedCommitted, 3000 + COMMIT_COOLDOWN_MS - 1), unmovedCommitted);
  assert.equal(expireCooldown(unmovedCommitted, 3000 + COMMIT_COOLDOWN_MS), IDLE);

  // Movement >= 5 px latches moved: true and commits insert-anchor.
  const moved = moveLegShape(started, { x: 160, y: 75, moved: true });
  assert.equal(moved.kind, 'shaping-leg');
  if (moved.kind !== 'shaping-leg') return;
  assert.equal(moved.x, 160);
  assert.equal(moved.y, 75);
  assert.equal(moved.moved, true);

  const latched = moveLegShape(moved, { x: 162, y: 78, moved: false });
  assert.equal(latched.kind, 'shaping-leg');
  if (latched.kind !== 'shaping-leg') return;
  assert.equal(latched.moved, true);

  const { state: committed, effect } = commitInteraction(latched, 4000);
  assert.deepEqual(effect, { type: 'insert-anchor', insertIndex: 2, x: 162, y: 78 });
  assert.deepEqual(committed, { kind: 'just-committed', untilMs: 4000 + COMMIT_COOLDOWN_MS });
  assert.equal(canAppendOnClick(committed, 4000 + COMMIT_COOLDOWN_MS), true);
});
