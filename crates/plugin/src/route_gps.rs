//! Slot-0 native GPS waypoint controller for Route Mode.
//!
//! Uses GTA VI `1.0.2.1`'s unnamed `SET_NEW_WAYPOINT` native (`0x43D5F41AED047FF0`,
//! wrapper RVA `0x044C3730`, signature `(x: f32, y: f32, z: f32, flags: i32) -> ()`)
//! to draw the native minimap road route line while coexisting cleanly with manual
//! pause-map waypoints in `WaypointManager` Slot 0.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use vicehook::natives::{HUD, MAP};

pub const NATIVE_SET_NEW_WAYPOINT: u64 = 0x43D5_F41A_ED04_7FF0;
pub const MANUAL_MOVE_THRESHOLD_M: f32 = 5.0;
pub const UPDATE_THRESHOLD_M: f32 = 15.0;
pub const ARRIVAL_CLEAR_RADIUS_M: f32 = 45.0;
pub const PAUSE_CLEAR_GRACE: Duration = Duration::from_millis(1500);

static PLUGIN_WAYPOINT_POS: Mutex<Option<(f32, f32, f32)>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RouteGpsAction {
    None,
    SetWaypoint(f32, f32, f32),
    ClearWaypoint,
}

fn dist2d(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// Returns `true` only when `wp_coords` is present, finite, and matches `ours`
/// within `MANUAL_MOVE_THRESHOLD_M`.
pub fn should_clear_waypoint(wp_coords: Option<(f32, f32)>, ours: (f32, f32, f32)) -> bool {
    match wp_coords {
        Some((wx, wy)) => {
            wx.is_finite()
                && wy.is_finite()
                && dist2d((wx, wy), (ours.0, ours.1)) <= MANUAL_MOVE_THRESHOLD_M
        }
        None => false,
    }
}

pub fn set_global_waypoint(pos: Option<(f32, f32, f32)>) {
    if let Ok(mut guard) = PLUGIN_WAYPOINT_POS.lock() {
        *guard = pos;
    }
}

/// Place GTA VI's Slot-0 GPS waypoint so the minimap renders a native road route line.
pub fn set_new_waypoint(x: f32, y: f32, z: f32) {
    if !x.is_finite() || !y.is_finite() || !z.is_finite() {
        return;
    }
    unsafe {
        vicehook::invoke::<()>(NATIVE_SET_NEW_WAYPOINT, &[&x, &y, &z, &0i32]);
    }
}

/// Clear our Slot-0 GPS waypoint during `__gtbikevi_unload` ONLY if the active
/// waypoint still matches our recorded position within `MANUAL_MOVE_THRESHOLD_M`.
pub fn clear_waypoint_on_unload() {
    let ours = PLUGIN_WAYPOINT_POS.try_lock().ok().and_then(|mut g| g.take());
    if let Some(pos) = ours {
        if HUD::IS_WAYPOINT_ACTIVE() {
            let w = MAP::_GET_WAYPOINT_COORDS();
            let wp_coords = (w.x.is_finite() && w.y.is_finite()).then_some((w.x, w.y));
            if should_clear_waypoint(wp_coords, pos) {
                HUD::SET_WAYPOINT_OFF();
            }
        }
    }
}

/// Pure, unit-tested state machine managing Slot-0 GPS ownership between Route Mode
/// and manual pause-map waypoints.
#[derive(Clone, Copy, Debug)]
pub struct RouteGpsController {
    plugin_wp_pos: Option<(f32, f32, f32)>,
    manual_wp_override: bool,
    suppress_until: Option<Instant>,
    was_pause_active: bool,
}

impl Default for RouteGpsController {
    fn default() -> Self {
        Self::new()
    }
}

impl RouteGpsController {
    pub fn new() -> Self {
        Self {
            plugin_wp_pos: None,
            manual_wp_override: false,
            suppress_until: None,
            was_pause_active: false,
        }
    }

    pub fn owned_waypoint(&self) -> Option<(f32, f32, f32)> {
        self.plugin_wp_pos
    }

    pub fn has_owned_waypoint(&self) -> bool {
        self.plugin_wp_pos.is_some()
    }

    /// Returns `true` when an active Slot-0 waypoint belongs to the user rather than
    /// GTBikeVI's Route Mode controller.
    pub fn is_manual_waypoint_active(&self, wp_active: bool) -> bool {
        wp_active && self.plugin_wp_pos.is_none()
    }

    /// Advance the Slot-0 ownership state machine for one frame.
    pub fn decide(
        &mut self,
        now: Instant,
        route_target: Option<(f32, f32, f32)>,
        player_pos: Option<(f32, f32)>,
        wp_active: bool,
        wp_coords: Option<(f32, f32)>,
        pause_active: bool,
    ) -> RouteGpsAction {
        let exited_pause = self.was_pause_active && !pause_active;
        self.was_pause_active = pause_active;

        if self.suppress_until.is_some_and(|until| now >= until) {
            self.suppress_until = None;
        }

        let route_target =
            route_target.filter(|&(x, y, z)| x.is_finite() && y.is_finite() && z.is_finite());

        // 1. Reconcile Slot-0 ownership and detect manual user overrides / clears.
        if !wp_active {
            self.manual_wp_override = false;
            if let Some(ours) = self.plugin_wp_pos.take() {
                let arrived = !exited_pause
                    && player_pos
                        .is_some_and(|p| dist2d(p, (ours.0, ours.1)) <= ARRIVAL_CLEAR_RADIUS_M);
                if !arrived {
                    // User cleared our waypoint manually (likely in Pause Map); back off briefly.
                    self.suppress_until = Some(now + PAUSE_CLEAR_GRACE);
                }
            }
        } else if let Some(ours) = self.plugin_wp_pos {
            if let Some(wc) = wp_coords {
                if dist2d(wc, (ours.0, ours.1)) > MANUAL_MOVE_THRESHOLD_M {
                    // User moved/replaced the Slot-0 waypoint manually.
                    self.plugin_wp_pos = None;
                    self.manual_wp_override = true;
                    return RouteGpsAction::None;
                }
            }
        } else {
            // An active waypoint we do not own belongs to the user.
            self.manual_wp_override = true;
            return RouteGpsAction::None;
        }

        // 2. Clean teardown when Route Mode ends (never clear a manual or unverified waypoint).
        let Some(target) = route_target else {
            if let Some(ours) = self.plugin_wp_pos.take() {
                if wp_active && should_clear_waypoint(wp_coords, ours) {
                    return RouteGpsAction::ClearWaypoint;
                }
            }
            return RouteGpsAction::None;
        };

        // 3. Never fight the Pause Map toggle or seize Slot 0 during grace/manual override.
        if pause_active || self.suppress_until.is_some() || self.manual_wp_override {
            return RouteGpsAction::None;
        }

        // 4. Throttled Route Mode placement / update.
        let need_set = match self.plugin_wp_pos {
            None => true,
            Some(ours) => dist2d((target.0, target.1), (ours.0, ours.1)) > UPDATE_THRESHOLD_M,
        };
        if need_set {
            self.plugin_wp_pos = Some(target);
            RouteGpsAction::SetWaypoint(target.0, target.1, target.2)
        } else {
            RouteGpsAction::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_placement_owns_slot_zero() {
        let t0 = Instant::now();
        let mut ctrl = RouteGpsController::new();

        let act = ctrl.decide(t0, Some((100.0, 200.0, 12.0)), Some((0.0, 0.0)), false, None, false);
        assert_eq!(act, RouteGpsAction::SetWaypoint(100.0, 200.0, 12.0));
        assert_eq!(ctrl.owned_waypoint(), Some((100.0, 200.0, 12.0)));
        assert!(!ctrl.is_manual_waypoint_active(false));

        // Next tick: game reports our waypoint active at the same coords.
        let act = ctrl.decide(
            t0 + Duration::from_millis(16),
            Some((100.0, 200.0, 12.0)),
            Some((0.0, 0.0)),
            true,
            Some((100.0, 200.0)),
            false,
        );
        assert_eq!(act, RouteGpsAction::None);
        assert!(!ctrl.is_manual_waypoint_active(true));
    }

    #[test]
    fn updates_are_throttled_at_fifteen_meters() {
        let t0 = Instant::now();
        let mut ctrl = RouteGpsController::new();
        assert_eq!(
            ctrl.decide(t0, Some((100.0, 200.0, 5.0)), None, false, None, false),
            RouteGpsAction::SetWaypoint(100.0, 200.0, 5.0)
        );

        // 15.0 m shift is still within threshold -> no-op.
        assert_eq!(
            ctrl.decide(
                t0 + Duration::from_millis(50),
                Some((115.0, 200.0, 5.0)),
                None,
                true,
                Some((100.0, 200.0)),
                false,
            ),
            RouteGpsAction::None
        );
        assert_eq!(ctrl.owned_waypoint(), Some((100.0, 200.0, 5.0)));

        // > 15.0 m shift -> re-issues SetWaypoint and updates owned position.
        assert_eq!(
            ctrl.decide(
                t0 + Duration::from_millis(100),
                Some((116.0, 200.0, 5.5)),
                None,
                true,
                Some((100.0, 200.0)),
                false,
            ),
            RouteGpsAction::SetWaypoint(116.0, 200.0, 5.5)
        );
        assert_eq!(ctrl.owned_waypoint(), Some((116.0, 200.0, 5.5)));
    }

    #[test]
    fn sub_fifteen_meter_jitter_is_noop() {
        let t0 = Instant::now();
        let mut ctrl = RouteGpsController::new();
        ctrl.decide(t0, Some((50.0, 50.0, 2.0)), None, false, None, false);

        for dx in [0.0_f32, 1.5, 4.9, 10.0, 14.9] {
            assert_eq!(
                ctrl.decide(
                    t0 + Duration::from_millis(100),
                    Some((50.0 + dx, 50.0, 2.0)),
                    None,
                    true,
                    Some((50.0, 50.0)),
                    false,
                ),
                RouteGpsAction::None
            );
        }
    }

    #[test]
    fn manual_waypoint_detection_and_move_override() {
        let t0 = Instant::now();
        let mut ctrl = RouteGpsController::new();

        // Pre-existing user waypoint before Route Mode places anything.
        assert_eq!(
            ctrl.decide(
                t0,
                Some((100.0, 200.0, 10.0)),
                None,
                true,
                Some((800.0, 900.0)),
                false,
            ),
            RouteGpsAction::None
        );
        assert!(ctrl.is_manual_waypoint_active(true));

        // User clears manual waypoint -> Route Mode takes Slot 0 cleanly.
        assert_eq!(
            ctrl.decide(t0 + Duration::from_millis(100), Some((100.0, 200.0, 10.0)), None, false, None, false),
            RouteGpsAction::SetWaypoint(100.0, 200.0, 10.0)
        );
        assert!(!ctrl.is_manual_waypoint_active(true));

        // Minor drift (<= 5.0 m) keeps ownership.
        assert_eq!(
            ctrl.decide(
                t0 + Duration::from_millis(150),
                Some((100.0, 200.0, 10.0)),
                None,
                true,
                Some((103.0, 204.0)), // 5.0 m exact
                false,
            ),
            RouteGpsAction::None
        );
        assert!(!ctrl.is_manual_waypoint_active(true));

        // Moving > 5.0 m transfers Slot 0 to manual override.
        assert_eq!(
            ctrl.decide(
                t0 + Duration::from_millis(200),
                Some((300.0, 400.0, 10.0)),
                None,
                true,
                Some((105.1, 200.0)),
                false,
            ),
            RouteGpsAction::None
        );
        assert!(ctrl.owned_waypoint().is_none());
        assert!(ctrl.is_manual_waypoint_active(true));
    }

    #[test]
    fn pause_menu_suppression_and_grace_after_clear() {
        let t0 = Instant::now();
        let mut ctrl = RouteGpsController::new();

        // While paused, never place a waypoint.
        assert_eq!(
            ctrl.decide(t0, Some((200.0, 200.0, 10.0)), Some((0.0, 0.0)), false, None, true),
            RouteGpsAction::None
        );
        assert!(ctrl.owned_waypoint().is_none());

        // Unpause -> places waypoint.
        let t1 = t0 + Duration::from_millis(100);
        assert_eq!(
            ctrl.decide(t1, Some((200.0, 200.0, 10.0)), Some((0.0, 0.0)), false, None, false),
            RouteGpsAction::SetWaypoint(200.0, 200.0, 10.0)
        );

        // User opens pause menu, clears our waypoint while far away, closes pause menu.
        let t2 = t1 + Duration::from_millis(100);
        assert_eq!(
            ctrl.decide(t2, Some((200.0, 200.0, 10.0)), Some((0.0, 0.0)), true, Some((200.0, 200.0)), true),
            RouteGpsAction::None
        );
        let t3 = t2 + Duration::from_millis(100);
        assert_eq!(
            ctrl.decide(t3, Some((200.0, 200.0, 10.0)), Some((190.0, 200.0)), false, None, false),
            RouteGpsAction::None,
            "exiting pause with cleared waypoint must start 1.5s grace even near target"
        );
        assert!(ctrl.owned_waypoint().is_none());

        // Still suppressed before 1.5s elapses.
        assert_eq!(
            ctrl.decide(
                t3 + Duration::from_millis(1499),
                Some((200.0, 200.0, 10.0)),
                Some((0.0, 0.0)),
                false,
                None,
                false,
            ),
            RouteGpsAction::None
        );

        // Grace elapsed -> re-places waypoint.
        assert_eq!(
            ctrl.decide(
                t3 + PAUSE_CLEAR_GRACE,
                Some((200.0, 200.0, 10.0)),
                Some((0.0, 0.0)),
                false,
                None,
                false,
            ),
            RouteGpsAction::SetWaypoint(200.0, 200.0, 10.0)
        );

        // Even without an observed pause_active=true tick (script halted while paused),
        // clearing far away (> 45 m) still enforces the 1.5s grace window.
        let t4 = t3 + Duration::from_secs(2);
        assert_eq!(
            ctrl.decide(t4, Some((200.0, 200.0, 10.0)), Some((0.0, 0.0)), false, None, false),
            RouteGpsAction::None
        );
        assert_eq!(
            ctrl.decide(
                t4 + Duration::from_millis(500),
                Some((200.0, 200.0, 10.0)),
                Some((0.0, 0.0)),
                false,
                None,
                false,
            ),
            RouteGpsAction::None
        );
        assert_eq!(
            ctrl.decide(
                t4 + PAUSE_CLEAR_GRACE,
                Some((200.0, 200.0, 10.0)),
                Some((0.0, 0.0)),
                false,
                None,
                false,
            ),
            RouteGpsAction::SetWaypoint(200.0, 200.0, 10.0)
        );
    }

    #[test]
    fn arrival_auto_clear_rearms_immediately() {
        let t0 = Instant::now();
        let mut ctrl = RouteGpsController::new();
        assert_eq!(
            ctrl.decide(t0, Some((100.0, 100.0, 5.0)), Some((0.0, 0.0)), false, None, false),
            RouteGpsAction::SetWaypoint(100.0, 100.0, 5.0)
        );

        // Game auto-clears Slot 0 when player is within 45 m -> immediately sets next target.
        assert_eq!(
            ctrl.decide(
                t0 + Duration::from_millis(100),
                Some((250.0, 100.0, 6.0)),
                Some((130.0, 100.0)), // 30 m from (100, 100) <= 45 m
                false,
                None,
                false,
            ),
            RouteGpsAction::SetWaypoint(250.0, 100.0, 6.0)
        );
        assert_eq!(ctrl.owned_waypoint(), Some((250.0, 100.0, 6.0)));
    }

    #[test]
    fn teardown_clears_only_matching_plugin_waypoint() {
        let t0 = Instant::now();
        let mut ctrl = RouteGpsController::new();

        // Matching owned waypoint -> ClearWaypoint.
        ctrl.decide(t0, Some((100.0, 200.0, 10.0)), None, false, None, false);
        assert_eq!(
            ctrl.decide(
                t0 + Duration::from_millis(50),
                None,
                None,
                true,
                Some((102.0, 201.0)),
                false,
            ),
            RouteGpsAction::ClearWaypoint
        );
        assert!(ctrl.owned_waypoint().is_none());

        // User moved waypoint before route ended -> NEVER clear manual waypoint.
        ctrl.decide(
            t0 + Duration::from_millis(100),
            Some((100.0, 200.0, 10.0)),
            None,
            false,
            None,
            false,
        );
        assert_eq!(
            ctrl.decide(
                t0 + Duration::from_millis(150),
                None,
                None,
                true,
                Some((110.0, 200.0)),
                false,
            ),
            RouteGpsAction::None
        );
        assert!(ctrl.owned_waypoint().is_none());
        assert!(ctrl.is_manual_waypoint_active(true));

        // Unknown coordinates on teardown -> NEVER clear.
        ctrl.decide(
            t0 + Duration::from_millis(200),
            Some((100.0, 200.0, 10.0)),
            None,
            false,
            None,
            false,
        );
        assert_eq!(
            ctrl.decide(t0 + Duration::from_millis(250), None, None, true, None, false),
            RouteGpsAction::None
        );
        assert!(ctrl.owned_waypoint().is_none());

        // Already inactive on teardown -> no redundant ClearWaypoint.
        ctrl.decide(
            t0 + Duration::from_millis(300),
            Some((100.0, 200.0, 10.0)),
            Some((0.0, 0.0)),
            false,
            None,
            false,
        );
        assert_eq!(
            ctrl.decide(t0 + Duration::from_millis(350), None, Some((100.0, 200.0)), false, None, false),
            RouteGpsAction::None
        );
        assert!(ctrl.owned_waypoint().is_none());
    }
}
