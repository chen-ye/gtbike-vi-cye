//! Shared `btleplug` adapter coordinator and interactive BLE scan-and-pick task.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use btleplug::api::{Central, Manager as _, Peripheral as _, ScanFilter};
use btleplug::platform::{Adapter, Manager, Peripheral};
use tokio::sync::{mpsc, watch, Mutex};
use uuid::Uuid;

use crate::ble_ftms::{FTMS_SERVICE_UUID, HRS_SERVICE_UUID};
use crate::ble_sterzo::STERZO_SERVICE_UUID;
use crate::sensors::{BleDiscoveredDevice, BleScanSnapshot, NativeTargetConfig, SensorKind};

pub enum BleScanCommand {
    Start { filter: Option<SensorKind> },
    Stop,
    Clear,
}

pub struct SharedBle {
    adapter: Mutex<Option<Adapter>>,
    scan_lock: Arc<Mutex<()>>,
    interactive_tx: watch::Sender<bool>,
    interactive_rx: watch::Receiver<bool>,
    sim_mode: bool,
    native_ble_available: bool,
}

impl SharedBle {
    pub fn new(sim_mode: bool, native_ble_available: bool) -> Self {
        let (interactive_tx, interactive_rx) = watch::channel(false);
        Self {
            adapter: Mutex::new(None),
            scan_lock: Arc::new(Mutex::new(())),
            interactive_tx,
            interactive_rx,
            sim_mode,
            native_ble_available,
        }
    }

    pub fn is_sim_mode(&self) -> bool {
        self.sim_mode
    }

    pub fn is_native_available(&self) -> bool {
        self.native_ble_available
    }

    pub fn subscribe_interactive(&self) -> watch::Receiver<bool> {
        self.interactive_rx.clone()
    }

    pub async fn get_adapter(&self) -> anyhow::Result<Adapter> {
        let mut guard = self.adapter.lock().await;
        if let Some(ref a) = *guard {
            return Ok(a.clone());
        }
        let manager = Manager::new().await?;
        let adapters = manager.adapters().await?;
        let adapter = adapters
            .into_iter()
            .next()
            .ok_or_else(|| anyhow::anyhow!("No BLE adapter found"))?;
        *guard = Some(adapter.clone());
        Ok(adapter)
    }

    pub async fn lock_scan(&self) -> tokio::sync::OwnedMutexGuard<()> {
        self.scan_lock.clone().lock_owned().await
    }

    pub fn set_interactive_active(&self, active: bool) {
        self.interactive_tx.send_if_modified(|cur| {
            if *cur != active {
                *cur = active;
                true
            } else {
                false
            }
        });
    }
}

pub fn peripheral_stable_id(p: &Peripheral) -> (String, String) {
    let addr = p.address().to_string();
    let is_zero = addr.is_empty() || addr == "00:00:00:00:00:00";
    let id = if is_zero {
        format!("{:?}", p.id())
    } else {
        addr.clone()
    };
    (id, addr)
}

fn classify_services(uuids: &[Uuid]) -> Vec<SensorKind> {
    let mut kinds = Vec::new();
    if uuids.contains(&FTMS_SERVICE_UUID) {
        kinds.push(SensorKind::Ftms);
    }
    if uuids.contains(&HRS_SERVICE_UUID) {
        kinds.push(SensorKind::Hrm);
    }
    if uuids.contains(&STERZO_SERVICE_UUID) {
        kinds.push(SensorKind::Sterzo);
    }
    kinds
}

pub fn simulated_devices(filter: Option<SensorKind>) -> Vec<BleDiscoveredDevice> {
    let all = vec![
        BleDiscoveredDevice {
            id: "sim-kickr".to_string(),
            address: "AA:BB:CC:11:22:01".to_string(),
            name: "Wahoo KICKR CORE".to_string(),
            rssi: Some(-52),
            services: vec![SensorKind::Ftms],
        },
        BleDiscoveredDevice {
            id: "sim-neo".to_string(),
            address: "AA:BB:CC:11:22:02".to_string(),
            name: "Tacx Neo 2T".to_string(),
            rssi: Some(-61),
            services: vec![SensorKind::Ftms, SensorKind::Hrm],
        },
        BleDiscoveredDevice {
            id: "sim-polar".to_string(),
            address: "AA:BB:CC:11:22:03".to_string(),
            name: "Polar H10".to_string(),
            rssi: Some(-58),
            services: vec![SensorKind::Hrm],
        },
        BleDiscoveredDevice {
            id: "sim-sterzo".to_string(),
            address: "AA:BB:CC:11:22:04".to_string(),
            name: "STERZO SMART".to_string(),
            rssi: Some(-65),
            services: vec![SensorKind::Sterzo],
        },
    ];
    match filter {
        None => all,
        Some(kind) => all
            .into_iter()
            .filter(|d| d.services.contains(&kind))
            .collect(),
    }
}

