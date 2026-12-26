/**
 * Crisp zero-dependency vector POI badge icons for Leonida scenic landmarks.
 * Single source of truth for Canvas2D MapLibre symbol registration (`registerMapPoiIcons`)
 * and inline Lit SVG rendering (`renderPoiIconSvg` / `renderPoiIconSvgNode`).
 */

import { svg } from 'lit';

/**
 * @typedef {'poi-landmark' | 'poi-skyscraper' | 'poi-curiosity' | 'poi-meditation' | 'poi-sculpture' | 'poi-mural' | 'poi-book' | 'poi-golf'} PoiIconId
 * @typedef {{ d: string; fill?: string; stroke?: string; strokeWidth?: number }} PoiIconPath
 * @typedef {{ id: PoiIconId; accent: string; paths: readonly PoiIconPath[] }} PoiIconDef
 */

const BADGE_BG = '#111722';
const BADGE_OUTER = 'rgba(2, 6, 23, 0.72)';
const GLYPH_INK = '#f8fafc';
const ICON_VIEWBOX_SIZE = 24;
const ICON_PIXEL_RATIO = 2;
const ICON_CANVAS_SIZE = ICON_VIEWBOX_SIZE * ICON_PIXEL_RATIO;

/** @type {Readonly<Record<string, PoiIconId>>} */
export const LANDMARK_CATEGORY_ICONS = Object.freeze({
  native_waink_landmarks: 'poi-landmark',
  challenge_skyscrapers: 'poi-skyscraper',
  native_waink_curiosities: 'poi-curiosity',
  native_meditations: 'poi-meditation',
  native_waink_sculptures: 'poi-sculpture',
  native_1010_murals: 'poi-mural',
  native_book_swaps: 'poi-book',
  native_golf_courses: 'poi-golf',
  native_minigolf_venues: 'poi-golf',
});

