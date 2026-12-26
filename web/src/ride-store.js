/**
 * Single-writer reactive store for active ride session state.
 * Owns `activeRouteDef`, whole-ride downsampled `trail`, and fallback `localHistory`,
 * eliminating duplicated `isRideReset` detection and active-route fetches across views.
 */

import { downsampleTrail } from './route-model.js';
import { HISTORY_CAPACITY, isRideReset } from './telemetry-format.js';

/**
 * @typedef {import('./client.js').BridgeClient} BridgeClient
 * @typedef {import('./client.js').UiSnapshot} UiSnapshot
 * @typedef {import('./client.js').RouteDefinition} RouteDefinition
 * @typedef {import('./client.js').RoutePoint} RoutePoint
 * @typedef {import('./client.js').HistorySample} HistorySample
 */

/**
 * @typedef {{
 *   routeChanged: boolean;
 *   trailChanged: boolean;
 *   snapshotChanged: boolean;
 * }} RideStoreChange
 */

export const TRAIL_MAX_POINTS = 1200;
const TRAIL_MIN_STEP_M = 4;

/**
 * Check whether a snapshot contains valid live in-game rider coordinates.
 * @param {UiSnapshot | null} snap
 * @returns {boolean}
 */
export function hasLiveRiderPos(snap) {
  if (!snap || snap.game_state === 'WAIT') return false;
  return Number.isFinite(snap.pos_x) && Number.isFinite(snap.pos_y);
}

/**
 * Resolve the rider marker position: live game coordinates when connected,
 * otherwise the last known position from `trail` or `snapshot.last_ride_pos`.
 * @param {UiSnapshot | null} snap
 * @param {RoutePoint[] | null | undefined} trail
 * @returns {{ x: number; y: number; headingRad: number; isLive: boolean } | null}
 */
export function resolveRiderMarkerPos(snap, trail) {
  if (hasLiveRiderPos(snap)) {
    return {
      x: /** @type {number} */ (snap?.pos_x),
      y: /** @type {number} */ (snap?.pos_y),
      headingRad: snap?.heading_rad ?? 0,
      isLive: true,
    };
  }
  const lastTrail = Array.isArray(trail) && trail.length > 0 ? trail.at(-1) : null;
  if (lastTrail && Number.isFinite(lastTrail.x) && Number.isFinite(lastTrail.y)) {
    return {
      x: lastTrail.x,
      y: lastTrail.y,
      headingRad: 0,
      isLive: false,
    };
  }
  const lastPos = snap?.last_ride_pos;
  if (
    Array.isArray(lastPos) &&
    lastPos.length === 3 &&
    Number.isFinite(lastPos[0]) &&
    Number.isFinite(lastPos[1])
  ) {
    return {
      x: lastPos[0],
      y: lastPos[1],
      headingRad: 0,
      isLive: false,
    };
  }
  return null;
}

/**
 * Normalize trail points from `/api/ride/trail` (Rust returns `[x, y]` tuples)
 * or `{ x, y, z? }` objects into clean `RoutePoint[]`, dropping non-finite entries.
 * @param {unknown} rawPoints
 * @returns {RoutePoint[]}
 */
export function normalizeTrailPoints(rawPoints) {
  if (!Array.isArray(rawPoints)) return [];
  /** @type {RoutePoint[]} */
  const out = [];
  for (const item of rawPoints) {
    if (Array.isArray(item)) {
      const x = Number(item[0]);
      const y = Number(item[1]);
      const z = item.length >= 3 && Number.isFinite(Number(item[2])) ? Number(item[2]) : 0;
      if (Number.isFinite(x) && Number.isFinite(y)) {
        out.push({ x, y, z });
      }
      continue;
    }
    if (item && typeof item === 'object') {
      const obj = /** @type {{ x?: unknown; y?: unknown; z?: unknown }} */ (item);
      const x = Number(obj.x);
      const y = Number(obj.y);
      const z = obj.z !== undefined && Number.isFinite(Number(obj.z)) ? Number(obj.z) : 0;
      if (Number.isFinite(x) && Number.isFinite(y)) {
        out.push({ x, y, z });
      }
    }
  }
  return out;
}

