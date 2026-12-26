/**
 * Pure SVG chart renderers for the `#ride` bike computer head unit.
 * Mirrors `crates/plugin/src/charts.rs` palettes and geometry.
 */

import { html, svg } from 'lit';
import {
  M_TO_FT,
  M_TO_MI,
  buildColoredRuns,
  classifyZone,
  effectiveFtp,
  gradeColor,
} from './telemetry-format.js';

/** 5-minute rolling window at 0.5 Hz (2 s cadence from bridge `MAX_HISTORY_POINTS = 150`). */
const POWER_WINDOW_SLOTS = 150;
const UPCOMING_WINDOW_M = 2000;
const ELEV_W = 420;
const ELEV_H = 96;
const ELEV_PAD_TOP = 28;
const ELEV_PAD_BOT = 6;
const ELEV_PAD_LEFT = 4;
const ELEV_PAD_RIGHT = 7;

export const ELEV_MIN_SPAN_M = 20.0;
export const ELEV_SNAP_M = 5.0;
export const ELEV_INIT_HEADROOM = 1.35;
export const ELEV_EXPAND_HEADROOM = 1.2;
export const ELEV_EXPAND_MARGIN_FRAC = 0.08;
export const ELEV_SHRINK_RATIO = 0.45;
export const ELEV_SHRINK_MIN_SPAN_M = 25.0;
export const ELEV_SHRINK_SLEW = 0.12;

/**
 * @typedef {import('./client.js').HistorySample} HistorySample
 * @typedef {import('./client.js').ActiveRouteSummary} ActiveRouteSummary
 * @typedef {{ lo: number; hi: number; initialized: boolean }} ElevRangeTracker
 * @typedef {{ lo: number; hi: number }} ElevRange
 * @typedef {{
 *   elevRange?: ElevRange | null;
 *   currentDistanceM?: number;
 *   currentElevM?: number;
 *   currentGradePct?: number;
 * }} SplitElevOptions
 * @typedef {{
 *   W: number;
 *   H: number;
 *   padTop: number;
 *   padBot: number;
 *   padLeft: number;
 *   padRight: number;
 *   plotH: number;
 *   yBase: number;
 *   nowX: number;
 *   leftW: number;
 *   rightW: number;
 *   windowM: number;
 *   pastWindowM: number;
 *   pxPerM: number;
 *   rawUpcomingPts: Array<{ d: number; elev: number }>;
 *   pastRev: Array<{ db: number; dist: number; elev: number; gradePct: number }>;
 *   dLast: number;
 *   riderE: number;
 *   nowGradePct: number;
 *   stopsBeforeWindow: boolean;
 *   hasElev: boolean;
 *   visMinE: number;
 *   visMaxE: number;
 *   tagTotalM: number;
 *   tagSpanM: number;
 * }} SplitElevFrame
 */

/** @param {number} v */
function clamp01(v) {
  return Math.max(0, Math.min(1, v));
}

/**
 * @param {number} minE
 * @param {number} maxE
 * @param {number} headroom
 * @returns {ElevRange}
 */
function snapOutwardRange(minE, maxE, headroom) {
  const rawSpan = Math.max(0, maxE - minE);
  const targetSpan = Math.max(ELEV_MIN_SPAN_M, rawSpan * headroom);
  const mid = (minE + maxE) * 0.5;
  const lo = Math.floor((mid - targetSpan * 0.5) / ELEV_SNAP_M + 1e-4) * ELEV_SNAP_M;
  const hi = Math.ceil((mid + targetSpan * 0.5) / ELEV_SNAP_M - 1e-4) * ELEV_SNAP_M;
  if (hi - lo < ELEV_MIN_SPAN_M) {
    return { lo, hi: lo + ELEV_MIN_SPAN_M };
  }
  return { lo, hi };
}

/**
 * Create an uninitialized hysteretic elevation Y-range tracker matching
 * `ElevRangeTracker::new` in `crates/plugin/src/charts.rs`.
 * @returns {ElevRangeTracker}
 */
export function createElevRangeTracker() {
  return { lo: 0, hi: ELEV_MIN_SPAN_M, initialized: false };
}

/**
 * Pure immutable step matching `ElevRangeTracker::update` in `crates/plugin/src/charts.rs`.
 * @param {ElevRangeTracker} tracker
 * @param {number} minE
 * @param {number} maxE
 * @returns {ElevRangeTracker}
 */
