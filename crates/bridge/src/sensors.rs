//! Sensor registry, Web Bluetooth ingestion state, and per-device source resolution.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::ble_ftms::{FtmsReading, HrReading};
use crate::ble_sterzo::SterzoReading;
use crate::web::ControlState;

pub const WEBBT_STALE_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SensorKind {
    Ftms,
    Hrm,
    Sterzo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SensorSource {
    Mock,
    Webbt,
    Native,
    Ftms,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceStatus {
    pub source: SensorSource,
    pub connected: bool,
    pub device_name: Option<String>,
    pub native_scanning: bool,
}

impl Default for DeviceStatus {
    fn default() -> Self {
        Self {
            source: SensorSource::None,
            connected: false,
            device_name: None,
            native_scanning: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SimTargetSnapshot {
    pub wind_mps: f32,
    pub grade_pct: f32,
    pub crr: f32,
    pub cw: f32,
}

impl Default for SimTargetSnapshot {
    fn default() -> Self {
        Self {
            wind_mps: 0.0,
            grade_pct: 0.0,
            crr: 0.004,
            cw: 0.49,
        }
    }
}

#[derive(Debug, Clone)]
pub enum WebBtSensorEvent {
    Claim {
        conn_id: u64,
        sensor: SensorKind,
        claimed: bool,
        device_name: Option<String>,
    },
    Reading {
        conn_id: u64,
        sensor: SensorKind,
        connected: bool,
        device_name: Option<String>,
        power_w: Option<f32>,
        cadence_rpm: Option<f32>,
        speed_mps: Option<f32>,
        heart_rate_bpm: Option<f32>,
        angle_deg: Option<f32>,
    },
    Disconnected {
        conn_id: u64,
    },
}

#[derive(Debug, Clone, Copy, Default)]
pub struct WebBtFtmsData {
    pub power_w: Option<f32>,
    pub cadence_rpm: Option<f32>,
    pub speed_mps: Option<f32>,
    pub heart_rate_bpm: Option<f32>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct WebBtHrmData {
    pub bpm: Option<f32>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct WebBtSterzoData {
    pub angle_deg: Option<f32>,
}

#[derive(Debug, Clone, Default)]
struct WebBtSlot<T: Default + Clone> {
    owner: Option<u64>,
    claimed: bool,
    connected: bool,
    device_name: Option<String>,
    last_seen: Option<Instant>,
    data: T,
}

impl<T: Default + Clone> WebBtSlot<T> {
    fn clear(&mut self) {
        self.owner = None;
        self.claimed = false;
        self.connected = false;
        self.device_name = None;
        self.last_seen = None;
        self.data = T::default();
    }

    fn apply_claim(&mut self, conn_id: u64, claimed: bool, device_name: Option<String>) {
        if claimed {
            if self.owner != Some(conn_id) {
                self.connected = false;
                self.last_seen = None;
                self.data = T::default();
                self.device_name = None;
            }
            self.owner = Some(conn_id);
            self.claimed = true;
            if device_name.is_some() {
                self.device_name = device_name;
            }
        } else if self.owner.is_none() || self.owner == Some(conn_id) {
            self.clear();
        }
    }

    fn clear_if_owner(&mut self, conn_id: u64) {
        if self.owner == Some(conn_id) {
            self.clear();
        }
    }

    fn is_fresh(&self, now: Instant) -> bool {
        self.connected
            && self
                .last_seen
                .is_some_and(|ts| now.saturating_duration_since(ts) <= WEBBT_STALE_TIMEOUT)
    }

    fn active(&self, now: Instant) -> Option<(&T, Option<&str>)> {
        self.is_fresh(now)
            .then_some((&self.data, self.device_name.as_deref()))
    }
}

#[derive(Debug, Clone, Default)]
pub struct WebBtRegistry {
    ftms: WebBtSlot<WebBtFtmsData>,
    hrm: WebBtSlot<WebBtHrmData>,
    sterzo: WebBtSlot<WebBtSterzoData>,
}

impl WebBtRegistry {
    pub fn apply_event(&mut self, event: WebBtSensorEvent, now: Instant) {
        match event {
            WebBtSensorEvent::Claim {
                conn_id,
                sensor,
                claimed,
                device_name,
            } => match sensor {
                SensorKind::Ftms => self.ftms.apply_claim(conn_id, claimed, device_name),
                SensorKind::Hrm => self.hrm.apply_claim(conn_id, claimed, device_name),
                SensorKind::Sterzo => self.sterzo.apply_claim(conn_id, claimed, device_name),
            },
            WebBtSensorEvent::Reading {
                conn_id,
                sensor,
                connected,
                device_name,
                power_w,
                cadence_rpm,
                speed_mps,
                heart_rate_bpm,
                angle_deg,
            } => match sensor {
                SensorKind::Ftms => {
                    if self.ftms.owner != Some(conn_id) {
                        self.ftms.data = WebBtFtmsData::default();
                        self.ftms.device_name = None;
                    }
                    self.ftms.owner = Some(conn_id);
                    self.ftms.claimed = true;
                    if device_name.is_some() {
                        self.ftms.device_name = device_name;
                    }
                    if connected {
                        self.ftms.connected = true;
                        self.ftms.last_seen = Some(now);
                        if let Some(v) = power_w.filter(|v| v.is_finite()) {
                            self.ftms.data.power_w = Some(v.clamp(0.0, 4000.0));
                        }
                        if let Some(v) = cadence_rpm.filter(|v| v.is_finite()) {
                            self.ftms.data.cadence_rpm = Some(v.clamp(0.0, 300.0));
                        }
                        if let Some(v) = speed_mps.filter(|v| v.is_finite()) {
                            self.ftms.data.speed_mps = Some(v.max(0.0));
                        }
                        if let Some(v) = heart_rate_bpm.filter(|v| v.is_finite() && *v > 0.0) {
                            self.ftms.data.heart_rate_bpm = Some(v.clamp(0.0, 260.0));
                        }
                    } else {
                        self.ftms.connected = false;
                        self.ftms.last_seen = None;
                        self.ftms.data = WebBtFtmsData::default();
                    }
                }
                SensorKind::Hrm => {
                    if self.hrm.owner != Some(conn_id) {
                        self.hrm.data = WebBtHrmData::default();
                        self.hrm.device_name = None;
                    }
                    self.hrm.owner = Some(conn_id);
                    self.hrm.claimed = true;
                    if device_name.is_some() {
                        self.hrm.device_name = device_name;
                    }
                    if connected {
                        self.hrm.connected = true;
                        self.hrm.last_seen = Some(now);
                        if let Some(v) = heart_rate_bpm.filter(|v| v.is_finite() && *v > 0.0) {
                            self.hrm.data.bpm = Some(v.clamp(0.0, 260.0));
                        }
                    } else {
                        self.hrm.connected = false;
                        self.hrm.last_seen = None;
                        self.hrm.data = WebBtHrmData::default();
                    }
                }
                SensorKind::Sterzo => {
                    if self.sterzo.owner != Some(conn_id) {
                        self.sterzo.data = WebBtSterzoData::default();
                        self.sterzo.device_name = None;
                    }
                    self.sterzo.owner = Some(conn_id);
                    self.sterzo.claimed = true;
                    if device_name.is_some() {
                        self.sterzo.device_name = device_name;
                    }
                    if connected {
                        self.sterzo.connected = true;
                        self.sterzo.last_seen = Some(now);
                        if let Some(v) = angle_deg.filter(|v| v.is_finite()) {
                            self.sterzo.data.angle_deg = Some(v.clamp(-90.0, 90.0));
                        }
                    } else {
                        self.sterzo.connected = false;
                        self.sterzo.last_seen = None;
                        self.sterzo.data = WebBtSterzoData::default();
                    }
                }
            },
            WebBtSensorEvent::Disconnected { conn_id } => {
                self.ftms.clear_if_owner(conn_id);
                self.hrm.clear_if_owner(conn_id);
                self.sterzo.clear_if_owner(conn_id);
            }
        }
    }

    pub fn is_claimed(&self, sensor: SensorKind) -> bool {
        match sensor {
            SensorKind::Ftms => self.ftms.claimed,
            SensorKind::Hrm => self.hrm.claimed,
            SensorKind::Sterzo => self.sterzo.claimed,
        }
    }

    pub fn active_ftms(&self, now: Instant) -> Option<(&WebBtFtmsData, Option<&str>)> {
        self.ftms.active(now)
    }

    pub fn active_hrm(&self, now: Instant) -> Option<(&WebBtHrmData, Option<&str>)> {
        self.hrm.active(now)
    }

    pub fn active_sterzo(&self, now: Instant) -> Option<(&WebBtSterzoData, Option<&str>)> {
        self.sterzo.active(now)
    }
}

#[derive(Debug, Clone)]
pub struct ResolvedSensors {
    pub trainer_ok: bool,
    pub power_w: f32,
    pub cadence_rpm: f32,
    pub brake: f32,
    pub hr_connected: bool,
    pub hr_bpm: f32,
    pub sterzo_ok: bool,
    pub steer_angle_deg: f32,
    pub sterzo_use_zero_center: bool,
    pub ftms_status: DeviceStatus,
    pub hrm_status: DeviceStatus,
    pub sterzo_status: DeviceStatus,
}

#[allow(clippy::too_many_arguments)]
pub fn resolve_sensors(
    ctrl: &ControlState,
    webbt: &WebBtRegistry,
    native_ftms: &FtmsReading,
    native_hr: &HrReading,
    native_sterzo: &SterzoReading,
    want_native: (bool, bool, bool),
    now: Instant,
) -> ResolvedSensors {
    let (want_ftms, want_hrm, want_sterzo) = want_native;

    // 1. FTMS precedence: Mock -> WebBT -> Native -> None.
    //    When mocked, never leak mock HR into live HRM fallback.
    let (trainer_ok, power_w, cadence_rpm, brake, live_ftms_hr, ftms_device_name, ftms_status) =
        if ctrl.mock_ftms {
            (
                true,
                ctrl.mock_watts,
                ctrl.mock_cadence,
                ctrl.mock_brake,
                None,
                None,
                DeviceStatus {
                    source: SensorSource::Mock,
                    connected: true,
                    device_name: None,
                    native_scanning: false,
                },
            )
        } else if let Some((wb, name)) = webbt.active_ftms(now) {
            let owned_name = name.map(str::to_string);
            (
                true,
                wb.power_w.unwrap_or(0.0),
                wb.cadence_rpm.unwrap_or(0.0),
                0.0,
                wb.heart_rate_bpm,
                owned_name.clone(),
                DeviceStatus {
                    source: SensorSource::Webbt,
                    connected: true,
                    device_name: owned_name,
                    native_scanning: false,
                },
            )
        } else if native_ftms.connected {
            let owned_name = native_ftms.device_name.clone();
            (
                true,
                native_ftms.power_w.unwrap_or(0.0),
                native_ftms.cadence_rpm.unwrap_or(0.0),
                0.0,
                native_ftms.heart_rate_bpm,
                owned_name.clone(),
                DeviceStatus {
                    source: SensorSource::Native,
                    connected: true,
                    device_name: owned_name,
                    native_scanning: false,
                },
            )
        } else {
            (
                false,
                0.0,
                0.0,
                0.0,
                None,
                None,
                DeviceStatus {
                    source: SensorSource::None,
                    connected: false,
                    device_name: None,
                    native_scanning: want_ftms,
                },
            )
        };

    // 2. HRM precedence: Mock -> WebBT -> Native -> live FTMS HR -> None.
    let (hr_connected, hr_bpm, hrm_status) = if ctrl.mock_hrm {
        (
            true,
            ctrl.mock_hr,
            DeviceStatus {
                source: SensorSource::Mock,
                connected: true,
                device_name: None,
                native_scanning: false,
            },
        )
    } else if let Some((wb, name)) = webbt.active_hrm(now) {
        (
            true,
            wb.bpm.unwrap_or(0.0),
            DeviceStatus {
                source: SensorSource::Webbt,
                connected: true,
                device_name: name.map(str::to_string),
                native_scanning: false,
            },
        )
    } else if native_hr.connected {
        (
            true,
            native_hr.bpm.unwrap_or(0.0),
            DeviceStatus {
                source: SensorSource::Native,
                connected: true,
                device_name: native_hr.device_name.clone(),
                native_scanning: false,
            },
        )
    } else if let Some(bpm) = live_ftms_hr {
        (
            true,
            bpm,
            DeviceStatus {
                source: SensorSource::Ftms,
                connected: true,
                device_name: ftms_device_name,
                native_scanning: want_hrm,
            },
        )
    } else {
        (
            false,
            0.0,
            DeviceStatus {
                source: SensorSource::None,
                connected: false,
                device_name: None,
                native_scanning: want_hrm,
            },
        )
    };

    // 3. Sterzo precedence: Mock -> WebBT -> Native -> None.
    let (sterzo_ok, steer_angle_deg, sterzo_use_zero_center, sterzo_status) = if ctrl.mock_sterzo {
        (
            true,
            ctrl.mock_steer_deg,
            true,
            DeviceStatus {
                source: SensorSource::Mock,
                connected: true,
                device_name: None,
                native_scanning: false,
            },
        )
    } else if let Some((wb, name)) = webbt.active_sterzo(now) {
        (
            true,
            wb.angle_deg.unwrap_or(0.0),
            false,
            DeviceStatus {
                source: SensorSource::Webbt,
                connected: true,
                device_name: name.map(str::to_string),
                native_scanning: false,
            },
        )
    } else if native_sterzo.connected {
        (
            true,
            native_sterzo.angle_deg,
            false,
            DeviceStatus {
                source: SensorSource::Native,
                connected: true,
                device_name: native_sterzo.device_name.clone(),
                native_scanning: false,
            },
        )
    } else {
        (
            false,
            0.0,
            false,
            DeviceStatus {
                source: SensorSource::None,
                connected: false,
                device_name: None,
                native_scanning: want_sterzo,
            },
        )
    };

    ResolvedSensors {
        trainer_ok,
        power_w,
        cadence_rpm,
        brake,
        hr_connected,
        hr_bpm,
        sterzo_ok,
        steer_angle_deg,
        sterzo_use_zero_center,
        ftms_status,
        hrm_status,
        sterzo_status,
    }
}

/// Physical grade sent to an actual FTMS smart trainer (forced to 0% when FTMS is mocked).
pub fn physical_trainer_grade_pct(mock_ftms: bool, active: bool, target_grade_pct: f32) -> f32 {
    if mock_ftms || !active {
        0.0
    } else {
        target_grade_pct
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_control() -> ControlState {
        ControlState {
            mock_enabled: false,
            mock_ftms: false,
            mock_hrm: false,
            mock_sterzo: false,
            mock_watts: 220.0,
            mock_cadence: 88.0,
            mock_hr: 145.0,
            mock_steer_deg: 12.0,
            mock_brake: 0.25,
            mock_grade_override: false,
            mock_grade_pct: 0.0,
            rider_weight_kg: 75.0,
            bike_weight_kg: 7.5,
            trainer_difficulty_pct: 100.0,
            slope_scale: 0.5,
            steer_mode: "native".to_string(),
            invert_steer: false,
        }
    }

    #[test]
    fn resolves_precedence_mock_over_webbt_over_native_over_ftms_hr() {
        let now = Instant::now();
        let mut ctrl = base_control();
        let mut webbt = WebBtRegistry::default();

        let native_ftms = FtmsReading {
            connected: true,
            device_name: Some("Native Kickr".to_string()),
            speed_mps: Some(9.0),
            cadence_rpm: Some(80.0),
            power_w: Some(180.0),
            heart_rate_bpm: Some(131.0),
        };
        let native_hr = HrReading::default();
        let native_sterzo = SterzoReading {
            connected: true,
            device_name: Some("Native Sterzo".to_string()),
            angle_deg: -6.0,
        };

        // Native FTMS + FTMS HR fallback + Native Sterzo.
        let r = resolve_sensors(
            &ctrl,
            &webbt,
            &native_ftms,
            &native_hr,
            &native_sterzo,
            (true, true, true),
            now,
        );
        assert_eq!(r.ftms_status.source, SensorSource::Native);
        assert_eq!(r.power_w, 180.0);
        assert_eq!(r.hrm_status.source, SensorSource::Ftms);
        assert_eq!(r.hr_bpm, 131.0);
        assert_eq!(r.sterzo_status.source, SensorSource::Native);
        assert_eq!(r.steer_angle_deg, -6.0);
        assert!(!r.sterzo_use_zero_center);

        // WebBT overrides native.
        webbt.apply_event(
            WebBtSensorEvent::Reading {
                conn_id: 1,
                sensor: SensorKind::Ftms,
                connected: true,
                device_name: Some("WebBT Trainer".to_string()),
                power_w: Some(260.0),
                cadence_rpm: Some(92.0),
                speed_mps: Some(10.0),
                heart_rate_bpm: Some(152.0),
                angle_deg: None,
            },
            now,
        );
        webbt.apply_event(
            WebBtSensorEvent::Reading {
                conn_id: 1,
                sensor: SensorKind::Sterzo,
                connected: true,
                device_name: Some("WebBT Sterzo".to_string()),
                power_w: None,
                cadence_rpm: None,
                speed_mps: None,
                heart_rate_bpm: None,
                angle_deg: Some(9.5),
            },
            now,
        );
        let r = resolve_sensors(
            &ctrl,
            &webbt,
            &native_ftms,
            &native_hr,
            &native_sterzo,
            (false, true, false),
            now,
        );
        assert_eq!(r.ftms_status.source, SensorSource::Webbt);
        assert_eq!(r.power_w, 260.0);
        assert_eq!(r.hrm_status.source, SensorSource::Ftms);
        assert_eq!(r.hr_bpm, 152.0);
        assert_eq!(r.sterzo_status.source, SensorSource::Webbt);
        assert_eq!(r.steer_angle_deg, 9.5);

        // Mock overrides WebBT for FTMS only; mock HR does not leak and live HRM drops FTMS fallback.
        ctrl.mock_ftms = true;
        let r = resolve_sensors(
            &ctrl,
            &webbt,
            &native_ftms,
            &native_hr,
            &native_sterzo,
            (false, true, false),
            now,
        );
        assert_eq!(r.ftms_status.source, SensorSource::Mock);
        assert_eq!(r.power_w, 220.0);
        assert_eq!(r.brake, 0.25);
        assert_eq!(r.hrm_status.source, SensorSource::None);
        assert!(!r.hr_connected);
        assert_eq!(r.hr_bpm, 0.0);
        assert_eq!(r.sterzo_status.source, SensorSource::Webbt);
        assert_eq!(r.steer_angle_deg, 9.5);

        // Mock Sterzo uses zero center and ignores real Sterzo.
        ctrl.mock_sterzo = true;
        let r = resolve_sensors(
            &ctrl,
            &webbt,
            &native_ftms,
            &native_hr,
            &native_sterzo,
            (false, true, false),
            now,
        );
        assert_eq!(r.sterzo_status.source, SensorSource::Mock);
        assert!(r.sterzo_use_zero_center);
        assert_eq!(r.steer_angle_deg, 12.0);
    }

    #[test]
    fn mock_ftms_forces_physical_trainer_grade_to_zero() {
        assert_eq!(physical_trainer_grade_pct(true, true, 6.5), 0.0);
        assert_eq!(physical_trainer_grade_pct(false, false, 6.5), 0.0);
        assert_eq!(physical_trainer_grade_pct(false, true, 6.5), 6.5);
    }

    #[test]
    fn webbt_registry_cleans_up_on_disconnect_and_expires_stale_readings() {
        let start = Instant::now();
        let mut reg = WebBtRegistry::default();

        reg.apply_event(
            WebBtSensorEvent::Claim {
                conn_id: 7,
                sensor: SensorKind::Hrm,
                claimed: true,
                device_name: Some("Polar H10".to_string()),
            },
            start,
        );
        reg.apply_event(
            WebBtSensorEvent::Reading {
                conn_id: 7,
                sensor: SensorKind::Hrm,
                connected: true,
                device_name: None,
                power_w: None,
                cadence_rpm: None,
                speed_mps: None,
                heart_rate_bpm: Some(148.0),
                angle_deg: None,
            },
            start,
        );
        assert!(reg.is_claimed(SensorKind::Hrm));
        assert!(reg.active_hrm(start).is_some());

        // Still fresh at 9s, stale past 10s.
        assert!(reg.active_hrm(start + Duration::from_secs(9)).is_some());
        assert!(reg.active_hrm(start + Duration::from_secs(11)).is_none());

        // Different conn_id cannot release conn 7's claim.
        reg.apply_event(
            WebBtSensorEvent::Disconnected { conn_id: 99 },
            start + Duration::from_secs(1),
        );
        assert!(reg.is_claimed(SensorKind::Hrm));

        // Disconnecting conn 7 clears claim and reading.
        reg.apply_event(
            WebBtSensorEvent::Disconnected { conn_id: 7 },
            start + Duration::from_secs(2),
        );
        assert!(!reg.is_claimed(SensorKind::Hrm));
        assert!(reg.active_hrm(start + Duration::from_secs(2)).is_none());
    }
}
