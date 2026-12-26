/**
 * Pure `#routes` URL hash query state parser and formatter.
 * Leaves `window.location.search` untouched so query flags like `?desktop=1` keep working.
 */

/**
 * @typedef {'night' | 'day'} MapTheme
 * @typedef {{
 *   x?: number;
 *   y?: number;
 *   z?: number;
 *   theme: MapTheme;
 *   roads: boolean;
 *   landmarks: boolean;
 *   bike?: boolean;
 * }} RoutesHashState
 */

export const ROUTES_ZOOM_MIN = 7;
export const ROUTES_ZOOM_MAX = 18;
export const DEFAULT_MAP_THEME = /** @type {MapTheme} */ ('night');

/**
 * @param {number} value
 * @param {number} min
 * @param {number} max
 * @returns {number}
 */
function clamp(value, min, max) {
  return Math.max(min, Math.min(max, value));
}

/** @param {number} v @returns {number} */
function noNegZero(v) {
  return Object.is(v, -0) ? 0 : v;
}

/**
 * @param {string | null} raw
 * @returns {number | undefined}
 */
function parseFiniteNumber(raw) {
  if (raw === null || raw.trim() === '') return undefined;
  const n = Number(raw);
  return Number.isFinite(n) ? n : undefined;
}

/**
 * @param {string | null} raw
 * @returns {boolean}
 */
function parseBoolFlag(raw) {
  if (!raw) return false;
  const v = raw.trim().toLowerCase();
  return v === '1' || v === 'true';
}

/**
 * Parse a boolean flag that defaults to `true` when omitted.
 * @param {string | null} raw
 * @returns {boolean}
 */
function parseBoolDefaultTrue(raw) {
  if (raw === null || raw.trim() === '') return true;
  const v = raw.trim().toLowerCase();
  if (v === '0' || v === 'false') return false;
  if (v === '1' || v === 'true') return true;
  return true;
}

/**
 * Parse an optional boolean flag (`1`/`true` -> `true`, `0`/`false` -> `false`, omitted/invalid -> `undefined`).
 * @param {string | null} raw
 * @returns {boolean | undefined}
 */
function parseOptionalBoolFlag(raw) {
  if (raw === null || raw.trim() === '') return undefined;
  const v = raw.trim().toLowerCase();
  if (v === '1' || v === 'true') return true;
  if (v === '0' || v === 'false') return false;
  return undefined;
}

/**
 * Extract the view name segment from a hash string (stripping `#/`, `?query`).
 * @param {string | null | undefined} hash
 * @returns {string}
 */
export function parseHashViewName(hash) {
  if (typeof hash !== 'string') return '';
  const body = hash.replace(/^#\/?/, '');
  const qIdx = body.indexOf('?');
  return (qIdx >= 0 ? body.slice(0, qIdx) : body).trim().toLowerCase();
}

/**
 * Parse `#routes?...` hash query parameters into validated map state.
 * Returns `null` when `hash` does not target `#routes`.
 * @param {string | null | undefined} hash
 * @returns {RoutesHashState | null}
 */
export function parseRoutesHashParams(hash) {
  if (parseHashViewName(hash) !== 'routes') return null;
  const raw = typeof hash === 'string' ? hash.replace(/^#\/?/, '') : '';
  const qIdx = raw.indexOf('?');
  const search = qIdx >= 0 ? raw.slice(qIdx + 1) : '';
  const params = new URLSearchParams(search);

  const x = parseFiniteNumber(params.get('x'));
  const y = parseFiniteNumber(params.get('y'));
  const rawZ = parseFiniteNumber(params.get('z'));
  const z = rawZ !== undefined ? clamp(rawZ, ROUTES_ZOOM_MIN, ROUTES_ZOOM_MAX) : undefined;
  const rawTheme = params.get('theme')?.trim().toLowerCase();
  /** @type {MapTheme} */
  const theme = rawTheme === 'day' ? 'day' : 'night';
  const roads = parseBoolFlag(params.get('roads'));
  const landmarks = parseBoolDefaultTrue(params.get('landmarks'));
  const bike = parseOptionalBoolFlag(params.get('bike'));

  return {
    ...(x !== undefined && y !== undefined && z !== undefined ? { x, y, z } : {}),
    theme,
    roads,
    landmarks,
    ...(bike !== undefined ? { bike } : {}),
  };
}

/**
 * Format `#routes` hash URL, rounding coordinates and omitting default values.
 * @param {Partial<RoutesHashState>} state
 * @returns {string}
 */
export function formatRoutesHash(state) {
  const params = new URLSearchParams();
  if (
    typeof state.x === 'number' &&
    Number.isFinite(state.x) &&
    typeof state.y === 'number' &&
    Number.isFinite(state.y) &&
    typeof state.z === 'number' &&
    Number.isFinite(state.z)
  ) {
    params.set('x', String(noNegZero(Math.round(state.x))));
    params.set('y', String(noNegZero(Math.round(state.y))));
    const zClamped = clamp(state.z, ROUTES_ZOOM_MIN, ROUTES_ZOOM_MAX);
    params.set('z', String(noNegZero(Math.round(zClamped * 10) / 10)));
  }
  if (state.theme === 'day') {
    params.set('theme', 'day');
  }
  if (state.roads) {
    params.set('roads', '1');
  }
  if (state.landmarks === false) {
    params.set('landmarks', '0');
  }
  if (typeof state.bike === 'boolean') {
    params.set('bike', state.bike ? '1' : '0');
  }
  const qs = params.toString();
  return qs ? `#routes?${qs}` : '#routes';
}