export function stepElevRangeTracker(tracker, minE, maxE) {
  if (!Number.isFinite(minE) || !Number.isFinite(maxE)) {
    return tracker;
  }
  const loIn = Math.min(minE, maxE);
  const hiIn = Math.max(minE, maxE);

  if (!tracker.initialized) {
    const snapped = snapOutwardRange(loIn, hiIn, ELEV_INIT_HEADROOM);
    return { lo: snapped.lo, hi: snapped.hi, initialized: true };
  }

  let lo = tracker.lo;
  let hi = tracker.hi;
  const curSpan = Math.max(ELEV_MIN_SPAN_M, hi - lo);
  const margin = curSpan * ELEV_EXPAND_MARGIN_FRAC;

  if (loIn < lo + margin || hiIn > hi - margin) {
    const cand = snapOutwardRange(loIn, hiIn, ELEV_EXPAND_HEADROOM);
    lo = Math.min(lo, cand.lo);
    hi = Math.max(hi, cand.hi);
  } else if (hiIn - loIn < ELEV_SHRINK_RATIO * curSpan && curSpan > ELEV_SHRINK_MIN_SPAN_M) {
    const ideal = snapOutwardRange(loIn, hiIn, ELEV_INIT_HEADROOM);
    lo += (ideal.lo - lo) * ELEV_SHRINK_SLEW;
    hi += (ideal.hi - hi) * ELEV_SHRINK_SLEW;
    if (hi - lo < ELEV_MIN_SPAN_M) {
      const mid = (lo + hi) * 0.5;
      lo = mid - ELEV_MIN_SPAN_M * 0.5;
      hi = mid + ELEV_MIN_SPAN_M * 0.5;
    }
  }

  return { lo, hi, initialized: true };
}

/**
 * Compute world-anchored split elevation geometry, monotonic past history,
 * clipped visible elevation bounds, and `NEXT · Δ` terrain tag stats.
 * Returns `null` when fewer than 2 finite upcoming samples or `upcoming_step_m <= 0`.
 * @param {HistorySample[]} samples
 * @param {ActiveRouteSummary | null | undefined} activeRoute
 * @param {SplitElevOptions} [opts]
 * @returns {SplitElevFrame | null}
 */
