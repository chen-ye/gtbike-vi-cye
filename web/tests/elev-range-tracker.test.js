import assert from 'node:assert/strict';
import test from 'node:test';
import {
  ELEV_MIN_SPAN_M,
  computeSplitElevFrame,
  createElevRangeTracker,
  stepElevRangeTracker,
} from '../src/ride-charts.js';

test('ElevRangeTracker snaps initial range outward to 5 m multiples with 1.35x headroom and MIN_SPAN_M', () => {
  const init = createElevRangeTracker();
  assert.equal(init.initialized, false);

  const tr = stepElevRangeTracker(init, 10, 20);
  assert.equal(tr.initialized, true);
  assert.equal(tr.lo, 5);
  assert.equal(tr.hi, 25);
  assert.equal(tr.hi - tr.lo, ELEV_MIN_SPAN_M);

  // Larger span applies 1.35x headroom and snaps outward to 5 m multiples.
  const wide = stepElevRangeTracker(createElevRangeTracker(), 10, 110);
  assert.equal(wide.lo, -10);
  assert.equal(wide.hi, 130);

  // Reversed inputs produce identical bounds.
  assert.deepEqual(stepElevRangeTracker(createElevRangeTracker(), 110, 10), wide);

  // Non-finite inputs leave state untouched.
  assert.deepEqual(stepElevRangeTracker(init, Number.NaN, 20), init);
  assert.deepEqual(stepElevRangeTracker(tr, 10, Number.POSITIVE_INFINITY), tr);
});

test('ElevRangeTracker locks inside 8% deadband, expands on breach without pulling opposite bound, and slews shrink at 0.12', () => {
  let tr = stepElevRangeTracker(createElevRangeTracker(), 10, 20);
  assert.deepEqual(tr, { lo: 5, hi: 25, initialized: true });

  // Zero breathing inside the 8% deadband [6.6, 23.4].
  for (const [lo, hi] of [
    [8, 22],
    [7, 23],
    [11, 19],
    [6.7, 23.3],
  ]) {
    const next = stepElevRangeTracker(tr, lo, hi);
    assert.deepEqual(next, tr, `unexpected breathing for [${lo}, ${hi}]`);
  }

  // Top breach (> 25 - 1.6 = 23.4) expands immediately outward with 1.20x headroom.
  tr = stepElevRangeTracker(tr, 10, 110);
  assert.deepEqual(tr, { lo: 0, hi: 120, initialized: true });

  // Stay inside deadband [9.6, 110.4] with >= 45% span -> zero breathing.
  const locked = stepElevRangeTracker(tr, 11, 108);
  assert.deepEqual(locked, tr);

  // Bottom breach does not pull the high bound inward.
  const botBreach = stepElevRangeTracker(tr, -20, 50);
  assert.ok(botBreach.lo < tr.lo, `expected lo to expand below 0, got ${botBreach.lo}`);
  assert.equal(botBreach.hi, tr.hi, 'top bound must not shrink during expand-on-breach');

  // Slack (< 45% of 120 = 54 m and span > 25 m) -> smooth 0.12 slew toward ideal 1.35x range (5..35).
  const s1 = stepElevRangeTracker(tr, 10, 30);
  assert.ok(Math.abs(s1.lo - 0.6) < 1e-9, `expected lo=0.6, got ${s1.lo}`);
  assert.ok(Math.abs(s1.hi - 109.8) < 1e-9, `expected hi=109.8, got ${s1.hi}`);

  let cur = s1;
  let lastSpan = cur.hi - cur.lo;
  for (let i = 0; i < 40; i += 1) {
    cur = stepElevRangeTracker(cur, 10, 30);
    const span = cur.hi - cur.lo;
    assert.ok(span <= lastSpan + 1e-9, 'shrink must be monotonic');
    lastSpan = span;
  }
  // Shrink halts once 20 m is no longer < 0.45 * curSpan (~44.4 m).
  assert.ok(
    lastSpan >= 40 && lastSpan <= 45,
    `expected equilibrium near 44.4 m, got ${lastSpan} (${cur.lo}..${cur.hi})`,
  );
  assert.ok(cur.lo > 3.5 && cur.lo < 5, `lo=${cur.lo}`);
  assert.ok(cur.hi > 42 && cur.hi < 52, `hi=${cur.hi}`);
});