/** @type {Readonly<Record<PoiIconId, PoiIconDef>>} */
export const POI_ICON_DEFS = Object.freeze({
  'poi-landmark': {
    id: 'poi-landmark',
    accent: '#38bdf8',
    paths: [
      {
        // Camera body with viewfinder bump
        d: 'M6.4 9.7h2.1l1.1-1.6h4.8l1.1 1.6h2.1a1.1 1.1 0 0 1 1.1 1.1v4.7a1.1 1.1 0 0 1-1.1 1.1H6.4a1.1 1.1 0 0 1-1.1-1.1v-4.7a1.1 1.1 0 0 1 1.1-1.1z',
        stroke: GLYPH_INK,
        strokeWidth: 1.5,
      },
      {
        // Camera lens
        d: 'M12 10.9a2.1 2.1 0 1 0 0 4.2 2.1 2.1 0 0 0 0-4.2z',
        fill: '#38bdf8',
      },
    ],
  },
  'poi-skyscraper': {
    id: 'poi-skyscraper',
    accent: '#38bdf8',
    paths: [
      {
        // Tower spire, stepped facade, and ground line
        d: 'M12 5.4v2M8.8 17.5V9.3L12 7.4l3.2 1.9v8.2M6.8 17.5h10.4',
        stroke: GLYPH_INK,
        strokeWidth: 1.55,
      },
      {
        // Lit window slits
        d: 'M10.7 11v1.5M13.3 11v1.5M10.7 14.1v1.5M13.3 14.1v1.5',
        stroke: '#38bdf8',
        strokeWidth: 1.45,
      },
    ],
  },
  'poi-curiosity': {
    id: 'poi-curiosity',
    accent: '#34d399',
    paths: [
      {
        // Compass outer bezel
        d: 'M12 6.2a5.8 5.8 0 1 0 0 11.6 5.8 5.8 0 0 0 0-11.6z',
        stroke: GLYPH_INK,
        strokeWidth: 1.5,
      },
      {
        // Compass directional needle
        d: 'M14.8 9.2l-1.6 4.1-4 1.5 1.6-4.1z',
        fill: '#34d399',
      },
    ],
  },
  'poi-meditation': {
    id: 'poi-meditation',
    accent: '#34d399',
    paths: [
      {
        // Center lotus petal
        d: 'M12 6.6c1.45 2.1 1.75 4.25 1.75 5.9 0 1.45-.72 2.55-1.75 3.15-1.03-.6-1.75-1.7-1.75-3.15 0-1.65.3-3.8 1.75-5.9z',
        fill: '#34d399',
      },
      {
        // Side lotus petals + zen base line
        d: 'M9.5 15.5c-1.85-.3-3.15-1.55-3.4-3.65 1.75.2 3.05.95 3.85 2.25M14.5 15.5c1.85-.3 3.15-1.55 3.4-3.65-1.75.2-3.05.95-3.85 2.25M7.4 17.5h9.2',
        stroke: GLYPH_INK,
        strokeWidth: 1.5,
      },
    ],
  },
  'poi-sculpture': {
    id: 'poi-sculpture',
    accent: '#c084fc',
    paths: [
      {
        // Faceted sculpture diamond
        d: 'M12 6.1l3.9 4.2-3.9 4.4-3.9-4.4z',
        fill: '#c084fc',
      },
      {
        // Plinth pedestal
        d: 'M9 17.5h6M10.4 15.1h3.2v2.4h-3.2z',
        stroke: GLYPH_INK,
        strokeWidth: 1.45,
      },
    ],
  },
  'poi-mural': {
    id: 'poi-mural',
    accent: '#c084fc',
    paths: [
      {
        // Mural canvas frame
        d: 'M6.8 7.5h10.4a1 1 0 0 1 1 1v7a1 1 0 0 1-1 1H6.8a1 1 0 0 1-1-1v-7a1 1 0 0 1 1-1z',
        stroke: GLYPH_INK,
        strokeWidth: 1.5,
      },
      {
        // Painted mountain horizon stroke
        d: 'M6.5 15.2l3.4-3.1 2.2 2 1.8-1.5 3.4 2.6',
        stroke: GLYPH_INK,
        strokeWidth: 1.35,
      },
      {
        // Accent sun spot
        d: 'M14.7 9.7a1.15 1.15 0 1 0 0 2.3 1.15 1.15 0 0 0 0-2.3z',
        fill: '#c084fc',
      },
    ],
  },
  'poi-book': {
    id: 'poi-book',
    accent: '#c084fc',
    paths: [
      {
        // Open book pages
        d: 'M12 8.2c-1.2-.9-3.1-1.2-5.5-.8v8.6c2.4-.4 4.3-.1 5.5.8M12 8.2c1.2-.9 3.1-1.2 5.5-.8v8.6c-2.4-.4-4.3-.1-5.5.8',
        stroke: GLYPH_INK,
        strokeWidth: 1.5,
      },
      {
        // Center spine accent
        d: 'M12 8.2v8.6',
        stroke: '#c084fc',
        strokeWidth: 1.6,
      },
    ],
  },
  'poi-golf': {
    id: 'poi-golf',
    accent: '#f59e0b',
    paths: [
      {
        // Triangular pennant flag
        d: 'M9.5 6.3l7 2.9-7 2.9z',
        fill: '#f59e0b',
      },
      {
        // Flagpole and putting green arc
        d: 'M9.5 6.1v10.2M6.7 17.2c1.6-.9 3.4-1.2 5.3-1.2s3.7.3 5.3 1.2',
        stroke: GLYPH_INK,
        strokeWidth: 1.55,
      },
    ],
  },
});

/** @type {readonly PoiIconDef[]} */
export const ALL_POI_ICON_DEFS = Object.freeze(Object.values(POI_ICON_DEFS));

/**
 * Resolve the MapLibre / SVG POI icon ID for a landmark category.
 * @param {string | undefined | null} category
 * @returns {PoiIconId}
 */
export function landmarkIconId(category) {
  if (!category) return 'poi-landmark';
  return LANDMARK_CATEGORY_ICONS[category] ?? 'poi-landmark';
}

/**
 * Draw a rounded rectangle path onto a Canvas2D context (no `roundRect` dependency surprises).
 * @param {CanvasRenderingContext2D} ctx
 * @param {number} x
 * @param {number} y
 * @param {number} w
 * @param {number} h
 * @param {number} r
 */
function traceRoundedRect(ctx, x, y, w, h, r) {
  ctx.beginPath();
  ctx.moveTo(x + r, y);
  ctx.lineTo(x + w - r, y);
  ctx.quadraticCurveTo(x + w, y, x + w, y + r);
  ctx.lineTo(x + w, y + h - r);
  ctx.quadraticCurveTo(x + w, y + h, x + w - r, y + h);
  ctx.lineTo(x + r, y + h);
  ctx.quadraticCurveTo(x, y + h, x, y + h - r);
  ctx.lineTo(x, y + r);
  ctx.quadraticCurveTo(x, y, x + r, y);
  ctx.closePath();
}