export function computeSplitElevFrame(samples, activeRoute, opts = {}) {
  const rawUpcoming = activeRoute?.upcoming_elev_m;
  const stepM = activeRoute?.upcoming_step_m ?? 0;
  if (
    !activeRoute ||
    !Array.isArray(rawUpcoming) ||
    rawUpcoming.length < 2 ||
    !Number.isFinite(stepM) ||
    stepM <= 0
  ) {
    return null;
  }

  const rawOrigin = activeRoute.upcoming_origin_m;
  const originM =
    typeof rawOrigin === 'number' && Number.isFinite(rawOrigin)
      ? Math.max(-stepM, Math.min(0, rawOrigin))
      : 0;
  const remRaw = activeRoute.distance_remaining_m;
  const remClamp =
    !activeRoute.loop_route && typeof remRaw === 'number' && Number.isFinite(remRaw) && remRaw >= 0
      ? remRaw
      : null;

  const upLen = rawUpcoming.length;
  /** @type {Array<{ d: number; elev: number }>} */
  const rawUpcomingPts = [];
  for (let i = 0; i < upLen; i += 1) {
    const e = rawUpcoming[i];
    if (!Number.isFinite(e)) continue;
    let d = originM + i * stepM;
    if (i + 1 === upLen && remClamp !== null) {
      d = Math.min(d, remClamp);
    }
    rawUpcomingPts.push({ d, elev: e });
  }
  if (rawUpcomingPts.length < 2) {
    return null;
  }

  const windowM = UPCOMING_WINDOW_M;
  const W = ELEV_W;
  const H = ELEV_H;
  const padTop = ELEV_PAD_TOP;
  const padBot = ELEV_PAD_BOT;
  const padLeft = ELEV_PAD_LEFT;
  const padRight = ELEV_PAD_RIGHT;
  const plotH = H - padTop - padBot;
  const yBase = H - padBot;
  const nowX = Math.round(padLeft + 0.4 * (W - padLeft - padRight));
  const leftW = nowX - padLeft;
  const rightW = W - padRight - nowX;
  const pxPerM = rightW / windowM;
  const pastWindowM = windowM * (leftW / rightW);

  const dLast = rawUpcomingPts[rawUpcomingPts.length - 1].d;
  let riderE = rawUpcomingPts[0].elev;
  let nowGradePct = 0;
  let matchedNow = false;
  let matchedNowGrade = false;
  for (let i = 0; i < rawUpcomingPts.length - 1; i += 1) {
    const p0 = rawUpcomingPts[i];
    const p1 = rawUpcomingPts[i + 1];
    if (p1.d > p0.d) {
      if (!matchedNow && p0.d <= 0 && p1.d >= 0) {
        const span = p1.d - p0.d;
        const t = clamp01(-p0.d / span);
        riderE = p0.elev + (p1.elev - p0.elev) * t;
        nowGradePct = ((p1.elev - p0.elev) / span) * 100;
        matchedNow = true;
      }
      if (!matchedNowGrade && p0.d <= 0 && p1.d > 0) {
        nowGradePct = ((p1.elev - p0.elev) / (p1.d - p0.d)) * 100;
        matchedNowGrade = true;
      }
    }
    if (matchedNow && matchedNowGrade) break;
  }
  if (!matchedNow && dLast < 0) {
    riderE = rawUpcomingPts[rawUpcomingPts.length - 1].elev;
  } else if (!matchedNow && rawUpcomingPts[1].d > rawUpcomingPts[0].d) {
    nowGradePct =
      ((rawUpcomingPts[1].elev - rawUpcomingPts[0].elev) /
        (rawUpcomingPts[1].d - rawUpcomingPts[0].d)) *
      100;
  }

  let curDist = 0;
  if (
    typeof opts.currentDistanceM === 'number' &&
    Number.isFinite(opts.currentDistanceM) &&
    opts.currentDistanceM >= 0
  ) {
    curDist = opts.currentDistanceM;
  } else {
    for (let i = samples.length - 1; i >= 0; i -= 1) {
      const d = samples[i].distance_m;
      if (typeof d === 'number' && Number.isFinite(d) && d >= 0) {
        curDist = d;
        break;
      }
    }
  }

  // Gather monotonic recent history backward from NOW up to one sample past `pastWindowM`.
  /** @type {Array<{ db: number; dist: number; elev: number; gradePct: number }>} */
  const pastRev = [];
  /** @type {number | null} */
  let olderDist = null;
  for (let i = samples.length - 1; i >= 0; i -= 1) {
    const s = samples[i];
    if (
      typeof s.distance_m !== 'number' ||
      !Number.isFinite(s.distance_m) ||
      !Number.isFinite(s.elev_m)
    ) {
      continue;
    }
    const d = Math.max(0, s.distance_m);
    if (d > curDist + 1.0) {
      break;
    }
    if (olderDist !== null && d > olderDist + 1e-3) {
      break;
    }
    const db = Math.max(0, curDist - d);
    pastRev.push({
      db,
      dist: d,
      elev: s.elev_m,
      gradePct: Number.isFinite(s.grade_pct) ? s.grade_pct : 0,
    });
    olderDist = d;
    if (db > pastWindowM) {
      break;
    }
  }
  pastRev.reverse();

  // Append live (currentDistanceM, currentElevM) at NOW_X so there is zero 2 s lag.
  // Preserves truthful absolute pos_z (never shifts to hide elevation mismatch vs route).
  if (typeof opts.currentElevM === 'number' && Number.isFinite(opts.currentElevM)) {
    const lastPast = pastRev.at(-1);
    const liveGrade =
      typeof opts.currentGradePct === 'number' && Number.isFinite(opts.currentGradePct)
        ? opts.currentGradePct
        : (lastPast?.gradePct ?? nowGradePct);
    if (!lastPast || curDist > lastPast.dist + 1e-3) {
      pastRev.push({ db: 0, dist: curDist, elev: opts.currentElevM, gradePct: liveGrade });
    } else if (Math.abs(curDist - lastPast.dist) <= 1e-3) {
      lastPast.elev = opts.currentElevM;
      lastPast.gradePct = liveGrade;
    }
  }

  // Strictly visible elevations across [-pastWindowM, min(windowM, dLast)].
  let visMinE = Number.POSITIVE_INFINITY;
  let visMaxE = Number.NEGATIVE_INFINITY;
  /** @param {number} e */
  const includeVis = (e) => {
    if (!Number.isFinite(e)) return;
    if (e < visMinE) visMinE = e;
    if (e > visMaxE) visMaxE = e;
  };
  for (let i = 0; i < pastRev.length; i += 1) {
    if (pastRev[i].db <= pastWindowM) {
      includeVis(pastRev[i].elev);
    }
    if (i + 1 < pastRev.length && pastRev[i].db > pastWindowM && pastRev[i + 1].db < pastWindowM) {
      const span = pastRev[i].db - pastRev[i + 1].db;
      if (span > 1e-6) {
        const t = clamp01((pastRev[i].db - pastWindowM) / span);
        includeVis(pastRev[i].elev + (pastRev[i + 1].elev - pastRev[i].elev) * t);
      }
    }
  }
  includeVis(riderE);
  for (let i = 0; i < rawUpcomingPts.length - 1; i += 1) {
    const p0 = rawUpcomingPts[i];
    const p1 = rawUpcomingPts[i + 1];
    if (p1.d <= 0 || p0.d >= windowM || p1.d <= p0.d) continue;
    const span = p1.d - p0.d;
    const ce0 = p0.d < 0 ? p0.elev + (p1.elev - p0.elev) * clamp01(-p0.d / span) : p0.elev;
    const ce1 =
      p1.d > windowM ? p0.elev + (p1.elev - p0.elev) * clamp01((windowM - p0.d) / span) : p1.elev;
    includeVis(ce0);
    includeVis(ce1);
  }

  // Upcoming terrain tag Δ matching `format_upcoming_terrain_tag` in `crates/plugin/src/hud.rs`.
  const tagTotalM = Math.max(0, Math.min(dLast, windowM));
  let tagMinE = Number.POSITIVE_INFINITY;
  let tagMaxE = Number.NEGATIVE_INFINITY;
  if (Number.isFinite(tagTotalM) && tagTotalM > 0) {
    for (let i = 0; i < rawUpcomingPts.length - 1; i += 1) {
      const p0 = rawUpcomingPts[i];
      const p1 = rawUpcomingPts[i + 1];
      if (p1.d <= 0 || p0.d >= tagTotalM || p1.d <= p0.d) continue;
      const span = p1.d - p0.d;
      const ce0 = p0.d < 0 ? p0.elev + (p1.elev - p0.elev) * clamp01(-p0.d / span) : p0.elev;
      const ce1 =
        p1.d > tagTotalM
          ? p0.elev + (p1.elev - p0.elev) * clamp01((tagTotalM - p0.d) / span)
          : p1.elev;
      if (ce0 < tagMinE) tagMinE = ce0;
      if (ce1 < tagMinE) tagMinE = ce1;
      if (ce0 > tagMaxE) tagMaxE = ce0;
      if (ce1 > tagMaxE) tagMaxE = ce1;
    }
  }
  const tagSpanM =
    Number.isFinite(tagMinE) && Number.isFinite(tagMaxE) ? Math.max(0, tagMaxE - tagMinE) : 0;
  const stopsBeforeWindow = !activeRoute.loop_route && dLast >= 0 && dLast < windowM - 1;
  const hasElev = Number.isFinite(visMinE) && Number.isFinite(visMaxE);

  return {
    W,
    H,
    padTop,
    padBot,
    padLeft,
    padRight,
    plotH,
    yBase,
    nowX,
    leftW,
    rightW,
    windowM,
    pastWindowM,
    pxPerM,
    rawUpcomingPts,
    pastRev,
    dLast,
    riderE,
    nowGradePct,
    stopsBeforeWindow,
    hasElev,
    visMinE,
    visMaxE,
    tagTotalM,
    tagSpanM,
  };
}

