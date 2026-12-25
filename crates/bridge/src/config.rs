//! Authoritative configuration, control state, and domain enums for `gtbikevi-bridge`.

use std::path::PathBuf;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub const DEFAULT_WEB_ADDR: &str = "0.0.0.0:47612";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Units {
    #[default]
    Metric,
    Imperial,
}

impl Units {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Metric => "metric",
            Self::Imperial => "imperial",
        }
    }
}

impl FromStr for Units {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "metric" => Ok(Self::Metric),
            "imperial" => Ok(Self::Imperial),
            _ => Err(()),
        }
    }
}

impl<'de> Deserialize<'de> for Units {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Ok(s.parse().unwrap_or_default())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SteerMode {
    #[default]
    Native,
    Pipe,
    Both,
}

impl SteerMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Pipe => "pipe",
            Self::Both => "both",
        }
    }

    pub const fn uses_native(self) -> bool {
        matches!(self, Self::Native | Self::Both)
    }

    pub const fn uses_pipe(self) -> bool {
        matches!(self, Self::Pipe | Self::Both)
    }
}

impl FromStr for SteerMode {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "native" => Ok(Self::Native),
            "pipe" => Ok(Self::Pipe),
            "both" => Ok(Self::Both),
            _ => Err(()),
        }
    }
}

impl<'de> Deserialize<'de> for SteerMode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Ok(s.parse().unwrap_or_default())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AutopilotMode {
    #[default]
    NativeAi,
    RoadFollower,
}

impl AutopilotMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NativeAi => "native_ai",
            Self::RoadFollower => "road_follower",
        }
    }
}

impl FromStr for AutopilotMode {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "native_ai" => Ok(Self::NativeAi),
            "road_follower" => Ok(Self::RoadFollower),
            _ => Err(()),
        }
    }
}

impl<'de> Deserialize<'de> for AutopilotMode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Ok(s.parse().unwrap_or_default())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GameState {
    #[default]
    Wait,
    Foot,
    Bike,
}

impl GameState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Wait => "WAIT",
            Self::Foot => "FOOT",
            Self::Bike => "BIKE",
        }
    }
}

/// Ephemeral mock sensor overrides (never persisted to `config.toml`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MockSensors {
    pub mock_ftms: bool,
    pub mock_hrm: bool,
    pub mock_sterzo: bool,
    pub mock_watts: f32,
    pub mock_cadence: f32,
    pub mock_hr: f32,
    pub mock_steer_deg: f32,
    pub mock_brake: f32,
    pub mock_grade_override: bool,
    pub mock_grade_pct: f32,
}

impl MockSensors {
    pub const fn mock_enabled(&self) -> bool {
        self.mock_ftms && self.mock_hrm && self.mock_sterzo
    }

    pub fn set_all(&mut self, enabled: bool) {
        self.mock_ftms = enabled;
        self.mock_hrm = enabled;
        self.mock_sterzo = enabled;
    }
}

impl Default for MockSensors {
    fn default() -> Self {
        Self {
            mock_ftms: false,
            mock_hrm: false,
            mock_sterzo: false,
            mock_watts: 200.0,
            mock_cadence: 85.0,
            mock_hr: 140.0,
            mock_steer_deg: 0.0,
            mock_brake: 0.0,
            mock_grade_override: false,
            mock_grade_pct: 0.0,
        }
    }
}

/// Persistent user/device configuration stored in `~/.config/gtbikevi/config.toml`.
///
/// Ephemeral mock toggles (`mock_ftms`, `mock_hrm`, `mock_sterzo`, `mock_watts`,
/// `mock_grade_override`, etc.) are intentionally excluded so mock testing never
/// traps the next real ride in mock mode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedConfig {
    // Player & physics
    pub rider_weight_kg: f32,
    #[serde(default)]
    pub bike_weight_override_kg: Option<f32>,
    pub ftp_w: f32,
    pub trainer_difficulty_pct: f32,
    pub slope_scale: f32,
    pub units: Units,
    #[serde(default)]
    pub equip_cycling_kit: bool,
    // Controls & steering
    pub steer_mode: SteerMode,
    pub invert_steer: bool,
    pub steer_deadband_deg: f32,
    pub steer_scale: f32,
    pub sterzo_center_deg: f32,
    pub autopilot_mode: AutopilotMode,
    // Devices & paths
    pub trainer_filter: Option<String>,
    pub hrm_filter: Option<String>,
    pub sterzo_filter: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_mods_dir: Option<String>,
    pub out_dir: String,
    pub min_distance_m: f32,
    pub web_addr: String,
}