/**
 * Synchronously rasterize a POI icon definition onto a 48×48 offscreen Canvas (pixelRatio 2).
 * @param {PoiIconDef} def
 * @returns {ImageData | null}
 */
function rasterizePoiIcon(def) {
  if (typeof document === 'undefined') return null;
  const canvas = document.createElement('canvas');
  canvas.width = ICON_CANVAS_SIZE;
  canvas.height = ICON_CANVAS_SIZE;
  const ctx = canvas.getContext('2d');
  if (!ctx) return null;

  ctx.clearRect(0, 0, ICON_CANVAS_SIZE, ICON_CANVAS_SIZE);
  ctx.scale(ICON_PIXEL_RATIO, ICON_PIXEL_RATIO);

  // Subtle dark outer halo ensures sharp separation on bright Day roads and water.
  traceRoundedRect(ctx, 1, 1, 22, 22, 6.8);
  ctx.fillStyle = BADGE_OUTER;
  ctx.fill();

  // Matte dark badge with crisp category-colored accent ring.
  traceRoundedRect(ctx, 2, 2, 20, 20, 6);
  ctx.fillStyle = BADGE_BG;
  ctx.fill();
  ctx.lineWidth = 1.75;
  ctx.strokeStyle = def.accent;
  ctx.stroke();

  ctx.lineCap = 'round';
  ctx.lineJoin = 'round';
  for (const p of def.paths) {
    const path = new Path2D(p.d);
    if (p.fill) {
      ctx.fillStyle = p.fill;
      ctx.fill(path);
    }
    if (p.stroke) {
      ctx.strokeStyle = p.stroke;
      ctx.lineWidth = p.strokeWidth ?? 1.5;
      ctx.stroke(path);
    }
  }

  return ctx.getImageData(0, 0, ICON_CANVAS_SIZE, ICON_CANVAS_SIZE);
}

/**
 * Register all POI badge icons on a MapLibre `Map` instance at 2× pixel ratio.
 * Safe to invoke on every `style.load` event; skips IDs already present on the style.
 * @param {import('maplibre-gl').Map} map
 */
export function registerMapPoiIcons(map) {
  for (const def of ALL_POI_ICON_DEFS) {
    if (map.hasImage(def.id)) continue;
    const img = rasterizePoiIcon(def);
    if (!img) continue;
    map.addImage(def.id, img, { pixelRatio: ICON_PIXEL_RATIO });
  }
}

const ARROW_LOGICAL_SIZE = 16;
const ARROW_CANVAS_SIZE = ARROW_LOGICAL_SIZE * ICON_PIXEL_RATIO;

/**
 * Synchronously rasterize a crisp open chevron (`>` pointing along `+x` for line placement).
 * @param {'dark' | 'day'} variant
 * @returns {ImageData | null}
 */
function rasterizeRouteArrowIcon(variant) {
  if (typeof document === 'undefined') return null;
  const canvas = document.createElement('canvas');
  canvas.width = ARROW_CANVAS_SIZE;
  canvas.height = ARROW_CANVAS_SIZE;
  const ctx = canvas.getContext('2d');
  if (!ctx) return null;

  ctx.clearRect(0, 0, ARROW_CANVAS_SIZE, ARROW_CANVAS_SIZE);
  ctx.scale(ICON_PIXEL_RATIO, ICON_PIXEL_RATIO);
  ctx.lineCap = 'round';
  ctx.lineJoin = 'round';

  const drawChevron = () => {
    ctx.beginPath();
    ctx.moveTo(5.5, 3.5);
    ctx.lineTo(11, 8);
    ctx.lineTo(5.5, 12.5);
  };

  // Subtle contrasting casing keeps the open chevron legible over cyan/amber strokes.
  drawChevron();
  ctx.strokeStyle = variant === 'day' ? 'rgba(248, 250, 252, 0.72)' : 'rgba(11, 15, 22, 0.55)';
  ctx.lineWidth = 3.6;
  ctx.stroke();

  drawChevron();
  ctx.strokeStyle = variant === 'day' ? 'rgba(15, 23, 42, 0.68)' : 'rgba(248, 250, 252, 0.78)';
  ctx.lineWidth = 1.9;
  ctx.stroke();

  return ctx.getImageData(0, 0, ARROW_CANVAS_SIZE, ARROW_CANVAS_SIZE);
}

/**
 * Register crisp dark/day route direction chevron icons on a MapLibre `Map` instance.
 * Safe to invoke on every `style.load` event; skips IDs already present on the style.
 * @param {import('maplibre-gl').Map} map
 */