/**
 * Inline SVG 5-minute Power + HR chart mirroring `crates/plugin/src/charts.rs`.
 * Right margin is inset to `W - 7` so the live dot never clips or collides with `FTP`.
 * @param {HistorySample[]} samples
 * @param {number} ftpW
 */
export function renderPowerHrChart(samples, ftpW) {
  const W = 420;
  const H = 96;
  const padTop = 26;
  const padBot = 6;
  const padLeft = 4;
  const padRight = 7;
  const plotH = H - padTop - padBot;
  const yBase = H - padBot;
  const ftp = effectiveFtp(ftpW);
  const n = samples.length;

  let maxP = ftp * 1.3;
  let minHr = Number.POSITIVE_INFINITY;
  let maxHr = Number.NEGATIVE_INFINITY;
  for (const s of samples) {
    if (s.power_w * 1.08 > maxP) maxP = s.power_w * 1.08;
    if (s.hr_bpm > 0) {
      if (s.hr_bpm < minHr) minHr = s.hr_bpm;
      if (s.hr_bpm > maxHr) maxHr = s.hr_bpm;
    }
  }
  maxP = Math.max(maxP, ftp * 1.25, 50);

  /** @param {number} p */
  const yForPower = (p) => padTop + plotH * (1 - Math.max(0, Math.min(1, p / maxP)));
  const ftpY = yForPower(ftp);

  const windowSlots = Math.max(POWER_WINDOW_SLOTS, n);
  const xStep = (W - padLeft - padRight) / Math.max(1, windowSlots - 1);
  /** @param {number} i */
  const xForIdx = (i) => W - padRight - (n - 1 - i) * xStep;

  /** @type {Array<{ x: number; y: number }>} */
  const pwrPts = [];
  for (let i = 0; i < n; i += 1) {
    pwrPts.push({ x: xForIdx(i), y: yForPower(samples[i].power_w) });
  }

  const runs = buildColoredRuns(
    pwrPts,
    (i) => classifyZone((samples[i].power_w + samples[i + 1].power_w) * 0.5, ftp).color,
    yBase,
  );

  const singlePwr = n === 1 ? samples[0] : null;
  const singleZone = singlePwr ? classifyZone(singlePwr.power_w, ftp) : null;
  const singleY = singlePwr ? yForPower(singlePwr.power_w) : yBase;

  /** @type {string[]} */
  const hrPaths = [];
  /** @type {{ x: number; y: number } | null} */
  let hrLastPt = null;
  if (Number.isFinite(minHr) && Number.isFinite(maxHr)) {
    const hrLo = Math.max(30, Math.min(minHr - 10, 100));
    const hrHi = Math.max(hrLo + 10, Math.max(maxHr + 10, 185));
    const hrSpan = hrHi - hrLo;
    /** @param {number} hr */
    const yForHr = (hr) => padTop + plotH * (1 - Math.max(0, Math.min(1, (hr - hrLo) / hrSpan)));

    if (n === 1 && samples[0].hr_bpm > 0) {
      const y = yForHr(samples[0].hr_bpm);
      hrPaths.push(
        `M ${(W - padRight - 21).toFixed(1)} ${y.toFixed(1)} L ${(W - padRight).toFixed(1)} ${y.toFixed(1)}`,
      );
      hrLastPt = { x: W - padRight, y };
    } else {
      let cur = '';
      for (let i = 0; i < n; i += 1) {
        const hr = samples[i].hr_bpm;
        if (hr > 0) {
          const x = xForIdx(i);
          const y = yForHr(hr);
          cur +=
            cur === '' ? `M ${x.toFixed(1)} ${y.toFixed(1)}` : ` L ${x.toFixed(1)} ${y.toFixed(1)}`;
          hrLastPt = { x, y };
        } else if (cur !== '') {
          hrPaths.push(cur);
          cur = '';
        }
      }
      if (cur !== '') hrPaths.push(cur);
    }
  }

  const lastPwrPt = n > 0 ? pwrPts[n - 1] : null;
  const lastPwrZone = n > 0 ? classifyZone(samples[n - 1].power_w, ftp) : null;

  return html`
    <div class="chart-well" data-testid="chart-power-hr">
      <svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="none" role="img" aria-label="5-minute power and heart rate chart">
        ${[0.25, 0.5, 0.75].map(
          (frac) => svg`
            <line
              class="chart-gridline"
              x1="0"
              y1=${(padTop + plotH * frac).toFixed(1)}
              x2=${W}
              y2=${(padTop + plotH * frac).toFixed(1)}
            />
          `,
        )}
        <line
          class="chart-ftp-line"
          x1="0"
          y1=${ftpY.toFixed(1)}
          x2=${W}
          y2=${ftpY.toFixed(1)}
        />
        ${
          singlePwr && singleZone
            ? svg`
                <rect
                  x=${W - padRight - 21}
                  y=${singleY.toFixed(1)}
                  width="21"
                  height=${Math.max(1, yBase - singleY).toFixed(1)}
                  fill=${singleZone.color}
                  fill-opacity="0.24"
                />
                <line
                  class="chart-stroke"
                  x1=${W - padRight - 21}
                  y1=${singleY.toFixed(1)}
                  x2=${W - padRight}
                  y2=${singleY.toFixed(1)}
                  stroke=${singleZone.color}
                />
              `
            : runs.map(
                (run) => svg`
                  <path d=${run.areaD} fill=${run.color} fill-opacity="0.22" />
                  <path
                    class="chart-stroke"
                    d=${run.lineD}
                    fill="none"
                    stroke=${run.color}
                    stroke-linejoin="round"
                    stroke-linecap="round"
                  />
                `,
              )
        }
        ${hrPaths.map(
          (d) => svg`
            <path
              class="chart-hr-stroke"
              d=${d}
              fill="none"
              stroke="#fb7185"
              stroke-opacity="0.92"
              stroke-linejoin="round"
              stroke-linecap="round"
            />
          `,
        )}
      </svg>
      ${
        lastPwrPt && lastPwrZone
          ? html`<span
              class="chart-dot"
              style="left: ${((lastPwrPt.x / W) * 100).toFixed(2)}%; top: ${((lastPwrPt.y / H) * 100).toFixed(2)}%; --dot-color: ${lastPwrZone.color}"
              aria-hidden="true"
            ></span>`
          : null
      }
      ${
        hrLastPt
          ? html`<span
              class="chart-dot is-hr"
              style="left: ${((hrLastPt.x / W) * 100).toFixed(2)}%; top: ${((hrLastPt.y / H) * 100).toFixed(2)}%; --dot-color: #fb7185"
              aria-hidden="true"
            ></span>`
          : null
      }
      <span class="chart-tag chart-tag-tl">5 min</span>
      <span class="chart-tag chart-tag-tr">FTP ${ftp.toFixed(0)} W</span>
    </div>
  `;
}

