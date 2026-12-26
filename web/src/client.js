/**
 * @typedef {Object} ControlState
 * @property {boolean} mock_enabled
 * @property {boolean} mock_ftms
 * @property {boolean} mock_hrm
 * @property {boolean} mock_sterzo
 * @property {number} mock_watts
 * @property {number} mock_cadence
 * @property {number} mock_hr
 * @property {number} mock_steer_deg
 * @property {number} mock_brake
 * @property {boolean} mock_grade_override
 * @property {number} mock_grade_pct
 * @property {number} rider_weight_kg
 * @property {number | null} [bike_weight_override_kg]
 * @property {number} ftp_w
 * @property {number} trainer_difficulty_pct
 * @property {number} slope_scale
 * @property {'native' | 'pipe' | 'both'} steer_mode
 * @property {boolean} invert_steer
 * @property {number} steer_deadband_deg
 * @property {number} steer_scale
 * @property {'road_follower' | 'native_ai'} autopilot_mode
 * @property {boolean} [equip_cycling_kit]
 * @property {'metric' | 'imperial'} units
 * @property {string | null} [trainer_filter]
 * @property {string | null} [hrm_filter]
 * @property {string | null} [sterzo_filter]
 * @property {string} [out_dir]
 * @property {number} [min_distance_m]
 * @property {string} [web_addr]
 */

/**
 * @typedef {Partial<ControlState>} ControlPatch
 */

/**
 * @typedef {'mock' | 'webbt' | 'native' | 'ftms' | 'none'} SensorSource
 */

/**
 * @typedef {Object} DeviceStatus
 * @property {SensorSource} source
 * @property {boolean} connected
 * @property {string | null} device_name
 * @property {boolean} native_scanning
 * @property {number | null} owner_client_id
 * @property {'auto' | 'pinned' | 'disconnected'} native_target
 * @property {string | null} pinned_device_name
 */

/**
 * @typedef {Object} BleDiscoveredDevice
 * @property {string} id
 * @property {string} address
 * @property {string} name
 * @property {number | null} rssi
 * @property {Array<'ftms' | 'hrm' | 'sterzo'>} services
 */

/**
 * @typedef {Object} BleScanSnapshot
 * @property {boolean} scanning
 * @property {'ftms' | 'hrm' | 'sterzo' | null} filter
 * @property {BleDiscoveredDevice[]} devices
 * @property {string | null} error
 * @property {boolean} native_ble_available
 */

/**
 * @typedef {Object} SimTargetSnapshot
 * @property {number} wind_mps
 * @property {number} grade_pct
 * @property {number} crr
 * @property {number} cw
 */

/**
 * @typedef {Object} HistorySample
 * @property {number} power_w
 * @property {number} hr_bpm
 * @property {number} elev_m
 * @property {number} grade_pct
 * @property {number} [distance_m]
 */

/**
 * @typedef {Object} RouteAnchor
 * @property {number} x
 * @property {number} y
 * @property {number | null} [z]
 * @property {string | null} [name]
 */

/**
 * @typedef {Object} RoutePoint
 * @property {number} x
 * @property {number} y
 * @property {number} z
 */

/**
 * @typedef {Object} RouteWaypoint
 * @property {number} x
 * @property {number} y
 * @property {number} z
 * @property {number} radius_m
 */

/**
 * @typedef {Object} RouteSurface
 * @property {number} paved_m
 * @property {number} highway_m
 * @property {number} dirt_m
 * @property {number} tunnel_m
 * @property {number} rail_m
 */

/**
 * @typedef {Object} SurfaceSpan
 * @property {number} start_m
 * @property {number} end_m
 * @property {number} class
 */

/**
 * @typedef {Object} DownhillRoute
 * @property {string} id
 * @property {string} label
 * @property {number} drop_m
 * @property {number} length_m
 * @property {number} avg_grade_pct
 * @property {Array<[number, number, number]>} points
 */

/**
 * @typedef {Object} HazardPoint
 * @property {number} x
 * @property {number} y
 * @property {number} z
 * @property {number} length_m
 */

/**
 * @typedef {Object} BikeOverlayLines
 * @property {Array<Array<[number, number]>>} bike_lane
 * @property {Array<Array<[number, number]>>} paved_path
 * @property {Array<Array<[number, number]>>} unpaved_trail
 * @property {DownhillRoute[]} downhill_routes
 */