test('computeSplitElevFrame translates world-anchored terrain and history at identical px/m with exact NOW interpolation', () => {
  const history = [];
  for (let i = 0; i < 60; i += 1) {
    history.push({
      power_w: 200,
      hr_bpm: 140,
      elev_m: 10,
      grade_pct: 0,
      distance_m: i * 25,
    });
  }
  const curDist0 = 59 * 25;

  const samplesAt0 = Array.from({ length: 82 }, (_, i) => {
    const worldD = i * 25;
    return Math.abs(worldD - 1000) <= 25 ? 70 : 10;
  });
  const frame0 = computeSplitElevFrame(
    history,
    {
      id: 'r1',
      name: 'Peak',
      current_wp: 0,
      total_wps: 20,
      distance_done_m: 0,
      distance_remaining_m: 3000,
      total_distance_m: 3000,
      distance_to_next_m: 100,
      loop_route: false,
      reverse: false,
      finished: false,
      profile_samples: [],
      upcoming_step_m: 25,
      upcoming_origin_m: 0,
      upcoming_elev_m: samplesAt0,
    },
    { currentDistanceM: curDist0, currentElevM: 10, currentGradePct: 0 },
  );
  assert.ok(frame0);
  assert.equal(frame0.pxPerM, frame0.rightW / frame0.windowM);
  assert.ok(Math.abs(frame0.pastWindowM * frame0.pxPerM - frame0.leftW) < 1e-9);

  const peak0 = frame0.rawUpcomingPts.reduce((best, p) => (p.elev > best.elev ? p : best));
  const peakX0 = frame0.nowX + (peak0.d / frame0.windowM) * frame0.rightW;
  const histMarker0 = frame0.pastRev.find((p) => p.dist === 1000);
  assert.ok(histMarker0);
  const histX0 = frame0.nowX - histMarker0.db * frame0.pxPerM;

  // Advance by 210 m: 8 stations popped + origin_m = -10.0 m.
  const samplesAt210 = Array.from({ length: 82 }, (_, i) => {
    const worldD = (8 + i) * 25;
    return Math.abs(worldD - 1000) <= 25 ? 70 : 10;
  });
  const frame1 = computeSplitElevFrame(
    history,
    {
      id: 'r1',
      name: 'Peak',
      current_wp: 1,
      total_wps: 20,
      distance_done_m: 210,
      distance_remaining_m: 2790,
      total_distance_m: 3000,
      distance_to_next_m: 90,
      loop_route: false,
      reverse: false,
      finished: false,
      profile_samples: [],
      upcoming_step_m: 25,
      upcoming_origin_m: -10,
      upcoming_elev_m: samplesAt210,
    },
    { currentDistanceM: curDist0 + 210, currentElevM: 10, currentGradePct: 0 },
  );
  assert.ok(frame1);
  const peak1 = frame1.rawUpcomingPts.reduce((best, p) => (p.elev > best.elev ? p : best));
  const peakX1 = frame1.nowX + (peak1.d / frame1.windowM) * frame1.rightW;
  const histMarker1 = frame1.pastRev.find((p) => p.dist === 1000);
  assert.ok(histMarker1);
  const histX1 = frame1.nowX - histMarker1.db * frame1.pxPerM;

  const expectedShift = 210 * frame0.pxPerM;
  assert.ok(
    Math.abs(peakX0 - peakX1 - expectedShift) < 1e-9,
    `upcoming peak shifted ${peakX0 - peakX1} px, expected ${expectedShift}`,
  );
  assert.ok(
    Math.abs(histX0 - histX1 - expectedShift) < 1e-9,
    `past history shifted ${histX0 - histX1} px, expected ${expectedShift}`,
  );
  // Live point is appended right at NOW_X (db = 0).
  const liveTail = frame1.pastRev.at(-1);
  assert.ok(liveTail);
  assert.equal(liveTail.db, 0);
  assert.equal(liveTail.dist, curDist0 + 210);
});