/**
 * Inline SVG Elevation + Grade profile.
 * When an active route supplies `upcoming_elev_m` + `upcoming_step_m`, splits at `NOW_X`
 * (40% recent ridden history plotted by distance behind `NOW`, 60% world-anchored upcoming
 * 2 km terrain at identical `px/m` scale) using a shared hysteretic Y elevation range.
 * Otherwise renders the classic 5-minute past profile mirroring `crates/plugin/src/charts.rs`.
 * @param {HistorySample[]} samples
 * @param {boolean} isImperial
 * @param {ActiveRouteSummary | null} [activeRoute]
 * @param {SplitElevOptions} [opts]
 */
export function renderElevGradeChart(samples, isImperial, activeRoute = null, opts = {}) {
  const W = ELEV_W;
  const H = ELEV_H;
  const padTop = ELEV_PAD_TOP;
  const padBot = ELEV_PAD_BOT;
  const padLeft = ELEV_PAD_LEFT;
  const padRight = ELEV_PAD_RIGHT;
  const plotH = H - padTop - padBot;
  const yBase = H - padBot;
  const n = samples.length;
  const elevUnit = isImperial ? 'ft' : 'm';

  const frame = computeSplitElevFrame(samples, activeRoute, opts);
  if (frame) {
    const {
      nowX,
      leftW,
      rightW,
      windowM,
      pastWindowM,
      pxPerM,
      rawUpcomingPts,
      pastRev,
      dLast,
      riderE,
      nowGradePct,
      stopsBeforeWindow,
      hasElev,
      visMinE,
      visMaxE,
      tagTotalM,
      tagSpanM,
    } = frame;

    const passedRange =
      opts.elevRange &&
      Number.isFinite(opts.elevRange.lo) &&
      Number.isFinite(opts.elevRange.hi) &&
      opts.elevRange.hi > opts.elevRange.lo
        ? opts.elevRange
        : null;
    const resolvedRange = passedRange
      ? passedRange
      : hasElev
        ? stepElevRangeTracker(createElevRangeTracker(), visMinE, visMaxE)
        : { lo: 0, hi: ELEV_MIN_SPAN_M };
    const eLo = resolvedRange.lo;
    const eSpan = Math.max(ELEV_MIN_SPAN_M, resolvedRange.hi - resolvedRange.lo);
    /** @param {number} e */
    const yForElev = (e) => padTop + plotH * (1 - clamp01((e - eLo) / eSpan));

    const pN = pastRev.length;
    const isPastStub = pN === 1 || (pN >= 2 && pastRev[0].db - pastRev[pN - 1].db <= 1e-3);
    const pastLast = pN > 0 ? pastRev[pN - 1] : null;
    const showPastStub = Boolean(isPastStub && pastLast && pastLast.db <= pastWindowM);
    const pastStubEndX = pastLast
      ? Math.max(padLeft, Math.min(nowX, nowX - pastLast.db * pxPerM))
      : nowX;
    const pastStubStartX = Math.max(padLeft, pastStubEndX - 8);
    const pastStubY = pastLast ? yForElev(pastLast.elev) : yBase;
    const pastStubCol = pastLast ? gradeColor(pastLast.gradePct) : '#cbd5e1';

    const pastPts = isPastStub
      ? []
      : pastRev.map((p) => ({
          x: nowX - p.db * pxPerM,
          y: yForElev(p.elev),
        }));
    const pastRuns = buildColoredRuns(
      pastPts,
      (i) => gradeColor((pastRev[i].gradePct + pastRev[i + 1].gradePct) * 0.5),
      yBase,
    );

    const upcomingPts = rawUpcomingPts.map((u) => ({
      x: nowX + (u.d / windowM) * rightW,
      y: yForElev(u.elev),
    }));
    const upcomingRuns = buildColoredRuns(
      upcomingPts,
      (i) => {
        const dd = rawUpcomingPts[i + 1].d - rawUpcomingPts[i].d;
        const dz = rawUpcomingPts[i + 1].elev - rawUpcomingPts[i].elev;
        return gradeColor(dd > 0 ? (dz / dd) * 100 : 0);
      },
      yBase,
    );

    const finishX = nowX + (dLast / windowM) * rightW;
    const nowY = yForElev(riderE);
    const nowCol = gradeColor(nowGradePct);

    const distLabel = isImperial
      ? `${(tagTotalM * M_TO_MI).toFixed(1)} mi`
      : `${(tagTotalM / 1000).toFixed(1)} km`;
    const spanVal = tagSpanM * (isImperial ? M_TO_FT : 1);

    return html`
      <div class="chart-well" data-testid="chart-elev-grade" data-has-upcoming="true">
        <svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="none" role="img" aria-label="Recent and upcoming 2 km elevation and slope grade profile">
          <defs>
            <clipPath id="elev-past-clip">
              <rect x=${padLeft} y="0" width=${Math.max(0, leftW)} height=${H} />
            </clipPath>
            <clipPath id="elev-upcoming-clip">
              <rect x=${nowX} y="0" width=${Math.max(0, rightW)} height=${H} />
            </clipPath>
          </defs>
          ${[0.25, 0.5, 0.75].map(
            (frac) => svg`
              <line
                class="chart-gridline"
                x1="0"
                y1=${(padTop + plotH * frac).toFixed(1)}
                x2=${W}
                y2=${(padTop + plotH * frac).toFixed(1)}
              />
            `,
          )}
          <g clip-path="url(#elev-past-clip)">
            ${
              showPastStub
                ? svg`
                    <rect
                      x=${pastStubStartX.toFixed(1)}
                      y=${pastStubY.toFixed(1)}
                      width=${Math.max(0, pastStubEndX - pastStubStartX).toFixed(1)}
                      height=${Math.max(1, yBase - pastStubY).toFixed(1)}
                      fill=${pastStubCol}
                      fill-opacity="0.14"
                    />
                    <line
                      class="chart-stroke"
                      x1=${pastStubStartX.toFixed(1)}
                      y1=${pastStubY.toFixed(1)}
                      x2=${pastStubEndX.toFixed(1)}
                      y2=${pastStubY.toFixed(1)}
                      stroke=${pastStubCol}
                      stroke-opacity="0.55"
                    />
                  `
                : pastRuns.map(
                    (run) => svg`
                      <path d=${run.areaD} fill=${run.color} fill-opacity="0.14" />
                      <path
                        class="chart-stroke"
                        d=${run.lineD}
                        fill="none"
                        stroke=${run.color}
                        stroke-opacity="0.55"
                        stroke-linejoin="round"
                        stroke-linecap="round"
                      />
                    `,
                  )
            }
          </g>
          <g clip-path="url(#elev-upcoming-clip)">
            ${upcomingRuns.map(
              (run) => svg`
                <path d=${run.areaD} fill=${run.color} fill-opacity="0.28" />
                <path
                  class="chart-stroke"
                  d=${run.lineD}
                  fill="none"
                  stroke=${run.color}
                  stroke-linejoin="round"
                  stroke-linecap="round"
                />
              `,
            )}
          </g>
          ${
            stopsBeforeWindow
              ? svg`
                  <line
                    x1=${finishX.toFixed(1)}
                    y1=${padTop}
                    x2=${finishX.toFixed(1)}
                    y2=${yBase}
                    stroke="rgba(245, 158, 11, 0.58)"
                    stroke-width="1"
                    stroke-dasharray="3 2"
                    vector-effect="non-scaling-stroke"
                  />
                `
              : null
          }
          <line
            x1=${nowX}
            y1=${padTop}
            x2=${nowX}
            y2=${yBase}
            stroke="rgba(226, 232, 240, 0.52)"
            stroke-width="1"
            vector-effect="non-scaling-stroke"
          />
        </svg>
        <span
          class="chart-dot"
          style="left: ${((nowX / W) * 100).toFixed(2)}%; top: ${((nowY / H) * 100).toFixed(2)}%; --dot-color: ${nowCol}"
          aria-hidden="true"
        ></span>
        <span
          class="chart-now-tag"
          style="left: ${((nowX / W) * 100).toFixed(2)}%"
          aria-hidden="true"
        >NOW</span>
        <span class="chart-tag chart-tag-tr" data-testid="elev-chart-upcoming">NEXT ${distLabel} · Δ ${spanVal.toFixed(0)} ${elevUnit}</span>
      </div>
    `;
  }

  let minE = Number.POSITIVE_INFINITY;
  let maxE = Number.NEGATIVE_INFINITY;
  for (const s of samples) {
    if (s.elev_m < minE) minE = s.elev_m;
    if (s.elev_m > maxE) maxE = s.elev_m;
  }

  const hasElev = n > 0 && Number.isFinite(minE) && Number.isFinite(maxE);
  const rawSpan = hasElev ? maxE - minE : 0;
  let eLo = -5;
  let eHi = 5;
  if (hasElev) {
    if (rawSpan < 10) {
      const mid = (minE + maxE) * 0.5;
      eLo = mid - 5;
      eHi = mid + 5;
    } else {
      const pad = rawSpan * 0.14;
      eLo = minE - pad;
      eHi = maxE + pad;
    }
  }
  const eSpan = Math.max(10, eHi - eLo);
  /** @param {number} e */
  const yForElev = (e) => padTop + plotH * (1 - Math.max(0, Math.min(1, (e - eLo) / eSpan)));

  const windowSlots = Math.max(POWER_WINDOW_SLOTS, n);
  const xStep = (W - padLeft - padRight) / Math.max(1, windowSlots - 1);
  /** @param {number} i */
  const xForIdx = (i) => W - padRight - (n - 1 - i) * xStep;

  /** @type {Array<{ x: number; y: number }>} */
  const elevPts = [];
  for (let i = 0; i < n; i += 1) {
    elevPts.push({ x: xForIdx(i), y: yForElev(samples[i].elev_m) });
  }

  const runs = buildColoredRuns(
    elevPts,
    (i) => gradeColor((samples[i].grade_pct + samples[i + 1].grade_pct) * 0.5),
    yBase,
  );

  const single = n === 1 ? samples[0] : null;
  const singleCol = single ? gradeColor(single.grade_pct) : '#cbd5e1';
  const singleY = single ? yForElev(single.elev_m) : yBase;

  const lastPt = n > 0 ? elevPts[n - 1] : null;
  const lastCol = n > 0 ? gradeColor(samples[n - 1].grade_pct) : '#cbd5e1';

  const spanVal = rawSpan * (isImperial ? M_TO_FT : 1);

  return html`
    <div class="chart-well" data-testid="chart-elev-grade">
      <svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="none" role="img" aria-label="5-minute elevation and slope grade profile">
        ${[0.25, 0.5, 0.75].map(
          (frac) => svg`
            <line
              class="chart-gridline"
              x1="0"
              y1=${(padTop + plotH * frac).toFixed(1)}
              x2=${W}
              y2=${(padTop + plotH * frac).toFixed(1)}
            />
          `,
        )}
        ${
          single
            ? svg`
                <rect
                  x=${W - padRight - 21}
                  y=${singleY.toFixed(1)}
                  width="21"
                  height=${Math.max(1, yBase - singleY).toFixed(1)}
                  fill=${singleCol}
                  fill-opacity="0.24"
                />
                <line
                  class="chart-stroke"
                  x1=${W - padRight - 21}
                  y1=${singleY.toFixed(1)}
                  x2=${W - padRight}
                  y2=${singleY.toFixed(1)}
                  stroke=${singleCol}
                />
              `
            : runs.map(
                (run) => svg`
                  <path d=${run.areaD} fill=${run.color} fill-opacity="0.24" />
                  <path
                    class="chart-stroke"
                    d=${run.lineD}
                    fill="none"
                    stroke=${run.color}
                    stroke-linejoin="round"
                    stroke-linecap="round"
                  />
                `,
              )
        }
      </svg>
      ${
        lastPt
          ? html`<span
              class="chart-dot"
              style="left: ${((lastPt.x / W) * 100).toFixed(2)}%; top: ${((lastPt.y / H) * 100).toFixed(2)}%; --dot-color: ${lastCol}"
              aria-hidden="true"
            ></span>`
          : null
      }
      <span class="chart-tag chart-tag-tr">Δ ${spanVal.toFixed(0)} ${elevUnit}</span>
    </div>
  `;
}