pub async fn find_peripheral_for_target(
    shared: &SharedBle,
    adapter: &Adapter,
    service_uuid: Uuid,
    cli_name_filter: Option<&str>,
    target: &NativeTargetConfig,
    label: &str,
) -> Option<(Peripheral, String)> {
    if target.is_disconnected() {
        return None;
    }

    let pinned_id = match target {
        NativeTargetConfig::Pinned { id, .. } => Some(id.as_str()),
        _ => None,
    };

    // Fast path: check already-cached peripherals when pinned.
    if let Some(pid) = pinned_id {
        if let Ok(peripherals) = adapter.peripherals().await {
            for p in peripherals {
                let (id, _) = peripheral_stable_id(&p);
                if id == pid {
                    let name = p
                        .properties()
                        .await
                        .ok()
                        .flatten()
                        .and_then(|pr| pr.local_name)
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| match target {
                            NativeTargetConfig::Pinned { name, .. } => name.clone(),
                            _ => label.to_string(),
                        });
                    return Some((p, name));
                }
            }
        }
    }

    if *shared.interactive_rx.borrow() {
        return None;
    }

    let _guard = shared.lock_scan().await;
    if *shared.interactive_rx.borrow() {
        return None;
    }

    let filter = ScanFilter {
        services: vec![service_uuid],
    };
    let _ = adapter.start_scan(filter).await;
    let needle = cli_name_filter.map(|s| s.to_ascii_lowercase());
    let mut interactive_rx = shared.subscribe_interactive();

    let deadline = Instant::now() + Duration::from_secs(8);
    let mut result = None;

    while Instant::now() < deadline {
        if *interactive_rx.borrow() {
            break;
        }
        if let Ok(peripherals) = adapter.peripherals().await {
            for p in peripherals {
                let (id, _) = peripheral_stable_id(&p);
                let Ok(Some(props)) = p.properties().await else {
                    continue;
                };
                let matches_service = props.services.contains(&service_uuid);
                let name = props.local_name.unwrap_or_default();
                let matches = if let Some(pid) = pinned_id {
                    id == pid
                } else {
                    let matches_name = needle
                        .as_ref()
                        .map(|n| name.to_ascii_lowercase().contains(n))
                        .unwrap_or(true);
                    matches_service && matches_name
                };
                if matches {
                    let display_name = if name.is_empty() {
                        match target {
                            NativeTargetConfig::Pinned { name, .. } => name.clone(),
                            _ => label.to_string(),
                        }
                    } else {
                        name
                    };
                    eprintln!("[BLE] Found {label}: '{display_name}' ({})", p.address());
                    result = Some((p, display_name));
                    break;
                }
            }
        }
        if result.is_some() {
            break;
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(400)) => {}
            _ = interactive_rx.changed() => {
                if *interactive_rx.borrow() {
                    break;
                }
            }
        }
    }

    let _ = adapter.stop_scan().await;
    result
}

