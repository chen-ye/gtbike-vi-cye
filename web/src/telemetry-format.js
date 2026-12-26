/**
 * Shared pure telemetry formatting, physics/zone classification, and ride-reset helpers.
 * Zero DOM, Lit, or network dependencies.
 */

/**
 * @typedef {import('./client.js').BikeCatalogEntry} BikeCatalogEntry
 */

export const KMH_TO_MPH = 0.621371192;
export const M_TO_MI = 1 / 1609.344;
export const M_TO_FT = 3.2808399;
export const KG_TO_LB = 2.20462262;
export const DEFAULT_FTP_W = 250;
export const HISTORY_CAPACITY = 300;
export const SPEED_DIV_ENTER_KMH = 1.3;
export const SPEED_DIV_EXIT_KMH = 0.5;
export const SPEED_DIV_STOP_KMH = 0.3;
export const SPEED_DIV_ENTER_DWELL_MS = 1000;
export const SPEED_DIV_EXIT_DWELL_MS = 2000;

/**
 * @typedef {{ visible: boolean; pendingSinceMs: number | null; nextCheckDelayMs: number | null }} SpeedDivergenceGate
 */

/** @returns {SpeedDivergenceGate} */
export function createSpeedDivergenceGate() {
  return { visible: false, pendingSinceMs: null, nextCheckDelayMs: null };
}

/**
 * Hysteresis + dwell debounce gate for the `IN-GAME` speed divergence sub-readout.
 * Operates in canonical km/h to stay consistent with the in-game HUD across unit switches.
 * @param {SpeedDivergenceGate} gate
 * @param {number} virtualKmh
 * @param {number} actualKmh
 * @param {boolean} onBike
 * @param {number} nowMs
 * @returns {SpeedDivergenceGate}
 */
export function stepSpeedDivergenceGate(gate, virtualKmh, actualKmh, onBike, nowMs) {
  if (!onBike) {
    return { visible: false, pendingSinceMs: null, nextCheckDelayMs: null };
  }
  const v = Number.isFinite(virtualKmh) ? Math.max(0, virtualKmh) : 0;
  const a = Number.isFinite(actualKmh) ? Math.max(0, actualKmh) : 0;
  const diffKmh = v < SPEED_DIV_STOP_KMH && a < SPEED_DIV_STOP_KMH ? 0 : Math.abs(v - a);
  const t = Number.isFinite(nowMs) ? nowMs : 0;

  if (!gate.visible) {
    if (diffKmh >= SPEED_DIV_ENTER_KMH) {
      const since = gate.pendingSinceMs !== null ? gate.pendingSinceMs : t;
      const elapsed = Math.max(0, t - since);
      if (elapsed >= SPEED_DIV_ENTER_DWELL_MS) {
        return { visible: true, pendingSinceMs: null, nextCheckDelayMs: null };
      }
      return {
        visible: false,
        pendingSinceMs: since,
        nextCheckDelayMs: SPEED_DIV_ENTER_DWELL_MS - elapsed,
      };
    }
    return { visible: false, pendingSinceMs: null, nextCheckDelayMs: null };
  }

  if (diffKmh <= SPEED_DIV_EXIT_KMH) {
    const since = gate.pendingSinceMs !== null ? gate.pendingSinceMs : t;
    const elapsed = Math.max(0, t - since);
    if (elapsed >= SPEED_DIV_EXIT_DWELL_MS) {
      return { visible: false, pendingSinceMs: null, nextCheckDelayMs: null };
    }
    return {
      visible: true,
      pendingSinceMs: since,
      nextCheckDelayMs: SPEED_DIV_EXIT_DWELL_MS - elapsed,
    };
  }
  return { visible: true, pendingSinceMs: null, nextCheckDelayMs: null };
}

/** @type {ReadonlyArray<BikeCatalogEntry>} */
export const DEFAULT_BIKE_CATALOG = Object.freeze([
  {
    index: 0,
    id: 'tribike',
    brand: 'Endurex',
    name: 'Aerobike',
    archetype: 'Road',
    weight_kg: 7.5,
    cda: 0.36,
    paved_crr_mult: 1.0,
    offroad_crr_mult: 1.5,
  },
  {
    index: 1,
    id: 'scorcher',
    brand: 'Del Perro',
    name: 'Scorcher',
    archetype: 'Classic MTB',
    weight_kg: 13.5,
    cda: 0.5,
    paved_crr_mult: 1.45,
    offroad_crr_mult: 0.72,
  },
  {
    index: 2,
    id: 'erode',
    brand: 'Del Perro',
    name: 'Erode',
    archetype: 'Modern MTB',
    weight_kg: 11.5,
    cda: 0.46,
    paved_crr_mult: 1.35,
    offroad_crr_mult: 0.7,
  },
  {
    index: 3,
    id: 'cruiser',
    brand: 'Walter',
    name: 'Cruiser',
    archetype: 'Beach Cruiser',
    weight_kg: 16.0,
    cda: 0.6,
    paved_crr_mult: 1.45,
    offroad_crr_mult: 0.8,
  },
  {
    index: 4,
    id: 'bmx',
    brand: 'Tuff',
    name: 'BMX',
    archetype: 'BMX',
    weight_kg: 11.0,
    cda: 0.54,
    paved_crr_mult: 1.25,
    offroad_crr_mult: 0.95,
  },
  {
    index: 5,
    id: 'gravel',
    brand: 'Endurex',
    name: 'Gravel',
    archetype: 'Gravel',
    weight_kg: 9.0,
    cda: 0.41,
    paved_crr_mult: 1.1,
    offroad_crr_mult: 0.82,
  },
]);

