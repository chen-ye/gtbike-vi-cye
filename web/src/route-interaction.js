/**
 * Pure discriminated-union state machine governing map pointer/drag interactions
 * for both MapLibre GL and the interactive SVG fallback canvas.
 */

/**
 * @typedef {{ x: number; y: number; z?: number | null; name?: string | null }} AnchorPoint
 */

/**
 * @typedef {{ kind: 'idle' }
 *   | { kind: 'panning'; startX: number; startY: number; vx: number; vy: number; moved: boolean }
 *   | { kind: 'dragging-anchor'; index: number; startX: number; startY: number; x: number; y: number; moved: boolean; prev: AnchorPoint | null; next: AnchorPoint | null }
 *   | { kind: 'shaping-leg'; insertIndex: number; prev: AnchorPoint; next: AnchorPoint | null; startX: number; startY: number; x: number; y: number; moved: boolean }
 *   | { kind: 'just-committed'; untilMs: number }} MapInteraction
 */

/**
 * @typedef {{ type: 'none' }
 *   | { type: 'move-anchor'; index: number; x: number; y: number }
 *   | { type: 'insert-anchor'; insertIndex: number; x: number; y: number }} CommitEffect
 */

export const COMMIT_COOLDOWN_MS = 250;
export const SHAPE_DRAG_THRESHOLD_PX = 5;

/** @type {Readonly<{ kind: 'idle' }>} */
export const IDLE = Object.freeze({ kind: 'idle' });

/**
 * Reset an expired `just-committed` cooldown back to `IDLE`.
 * @param {MapInteraction} state
 * @param {number} nowMs
 * @returns {MapInteraction}
 */
export function expireCooldown(state, nowMs) {
  if (state.kind === 'just-committed' && nowMs >= state.untilMs) {
    return IDLE;
  }
  return state;
}

/**
 * Whether it is safe to tear down and recreate anchor markers without breaking an active drag.
 * @param {MapInteraction} state
 * @returns {boolean}
 */
export function canSyncMarkers(state) {
  return state.kind === 'idle' || state.kind === 'just-committed';
}

/**
 * Whether a map click should append a new route anchor.
 * Automatically resumes once a `just-committed` cooldown window elapses.
 * @param {MapInteraction} state
 * @param {number} nowMs
 * @returns {boolean}
 */
export function canAppendOnClick(state, nowMs) {
  return state.kind === 'idle' || (state.kind === 'just-committed' && nowMs >= state.untilMs);
}

/**
 * Whether route-line hover previews may be shown.
 * @param {MapInteraction} state
 * @returns {boolean}
 */
export function canShowLineHover(state) {
  return state.kind === 'idle' || state.kind === 'just-committed';
}

/**
 * Whether an anchor drag or leg-shaping gesture is currently active.
 * @param {MapInteraction} state
 * @returns {boolean}
 */
export function isInteractiveDrag(state) {
  return state.kind === 'dragging-anchor' || state.kind === 'shaping-leg';
}

/**
 * Begin a canvas pan gesture when idle or after any commit cooldown has expired.
 * @param {MapInteraction} state
 * @param {{ startX: number; startY: number; vx: number; vy: number }} params
 * @param {number} [nowMs]
 * @returns {MapInteraction}
 */
export function startPan(state, { startX, startY, vx, vy }, nowMs = Date.now()) {
  if (!canAppendOnClick(state, nowMs)) return state;
  return { kind: 'panning', startX, startY, vx, vy, moved: false };
}

/**
 * Update an in-progress pan gesture, reporting a new SVG viewBox origin once past threshold.
 * @param {MapInteraction} state
 * @param {{ clientX: number; clientY: number; scale: number; thresholdPx?: number }} params
 * @returns {{ state: MapInteraction; viewBox: { x: number; y: number } | null }}
 */