impl Default for PersistedConfig {
    fn default() -> Self {
        Self {
            rider_weight_kg: 75.0,
            bike_weight_override_kg: None,
            ftp_w: 250.0,
            trainer_difficulty_pct: 100.0,
            slope_scale: 0.5,
            units: Units::Metric,
            equip_cycling_kit: false,
            steer_mode: SteerMode::Native,
            invert_steer: false,
            steer_deadband_deg: 1.5,
            steer_scale: 1.0,
            sterzo_center_deg: 0.0,
            autopilot_mode: AutopilotMode::NativeAi,
            trainer_filter: None,
            hrm_filter: None,
            sterzo_filter: None,
            plugin_mods_dir: None,
            out_dir: "recordings".to_string(),
            min_distance_m: 50.0,
            web_addr: DEFAULT_WEB_ADDR.to_string(),
        }
    }
}

/// Explicit CLI overrides applied on top of `config.toml` (only `Some` / `true` fields win).
#[derive(Debug, Clone, Default)]
pub struct CliConfigOverrides {
    pub weight: Option<f32>,
    pub ftp: Option<f32>,
    pub difficulty: Option<f32>,
    pub slope_scale: Option<f32>,
    pub imperial: bool,
    pub steer_deadband: Option<f32>,
    pub steer_scale: Option<f32>,
    pub trainer: Option<String>,
    pub hrm: Option<String>,
    pub sterzo: Option<String>,
    pub out_dir: Option<PathBuf>,
    pub min_distance: Option<f32>,
    pub web_addr: Option<String>,
}

impl PersistedConfig {
    /// Clamp numeric fields and validate strings after loading from disk or CLI.
    pub fn sanitize(&mut self) {
        self.rider_weight_kg = clamp_finite(self.rider_weight_kg, 30.0, 200.0, 75.0);
        self.bike_weight_override_kg = sanitize_bike_weight_override(self.bike_weight_override_kg);
        self.ftp_w = clamp_finite(self.ftp_w, 50.0, 1000.0, 250.0);
        self.trainer_difficulty_pct = clamp_finite(self.trainer_difficulty_pct, 0.0, 100.0, 100.0);
        self.slope_scale = clamp_finite(self.slope_scale, 0.0, 2.0, 0.5);
        self.steer_deadband_deg = clamp_finite(self.steer_deadband_deg, 0.0, 15.0, 1.5);
        self.steer_scale = clamp_finite(self.steer_scale, 0.1, 3.0, 1.0);
        self.sterzo_center_deg = clamp_finite(self.sterzo_center_deg, -45.0, 45.0, 0.0);
        self.min_distance_m = if self.min_distance_m.is_finite() {
            self.min_distance_m.max(0.0)
        } else {
            50.0
        };
        if self.out_dir.trim().is_empty() {
            self.out_dir = "recordings".to_string();
        }
        if self.web_addr.trim().is_empty() {
            self.web_addr = DEFAULT_WEB_ADDR.to_string();
        }
        sanitize_filter(&mut self.trainer_filter);
        sanitize_filter(&mut self.hrm_filter);
        sanitize_filter(&mut self.sterzo_filter);
        sanitize_filter(&mut self.plugin_mods_dir);
    }

    /// Apply explicit CLI overrides (`default < config.toml < CLI`) and sanitize.
    pub fn merge_cli_overrides(&mut self, cli: CliConfigOverrides) {
        if let Some(v) = cli.weight {
            self.rider_weight_kg = v;
        }
        if let Some(v) = cli.ftp {
            self.ftp_w = v;
        }
        if let Some(v) = cli.difficulty {
            self.trainer_difficulty_pct = v;
        }
        if let Some(v) = cli.slope_scale {
            self.slope_scale = v;
        }
        if cli.imperial {
            self.units = Units::Imperial;
        }
        if let Some(v) = cli.steer_deadband {
            self.steer_deadband_deg = v;
        }
        if let Some(v) = cli.steer_scale {
            self.steer_scale = v;
        }
        if let Some(v) = cli.trainer {
            self.trainer_filter = Some(v);
        }
        if let Some(v) = cli.hrm {
            self.hrm_filter = Some(v);
        }
        if let Some(v) = cli.sterzo {
            self.sterzo_filter = Some(v);
        }
        if let Some(v) = cli.out_dir {
            self.out_dir = v.to_string_lossy().into_owned();
        }
        if let Some(v) = cli.min_distance {
            self.min_distance_m = v;
        }
        if let Some(v) = cli.web_addr {
            self.web_addr = v;
        }
        self.sanitize();
    }