/**
 * @typedef {Object} HazardOverlayLines
 * @property {HazardPoint[]} derelict_spans
 * @property {HazardPoint[]} drawbridges
 * @property {Array<[number, number, number]>} stunt_jumps
 */

/**
 * @typedef {Object} MapRoadsPayload
 * @property {boolean} has_meta
 * @property {string[]} classes
 * @property {Record<string, number[][]>} lines
 * @property {BikeOverlayLines} [bike]
 * @property {HazardOverlayLines} [hazards]
 */

/**
 * @typedef {'derelict_bridge_gap' | 'drawbridge' | 'stunt_jump'} RouteWarningKind
 */

/**
 * @typedef {Object} RouteWarning
 * @property {RouteWarningKind} kind
 * @property {number} start_m
 * @property {number} end_m
 * @property {number} x
 * @property {number} y
 * @property {string} label
 */

/**
 * @typedef {'balanced' | 'prefer_paved' | 'prefer_dirt'} SurfacePreference
 */

/**
 * @typedef {Object} RoutingOptions
 * @property {SurfacePreference} surface_preference
 * @property {number} highway_penalty
 * @property {number} oneway_penalty
 * @property {number} alley_penalty
 * @property {number} backtrack_penalty
 * @property {number} uturn_penalty_m
 * @property {boolean} [avoid_stunt_jumps]
 */

/**
 * @typedef {Object} RouteSummary
 * @property {string} id
 * @property {string} name
 * @property {string} description
 * @property {boolean} loop_route
 * @property {boolean} reverse
 * @property {number} waypoint_count
 * @property {number} anchor_count
 * @property {number} total_distance_m
 * @property {number} elev_gain_m
 * @property {number[]} profile_samples
 * @property {Array<[number, number]>} [shape_preview]
 * @property {RouteSurface | null} [surface]
 * @property {number} [warning_count]
 * @property {boolean} [has_derelict_warning]
 * @property {number} updated_at_unix_s
 */

/**
 * @typedef {Object} RouteDefinition
 * @property {string} id
 * @property {string} name
 * @property {string} description
 * @property {boolean} loop_route
 * @property {boolean} reverse
 * @property {RouteAnchor[]} anchors
 * @property {RouteWaypoint[]} waypoints
 * @property {RoutePoint[]} geometry
 * @property {number} total_distance_m
 * @property {number} elev_gain_m
 * @property {number[]} profile_samples
 * @property {RouteSurface | null} [surface]
 * @property {SurfaceSpan[]} [surface_spans]
 * @property {RoutingOptions} [routing]
 * @property {number} created_at_unix_s
 * @property {number} updated_at_unix_s
 */

/**
 * @typedef {RouteDefinition & { warnings?: RouteWarning[] }} RouteDetailResponse
 */

/**
 * @typedef {Object} SnappedRoute
 * @property {RouteAnchor[]} anchors
 * @property {RouteWaypoint[]} waypoints
 * @property {RoutePoint[]} geometry
 * @property {number} total_distance_m
 * @property {number} elev_gain_m
 * @property {number[]} profile_samples
 * @property {RouteSurface | null} [surface]
 * @property {SurfaceSpan[]} [surface_spans]
 * @property {number[]} [leg_geom_offsets]
 * @property {number[]} [unsnapped_legs]
 * @property {RouteWarning[]} [warnings]
 * @property {boolean} [snapped_to_graph]
 * @property {RoutingOptions} [routing]
 */

/**
 * @typedef {Object} ActiveRouteSummary
 * @property {string} id
 * @property {string} name
 * @property {number} current_wp
 * @property {number} total_wps
 * @property {number} distance_done_m
 * @property {number} distance_remaining_m
 * @property {number} total_distance_m
 * @property {number} distance_to_next_m
 * @property {boolean} loop_route
 * @property {boolean} reverse
 * @property {boolean} finished
 * @property {number[]} profile_samples
 * @property {number} [upcoming_step_m]
 * @property {number} [upcoming_origin_m]
 * @property {number[]} [upcoming_elev_m]
 */

/**
 * @typedef {Object} RemoteTunnelStatus
 * @property {'off' | 'installing' | 'starting' | 'running' | 'error'} state
 * @property {string | null} [public_url]
 * @property {string | null} [connect_url]
 * @property {string | null} [error]
 */

/**
 * @typedef {Object} MapTileVersions
 * @property {string} [latest]
 * @property {Record<string, { day?: string; night?: string }>} [versions]
 */