/**
 * Exact 7-zone Coggan FTP palette matching `crates/plugin/src/charts.rs`.
 * @type {ReadonlyArray<{ idx: number; short: string; tag: string; color: string }>}
 */
export const ZONES = Object.freeze([
  { idx: 0, short: 'Z1', tag: 'Z1 RCV', color: '#94a3b8' },
  { idx: 1, short: 'Z2', tag: 'Z2 END', color: '#38bdf8' },
  { idx: 2, short: 'Z3', tag: 'Z3 TMP', color: '#22c55e' },
  { idx: 3, short: 'Z4', tag: 'Z4 THR', color: '#facc15' },
  { idx: 4, short: 'Z5', tag: 'Z5 VO2', color: '#fb923c' },
  { idx: 5, short: 'Z6', tag: 'Z6 ANA', color: '#f43f5e' },
  { idx: 6, short: 'Z7', tag: 'Z7 NEU', color: '#c084fc' },
]);

/** @param {number} ftpW */
export function effectiveFtp(ftpW) {
  return Number.isFinite(ftpW) && ftpW > 0 ? ftpW : DEFAULT_FTP_W;
}

/**
 * @param {number} powerW
 * @param {number} ftpW
 */
export function classifyZone(powerW, ftpW) {
  const ftp = effectiveFtp(ftpW);
  const p = Number.isFinite(powerW) ? Math.max(0, powerW) : 0;
  const ratio = p / ftp;
  if (ratio <= 0.55) return ZONES[0];
  if (ratio <= 0.75) return ZONES[1];
  if (ratio <= 0.9) return ZONES[2];
  if (ratio <= 1.05) return ZONES[3];
  if (ratio <= 1.2) return ZONES[4];
  if (ratio <= 1.5) return ZONES[5];
  return ZONES[6];
}

/**
 * Canonical grade color bands matching `gradeColor` and `crates/plugin/src/charts.rs`.
 * @type {ReadonlyArray<{ id: 'descent' | 'flat' | 'moderate' | 'steep'; label: string; range: string; color: string }>}
 */
export const GRADE_BANDS = Object.freeze([
  Object.freeze({ id: 'descent', label: 'Descent', range: '≤ -1%', color: '#22c55e' }),
  Object.freeze({ id: 'flat', label: 'Flat / Rolling', range: '-1% to 3%', color: '#cbd5e1' }),
  Object.freeze({ id: 'moderate', label: 'Climb', range: '3% to 8%', color: '#f59e0b' }),
  Object.freeze({ id: 'steep', label: 'Steep', range: '≥ 8%', color: '#ef4444' }),
]);

/**
 * Exact slope grade palette matching `crates/plugin/src/charts.rs`.
 * @param {number} gradePct
 */
export function gradeColor(gradePct) {
  if (!Number.isFinite(gradePct)) return '#cbd5e1';
  if (gradePct >= 8) return '#ef4444';
  if (gradePct >= 3) return '#f59e0b';
  if (gradePct <= -1) return '#22c55e';
  return '#cbd5e1';
}

/** @param {number} grade */
export function gradeClass(grade) {
  if (grade >= 8) return 'grade-steep';
  if (grade >= 3) return 'grade-up';
  if (grade <= -1) return 'grade-down';
  return '';
}

/**
 * Groups consecutive line segments by color into seamless area+stroke SVG path descriptors.
 * @param {Array<{ x: number; y: number }>} pts
 * @param {(i: number) => string} colorAtSeg
 * @param {number} yBase
 * @returns {Array<{ color: string; lineD: string; areaD: string }>}
 */
export function buildColoredRuns(pts, colorAtSeg, yBase) {
  const n = pts.length;
  if (n < 2) return [];
  /** @type {Array<{ color: string; lineD: string; areaD: string }>} */
  const runs = [];
  let start = 0;
  let curColor = colorAtSeg(0);

  /**
   * @param {number} s
   * @param {number} e
   * @param {string} color
   */
  const pushRun = (s, e, color) => {
    const first = pts[s];
    const last = pts[e];
    let lineD = `M ${first.x.toFixed(1)} ${first.y.toFixed(1)}`;
    for (let k = s + 1; k <= e; k += 1) {
      lineD += ` L ${pts[k].x.toFixed(1)} ${pts[k].y.toFixed(1)}`;
    }
    const areaD = `${lineD} L ${last.x.toFixed(1)} ${yBase.toFixed(1)} L ${first.x.toFixed(1)} ${yBase.toFixed(1)} Z`;
    runs.push({ color, lineD, areaD });
  };

  for (let i = 1; i < n - 1; i += 1) {
    const nextColor = colorAtSeg(i);
    if (nextColor !== curColor) {
      pushRun(start, i, curColor);
      start = i;
      curColor = nextColor;
    }
  }
  pushRun(start, n - 1, curColor);
  return runs;
}