export class RideSessionStore extends EventTarget {
  /** @type {BridgeClient} */
  #client;
  /** @type {UiSnapshot | null} */
  #snapshot = null;
  /** @type {RouteDefinition | null} */
  #activeRouteDef = null;
  /** @type {string | null} */
  #fetchedRouteId = null;
  #routeConsumers = 0;
  /** @type {RoutePoint[]} */
  #rawTrail = [];
  /** @type {RoutePoint[]} */
  #trail = [];
  /** @type {HistorySample[]} */
  #localHistory = [];
  #lastLocalSampleAt = 0;
  #lastElevTickAt = 0;
  #localElevM = 0;
  /** @type {number | null} */
  #lastElapsedS = null;
  #trailHydrated = false;
  #prevConnected = false;

  /** @type {(ev: Event) => void} */
  #onStatus;
  /** @type {(ev: Event) => void} */
  #onSnapshot;

  /** @param {BridgeClient} client */
  constructor(client) {
    super();
    this.#client = client;

    this.#onStatus = (ev) => {
      const isUp = /** @type {CustomEvent<boolean>} */ (ev).detail;
      if (isUp && !this.#prevConnected) {
        this.#fetchedRouteId = null;
        void this.hydrateTrail();
        this.syncActiveRouteFetch();
      }
      this.#prevConnected = isUp;
    };