/**
 * @typedef {Object} MapRegionMarker
 * @property {string} [key]
 * @property {string} title
 * @property {number} x
 * @property {number} y
 * @property {number} minZoom
 * @property {number} [maxZoom]
 * @property {'major' | 'regional' | string} [importance]
 */

/**
 * @typedef {Object} MapRegionGroup
 * @property {string} key
 * @property {MapRegionMarker[]} markers
 */

/**
 * @typedef {Object} MapLandmark
 * @property {string} id
 * @property {string} name
 * @property {string} category
 * @property {number} x
 * @property {number} y
 * @property {number} z
 * @property {string} [screenshot]
 */

/**
 * @typedef {Object} MapHighwayShield
 * @property {string} ref
 * @property {string} kind
 * @property {number} x
 * @property {number} y
 */

/**
 * @typedef {Object} DesktopAutostartStatus
 * @property {boolean} supported
 * @property {boolean} enabled
 */

/**
 * @typedef {'auto' | 'local' | 'remote'} MapSyncMode
 */

/**
 * @typedef {Object} MapConfig
 * @property {boolean} graph_loaded
 * @property {boolean} [graph_loading]
 * @property {number} graph_nodes
 * @property {'local_rpf' | 'gtavimap' | 'none'} [graph_source]
 * @property {boolean} has_basemap
 * @property {boolean} [has_road_meta]
 * @property {boolean} [has_bike_meta]
 * @property {boolean} [can_build_local_graph]
 * @property {boolean} [has_landmarks]
 * @property {boolean} [has_shields]
 * @property {'idle' | 'syncing' | 'error'} [map_sync_status]
 * @property {string | null} [map_sync_error]
 * @property {MapTileVersions} [tile_versions]
 * @property {MapRegionGroup[] | Array<{ name?: string; x?: number; y?: number }>} [regions]
 */

/**
 * @typedef {Object} BasemapFeature
 * @property {string} name
 * @property {string} [level]
 * @property {Array<Array<[number, number]>>} rings
 */

/**
 * @typedef {Object} BasemapPlace
 * @property {string} name
 * @property {string} kind
 * @property {number} x
 * @property {number} y
 */

/**
 * @typedef {Object} BasemapData
 * @property {{ min_x: number; max_x: number; min_y: number; max_y: number }} bounds
 * @property {BasemapFeature[]} water
 * @property {BasemapFeature[]} land_regions
 * @property {BasemapPlace[]} places
 */

/**
 * @typedef {Object} RecordingInfo
 * @property {string} filename
 * @property {number} size_bytes
 * @property {number} modified_unix_s
 */

/**
 * @typedef {Object} RouteListResponse
 * @property {RouteSummary[]} routes
 * @property {string | null} active_id
 * @property {boolean} graph_loaded
 */

/**
 * @typedef {Object} BikeCatalogEntry
 * @property {number} index
 * @property {string} id
 * @property {string} brand
 * @property {string} name
 * @property {string} archetype
 * @property {number} weight_kg
 * @property {number} cda
 * @property {number} paved_crr_mult
 * @property {number} offroad_crr_mult
 */

/**
 * @typedef {Object} PluginStatus
 * @property {boolean} embedded_available
 * @property {'not_bundled' | 'missing' | 'outdated' | 'disabled' | 'up_to_date'} status
 * @property {string | null} [mods_dir]
 * @property {boolean} vicehook_present
 * @property {string | null} [installed_path]
 * @property {string[]} [candidates]
 */

