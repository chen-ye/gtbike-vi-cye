/**
 * Pure `#routes` URL hash query state parser/formatter and SVG camera mapping helpers.
 * Leaves `window.location.search` untouched so query flags like `?desktop=1` keep working.
 */

import { INITIAL_ZOOM, SVG_WORLD_DEFAULT } from './map-common.js';

/**
 * @typedef {'night' | 'day'} MapTheme
 * @typedef {{
 *   x?: number;
 *   y?: number;
 *   z?: number;
 *   theme: MapTheme;
 *   roads: boolean;
 *   landmarks: boolean;
 * }} RoutesHashState
 * @typedef {{ x: number; y: number; w: number; h: number }} SvgViewBox
 */

export const ROUTES_ZOOM_MIN = 7;
export const ROUTES_ZOOM_MAX = 18;
export const DEFAULT_MAP_THEME = /** @type {MapTheme} */ ('night');

const SVG_REF_W = SVG_WORLD_DEFAULT.maxX - SVG_WORLD_DEFAULT.minX;
const SVG_REF_H = SVG_WORLD_DEFAULT.maxY - SVG_WORLD_DEFAULT.minY;
const SVG_MIN_SPAN = 800;
const SVG_MAX_SPAN = 34000;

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
  const landmarks = parseBoolFlag(params.get('landmarks'));

  return {
    ...(x !== undefined && y !== undefined && z !== undefined ? { x, y, z } : {}),
    theme,
    roads,
    landmarks,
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
  if (state.landmarks) {
    params.set('landmarks', '1');
  }
  const qs = params.toString();
  return qs ? `#routes?${qs}` : '#routes';
}

/**
 * Convert an SVG fallback viewBox into Leonida world camera `(x, y, z)`.
 * @param {SvgViewBox} view
 * @returns {{ x: number; y: number; z: number }}
 */
export function svgViewToMapCamera(view) {
  const w = Number.isFinite(view.w) && view.w > 0 ? view.w : SVG_REF_W;
  const h = Number.isFinite(view.h) && view.h > 0 ? view.h : SVG_REF_H;
  const cx = view.x + w * 0.5;
  const cy = -(view.y + h * 0.5);
  const z = clamp(INITIAL_ZOOM + Math.log2(SVG_REF_W / w), ROUTES_ZOOM_MIN, ROUTES_ZOOM_MAX);
  return { x: cx, y: cy, z };
}

/**
 * Convert Leonida world camera `(x, y, z)` into an SVG fallback viewBox.
 * @param {number} x
 * @param {number} y
 * @param {number} z
 * @returns {SvgViewBox}
 */
export function mapCameraToSvgView(x, y, z) {
  const zClamped = clamp(z, ROUTES_ZOOM_MIN, ROUTES_ZOOM_MAX);
  const scale = 2 ** (zClamped - INITIAL_ZOOM);
  const w = clamp(SVG_REF_W / scale, SVG_MIN_SPAN, SVG_MAX_SPAN);
  const h = clamp(SVG_REF_H / scale, SVG_MIN_SPAN, SVG_MAX_SPAN);
  return {
    x: x - w * 0.5,
    y: -y - h * 0.5,
    w,
    h,
  };
}