export function registerRouteArrowIcons(map) {
  /** @type {Array<{ id: string; variant: 'dark' | 'day' }>} */
  const specs = [
    { id: 'route-dir-arrow-dark', variant: 'dark' },
    { id: 'route-dir-arrow-day', variant: 'day' },
  ];
  for (const spec of specs) {
    if (map.hasImage(spec.id)) continue;
    const img = rasterizeRouteArrowIcon(spec.variant);
    if (!img) continue;
    map.addImage(spec.id, img, { pixelRatio: ICON_PIXEL_RATIO });
  }
}

/**
 * @typedef {'interstate' | 'us' | 'state' | 'county' | 'toll'} HighwayShieldKind
 */

const SHIELD_LOGICAL_W = 22;
const SHIELD_LOGICAL_H = 19;
const SHIELD_CANVAS_W = SHIELD_LOGICAL_W * ICON_PIXEL_RATIO;
const SHIELD_CANVAS_H = SHIELD_LOGICAL_H * ICON_PIXEL_RATIO;

/** @type {readonly HighwayShieldKind[]} */
export const HIGHWAY_SHIELD_KINDS = Object.freeze(['interstate', 'us', 'state', 'county', 'toll']);

/**
 * Build the MapLibre sprite ID for a highway shield family and map theme.
 * @param {string | undefined | null} kind
 * @param {'night' | 'day'} theme
 * @returns {string}
 */
export function highwayShieldIconId(kind, theme) {
  const k =
    kind === 'interstate' ||
    kind === 'us' ||
    kind === 'state' ||
    kind === 'county' ||
    kind === 'toll'
      ? kind
      : 'state';
  return `shield-${k}-${theme}`;
}

/**
 * Trace the classic US Interstate shield silhouette inside `22x19` logical coordinates.
 * @param {CanvasRenderingContext2D} ctx
 */
function traceInterstateShield(ctx) {
  ctx.beginPath();
  ctx.moveTo(3.0, 2.2);
  ctx.quadraticCurveTo(7.0, 3.2, 11.0, 1.8);
  ctx.quadraticCurveTo(15.0, 3.2, 19.0, 2.2);
  ctx.bezierCurveTo(20.8, 7.0, 20.2, 13.8, 11.0, 17.6);
  ctx.bezierCurveTo(1.8, 13.8, 1.2, 7.0, 3.0, 2.2);
  ctx.closePath();
}

/**
 * Trace the contoured US Route shield silhouette inside `22x19` logical coordinates.
 * @param {CanvasRenderingContext2D} ctx
 */
function traceUsShield(ctx) {
  ctx.beginPath();
  ctx.moveTo(3.4, 2.4);
  ctx.quadraticCurveTo(6.8, 3.3, 11.0, 2.0);
  ctx.quadraticCurveTo(15.2, 3.3, 18.6, 2.4);
  ctx.lineTo(20.1, 5.4);
  ctx.bezierCurveTo(18.6, 6.8, 20.6, 9.8, 19.8, 12.8);
  ctx.bezierCurveTo(19.0, 15.4, 15.2, 15.9, 11.0, 17.7);
  ctx.bezierCurveTo(6.8, 15.9, 3.0, 15.4, 2.2, 12.8);
  ctx.bezierCurveTo(1.4, 9.8, 3.4, 6.8, 1.9, 5.4);
  ctx.closePath();
}

/**
 * Trace the classic flat-top pentagon county marker inside `22x19` logical coordinates.
 * @param {CanvasRenderingContext2D} ctx
 */
function traceCountyShield(ctx) {
  ctx.beginPath();
  ctx.moveTo(3.8, 2.0);
  ctx.lineTo(18.2, 2.0);
  ctx.quadraticCurveTo(19.6, 2.0, 19.8, 3.4);
  ctx.lineTo(18.1, 12.4);
  ctx.quadraticCurveTo(17.9, 13.5, 16.8, 14.2);
  ctx.lineTo(11.4, 17.3);
  ctx.quadraticCurveTo(11.0, 17.6, 10.6, 17.3);
  ctx.lineTo(5.2, 14.2);
  ctx.quadraticCurveTo(4.1, 13.5, 3.9, 12.4);
  ctx.lineTo(2.2, 3.4);
  ctx.quadraticCurveTo(2.4, 2.0, 3.8, 2.0);
  ctx.closePath();
}