    /// Apply only persistent fields that changed between `prev` and `next` `ControlState`.
    /// Returns `true` if any persisted field changed on `self`.
    ///
    /// Keeping this diff-based prevents one-off CLI overrides (e.g. `--ftp 300`) from leaking
    /// into `config.toml` when an unrelated setting is edited in the Web UI.
    pub fn apply_control_diff(&mut self, prev: &ControlState, next: &ControlState) -> bool {
        let before = self.clone();
        let p = &prev.persisted;
        let n = &next.persisted;
        if n.rider_weight_kg != p.rider_weight_kg {
            self.rider_weight_kg = n.rider_weight_kg;
        }
        if n.bike_weight_override_kg != p.bike_weight_override_kg {
            self.bike_weight_override_kg = n.bike_weight_override_kg;
        }
        if n.ftp_w != p.ftp_w {
            self.ftp_w = n.ftp_w;
        }
        if n.trainer_difficulty_pct != p.trainer_difficulty_pct {
            self.trainer_difficulty_pct = n.trainer_difficulty_pct;
        }
        if n.slope_scale != p.slope_scale {
            self.slope_scale = n.slope_scale;
        }
        if n.units != p.units {
            self.units = n.units;
        }
        if n.equip_cycling_kit != p.equip_cycling_kit {
            self.equip_cycling_kit = n.equip_cycling_kit;
        }
        if n.steer_mode != p.steer_mode {
            self.steer_mode = n.steer_mode;
        }
        if n.invert_steer != p.invert_steer {
            self.invert_steer = n.invert_steer;
        }
        if n.steer_deadband_deg != p.steer_deadband_deg {
            self.steer_deadband_deg = n.steer_deadband_deg;
        }
        if n.steer_scale != p.steer_scale {
            self.steer_scale = n.steer_scale;
        }
        if n.autopilot_mode != p.autopilot_mode {
            self.autopilot_mode = n.autopilot_mode;
        }
        if n.trainer_filter != p.trainer_filter {
            self.trainer_filter = n.trainer_filter.clone();
        }
        if n.hrm_filter != p.hrm_filter {
            self.hrm_filter = n.hrm_filter.clone();
        }
        if n.sterzo_filter != p.sterzo_filter {
            self.sterzo_filter = n.sterzo_filter.clone();
        }
        if n.plugin_mods_dir != p.plugin_mods_dir {
            self.plugin_mods_dir = n.plugin_mods_dir.clone();
        }
        if n.out_dir != p.out_dir {
            self.out_dir = n.out_dir.clone();
        }
        if n.min_distance_m != p.min_distance_m {
            self.min_distance_m = n.min_distance_m;
        }
        if n.web_addr != p.web_addr {
            self.web_addr = n.web_addr.clone();
        }
        self.sanitize();
        *self != before
    }
}

/// Live runtime control state combining ephemeral mock sensor settings and persisted config.
///
/// Serializes flat on the JSON wire with a derived `mock_enabled` boolean for 100% compatibility
/// with the Web UI and E2E tests.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ControlState {
    pub mock: MockSensors,
    pub persisted: PersistedConfig,
}

#[derive(Serialize)]
struct ControlStateWire<'a> {
    mock_enabled: bool,
    #[serde(flatten)]
    mock: &'a MockSensors,
    #[serde(flatten)]
    persisted: &'a PersistedConfig,
}

#[derive(Deserialize)]
struct ControlStateWireDe {
    #[serde(default)]
    #[allow(dead_code)]
    mock_enabled: Option<bool>,
    #[serde(flatten)]
    mock: MockSensors,
    #[serde(flatten)]
    persisted: PersistedConfig,
}