/**
 * @param {number} meters
 * @param {boolean} isImperial
 */
export function formatDistance(meters, isImperial) {
  const m = Number.isFinite(meters) ? Math.max(0, meters) : 0;
  if (isImperial) {
    return `${(m * M_TO_MI).toFixed(1)} mi`;
  }
  return `${(m / 1000).toFixed(1)} km`;
}

/**
 * @param {number} meters
 * @param {boolean} isImperial
 */
export function formatElevation(meters, isImperial) {
  const m = Number.isFinite(meters) ? Math.max(0, meters) : 0;
  if (isImperial) {
    return `${Math.round(m * M_TO_FT).toLocaleString()} ft`;
  }
  return `${Math.round(m).toLocaleString()} m`;
}

/** @param {number} seconds */
export function formatDuration(seconds) {
  const s = Math.max(0, Math.floor(seconds));
  const hrs = Math.floor(s / 3600);
  const mins = Math.floor((s % 3600) / 60);
  const secs = s % 60;
  const pad = (/** @type {number} */ n) => String(n).padStart(2, '0');
  return hrs > 0 ? `${hrs}:${pad(mins)}:${pad(secs)}` : `${pad(mins)}:${pad(secs)}`;
}

/**
 * Compact distance to next waypoint (e.g. `0.4 mi`, `320 ft`, `420 m`, `1.2 km`).
 * @param {number} meters
 * @param {boolean} isImperial
 */
export function formatNextWpDist(meters, isImperial) {
  const m = Number.isFinite(meters) ? Math.max(0, meters) : 0;
  if (isImperial) {
    const mi = m * M_TO_MI;
    return mi >= 0.1 ? `${mi.toFixed(1)} mi` : `${Math.round(m * M_TO_FT)} ft`;
  }
  return m >= 1000 ? `${(m / 1000).toFixed(1)} km` : `${Math.round(m)} m`;
}

/**
 * Detect whether a ride session reset occurred between two snapshots.
 * @param {number | null} prevElapsedS
 * @param {number} nextElapsedS
 * @param {number} distanceM
 * @returns {boolean}
 */
export function isRideReset(prevElapsedS, nextElapsedS, distanceM) {
  if (prevElapsedS === null) return false;
  return (
    (nextElapsedS + 5 < prevElapsedS && nextElapsedS <= 5) ||
    (distanceM === 0 && prevElapsedS > 0 && nextElapsedS === 0)
  );
}

/**
 * Format brand + model cleanly without duplicating a brand prefix.
 * @param {string | undefined} brand
 * @param {string | undefined} name
 */
export function formatBikeFullName(brand, name) {
  const b = brand?.trim() || '';
  const n = name?.trim() || '';
  if (b && n && !n.toLowerCase().startsWith(b.toLowerCase())) {
    return `${b} ${n}`;
  }
  return n || b || 'Endurex Aerobike';
}

/**
 * Derive a concise, non-redundant terrain cue from bike profile physics.
 * @param {BikeCatalogEntry} bike
 */
export function bikeTerrainCue(bike) {
  const id = bike.id?.trim().toLowerCase() || '';
  if (id === 'cruiser') return 'Soft sand & cruise';
  if (id === 'bmx') return 'Street & park';
  const paved = Number.isFinite(bike.paved_crr_mult) ? bike.paved_crr_mult : 1;
  const offroad = Number.isFinite(bike.offroad_crr_mult) ? bike.offroad_crr_mult : 1;
  if (paved <= 1.05 && offroad >= 1.3) return 'Fast on pavement';
  if (offroad <= 0.75) return 'Fast on dirt';
  if (offroad + 0.05 < paved) return 'Loose & mixed';
  if (paved + 0.05 < offroad) return 'Fast on pavement';
  return 'All-surface';
}

/**
 * @param {number} weightKg
 * @param {boolean} isImperial
 */
export function formatBikeWeight(weightKg, isImperial) {
  const val = isImperial ? weightKg * KG_TO_LB : weightKg;
  return `${val.toFixed(1)} ${isImperial ? 'lb' : 'kg'}`;
}

/** @param {string} filePath */
export function basename(filePath) {
  const parts = filePath.split(/[\\/]/);
  return parts.at(-1) || filePath;
}

/**
 * Format a numeric value with explicit leading `+` for non-negative values.
 * @param {number} v
 * @param {number} [d]
 */
export function signed(v, d = 1) {
  return `${v >= 0 ? '+' : ''}${v.toFixed(d)}`;
}