/**
 * Rasterize a compact 2x highway shield sprite (`44x38` px) with 9-slice metadata
 * matching `icon-text-fit: 'both'` so rendered height stays ~18–20 px on `#routes`.
 * @param {HighwayShieldKind} kind
 * @param {'night' | 'day'} theme
 * @returns {{ data: ImageData; stretchX: Array<[number, number]>; stretchY: Array<[number, number]>; content: [number, number, number, number] } | null}
 */
function rasterizeHighwayShieldIcon(kind, theme) {
  if (typeof document === 'undefined') return null;
  const canvas = document.createElement('canvas');
  canvas.width = SHIELD_CANVAS_W;
  canvas.height = SHIELD_CANVAS_H;
  const ctx = canvas.getContext('2d');
  if (!ctx) return null;

  const isDay = theme === 'day';
  ctx.clearRect(0, 0, SHIELD_CANVAS_W, SHIELD_CANVAS_H);
  ctx.scale(ICON_PIXEL_RATIO, ICON_PIXEL_RATIO);
  ctx.lineJoin = 'round';
  ctx.lineCap = 'round';

  const drawOuterHalo = (/** @type {() => void} */ traceFn) => {
    ctx.save();
    traceFn();
    ctx.strokeStyle = isDay ? 'rgba(15, 23, 42, 0.22)' : 'rgba(2, 6, 23, 0.72)';
    ctx.lineWidth = 2.4;
    ctx.stroke();
    ctx.restore();
  };

  /** @type {Array<[number, number]>} */
  let stretchX = [[16, 28]];
  /** @type {Array<[number, number]>} */
  let stretchY = [[14, 26]];
  /** @type {[number, number, number, number]} */
  let content = [8, 8, 36, 30];

  switch (kind) {
    case 'interstate': {
      drawOuterHalo(() => traceInterstateShield(ctx));
      traceInterstateShield(ctx);
      ctx.fillStyle = isDay ? '#1d4ed8' : '#1e3a8a';
      ctx.fill();
      ctx.save();
      traceInterstateShield(ctx);
      ctx.clip();
      ctx.fillStyle = isDay ? '#b91c1c' : '#991b1b';
      ctx.fillRect(0, 0, SHIELD_LOGICAL_W, 5.0);
      ctx.strokeStyle = isDay ? 'rgba(248, 250, 252, 0.55)' : 'rgba(226, 232, 240, 0.45)';
      ctx.lineWidth = 0.65;
      ctx.beginPath();
      ctx.moveTo(0, 5.0);
      ctx.lineTo(SHIELD_LOGICAL_W, 5.0);
      ctx.stroke();
      ctx.restore();
      traceInterstateShield(ctx);
      ctx.strokeStyle = isDay ? '#f8fafc' : '#e2e8f0';
      ctx.lineWidth = 1.15;
      ctx.stroke();
      stretchX = [[16, 28]];
      stretchY = [[16, 26]];
      content = [8, 13, 36, 33];
      break;
    }
    case 'us': {
      drawOuterHalo(() => traceUsShield(ctx));
      traceUsShield(ctx);
      ctx.fillStyle = isDay ? '#f4f1ea' : '#cbd5e1';
      ctx.fill();
      ctx.strokeStyle = isDay ? '#1e293b' : '#0f172a';
      ctx.lineWidth = 1.25;
      ctx.stroke();
      stretchX = [[16, 28]];
      stretchY = [[12, 26]];
      content = [8, 8, 36, 30];
      break;
    }
    case 'state': {
      drawOuterHalo(() => traceRoundedRect(ctx, 1.8, 2.0, 18.4, 15.0, 3.2));
      traceRoundedRect(ctx, 1.8, 2.0, 18.4, 15.0, 3.2);
      ctx.fillStyle = isDay ? '#f1f5f9' : '#1e293b';
      ctx.fill();
      ctx.strokeStyle = isDay ? '#2c6e73' : '#5ea6a8';
      ctx.lineWidth = 1.25;
      ctx.stroke();
      stretchX = [[13, 31]];
      stretchY = [[11, 27]];
      content = [7, 7, 37, 31];
      break;
    }
    case 'county': {
      drawOuterHalo(() => traceCountyShield(ctx));
      traceCountyShield(ctx);
      ctx.fillStyle = isDay ? '#1e3a5f' : '#1b314c';
      ctx.fill();
      ctx.strokeStyle = isDay ? '#c9972c' : '#d4a84f';
      ctx.lineWidth = 1.25;
      ctx.stroke();
      stretchX = [[15, 29]];
      stretchY = [[11, 24]];
      content = [8, 7, 36, 29];
      break;
    }
    case 'toll': {
      drawOuterHalo(() => traceRoundedRect(ctx, 1.6, 2.0, 18.8, 15.0, 4.6));
      traceRoundedRect(ctx, 1.6, 2.0, 18.8, 15.0, 4.6);
      ctx.fillStyle = isDay ? '#0f172a' : '#1e293b';
      ctx.fill();
      ctx.save();
      traceRoundedRect(ctx, 1.6, 2.0, 18.8, 15.0, 4.6);
      ctx.clip();
      ctx.fillStyle = isDay ? '#d97706' : '#b45309';
      ctx.fillRect(0, 0, SHIELD_LOGICAL_W, 5.0);
      ctx.strokeStyle = isDay ? 'rgba(254, 243, 199, 0.55)' : 'rgba(251, 191, 36, 0.45)';
      ctx.lineWidth = 0.65;
      ctx.beginPath();
      ctx.moveTo(0, 5.0);
      ctx.lineTo(SHIELD_LOGICAL_W, 5.0);
      ctx.stroke();
      ctx.restore();
      traceRoundedRect(ctx, 1.6, 2.0, 18.8, 15.0, 4.6);
      ctx.strokeStyle = isDay ? '#f59e0b' : '#eab308';
      ctx.lineWidth = 1.1;
      ctx.stroke();
      stretchX = [[15, 29]];
      stretchY = [[16, 27]];
      content = [8, 13, 36, 33];
      break;
    }
  }

  return {
    data: ctx.getImageData(0, 0, SHIELD_CANVAS_W, SHIELD_CANVAS_H),
    stretchX,
    stretchY,
    content,
  };
}