impl Serialize for ControlState {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ControlStateWire {
            mock_enabled: self.mock.mock_enabled(),
            mock: &self.mock,
            persisted: &self.persisted,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ControlState {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = ControlStateWireDe::deserialize(deserializer)?;
        Ok(Self {
            mock: wire.mock,
            persisted: wire.persisted,
        })
    }
}

fn deserialize_optional_string<'de, D>(deserializer: D) -> Result<Option<Option<String>>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(Some)
}

fn deserialize_optional_f32<'de, D>(deserializer: D) -> Result<Option<Option<f32>>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<f32>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ControlPatch {
    pub mock_enabled: Option<bool>,
    pub mock_ftms: Option<bool>,
    pub mock_hrm: Option<bool>,
    pub mock_sterzo: Option<bool>,
    pub mock_watts: Option<f32>,
    pub mock_cadence: Option<f32>,
    pub mock_hr: Option<f32>,
    pub mock_steer_deg: Option<f32>,
    pub mock_brake: Option<f32>,
    pub mock_grade_override: Option<bool>,
    pub mock_grade_pct: Option<f32>,
    pub rider_weight_kg: Option<f32>,
    #[serde(default, deserialize_with = "deserialize_optional_f32")]
    pub bike_weight_override_kg: Option<Option<f32>>,
    pub ftp_w: Option<f32>,
    pub trainer_difficulty_pct: Option<f32>,
    pub slope_scale: Option<f32>,
    pub equip_cycling_kit: Option<bool>,
    pub steer_mode: Option<String>,
    pub invert_steer: Option<bool>,
    pub steer_deadband_deg: Option<f32>,
    pub steer_scale: Option<f32>,
    pub autopilot_mode: Option<String>,
    pub units: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_string")]
    pub trainer_filter: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_optional_string")]
    pub hrm_filter: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_optional_string")]
    pub sterzo_filter: Option<Option<String>>,
    pub out_dir: Option<String>,
    pub min_distance_m: Option<f32>,
    pub web_addr: Option<String>,
}

impl ControlState {
    pub fn mock_enabled(&self) -> bool {
        self.mock.mock_enabled()
    }

    pub fn apply_patch(&mut self, patch: ControlPatch) {
        if let Some(v) = patch.mock_enabled {
            self.mock.set_all(v);
        }
        if let Some(v) = patch.mock_ftms {
            self.mock.mock_ftms = v;
        }
        if let Some(v) = patch.mock_hrm {
            self.mock.mock_hrm = v;
        }
        if let Some(v) = patch.mock_sterzo {
            self.mock.mock_sterzo = v;
        }
        if let Some(v) = patch.mock_watts {
            if v.is_finite() {
                self.mock.mock_watts = v.clamp(0.0, 2000.0);
            }
        }
        if let Some(v) = patch.mock_cadence {
            if v.is_finite() {
                self.mock.mock_cadence = v.clamp(0.0, 200.0);
            }
        }
        if let Some(v) = patch.mock_hr {
            if v.is_finite() {
                self.mock.mock_hr = v.clamp(0.0, 240.0);
            }
        }
        if let Some(v) = patch.mock_steer_deg {
            if v.is_finite() {
                self.mock.mock_steer_deg = v.clamp(-45.0, 45.0);
            }
        }
        if let Some(v) = patch.mock_brake {
            if v.is_finite() {
                self.mock.mock_brake = v.clamp(0.0, 1.0);
            }
        }
        if let Some(v) = patch.mock_grade_override {
            self.mock.mock_grade_override = v;
        }
        if let Some(v) = patch.mock_grade_pct {
            if v.is_finite() {
                self.mock.mock_grade_pct = v.clamp(-20.0, 25.0);
            }
        }
        let p = &mut self.persisted;
        if let Some(v) = patch.rider_weight_kg {
            if v.is_finite() {
                p.rider_weight_kg = v.clamp(30.0, 200.0);
            }
        }
        if let Some(v) = patch.bike_weight_override_kg {
            p.bike_weight_override_kg =
                apply_bike_weight_override_patch(p.bike_weight_override_kg, v);
        }
        if let Some(v) = patch.ftp_w {
            if v.is_finite() {
                p.ftp_w = v.clamp(50.0, 1000.0);
            }
        }
        if let Some(v) = patch.trainer_difficulty_pct {
            if v.is_finite() {
                p.trainer_difficulty_pct = v.clamp(0.0, 100.0);
            }
        }
        if let Some(v) = patch.slope_scale {
            if v.is_finite() {
                p.slope_scale = v.clamp(0.0, 2.0);
            }
        }
        if let Some(v) = patch.equip_cycling_kit {
            p.equip_cycling_kit = v;
        }
        if let Some(v) = patch.steer_mode {
            if let Ok(mode) = v.parse() {
                p.steer_mode = mode;
            }
        }
        if let Some(v) = patch.invert_steer {
            p.invert_steer = v;
        }
        if let Some(v) = patch.steer_deadband_deg {
            if v.is_finite() {
                p.steer_deadband_deg = v.clamp(0.0, 15.0);
            }
        }
        if let Some(v) = patch.steer_scale {
            if v.is_finite() {
                p.steer_scale = v.clamp(0.1, 3.0);
            }
        }
        if let Some(v) = patch.autopilot_mode {
            if let Ok(mode) = v.parse() {
                p.autopilot_mode = mode;
            }
        }
        if let Some(v) = patch.units {
            if let Ok(units) = v.parse() {
                p.units = units;
            }
        }
        if let Some(v) = patch.trainer_filter {
            p.trainer_filter = normalize_filter(v);
        }
        if let Some(v) = patch.hrm_filter {
            p.hrm_filter = normalize_filter(v);
        }
        if let Some(v) = patch.sterzo_filter {
            p.sterzo_filter = normalize_filter(v);
        }
        if let Some(v) = patch.out_dir {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                p.out_dir = trimmed.to_string();
            }
        }
        if let Some(v) = patch.min_distance_m {
            if v.is_finite() {
                p.min_distance_m = v.max(0.0);
            }
        }
        if let Some(v) = patch.web_addr {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                p.web_addr = trimmed.to_string();
            }
        }
    }
}