/**
 * @typedef {Object} UiSnapshot
 * @property {'WAIT' | 'FOOT' | 'BIKE'} game_state
 * @property {boolean} on_bike
 * @property {boolean} in_air
 * @property {boolean} override_enabled
 * @property {boolean} autopilot
 * @property {boolean} show_hud
 * @property {'full' | 'compact' | 'minimal' | 'off'} hud_mode
 * @property {string} bike_model
 * @property {number} bike_index
 * @property {boolean} pipe_connected
 * @property {boolean} trainer_connected
 * @property {boolean} sterzo_connected
 * @property {boolean} hr_connected
 * @property {DeviceStatus} ftms_status
 * @property {DeviceStatus} hrm_status
 * @property {DeviceStatus} sterzo_status
 * @property {SimTargetSnapshot} sim_target
 * @property {number} web_clients
 * @property {BleScanSnapshot} ble_scan
 * @property {boolean} recording
 * @property {number} power_w
 * @property {number} cadence_rpm
 * @property {number} heart_rate_bpm
 * @property {number} target_speed_kmh
 * @property {number} actual_speed_kmh
 * @property {number} raw_grade_pct
 * @property {number} trainer_grade_pct
 * @property {string} [surface_name]
 * @property {number} steer_angle_deg
 * @property {number} steer_norm
 * @property {number} distance_m
 * @property {number} elapsed_s
 * @property {number} trackpoints
 * @property {string | null} last_saved_gpx
 * @property {number} [pos_x]
 * @property {number} [pos_y]
 * @property {number} [elev_m]
 * @property {number} [heading_rad]
 * @property {ActiveRouteSummary | null} [active_route]
 * @property {HistorySample[]} [history]
 * @property {string | null} [config_path]
 * @property {boolean} [config_exists]
 * @property {number} [effective_bike_weight_kg]
 * @property {number} [effective_bike_cda]
 * @property {string} [active_bike_brand]
 * @property {string} [active_bike_name]
 * @property {string} [active_bike_archetype]
 * @property {BikeCatalogEntry[]} [bike_catalog]
 * @property {PluginStatus} [plugin_status]
 * @property {RemoteTunnelStatus} [remote_tunnel]
 * @property {boolean} [session_resumed]
 * @property {[number, number, number] | null} [last_ride_pos]
 * @property {boolean} [autostart_supported]
 * @property {boolean} [autostart_enabled]
 * @property {ControlState} control
 */

/**
 * @typedef {'save_gpx' | 'reset_ride' | 'zero_sterzo' | 'spawn_bike' | 'respawn_at_last_pos' | 'cycle_bike' | 'select_bike' | 'toggle_override' | 'toggle_autopilot' | 'toggle_hud' | 'set_hud_mode' | 'confirm_profile'} BridgeAction
 */

export class BridgeClient extends EventTarget {
  /** @type {WebSocket | null} */
  #ws = null;
  #retryMs = 400;
  #closed = false;
  /** @type {number | null} */
  #timer = null;
  /** @type {number | null} */
  clientId = null;
  /** @type {Promise<MapRoadsPayload> | null} */
  #mapRoadsPromise = null;
  /** @type {Promise<MapRegionGroup[]> | null} */
  #mapRegionsPromise = null;
  /** @type {Promise<MapLandmark[]> | null} */
  #mapLandmarksPromise = null;
  /** @type {Promise<MapHighwayShield[]> | null} */
  #mapShieldsPromise = null;

  connect() {
    this.#closed = false;
    this.#openSocket();
  }

  disconnect() {
    this.#closed = true;
    if (this.#timer !== null) {
      window.clearTimeout(this.#timer);
      this.#timer = null;
    }
    this.#ws?.close();
    this.#ws = null;
  }

  /** @param {ControlPatch} patch */
  sendPatch(patch) {
    if (this.#ws?.readyState === WebSocket.OPEN) {
      this.#ws.send(JSON.stringify({ type: 'patch', patch }));
    } else {
      fetch('/api/control', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify(patch),
      }).catch(() => {});
    }
  }