/**
 * @typedef {'stunt_jump' | 'derelict_span' | 'drawbridge'} HazardIconKind
 * @typedef {'hazard-stunt-jump' | 'hazard-derelict-span' | 'hazard-drawbridge'} HazardIconId
 */

export const DOWNHILL_ARROW_ICON_ID = 'downhill-arrow';

/** @type {Readonly<Record<HazardIconKind, HazardIconId>>} */
export const HAZARD_ICON_IDS = Object.freeze({
  stunt_jump: 'hazard-stunt-jump',
  derelict_span: 'hazard-derelict-span',
  drawbridge: 'hazard-drawbridge',
});

/**
 * Resolve the MapLibre sprite ID for a hazard kind.
 * @param {HazardIconKind | string | null | undefined} kind
 * @returns {HazardIconId}
 */
export function hazardIconId(kind) {
  if (kind === 'derelict_span') return HAZARD_ICON_IDS.derelict_span;
  if (kind === 'drawbridge') return HAZARD_ICON_IDS.drawbridge;
  return HAZARD_ICON_IDS.stunt_jump;
}

const HAZARD_LOGICAL_SIZE = 22;
const HAZARD_CANVAS_SIZE = HAZARD_LOGICAL_SIZE * ICON_PIXEL_RATIO;

/**
 * Synchronously rasterize a white SDF chevron pointing along `+X` for downhill MTB lines.
 * Registered with `{ pixelRatio: 2, sdf: true }` so MapLibre tints it per theme via `icon-color`.
 * @returns {ImageData | null}
 */
export function rasterizeDownhillArrowIcon() {
  if (typeof document === 'undefined') return null;
  const canvas = document.createElement('canvas');
  canvas.width = ARROW_CANVAS_SIZE;
  canvas.height = ARROW_CANVAS_SIZE;
  const ctx = canvas.getContext('2d');
  if (!ctx) return null;

  ctx.clearRect(0, 0, ARROW_CANVAS_SIZE, ARROW_CANVAS_SIZE);
  ctx.scale(ICON_PIXEL_RATIO, ICON_PIXEL_RATIO);
  ctx.lineCap = 'round';
  ctx.lineJoin = 'round';
  ctx.strokeStyle = '#ffffff';
  ctx.lineWidth = 2.8;
  ctx.beginPath();
  ctx.moveTo(5.0, 3.2);
  ctx.lineTo(11.2, 8.0);
  ctx.lineTo(5.0, 12.8);
  ctx.stroke();

  return ctx.getImageData(0, 0, ARROW_CANVAS_SIZE, ARROW_CANVAS_SIZE);
}

/**
 * Trace a rounded diamond silhouette inside `22x22` logical coordinates.
 * @param {CanvasRenderingContext2D} ctx
 * @param {number} cx
 * @param {number} cy
 * @param {number} r
 */