pub fn normalize_filter(raw: Option<String>) -> Option<String> {
    raw.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn sanitize_filter(opt: &mut Option<String>) {
    *opt = normalize_filter(opt.take());
}

/// Sanitize an optional manual bike weight override: `None` or non-positive/non-finite becomes `None`,
/// positive finite values clamp to `3.0..=40.0` kg.
pub fn sanitize_bike_weight_override(v: Option<f32>) -> Option<f32> {
    v.filter(|w| w.is_finite() && *w > 0.0)
        .map(|w| w.clamp(3.0, 40.0))
}

/// Apply a patched bike weight override, preserving `current` when `patch` is non-finite (`NaN`/`inf`).
pub fn apply_bike_weight_override_patch(current: Option<f32>, patch: Option<f32>) -> Option<f32> {
    match patch {
        Some(w) if !w.is_finite() => current,
        other => sanitize_bike_weight_override(other),
    }
}

pub fn clamp_finite(v: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(min, max)
    } else {
        fallback
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_ctrl() -> ControlState {
        ControlState {
            mock: MockSensors {
                mock_ftms: true,
                mock_hrm: true,
                mock_sterzo: true,
                ..Default::default()
            },
            persisted: PersistedConfig {
                autopilot_mode: AutopilotMode::RoadFollower,
                ..Default::default()
            },
        }
    }

    #[test]
    fn control_state_wire_json_remains_flat_with_derived_mock_enabled() {
        let mut ctrl = default_ctrl();
        ctrl.persisted.equip_cycling_kit = true;
        let val = serde_json::to_value(&ctrl).unwrap();
        assert_eq!(val["mock_enabled"], true);
        assert_eq!(val["mock_ftms"], true);
        assert_eq!(val["equip_cycling_kit"], true);
        assert_eq!(val["units"], "metric");
        assert_eq!(val["steer_mode"], "native");
        assert_eq!(val["autopilot_mode"], "road_follower");
        assert!(val.get("mock").is_none());
        assert!(val.get("persisted").is_none());

        let roundtrip: ControlState = serde_json::from_value(val).unwrap();
        assert_eq!(roundtrip, ctrl);

        ctrl.mock.mock_hrm = false;
        let val2 = serde_json::to_value(&ctrl).unwrap();
        assert_eq!(val2["mock_enabled"], false);
    }

    #[test]
    fn apply_patch_supports_granular_and_bulk_mock_flags() {
        let mut ctrl = default_ctrl();

        ctrl.apply_patch(ControlPatch {
            mock_ftms: Some(false),
            ..Default::default()
        });
        assert!(!ctrl.mock.mock_ftms);
        assert!(ctrl.mock.mock_hrm);
        assert!(ctrl.mock.mock_sterzo);
        assert!(!ctrl.mock_enabled());

        ctrl.apply_patch(ControlPatch {
            mock_enabled: Some(false),
            ..Default::default()
        });
        assert!(
            !ctrl.mock.mock_ftms
                && !ctrl.mock.mock_hrm
                && !ctrl.mock.mock_sterzo
                && !ctrl.mock_enabled()
        );

        ctrl.apply_patch(ControlPatch {
            mock_enabled: Some(true),
            mock_hrm: Some(false),
            ..Default::default()
        });
        assert!(ctrl.mock.mock_ftms);
        assert!(!ctrl.mock.mock_hrm);
        assert!(ctrl.mock.mock_sterzo);
        assert!(!ctrl.mock_enabled());

        ctrl.apply_patch(ControlPatch {
            mock_hrm: Some(true),
            ..Default::default()
        });
        assert!(ctrl.mock_enabled());
    }

    #[test]
    fn apply_patch_validates_modes_units_and_cycling_kit() {
        let mut ctrl = default_ctrl();
        assert!(!ctrl.persisted.equip_cycling_kit);

        ctrl.apply_patch(ControlPatch {
            autopilot_mode: Some("native_ai".to_string()),
            units: Some("imperial".to_string()),
            steer_mode: Some("both".to_string()),
            equip_cycling_kit: Some(true),
            ..Default::default()
        });
        assert_eq!(ctrl.persisted.autopilot_mode, AutopilotMode::NativeAi);
        assert_eq!(ctrl.persisted.units, Units::Imperial);
        assert_eq!(ctrl.persisted.steer_mode, SteerMode::Both);
        assert!(ctrl.persisted.equip_cycling_kit);

        // Invalid values are ignored.
        ctrl.apply_patch(ControlPatch {
            autopilot_mode: Some("bogus".to_string()),
            units: Some("furlongs".to_string()),
            steer_mode: Some("telepathy".to_string()),
            ..Default::default()
        });
        assert_eq!(ctrl.persisted.autopilot_mode, AutopilotMode::NativeAi);
        assert_eq!(ctrl.persisted.units, Units::Imperial);
        assert_eq!(ctrl.persisted.steer_mode, SteerMode::Both);

        ctrl.apply_patch(ControlPatch {
            autopilot_mode: Some("road_follower".to_string()),
            units: Some("metric".to_string()),
            steer_mode: Some("pipe".to_string()),
            ..Default::default()
        });
        assert_eq!(ctrl.persisted.autopilot_mode, AutopilotMode::RoadFollower);
        assert_eq!(ctrl.persisted.units, Units::Metric);
        assert_eq!(ctrl.persisted.steer_mode, SteerMode::Pipe);
    }

    #[test]
    fn apply_patch_clamps_steer_deadband_scale_and_ftp() {
        let mut ctrl = default_ctrl();

        ctrl.apply_patch(ControlPatch {
            steer_deadband_deg: Some(4.5),
            steer_scale: Some(1.6),
            ftp_w: Some(315.0),
            ..Default::default()
        });
        assert_eq!(ctrl.persisted.steer_deadband_deg, 4.5);
        assert_eq!(ctrl.persisted.steer_scale, 1.6);
        assert_eq!(ctrl.persisted.ftp_w, 315.0);

        ctrl.apply_patch(ControlPatch {
            steer_deadband_deg: Some(-5.0),
            steer_scale: Some(0.0),
            ftp_w: Some(10.0),
            ..Default::default()
        });
        assert_eq!(ctrl.persisted.steer_deadband_deg, 0.0);
        assert_eq!(ctrl.persisted.steer_scale, 0.1);
        assert_eq!(ctrl.persisted.ftp_w, 50.0);

        ctrl.apply_patch(ControlPatch {
            steer_deadband_deg: Some(99.0),
            steer_scale: Some(10.0),
            ftp_w: Some(2500.0),
            ..Default::default()
        });
        assert_eq!(ctrl.persisted.steer_deadband_deg, 15.0);
        assert_eq!(ctrl.persisted.steer_scale, 3.0);
        assert_eq!(ctrl.persisted.ftp_w, 1000.0);

        ctrl.apply_patch(ControlPatch {
            ftp_w: Some(f32::NAN),
            ..Default::default()
        });
        assert_eq!(ctrl.persisted.ftp_w, 1000.0);
        ctrl.apply_patch(ControlPatch {
            ftp_w: Some(f32::INFINITY),
            ..Default::default()
        });
        assert_eq!(ctrl.persisted.ftp_w, 1000.0);
    }

    #[test]
    fn apply_patch_handles_absent_null_empty_and_trimmed_filters() {
        let mut ctrl = default_ctrl();

        ctrl.persisted.trainer_filter = Some("KICKR".to_string());
        ctrl.persisted.hrm_filter = Some("TICKR".to_string());
        ctrl.persisted.sterzo_filter = Some("STERZO".to_string());
        let patch: ControlPatch = serde_json::from_str(r#"{"ftp_w":280}"#).unwrap();
        ctrl.apply_patch(patch);
        assert_eq!(ctrl.persisted.ftp_w, 280.0);
        assert_eq!(ctrl.persisted.trainer_filter.as_deref(), Some("KICKR"));
        assert_eq!(ctrl.persisted.hrm_filter.as_deref(), Some("TICKR"));
        assert_eq!(ctrl.persisted.sterzo_filter.as_deref(), Some("STERZO"));

        let patch: ControlPatch = serde_json::from_str(
            r#"{"trainer_filter":"","hrm_filter":null,"sterzo_filter":"  Elite  ","out_dir":"~/rides","min_distance_m":15.5,"web_addr":"127.0.0.1:48080"}"#,
        )
        .unwrap();
        ctrl.apply_patch(patch);
        assert_eq!(ctrl.persisted.trainer_filter, None);
        assert_eq!(ctrl.persisted.hrm_filter, None);
        assert_eq!(ctrl.persisted.sterzo_filter.as_deref(), Some("Elite"));
        assert_eq!(ctrl.persisted.out_dir, "~/rides");
        assert_eq!(ctrl.persisted.min_distance_m, 15.5);
        assert_eq!(ctrl.persisted.web_addr, "127.0.0.1:48080");

        let patch: ControlPatch =
            serde_json::from_str(r#"{"out_dir":"   ","web_addr":"","min_distance_m":-10}"#).unwrap();
        ctrl.apply_patch(patch);
        assert_eq!(ctrl.persisted.out_dir, "~/rides");
        assert_eq!(ctrl.persisted.web_addr, "127.0.0.1:48080");
        assert_eq!(ctrl.persisted.min_distance_m, 0.0);
    }

    #[test]
    fn apply_patch_handles_bike_weight_override_clearing_and_clamping() {
        let mut ctrl = default_ctrl();
        assert_eq!(ctrl.persisted.bike_weight_override_kg, None);

        let p: ControlPatch = serde_json::from_str(r#"{"bike_weight_override_kg":8.5}"#).unwrap();
        ctrl.apply_patch(p);
        assert_eq!(ctrl.persisted.bike_weight_override_kg, Some(8.5));

        let p: ControlPatch = serde_json::from_str(r#"{"ftp_w":260}"#).unwrap();
        ctrl.apply_patch(p);
        assert_eq!(ctrl.persisted.bike_weight_override_kg, Some(8.5));

        let p: ControlPatch = serde_json::from_str(r#"{"bike_weight_override_kg":1.2}"#).unwrap();
        ctrl.apply_patch(p);
        assert_eq!(ctrl.persisted.bike_weight_override_kg, Some(3.0));

        let p: ControlPatch = serde_json::from_str(r#"{"bike_weight_override_kg":55.0}"#).unwrap();
        ctrl.apply_patch(p);
        assert_eq!(ctrl.persisted.bike_weight_override_kg, Some(40.0));

        let p: ControlPatch = serde_json::from_str(r#"{"bike_weight_override_kg":0}"#).unwrap();
        ctrl.apply_patch(p);
        assert_eq!(ctrl.persisted.bike_weight_override_kg, None);

        let p: ControlPatch = serde_json::from_str(r#"{"bike_weight_override_kg":9.0}"#).unwrap();
        ctrl.apply_patch(p);
        assert_eq!(ctrl.persisted.bike_weight_override_kg, Some(9.0));

        let p: ControlPatch = serde_json::from_str(r#"{"bike_weight_override_kg":-3.5}"#).unwrap();
        ctrl.apply_patch(p);
        assert_eq!(ctrl.persisted.bike_weight_override_kg, None);

        let p: ControlPatch = serde_json::from_str(r#"{"bike_weight_override_kg":10.5}"#).unwrap();
        ctrl.apply_patch(p);
        assert_eq!(ctrl.persisted.bike_weight_override_kg, Some(10.5));

        let p: ControlPatch = serde_json::from_str(r#"{"bike_weight_override_kg":null}"#).unwrap();
        ctrl.apply_patch(p);
        assert_eq!(ctrl.persisted.bike_weight_override_kg, None);

        ctrl.apply_patch(ControlPatch {
            bike_weight_override_kg: Some(Some(12.0)),
            ..Default::default()
        });
        ctrl.apply_patch(ControlPatch {
            bike_weight_override_kg: Some(Some(f32::NAN)),
            ..Default::default()
        });
        assert_eq!(ctrl.persisted.bike_weight_override_kg, Some(12.0));
        ctrl.apply_patch(ControlPatch {
            bike_weight_override_kg: Some(Some(f32::INFINITY)),
            ..Default::default()
        });
        assert_eq!(ctrl.persisted.bike_weight_override_kg, Some(12.0));
    }

    #[test]
    fn apply_control_diff_ignores_mock_and_preserves_cli_overrides() {
        let mut disk_cfg = PersistedConfig {
            ftp_w: 250.0,
            web_addr: DEFAULT_WEB_ADDR.to_string(),
            units: Units::Metric,
            ..Default::default()
        };
        let mut effective = disk_cfg.clone();
        effective.merge_cli_overrides(CliConfigOverrides {
            ftp: Some(300.0),
            web_addr: Some("127.0.0.1:49000".to_string()),
            ..Default::default()
        });

        let prev = ControlState {
            mock: MockSensors::default(),
            persisted: effective,
        };

        let mut mock_next = prev.clone();
        mock_next.mock.mock_ftms = true;
        mock_next.mock.mock_watts = 350.0;
        mock_next.mock.mock_grade_override = true;
        mock_next.mock.mock_grade_pct = 8.0;
        assert!(!disk_cfg.apply_control_diff(&prev, &mock_next));
        assert_eq!(disk_cfg.ftp_w, 250.0);

        let mut units_next = mock_next.clone();
        units_next.persisted.units = Units::Imperial;
        units_next.persisted.equip_cycling_kit = true;
        assert!(disk_cfg.apply_control_diff(&mock_next, &units_next));
        assert_eq!(disk_cfg.units, Units::Imperial);
        assert!(disk_cfg.equip_cycling_kit);
        assert_eq!(disk_cfg.ftp_w, 250.0);
        assert_eq!(disk_cfg.web_addr, DEFAULT_WEB_ADDR);
        assert!(!disk_cfg.apply_control_diff(&units_next, &units_next));

        let mut ftp_next = units_next.clone();
        ftp_next.persisted.ftp_w = 275.0;
        assert!(disk_cfg.apply_control_diff(&units_next, &ftp_next));
        assert_eq!(disk_cfg.ftp_w, 275.0);
        assert_eq!(disk_cfg.web_addr, DEFAULT_WEB_ADDR);

        let mut adv_next = ftp_next.clone();
        adv_next.persisted.hrm_filter = Some("  Polar H10  ".to_string());
        adv_next.persisted.trainer_filter = Some("".to_string());
        adv_next.persisted.out_dir = "~/custom-rides".to_string();
        adv_next.persisted.min_distance_m = 25.0;
        assert!(disk_cfg.apply_control_diff(&ftp_next, &adv_next));
        assert_eq!(disk_cfg.hrm_filter.as_deref(), Some("Polar H10"));
        assert_eq!(disk_cfg.trainer_filter, None);
        assert_eq!(disk_cfg.out_dir, "~/custom-rides");
        assert_eq!(disk_cfg.min_distance_m, 25.0);
        assert_eq!(disk_cfg.web_addr, DEFAULT_WEB_ADDR);
    }
}