/**
 * Clean bottom-strip SVG elevation & progress sparkline for the Route-Mode `DIST` cell.
 * Confined to the bottom 14 px strip below the text so it never overlaps `22.9 mi 140.1 LEFT`.
 * Brighter sky-cyan on completed `0..progress`, muted slate on remaining `progress..1`.
 * @param {number[]} samples
 * @param {number} progress
 */
export function renderRouteSparkline(samples, progress) {
  const W = 200;
  const H = 14;
  const yTop = 2;
  const yBot = 13;
  const spanY = yBot - yTop;
  const clampedP = Math.max(0, Math.min(1, Number.isFinite(progress) ? progress : 0));
  const splitX = clampedP * W;

  const pts = Array.isArray(samples) && samples.length >= 2 ? samples : [128, 128];
  const n = pts.length;
  let lineD = '';
  for (let i = 0; i < n; i += 1) {
    const x = (i / (n - 1)) * W;
    const norm = Math.max(0, Math.min(1, pts[i] / 255));
    const y = yBot - norm * spanY;
    lineD += i === 0 ? `M ${x.toFixed(1)} ${y.toFixed(1)}` : ` L ${x.toFixed(1)} ${y.toFixed(1)}`;
  }
  const areaD = `${lineD} L ${W} ${H} L 0 ${H} Z`;

  return html`
    <svg
      class="route-sparkline"
      data-testid="route-sparkline"
      viewBox="0 0 ${W} ${H}"
      preserveAspectRatio="none"
      aria-hidden="true"
    >
      <defs>
        <clipPath id="route-done-clip">
          <rect x="0" y="0" width=${splitX.toFixed(1)} height=${H} />
        </clipPath>
        <clipPath id="route-rem-clip">
          <rect x=${splitX.toFixed(1)} y="0" width=${(W - splitX).toFixed(1)} height=${H} />
        </clipPath>
      </defs>
      <g clip-path="url(#route-done-clip)">
        <path d=${areaD} fill="#38bdf8" fill-opacity="0.22" />
        <path
          d=${lineD}
          fill="none"
          stroke="#38bdf8"
          stroke-opacity="0.78"
          stroke-width="1.6"
          vector-effect="non-scaling-stroke"
        />
      </g>
      <g clip-path="url(#route-rem-clip)">
        <path d=${areaD} fill="#64748b" fill-opacity="0.16" />
        <path
          d=${lineD}
          fill="none"
          stroke="#94a3b8"
          stroke-opacity="0.38"
          stroke-width="1.4"
          vector-effect="non-scaling-stroke"
        />
      </g>
      ${
        clampedP > 0.01 && clampedP < 0.99
          ? svg`
              <line
                x1=${splitX.toFixed(1)}
                y1=${yTop}
                x2=${splitX.toFixed(1)}
                y2=${H}
                stroke="#7dd3fc"
                stroke-opacity="0.6"
                stroke-width="1"
                vector-effect="non-scaling-stroke"
              />
            `
          : null
      }
    </svg>
  `;
}