  /**
   * @param {BridgeAction} action
   * @param {number} [arg]
   */
  sendAction(action, arg = 0) {
    if (this.#ws?.readyState === WebSocket.OPEN) {
      this.#ws.send(JSON.stringify({ type: 'action', action, arg }));
    } else {
      fetch('/api/action', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ action, arg }),
      }).catch(() => {});
    }
  }

  /**
   * Respawn the bike at the last recorded in-game ride position.
   * @param {number} [bikeIndex]
   */
  respawnAtLastPos(bikeIndex) {
    /** @type {{ action: 'respawn_at_last_pos'; bike_index?: number }} */
    const body =
      bikeIndex !== undefined
        ? { action: 'respawn_at_last_pos', bike_index: bikeIndex }
        : { action: 'respawn_at_last_pos' };
    if (this.#ws?.readyState === WebSocket.OPEN) {
      this.#ws.send(JSON.stringify({ type: 'action', ...body }));
    } else {
      fetch('/api/action', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify(body),
      }).catch(() => {});
    }
  }

  /**
   * Synchronously claim/release a sensor over WebSocket so native BLE drops it immediately.
   * @param {'ftms' | 'hrm' | 'sterzo'} sensor
   * @param {boolean} claimed
   * @param {string | null} [deviceName]
   */
  sendSensorClaim(sensor, claimed, deviceName = null) {
    if (this.#ws?.readyState === WebSocket.OPEN) {
      this.#ws.send(
        JSON.stringify({
          type: 'sensor_claim',
          sensor,
          claimed,
          ...(deviceName ? { device_name: deviceName } : {}),
        }),
      );
    }
  }

  /**
   * @param {import('./webbt.js').WebBtReadingPayload} payload
   */
  sendSensorReading(payload) {
    if (this.#ws?.readyState === WebSocket.OPEN) {
      this.#ws.send(
        JSON.stringify({
          type: 'sensor_reading',
          ...payload,
        }),
      );
    }
  }

  /**
   * @param {'start' | 'stop' | 'clear'} action
   * @param {'ftms' | 'hrm' | 'sterzo' | null} [filter]
   */
  sendBleScan(action, filter = null) {
    if (this.#ws?.readyState === WebSocket.OPEN) {
      this.#ws.send(
        JSON.stringify({
          type: 'ble_scan',
          action,
          filter,
        }),
      );
    }
  }

  /**
   * @param {'ftms' | 'hrm' | 'sterzo'} sensor
   * @param {string} deviceId
   * @param {string} deviceName
   */
  sendNativeConnect(sensor, deviceId, deviceName) {
    if (this.#ws?.readyState === WebSocket.OPEN) {
      this.#ws.send(
        JSON.stringify({
          type: 'native_connect',
          sensor,
          device_id: deviceId,
          device_name: deviceName,
        }),
      );
    }
  }

  /** @param {'ftms' | 'hrm' | 'sterzo'} sensor */
  sendNativeDisconnect(sensor) {
    if (this.#ws?.readyState === WebSocket.OPEN) {
      this.#ws.send(JSON.stringify({ type: 'native_disconnect', sensor }));
    }
  }

  /** @param {'ftms' | 'hrm' | 'sterzo'} sensor */
  sendNativeAuto(sensor) {
    if (this.#ws?.readyState === WebSocket.OPEN) {
      this.#ws.send(JSON.stringify({ type: 'native_auto', sensor }));
    }
  }

  /** @param {'ftms' | 'hrm' | 'sterzo'} sensor */
  sendReleaseWebbt(sensor) {
    if (this.#ws?.readyState === WebSocket.OPEN) {
      this.#ws.send(JSON.stringify({ type: 'release_webbt', sensor }));
    }
  }

  /**
   * @template T
   * @param {string} url
   * @param {RequestInit} [init]
   * @returns {Promise<T>}
   */
  async #requestJson(url, init) {
    const res = await fetch(url, init);
    const text = await res.text();
    /** @type {unknown} */
    let data = null;
    if (text) {
      try {
        data = JSON.parse(text);
      } catch {
        data = null;
      }
    }
    if (!res.ok) {
      const errField =
        data && typeof data === 'object' && 'error' in data
          ? /** @type {{ error?: unknown }} */ (data).error
          : null;
      const msg = (typeof errField === 'string' && errField) || `Request failed (${res.status})`;
      throw new Error(msg);
    }
    return /** @type {T} */ (data);
  }

  /**
   * Confirm the first-run rider profile and persist config.toml.
   * Uses the active WebSocket when open so ordering after control patches is guaranteed;
   * falls back to POST /api/config/confirm when disconnected.
   * @returns {Promise<{ ok?: boolean }>}
   */
  confirmProfile() {
    if (this.#ws?.readyState === WebSocket.OPEN) {
      this.#ws.send(JSON.stringify({ type: 'action', action: 'confirm_profile' }));
      return Promise.resolve({ ok: true });
    }
    return this.#requestJson('/api/config/confirm', { method: 'POST' });
  }

  /**
   * Trigger background download/sync or local rebuild of Leonida road graph assets.
   * @param {boolean} [force]
   * @param {MapSyncMode} [mode]
   * @returns {Promise<{ ok?: boolean; status?: string; map_sync_status?: string; error?: string | null }>}
   */
  syncMapData(force = false, mode = undefined) {
    /** @type {{ force: boolean; mode?: MapSyncMode }} */
    const body = mode ? { force, mode } : { force };
    return this.#requestJson('/api/map/sync', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(body),
    });
  }

  /** @returns {Promise<RemoteTunnelStatus>} */
  startTunnel() {
    return this.#requestJson('/api/tunnel/start', { method: 'POST' });
  }

  /** @returns {Promise<RemoteTunnelStatus>} */
  stopTunnel() {
    return this.#requestJson('/api/tunnel/stop', { method: 'POST' });
  }

  /** @returns {Promise<RemoteTunnelStatus>} */
  getTunnelStatus() {
    return this.#requestJson('/api/tunnel/status');
  }

  /** @returns {Promise<PluginStatus>} */
  getPluginStatus() {
    return this.#requestJson('/api/plugin/status');
  }

  /**
   * Install or update the embedded GTBikeVI.asi plugin into the GTA VI mods folder.
   * @param {string} [modsDir]
   * @returns {Promise<{ ok?: boolean; status?: PluginStatus['status']; mods_dir?: string | null; vicehook_present?: boolean; installed_path?: string | null; candidates?: string[]; plugin_status?: PluginStatus; error?: string | null }>}
   */
  installPlugin(modsDir) {
    const trimmed = typeof modsDir === 'string' ? modsDir.trim() : '';
    return this.#requestJson('/api/plugin/install', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(trimmed ? { mods_dir: trimmed } : {}),
    });
  }

  /** @returns {Promise<MapConfig>} */
  getMapConfig() {
    return this.#requestJson('/api/map/config');
  }

  /** @returns {Promise<BasemapData>} */
  getBasemap() {
    return this.#requestJson('/api/map/basemap');
  }

  /** @returns {Promise<MapRoadsPayload>} */
  getMapRoads() {
    if (!this.#mapRoadsPromise) {
      this.#mapRoadsPromise = this.#requestJson('/api/map/roads').catch((err) => {
        this.#mapRoadsPromise = null;
        throw err;
      });
    }
    return this.#mapRoadsPromise;
  }

  /** @returns {Promise<MapRegionGroup[]>} */
  getMapRegions() {
    if (!this.#mapRegionsPromise) {
      this.#mapRegionsPromise = this.#requestJson('/api/map/regions')
        .then((res) => (Array.isArray(res) ? res : []))
        .catch((err) => {
          this.#mapRegionsPromise = null;
          throw err;
        });
    }
    return this.#mapRegionsPromise;
  }

  /** @returns {Promise<MapLandmark[]>} */
  getMapLandmarks() {
    if (!this.#mapLandmarksPromise) {
      this.#mapLandmarksPromise = this.#requestJson('/api/map/landmarks')
        .then((res) => (Array.isArray(res) ? res : []))
        .catch((err) => {
          this.#mapLandmarksPromise = null;
          throw err;
        });
    }
    return this.#mapLandmarksPromise;
  }

  /** @returns {Promise<MapHighwayShield[]>} */
  getMapShields() {
    if (!this.#mapShieldsPromise) {
      this.#mapShieldsPromise = this.#requestJson('/api/map/shields')
        .then((res) => (Array.isArray(res) ? res : []))
        .catch((err) => {
          this.#mapShieldsPromise = null;
          throw err;
        });
    }
    return this.#mapShieldsPromise;
  }

  /** @returns {Promise<DesktopAutostartStatus>} */
  getAutostart() {
    return this.#requestJson('/api/desktop/autostart');
  }

  /**
   * Toggle desktop launch-at-login autostart.
   * @param {boolean} enabled
   * @returns {Promise<DesktopAutostartStatus>}
   */
  setAutostart(enabled) {
    return this.#requestJson('/api/desktop/autostart', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ enabled }),
    });
  }

  /** @returns {Promise<RouteListResponse>} */
  listRoutes() {
    return this.#requestJson('/api/routes');
  }

  /**
   * @param {string} id
   * @returns {Promise<RouteDetailResponse>}
   */
  getRoute(id) {
    return this.#requestJson(`/api/routes/${encodeURIComponent(id)}`);
  }

  /**
   * @param {RouteAnchor[]} anchors
   * @param {boolean} loopRoute
   * @param {RoutingOptions} [routing]
   * @returns {Promise<SnappedRoute>}
   */
  snapRoute(anchors, loopRoute, routing) {
    return this.#requestJson('/api/routes/snap', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({
        anchors,
        loop_route: loopRoute,
        ...(routing ? { routing } : {}),
      }),
    });
  }

  /**
   * @param {{
   *   id?: string | null;
   *   name: string;
   *   description?: string;
   *   loop_route: boolean;
   *   reverse: boolean;
   *   anchors: RouteAnchor[];
   *   waypoints?: RouteWaypoint[];
   *   geometry?: RoutePoint[];
   *   surface?: RouteSurface | null;
   *   surface_spans?: SurfaceSpan[];
   *   routing?: RoutingOptions;
   * }} payload
   * @returns {Promise<RouteDefinition>}
   */
  saveRoute(payload) {
    const id = typeof payload.id === 'string' && payload.id.trim() ? payload.id.trim() : '';
    const url = id ? `/api/routes/${encodeURIComponent(id)}` : '/api/routes';
    const method = id ? 'PUT' : 'POST';
    return this.#requestJson(url, {
      method,
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(payload),
    });
  }

  /**
   * @param {string} id
   * @returns {Promise<{ ok: boolean }>}
   */
  deleteRoute(id) {
    return this.#requestJson(`/api/routes/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    });
  }

  /**
   * @param {string} name
   * @param {string} gpx
   * @param {boolean} loopRoute
   * @returns {Promise<RouteDefinition>}
   */
  importGpx(name, gpx, loopRoute) {
    return this.#requestJson('/api/routes/import-gpx', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ name, gpx, loop_route: loopRoute }),
    });
  }

  /** @returns {Promise<{ points: Array<RoutePoint | [number, number] | [number, number, number]> }>} */
  getRideTrail() {
    return this.#requestJson('/api/ride/trail');
  }

  /** @returns {Promise<{ recordings: RecordingInfo[] }>} */
  listRecordings() {
    return this.#requestJson('/api/recordings');
  }

  /**
   * @param {{ filename?: string; name?: string; loop_route?: boolean }} payload
   * @returns {Promise<RouteDefinition>}
   */
  routeFromRecording(payload) {
    return this.#requestJson('/api/routes/from-recording', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(payload),
    });
  }

  /**
   * @param {string} id
   * @param {{ loop_route?: boolean; reverse?: boolean; start_mode?: 'start' | 'nearest' }} [opts]
   * @returns {Promise<ActiveRouteSummary>}
   */
  activateRoute(id, opts = {}) {
    return this.#requestJson('/api/routes/activate', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({
        id,
        ...(opts.loop_route !== undefined ? { loop_route: opts.loop_route } : {}),
        ...(opts.reverse !== undefined ? { reverse: opts.reverse } : {}),
        ...(opts.start_mode !== undefined ? { start_mode: opts.start_mode } : {}),
      }),
    });
  }

  /** @returns {Promise<{ ok: boolean }>} */
  stopRoute() {
    return this.#requestJson('/api/routes/stop', {
      method: 'POST',
    });
  }

  /** @param {string} id */
  exportGpxUrl(id) {
    return `/api/routes/${encodeURIComponent(id)}/gpx`;
  }

  #openSocket() {
    const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
    const ws = new WebSocket(`${proto}//${location.host}/ws`);
    this.#ws = ws;

    ws.addEventListener('open', () => {
      this.#retryMs = 400;
      this.dispatchEvent(new CustomEvent('status', { detail: true }));
    });

    ws.addEventListener('message', (event) => {
      try {
        const parsed = JSON.parse(String(event.data));
        if (parsed?.type === 'welcome' && typeof parsed.client_id === 'number') {
          this.clientId = parsed.client_id;
          this.dispatchEvent(new CustomEvent('welcome', { detail: parsed.client_id }));
        } else if (parsed?.type === 'sensor_released') {
          this.dispatchEvent(
            new CustomEvent('sensor_released', {
              detail: { sensor: parsed.sensor, reason: String(parsed.reason ?? '') },
            }),
          );
        } else {
          this.dispatchEvent(
            new CustomEvent('snapshot', { detail: /** @type {UiSnapshot} */ (parsed) }),
          );
        }
      } catch {
        // Ignore malformed messages.
      }
    });

    ws.addEventListener('close', () => {
      this.clientId = null;
      this.dispatchEvent(new CustomEvent('status', { detail: false }));
      if (!this.#closed) {
        const wait = this.#retryMs;
        this.#retryMs = Math.min(this.#retryMs * 1.5, 4000);
        this.#timer = window.setTimeout(() => this.#openSocket(), wait);
      }
    });
  }
}