test('computeSplitElevFrame matches finish clamp, NOW lerp, Δ tag, loop behavior, and truthful pos_z', () => {
  // Matches `upcoming_terrain_tag_formats_imperial_and_metric` in `crates/plugin/src/hud.rs`.
  const shifted = computeSplitElevFrame(
    [{ power_w: 200, hr_bpm: 130, elev_m: 20, grade_pct: 0, distance_m: 500 }],
    {
      id: 'finish-test',
      name: 'Short Finish',
      current_wp: 3,
      total_wps: 4,
      distance_done_m: 380,
      distance_remaining_m: 120,
      total_distance_m: 500,
      distance_to_next_m: 120,
      loop_route: false,
      reverse: false,
      finished: false,
      profile_samples: [],
      upcoming_step_m: 25,
      upcoming_origin_m: -12.5,
      upcoming_elev_m: [0, 10, 10, 10, 10, 10, 20],
    },
    { currentDistanceM: 500, currentElevM: 12, currentGradePct: 0 },
  );
  assert.ok(shifted);
  assert.equal(shifted.dLast, 120);
  assert.equal(shifted.stopsBeforeWindow, true);
  assert.equal(shifted.riderE, 5);
  assert.equal(shifted.tagTotalM, 120);
  assert.equal(shifted.tagSpanM, 15);
  // Truthful pos_z mismatch between live 12 m and interpolated route 5 m is preserved.
  assert.equal(shifted.pastRev.at(-1)?.elev, 12);

  // Loop routes never clamp d_last to distance_remaining_m or show a finish tick.
  const loopFrame = computeSplitElevFrame(
    [],
    {
      id: 'loop-test',
      name: 'Loop',
      current_wp: 0,
      total_wps: 10,
      distance_done_m: 100,
      distance_remaining_m: 120,
      total_distance_m: 220,
      distance_to_next_m: 50,
      loop_route: true,
      reverse: false,
      finished: false,
      profile_samples: [],
      upcoming_step_m: 25,
      upcoming_origin_m: -10,
      upcoming_elev_m: [10, 20, 30, 40, 50, 60, 70],
    },
    { currentDistanceM: 100, currentElevM: 14 },
  );
  assert.ok(loopFrame);
  assert.equal(loopFrame.dLast, 140);
  assert.equal(loopFrame.stopsBeforeWindow, false);
  // lerp(10, 20, -(-10)/25) = 14
  assert.equal(loopFrame.riderE, 14);

  // Off-window peaks (> 2000 m) do not inflate visible Y bounds.
  const offWindow = computeSplitElevFrame(
    [{ power_w: 180, hr_bpm: 130, elev_m: 10, grade_pct: 0, distance_m: 0 }],
    {
      id: 'clip-test',
      name: 'Long',
      current_wp: 0,
      total_wps: 40,
      distance_done_m: 0,
      distance_remaining_m: 5000,
      total_distance_m: 5000,
      distance_to_next_m: 100,
      loop_route: false,
      reverse: false,
      finished: false,
      profile_samples: [],
      upcoming_step_m: 500,
      upcoming_origin_m: 0,
      upcoming_elev_m: [10, 20, 20, 20, 20, 220],
    },
    { currentDistanceM: 0, currentElevM: 10 },
  );
  assert.ok(offWindow);
  assert.equal(offWindow.visMinE, 10);
  assert.equal(offWindow.visMaxE, 20);
  assert.equal(offWindow.tagSpanM, 10);

  // Segment straddling the 2000 m window edge interpolates the right endpoint exactly.
  const straddle = computeSplitElevFrame(
    [],
    {
      id: 'straddle-test',
      name: 'Straddle',
      current_wp: 0,
      total_wps: 20,
      distance_done_m: 0,
      distance_remaining_m: 5000,
      total_distance_m: 5000,
      distance_to_next_m: 100,
      loop_route: false,
      reverse: false,
      finished: false,
      profile_samples: [],
      upcoming_step_m: 600,
      upcoming_origin_m: 0,
      upcoming_elev_m: [10, 20, 20, 20, 200],
    },
    { currentDistanceM: 0, currentElevM: 10 },
  );
  assert.ok(straddle);
  const expectedEdge = 20 + (180 * 200) / 600;
  assert.ok(Math.abs(straddle.visMaxE - expectedEdge) < 1e-9);
  assert.ok(Math.abs(straddle.tagSpanM - (expectedEdge - 10)) < 1e-9);

  // Fallback returns null on < 2 upcoming samples or zero step_m.
  assert.equal(
    computeSplitElevFrame([], {
      id: 'bad',
      name: 'Bad',
      current_wp: 0,
      total_wps: 1,
      distance_done_m: 0,
      distance_remaining_m: 0,
      total_distance_m: 0,
      distance_to_next_m: 0,
      loop_route: false,
      reverse: false,
      finished: false,
      profile_samples: [],
      upcoming_step_m: 0,
      upcoming_elev_m: [10, 20],
    }),
    null,
  );
  assert.equal(
    computeSplitElevFrame([], {
      id: 'bad2',
      name: 'Bad2',
      current_wp: 0,
      total_wps: 1,
      distance_done_m: 0,
      distance_remaining_m: 0,
      total_distance_m: 0,
      distance_to_next_m: 0,
      loop_route: false,
      reverse: false,
      finished: false,
      profile_samples: [],
      upcoming_step_m: 25,
      upcoming_elev_m: [10],
    }),
    null,
  );
});