pub async fn run_interactive_scan_task(
    shared: Arc<SharedBle>,
    mut cmd_rx: mpsc::Receiver<BleScanCommand>,
    scan_tx: watch::Sender<BleScanSnapshot>,
) {
    loop {
        let Some(cmd) = cmd_rx.recv().await else {
            return;
        };
        match cmd {
            BleScanCommand::Stop => {
                shared.set_interactive_active(false);
                scan_tx.send_modify(|s| {
                    s.scanning = false;
                });
            }
            BleScanCommand::Clear => {
                shared.set_interactive_active(false);
                scan_tx.send_modify(|s| {
                    s.scanning = false;
                    s.filter = None;
                    s.devices.clear();
                    s.error = None;
                });
            }
            BleScanCommand::Start { filter } => {
                if !shared.is_native_available() {
                    scan_tx.send_modify(|s| {
                        s.scanning = false;
                        s.filter = filter;
                        s.error = Some(
                            "Native BLE is disabled (--no-native-ble). Restart without it to scan."
                                .to_string(),
                        );
                    });
                    continue;
                }

                let active_filter = filter;
                shared.set_interactive_active(true);
                scan_tx.send_modify(|s| {
                    s.scanning = true;
                    s.filter = active_filter;
                    s.devices.clear();
                    s.error = None;
                });

                if shared.is_sim_mode() {
                    let cancelled = tokio::select! {
                        _ = tokio::time::sleep(Duration::from_millis(120)) => false,
                        maybe = cmd_rx.recv() => {
                            match maybe {
                                Some(BleScanCommand::Clear) => {
                                    shared.set_interactive_active(false);
                                    scan_tx.send_modify(|s| {
                                        s.scanning = false;
                                        s.filter = None;
                                        s.devices.clear();
                                        s.error = None;
                                    });
                                }
                                Some(BleScanCommand::Stop) => {
                                    shared.set_interactive_active(false);
                                    scan_tx.send_modify(|s| {
                                        s.scanning = false;
                                    });
                                }
                                Some(BleScanCommand::Start { .. }) | None => {}
                            }
                            true
                        }
                    };
                    if !cancelled {
                        let devices = simulated_devices(active_filter);
                        shared.set_interactive_active(false);
                        scan_tx.send_modify(|s| {
                            s.scanning = false;
                            s.devices = devices;
                            s.error = None;
                        });
                    }
                    continue;
                }

                let adapter = match shared.get_adapter().await {
                    Ok(a) => a,
                    Err(err) => {
                        shared.set_interactive_active(false);
                        scan_tx.send_modify(|s| {
                            s.scanning = false;
                            s.error = Some(format!("BLE adapter error: {err}"));
                        });
                        continue;
                    }
                };

                let _guard = shared.lock_scan().await;
                if let Err(err) = adapter.start_scan(ScanFilter::default()).await {
                    shared.set_interactive_active(false);
                    scan_tx.send_modify(|s| {
                        s.scanning = false;
                        s.error = Some(format!("Failed to start BLE scan: {err}"));
                    });
                    continue;
                }

                let deadline = Instant::now() + Duration::from_secs(8);
                let mut found: BTreeMap<String, BleDiscoveredDevice> = BTreeMap::new();
                let mut cleared = false;

                while Instant::now() < deadline {
                    if let Ok(peripherals) = adapter.peripherals().await {
                        for p in peripherals {
                            let Ok(Some(props)) = p.properties().await else {
                                continue;
                            };
                            let services = classify_services(&props.services);
                            if services.is_empty() {
                                continue;
                            }
                            if let Some(req) = active_filter {
                                if !services.contains(&req) {
                                    continue;
                                }
                            }
                            let (id, address) = peripheral_stable_id(&p);
                            let name = props
                                .local_name
                                .filter(|n| !n.trim().is_empty())
                                .unwrap_or_else(|| format!("BLE {}", &address));
                            found.insert(
                                id.clone(),
                                BleDiscoveredDevice {
                                    id,
                                    address,
                                    name,
                                    rssi: props.rssi,
                                    services,
                                },
                            );
                        }

                        let mut devices: Vec<BleDiscoveredDevice> =
                            found.values().cloned().collect();
                        devices.sort_by(|a, b| {
                            b.rssi
                                .unwrap_or(i16::MIN)
                                .cmp(&a.rssi.unwrap_or(i16::MIN))
                                .then_with(|| a.name.cmp(&b.name))
                        });
                        scan_tx.send_modify(|s| {
                            s.devices = devices;
                        });
                    }

                    let stop_now = tokio::select! {
                        _ = tokio::time::sleep(Duration::from_millis(400)) => false,
                        maybe = cmd_rx.recv() => match maybe {
                            Some(BleScanCommand::Stop) => true,
                            Some(BleScanCommand::Clear) => {
                                cleared = true;
                                true
                            }
                            Some(BleScanCommand::Start { .. }) => true,
                            None => {
                                let _ = adapter.stop_scan().await;
                                shared.set_interactive_active(false);
                                return;
                            }
                        }
                    };
                    if stop_now {
                        break;
                    }
                }

                let _ = adapter.stop_scan().await;
                shared.set_interactive_active(false);
                scan_tx.send_modify(|s| {
                    s.scanning = false;
                    if cleared {
                        s.filter = None;
                        s.devices.clear();
                        s.error = None;
                    }
                });
            }
        }
    }
}