export function updatePan(state, { clientX, clientY, scale, thresholdPx = 6 }) {
  if (state.kind !== 'panning') return { state, viewBox: null };
  const dx = clientX - state.startX;
  const dy = clientY - state.startY;
  const moved = state.moved || Math.hypot(dx, dy) >= thresholdPx;
  if (!moved) return { state, viewBox: null };
  const next = state.moved ? state : { ...state, moved: true };
  return {
    state: next,
    viewBox: {
      x: state.vx - dx * scale,
      y: state.vy - dy * scale,
    },
  };
}

/**
 * Begin dragging an existing route anchor. Refuses if another drag/shape/pan is active.
 * @param {MapInteraction} state
 * @param {{ index: number; startX: number; startY: number; x: number; y: number; prev: AnchorPoint | null; next: AnchorPoint | null }} params
 * @returns {MapInteraction}
 */
export function startAnchorDrag(state, { index, startX, startY, x, y, prev, next }) {
  if (state.kind !== 'idle' && state.kind !== 'just-committed') return state;
  return {
    kind: 'dragging-anchor',
    index,
    startX,
    startY,
    x,
    y,
    moved: false,
    prev,
    next,
  };
}

/**
 * Update the current anchor drag coordinates. No-op unless `dragging-anchor`.
 * @param {MapInteraction} state
 * @param {{ x: number; y: number; moved: boolean }} params
 * @returns {MapInteraction}
 */
export function moveAnchorDrag(state, { x, y, moved }) {
  if (state.kind !== 'dragging-anchor') return state;
  return {
    ...state,
    x,
    y,
    moved: state.moved || moved,
  };
}

/**
 * Begin shaping a route leg by inserting a new anchor. Refuses if already dragging/shaping/panning.
 * @param {MapInteraction} state
 * @param {{ insertIndex: number; prev: AnchorPoint; next: AnchorPoint | null; startX: number; startY: number; x: number; y: number }} params
 * @returns {MapInteraction}
 */
export function startLegShape(state, { insertIndex, prev, next, startX, startY, x, y }) {
  if (state.kind !== 'idle' && state.kind !== 'just-committed') return state;
  return {
    kind: 'shaping-leg',
    insertIndex,
    prev,
    next,
    startX,
    startY,
    x,
    y,
    moved: false,
  };
}

/**
 * Update the current leg-shaping coordinates. No-op unless `shaping-leg`.
 * @param {MapInteraction} state
 * @param {{ x: number; y: number; moved: boolean }} params
 * @returns {MapInteraction}
 */
export function moveLegShape(state, { x, y, moved }) {
  if (state.kind !== 'shaping-leg') return state;
  return {
    ...state,
    x,
    y,
    moved: state.moved || moved,
  };
}

/**
 * Commit the current interaction, returning the cooldown state and any route-mutation effect.
 * @param {MapInteraction} state
 * @param {number} nowMs
 * @returns {{ state: MapInteraction; effect: CommitEffect }}
 */
export function commitInteraction(state, nowMs) {
  /** @type {MapInteraction} */
  const next = { kind: 'just-committed', untilMs: nowMs + COMMIT_COOLDOWN_MS };
  switch (state.kind) {
    case 'dragging-anchor':
      return {
        state: next,
        effect: state.moved
          ? { type: 'move-anchor', index: state.index, x: state.x, y: state.y }
          : { type: 'none' },
      };
    case 'shaping-leg':
      return {
        state: next,
        effect: state.moved
          ? {
              type: 'insert-anchor',
              insertIndex: state.insertIndex,
              x: state.x,
              y: state.y,
            }
          : { type: 'none' },
      };
    case 'panning':
    case 'idle':
    case 'just-committed':
      return { state: next, effect: { type: 'none' } };
    default: {
      /** @type {never} */
      const _exhaustive = state;
      return _exhaustive;
    }
  }
}

/**
 * Cancel any active interaction immediately and return to `IDLE`.
 * @returns {Readonly<{ kind: 'idle' }>}
 */
export function cancelInteraction() {
  return IDLE;
}