function traceDiamond(ctx, cx, cy, r) {
  ctx.beginPath();
  ctx.moveTo(cx, cy - r);
  ctx.lineTo(cx + r, cy);
  ctx.lineTo(cx, cy + r);
  ctx.lineTo(cx - r, cy);
  ctx.closePath();
}

/**
 * Trace a rounded warning triangle silhouette inside `22x22` logical coordinates.
 * @param {CanvasRenderingContext2D} ctx
 */
function traceWarningTriangle(ctx) {
  ctx.beginPath();
  ctx.moveTo(11, 2.4);
  ctx.lineTo(19.6, 18.2);
  ctx.lineTo(2.4, 18.2);
  ctx.closePath();
}

/**
 * Synchronously rasterize a high-contrast 2× warning badge (`44×44` px) for a road hazard.
 * @param {HazardIconKind} kind
 * @returns {ImageData | null}
 */
export function rasterizeHazardIcon(kind) {
  if (typeof document === 'undefined') return null;
  const canvas = document.createElement('canvas');
  canvas.width = HAZARD_CANVAS_SIZE;
  canvas.height = HAZARD_CANVAS_SIZE;
  const ctx = canvas.getContext('2d');
  if (!ctx) return null;

  ctx.clearRect(0, 0, HAZARD_CANVAS_SIZE, HAZARD_CANVAS_SIZE);
  ctx.scale(ICON_PIXEL_RATIO, ICON_PIXEL_RATIO);
  ctx.lineCap = 'round';
  ctx.lineJoin = 'round';

  switch (kind) {
    case 'stunt_jump': {
      traceDiamond(ctx, 11, 11, 9.5);
      ctx.strokeStyle = BADGE_OUTER;
      ctx.lineWidth = 2.6;
      ctx.stroke();

      traceDiamond(ctx, 11, 11, 8.8);
      ctx.fillStyle = '#1c1409';
      ctx.fill();
      ctx.strokeStyle = '#f97316';
      ctx.lineWidth = 1.65;
      ctx.stroke();

      // Solid launch ramp rising left-to-right
      ctx.beginPath();
      ctx.moveTo(5.8, 13.8);
      ctx.lineTo(11.6, 13.8);
      ctx.lineTo(11.6, 10.6);
      ctx.closePath();
      ctx.fillStyle = '#fb923c';
      ctx.fill();

      // Airborne jump arc + landing tick
      ctx.beginPath();
      ctx.moveTo(11.9, 9.8);
      ctx.quadraticCurveTo(14.3, 6.9, 16.4, 11.4);
      ctx.strokeStyle = '#fef3c7';
      ctx.lineWidth = 1.45;
      ctx.stroke();

      ctx.beginPath();
      ctx.moveTo(15.2, 10.6);
      ctx.lineTo(16.5, 11.8);
      ctx.lineTo(17.1, 10.0);
      ctx.stroke();
      break;
    }
    case 'derelict_span': {
      traceWarningTriangle(ctx);
      ctx.strokeStyle = BADGE_OUTER;
      ctx.lineWidth = 3.6;
      ctx.stroke();

      traceWarningTriangle(ctx);
      ctx.fillStyle = '#1b1012';
      ctx.fill();
      ctx.strokeStyle = '#ef4444';
      ctx.lineWidth = 1.85;
      ctx.stroke();

      // Broken bridge deck with center gap
      ctx.strokeStyle = GLYPH_INK;
      ctx.lineWidth = 1.7;
      ctx.beginPath();
      ctx.moveTo(6.2, 13.2);
      ctx.lineTo(9.4, 13.2);
      ctx.moveTo(12.6, 13.2);
      ctx.lineTo(15.8, 13.2);
      ctx.stroke();

      // Red-amber drop bars inside the collapsed gap
      ctx.strokeStyle = '#f59e0b';
      ctx.lineWidth = 1.3;
      ctx.beginPath();
      ctx.moveTo(9.6, 13.8);
      ctx.lineTo(10.3, 15.8);
      ctx.moveTo(12.4, 13.8);
      ctx.lineTo(11.7, 15.8);
      ctx.stroke();
      break;
    }
    case 'drawbridge': {
      traceRoundedRect(ctx, 1.3, 1.3, 19.4, 19.4, 5.4);
      ctx.fillStyle = BADGE_OUTER;
      ctx.fill();

      traceRoundedRect(ctx, 2.2, 2.2, 17.6, 17.6, 4.6);
      ctx.fillStyle = '#17140d';
      ctx.fill();
      ctx.strokeStyle = '#f59e0b';
      ctx.lineWidth = 1.65;
      ctx.stroke();

      // Raised bascule bridge leaves + abutments
      ctx.strokeStyle = GLYPH_INK;
      ctx.lineWidth = 1.65;
      ctx.beginPath();
      ctx.moveTo(4.8, 13.6);
      ctx.lineTo(7.4, 13.6);
      ctx.lineTo(10.1, 7.8);
      ctx.moveTo(17.2, 13.6);
      ctx.lineTo(14.6, 13.6);
      ctx.lineTo(11.9, 7.8);
      ctx.stroke();

      // Water / gap warning bar below raised span
      ctx.strokeStyle = '#f59e0b';
      ctx.lineWidth = 1.35;
      ctx.beginPath();
      ctx.moveTo(6.2, 16.4);
      ctx.lineTo(15.8, 16.4);
      ctx.stroke();
      break;
    }
  }

  return ctx.getImageData(0, 0, HAZARD_CANVAS_SIZE, HAZARD_CANVAS_SIZE);
}

