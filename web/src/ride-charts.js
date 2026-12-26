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
/** 2-minute recent past window on split upcoming terrain chart at 0.5 Hz. */
const PAST_SPLIT_SLOTS = 60;

/**
 * @typedef {import('./client.js').HistorySample} HistorySample
 * @typedef {import('./client.js').ActiveRouteSummary} ActiveRouteSummary
 */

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
 * (40% recent ridden history on the left, 60% upcoming 2 km terrain on the right) using one
 * shared Y elevation range so there is zero jump at `NOW_X`.
 * Otherwise renders the classic 5-minute past profile mirroring `crates/plugin/src/charts.rs`.
 * @param {HistorySample[]} samples
 * @param {boolean} isImperial
 * @param {ActiveRouteSummary | null} [activeRoute]
 */
export function renderElevGradeChart(samples, isImperial, activeRoute = null) {
  const W = 420;
  const H = 96;
  const padTop = 28;
  const padBot = 6;
  const padLeft = 4;
  const padRight = 7;
  const plotH = H - padTop - padBot;
  const yBase = H - padBot;
  const n = samples.length;
  const elevUnit = isImperial ? 'ft' : 'm';

  const rawUpcoming = activeRoute?.upcoming_elev_m;
  const upcomingStepM = activeRoute?.upcoming_step_m ?? 0;
  const hasUpcoming =
    Boolean(activeRoute) &&
    Array.isArray(rawUpcoming) &&
    rawUpcoming.length >= 2 &&
    Number.isFinite(upcomingStepM) &&
    upcomingStepM > 0;

  if (hasUpcoming && rawUpcoming) {
    const windowM = 2000;
    const nowX = Math.round(padLeft + 0.4 * (W - padLeft - padRight));
    const leftW = nowX - padLeft;
    const rightW = W - padRight - nowX;

    /** @type {Array<{ d: number; elev: number }>} */
    const upcomingSamples = [];
    for (let i = 0; i < rawUpcoming.length; i += 1) {
      const e = rawUpcoming[i];
      if (!Number.isFinite(e)) continue;
      const d = i * upcomingStepM;
      if (d > windowM) {
        const prev = upcomingSamples.at(-1);
        if (prev && prev.d < windowM && d > prev.d) {
          const t = (windowM - prev.d) / (d - prev.d);
          upcomingSamples.push({ d: windowM, elev: prev.elev + (e - prev.elev) * t });
        }
        break;
      }
      upcomingSamples.push({ d, elev: e });
    }

    if (upcomingSamples.length >= 2) {
      const pastSamples = n > PAST_SPLIT_SLOTS ? samples.slice(n - PAST_SPLIT_SLOTS) : samples;
      const pN = pastSamples.length;

      let minE = Number.POSITIVE_INFINITY;
      let maxE = Number.NEGATIVE_INFINITY;
      for (const s of pastSamples) {
        if (Number.isFinite(s.elev_m)) {
          if (s.elev_m < minE) minE = s.elev_m;
          if (s.elev_m > maxE) maxE = s.elev_m;
        }
      }
      for (const u of upcomingSamples) {
        if (u.elev < minE) minE = u.elev;
        if (u.elev > maxE) maxE = u.elev;
      }

      const hasElev = Number.isFinite(minE) && Number.isFinite(maxE);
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

      const pastStep = leftW / Math.max(1, PAST_SPLIT_SLOTS - 1);
      /** @param {number} i */
      const xForPastIdx = (i) => nowX - (pN - 1 - i) * pastStep;
      /** @type {Array<{ x: number; y: number }>} */
      const pastPts = [];
      for (let i = 0; i < pN; i += 1) {
        pastPts.push({ x: xForPastIdx(i), y: yForElev(pastSamples[i].elev_m) });
      }
      const pastRuns = buildColoredRuns(
        pastPts,
        (i) => gradeColor((pastSamples[i].grade_pct + pastSamples[i + 1].grade_pct) * 0.5),
        yBase,
      );

      const upcomingPts = upcomingSamples.map((u) => ({
        x: nowX + (u.d / windowM) * rightW,
        y: yForElev(u.elev),
      }));
      const upcomingRuns = buildColoredRuns(
        upcomingPts,
        (i) => {
          const dd = Math.max(1, upcomingSamples[i + 1].d - upcomingSamples[i].d);
          const dz = upcomingSamples[i + 1].elev - upcomingSamples[i].elev;
          return gradeColor((dz / dd) * 100);
        },
        yBase,
      );

      const upcomingEndD = upcomingSamples[upcomingSamples.length - 1].d;
      const stopsBeforeWindow = upcomingEndD < windowM - 1;
      const finishX = nowX + (upcomingEndD / windowM) * rightW;

      const nowY = yForElev(upcomingSamples[0].elev);
      const nowDd = Math.max(1, upcomingSamples[1].d - upcomingSamples[0].d);
      const nowDz = upcomingSamples[1].elev - upcomingSamples[0].elev;
      const nowCol = gradeColor((nowDz / nowDd) * 100);

      const shownWindowM = Math.min(windowM, upcomingEndD);
      const distLabel = isImperial
        ? `${(shownWindowM * M_TO_MI).toFixed(1)} mi`
        : `${(shownWindowM / 1000).toFixed(1)} km`;
      const spanVal = rawSpan * (isImperial ? M_TO_FT : 1);

      return html`
        <div class="chart-well" data-testid="chart-elev-grade" data-has-upcoming="true">
          <svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="none" role="img" aria-label="Recent and upcoming 2 km elevation and slope grade profile">
            <defs>
              <clipPath id="elev-past-clip">
                <rect x=${padLeft} y="0" width=${Math.max(0, nowX - padLeft)} height=${H} />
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
              ${pastRuns.map(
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
              )}
            </g>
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