test('computeSplitElevFrame stops past history at non-monotonic distance jumps and ignores stale pre-reset samples', () => {
  const frame = computeSplitElevFrame(
    [
      { power_w: 200, hr_bpm: 130, elev_m: 999, grade_pct: 5, distance_m: 500 },
      { power_w: 200, hr_bpm: 130, elev_m: 10, grade_pct: 0, distance_m: 100 },
      { power_w: 200, hr_bpm: 130, elev_m: 12, grade_pct: 1, distance_m: 120 },
      { power_w: 200, hr_bpm: 130, elev_m: 14, grade_pct: 1, distance_m: 140 },
    ],
    {
      id: 'mono',
      name: 'Mono',
      current_wp: 0,
      total_wps: 10,
      distance_done_m: 150,
      distance_remaining_m: 1000,
      total_distance_m: 1150,
      distance_to_next_m: 100,
      loop_route: false,
      reverse: false,
      finished: false,
      profile_samples: [],
      upcoming_step_m: 25,
      upcoming_origin_m: 0,
      upcoming_elev_m: [15, 16, 17],
    },
    { currentDistanceM: 150, currentElevM: 15, currentGradePct: 1 },
  );
  assert.ok(frame);
  assert.deepEqual(
    frame.pastRev.map((p) => p.dist),
    [100, 120, 140, 150],
  );
  assert.equal(frame.visMinE, 10);

  // Stale history ahead of curDist (> curDist + 1.0) is skipped cleanly.
  const resetFrame = computeSplitElevFrame(
    [{ power_w: 200, hr_bpm: 130, elev_m: 999, grade_pct: 5, distance_m: 500 }],
    {
      id: 'reset',
      name: 'Reset',
      current_wp: 0,
      total_wps: 10,
      distance_done_m: 10,
      distance_remaining_m: 1000,
      total_distance_m: 1010,
      distance_to_next_m: 100,
      loop_route: false,
      reverse: false,
      finished: false,
      profile_samples: [],
      upcoming_step_m: 25,
      upcoming_origin_m: 0,
      upcoming_elev_m: [10, 10, 10],
    },
    { currentDistanceM: 10, currentElevM: 10, currentGradePct: 0 },
  );
  assert.ok(resetFrame);
  assert.deepEqual(
    resetFrame.pastRev.map((p) => p.dist),
    [10],
  );
});