/**
 * Register the SDF downhill directional arrow and all three hazard warning badge icons
 * on a MapLibre `Map` instance at 2× pixel ratio. Safe to invoke on every `style.load` event.
 * @param {import('maplibre-gl').Map} map
 */
export function registerBikeOverlayIcons(map) {
  if (!map.hasImage(DOWNHILL_ARROW_ICON_ID)) {
    const arrow = rasterizeDownhillArrowIcon();
    if (arrow) {
      map.addImage(DOWNHILL_ARROW_ICON_ID, arrow, { pixelRatio: ICON_PIXEL_RATIO, sdf: true });
    }
  }
  /** @type {readonly HazardIconKind[]} */
  const kinds = ['stunt_jump', 'derelict_span', 'drawbridge'];
  for (const kind of kinds) {
    const id = HAZARD_ICON_IDS[kind];
    if (map.hasImage(id)) continue;
    const img = rasterizeHazardIcon(kind);
    if (!img) continue;
    map.addImage(id, img, { pixelRatio: ICON_PIXEL_RATIO });
  }
}

/**
 * Register all 5 highway shield family sprites (`interstate`, `us`, `state`, `county`, `toll`)
 * for `theme` at 2× pixel ratio with 9-slice `stretchX`/`stretchY`/`content` metadata.
 * Safe to invoke on every `style.load` event; skips IDs already present on the style.
 * @param {import('maplibre-gl').Map} map
 * @param {'night' | 'day'} theme
 */
export function registerHighwayShieldIcons(map, theme) {
  for (const kind of HIGHWAY_SHIELD_KINDS) {
    const id = highwayShieldIconId(kind, theme);
    if (map.hasImage(id)) continue;
    const sprite = rasterizeHighwayShieldIcon(kind, theme);
    if (!sprite) continue;
    map.addImage(id, sprite.data, {
      pixelRatio: ICON_PIXEL_RATIO,
      stretchX: sprite.stretchX,
      stretchY: sprite.stretchY,
      content: sprite.content,
    });
  }
}

/**
 * Render the raw badge + glyph SVG primitives for a POI icon inside a `0 0 24 24` box.
 * Used by standalone legend and popover icons.
 * @param {PoiIconId} iconId
 */
export function renderPoiIconParts(iconId) {
  const def = POI_ICON_DEFS[iconId] ?? POI_ICON_DEFS['poi-landmark'];
  return svg`
    <rect x="1" y="1" width="22" height="22" rx="6.8" fill=${BADGE_OUTER} />
    <rect x="2" y="2" width="20" height="20" rx="6" fill=${BADGE_BG} stroke=${def.accent} stroke-width="1.75" />
    ${def.paths.map(
      (p) => svg`
        <path
          d=${p.d}
          fill=${p.fill ?? 'none'}
          stroke=${p.stroke ?? 'none'}
          stroke-width=${p.stroke ? (p.strokeWidth ?? 1.5) : 0}
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      `,
    )}
  `;
}

/**
 * Render a standalone Lit SVG POI icon badge for legends and popovers.
 * @param {PoiIconId} iconId
 * @param {number} [size]
 */
export function renderPoiIconSvg(iconId, size = 16) {
  return svg`
    <svg
      class="landmark-poi-icon"
      data-poi-icon=${iconId}
      viewBox="0 0 24 24"
      width=${size}
      height=${size}
      aria-hidden="true"
    >
      ${renderPoiIconParts(iconId)}
    </svg>
  `;
}