    this.#onSnapshot = (ev) => {
      const snap = /** @type {CustomEvent<UiSnapshot>} */ (ev).detail;
      this.ingestSnapshot(snap);
    };
  }

  get snapshot() {
    return this.#snapshot;
  }

  get activeRouteDef() {
    return this.#activeRouteDef;
  }

  get trail() {
    return this.#trail;
  }

  get localHistory() {
    return this.#localHistory;
  }

  get localElevM() {
    return this.#localElevM;
  }

  /** @returns {HistorySample[]} */
  activeHistory() {
    const serverHistory = this.#snapshot?.history;
    if (Array.isArray(serverHistory) && serverHistory.length > 0) {
      return serverHistory;
    }
    return this.#localHistory;
  }

  connect() {
    this.#client.addEventListener('status', this.#onStatus);
    this.#client.addEventListener('snapshot', this.#onSnapshot);
  }

  dispose() {
    this.#client.removeEventListener('status', this.#onStatus);
    this.#client.removeEventListener('snapshot', this.#onSnapshot);
  }

  async hydrateTrail() {
    try {
      const res = await this.#client.getRideTrail();
      if (Array.isArray(res?.points)) {
        this.#rawTrail = normalizeTrailPoints(res.points);
        this.#trail = downsampleTrail(this.#rawTrail, TRAIL_MAX_POINTS);
        this.#trailHydrated = true;
        this.#emit({ routeChanged: false, trailChanged: true, snapshotChanged: false });
      }
    } catch {
      // Trail starts empty if bridge hasn't accumulated points yet.
    }
  }

  /**
   * Register a consumer that needs full `activeRouteDef` geometry/waypoints.
   * Prevents unnecessary `/api/routes/:id` fetches when no map view is mounted.
   * Returns a release function to call on disconnect.
   * @returns {() => void}
   */
  retainActiveRouteDef() {
    this.#routeConsumers += 1;
    if (this.#routeConsumers === 1 || !this.#activeRouteDef) {
      this.syncActiveRouteFetch();
    }
    let released = false;
    return () => {
      if (released) return;
      released = true;
      this.#routeConsumers = Math.max(0, this.#routeConsumers - 1);
    };
  }

  syncActiveRouteFetch() {
    const activeId = this.#snapshot?.active_route?.id ?? null;
    if (!activeId) {
      if (this.#fetchedRouteId !== null || this.#activeRouteDef !== null) {
        this.#fetchedRouteId = null;
        this.#activeRouteDef = null;
        this.#emit({ routeChanged: true, trailChanged: false, snapshotChanged: false });
      }
      return;
    }
    if (this.#routeConsumers <= 0) return;
    if (activeId === this.#fetchedRouteId) return;
    this.#fetchedRouteId = activeId;
    void this.#client
      .getRoute(activeId)
      .then((def) => {
        if (this.#fetchedRouteId === activeId) {
          this.#activeRouteDef = def;
          this.#emit({ routeChanged: true, trailChanged: false, snapshotChanged: false });
        }
      })
      .catch(() => {
        if (this.#fetchedRouteId === activeId) {
          this.#fetchedRouteId = null;
        }
      });
  }

  /** @param {UiSnapshot} snap */
  ingestSnapshot(snap) {
    this.#snapshot = snap;
    const now = performance.now();
    const rideReset = isRideReset(this.#lastElapsedS, snap.elapsed_s, snap.distance_m);
    this.#lastElapsedS = snap.elapsed_s;

    let trailChanged = false;
    if (rideReset) {
      this.#localHistory = [];
      this.#localElevM = 0;
      this.#lastLocalSampleAt = 0;
      this.#lastElevTickAt = now;
      this.#rawTrail = [];
      if (this.#trail.length > 0) {
        this.#trail = [];
        trailChanged = true;
      }
    }

    this.#updateLocalHistory(snap, now);

    if (hasLiveRiderPos(snap)) {
      const px = /** @type {number} */ (snap.pos_x);
      const py = /** @type {number} */ (snap.pos_y);
      const last = this.#rawTrail.at(-1);
      if (!last || Math.hypot(px - last.x, py - last.y) >= TRAIL_MIN_STEP_M) {
        this.#rawTrail.push({ x: px, y: py, z: 0 });
        this.#trail = downsampleTrail(this.#rawTrail, TRAIL_MAX_POINTS);
        trailChanged = true;
      }
    }

    const activeId = snap.active_route?.id ?? null;
    let routeChanged = false;
    if (!activeId && (this.#fetchedRouteId !== null || this.#activeRouteDef !== null)) {
      this.#fetchedRouteId = null;
      this.#activeRouteDef = null;
      routeChanged = true;
    } else if (activeId && activeId !== this.#fetchedRouteId) {
      this.syncActiveRouteFetch();
    }

    if (!this.#trailHydrated && this.#prevConnected) {
      this.#trailHydrated = true;
      void this.hydrateTrail();
    }

    this.#emit({ routeChanged, trailChanged, snapshotChanged: true });
  }

  /**
   * @param {UiSnapshot} snap
   * @param {number} now
   */
  #updateLocalHistory(snap, now) {
    if (Array.isArray(snap.history) && snap.history.length > 0) {
      return;
    }

    if (this.#lastElevTickAt > 0) {
      const dtS = Math.min(1.5, Math.max(0, (now - this.#lastElevTickAt) / 1000));
      const speedKmh = snap.on_bike ? snap.actual_speed_kmh : snap.target_speed_kmh;
      const speedMps = Number.isFinite(speedKmh) ? Math.max(0, speedKmh) / 3.6 : 0;
      const grade = Number.isFinite(snap.raw_grade_pct) ? snap.raw_grade_pct : 0;
      this.#localElevM += speedMps * dtS * (grade / 100);
    }
    this.#lastElevTickAt = now;

    const prev = this.#localHistory.at(-1);
    const powerW = Number.isFinite(snap.power_w) ? Math.max(0, snap.power_w) : 0;
    const hrBpm = Number.isFinite(snap.heart_rate_bpm) ? Math.max(0, snap.heart_rate_bpm) : 0;
    const gradePct = Number.isFinite(snap.raw_grade_pct) ? snap.raw_grade_pct : 0;

    const elapsedMs = now - this.#lastLocalSampleAt;
    const significantDelta =
      prev !== undefined &&
      elapsedMs >= 120 &&
      (Math.abs(powerW - prev.power_w) >= 10 ||
        Math.abs(gradePct - prev.grade_pct) >= 0.5 ||
        Math.abs(hrBpm - prev.hr_bpm) >= 4);

    if (this.#localHistory.length === 0 || elapsedMs >= 1000 || significantDelta) {
      const distanceM = Number.isFinite(snap.distance_m) ? Math.max(0, snap.distance_m) : 0;
      this.#localHistory.push({
        power_w: powerW,
        hr_bpm: hrBpm,
        elev_m: this.#localElevM,
        grade_pct: gradePct,
        distance_m: distanceM,
      });
      if (this.#localHistory.length > HISTORY_CAPACITY) {
        this.#localHistory.shift();
      }
      this.#lastLocalSampleAt = now;
    }
  }

  /** @param {RideStoreChange} detail */
  #emit(detail) {
    this.dispatchEvent(new CustomEvent('change', { detail }));
  }
}
