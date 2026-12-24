//! GPX 1.1 ride recorder with Strava/Garmin TrackPointExtension (power, cadence, HR).
//!
//! Projects GTA VI world coordinates `(x, y, z)` in meters onto a synthetic Miami / Vice City
//! WGS84 origin using the same spherical travel-bearing projection as GTBikeV's `Activity.cs`.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::Path;

use chrono::{DateTime, SecondsFormat, Utc};
use quick_xml::events::Event;
use quick_xml::Reader;
use serde::{Deserialize, Serialize};

pub const DEFAULT_ORIGIN_LAT: f64 = 25.7825;
pub const DEFAULT_ORIGIN_LON: f64 = -80.1304;
const EARTH_RADIUS_M: f64 = 6_371_000.0;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct TrackPoint {
    pub time_utc: DateTime<Utc>,
    pub lat: f64,
    pub lon: f64,
    pub ele_m: f32,
    pub power_w: f32,
    pub cadence_rpm: f32,
    pub heart_rate_bpm: f32,
    /// Road grade (%) for Web UI elevation/grade graphs; ignored in GPX XML output.
    #[serde(default)]
    pub grade_pct: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecorderSnapshot {
    pub points: Vec<TrackPoint>,
    pub last_pos: Option<(f32, f32, f32)>,
    pub total_distance_m: f32,
    pub moving_time_s: f64,
}

/// Project local game `(x, y)` meters to WGS84 `(lat, lon)` degrees from the origin anchor.
pub fn project_to_wgs84(origin_lat: f64, origin_lon: f64, x_m: f32, y_m: f32) -> (f64, f64) {
    let dx = x_m as f64;
    let dy = y_m as f64;
    let dist = (dx * dx + dy * dy).sqrt();
    if dist < 1e-6 {
        return (origin_lat, origin_lon);
    }

    // Bearing clockwise from North (+Y = North, +X = East).
    let bearing = -dy.atan2(dx) + std::f64::consts::FRAC_PI_2;
    let angular = dist / EARTH_RADIUS_M;

    let lat1 = origin_lat.to_radians();
    let lon1 = origin_lon.to_radians();

    let sin_lat2 = lat1.sin() * angular.cos() + lat1.cos() * angular.sin() * bearing.cos();
    let lat2 = sin_lat2.clamp(-1.0, 1.0).asin();
    let lon2 = lon1
        + (bearing.sin() * angular.sin() * lat1.cos())
            .atan2(angular.cos() - lat1.sin() * lat2.sin());

    (lat2.to_degrees(), lon2.to_degrees())
}

/// Exact spherical inverse of `project_to_wgs84`: converts WGS84 `(lat, lon)` degrees back to
/// local GTA VI world `(x, y)` meters relative to `(origin_lat, origin_lon)`.
pub fn wgs84_to_world(origin_lat: f64, origin_lon: f64, lat: f64, lon: f64) -> (f32, f32) {
    let lat1 = origin_lat.to_radians();
    let lon1 = origin_lon.to_radians();
    let lat2 = lat.to_radians();
    let lon2 = lon.to_radians();

    let dlat = lat2 - lat1;
    let dlon = lon2 - lon1;

    let sin_dlat2 = (dlat * 0.5).sin();
    let sin_dlon2 = (dlon * 0.5).sin();
    let a = sin_dlat2 * sin_dlat2 + lat1.cos() * lat2.cos() * sin_dlon2 * sin_dlon2;
    let angular = 2.0 * a.sqrt().clamp(0.0, 1.0).asin();
    let dist = angular * EARTH_RADIUS_M;
    if dist < 1e-9 {
        return (0.0, 0.0);
    }

    let y = dlon.sin() * lat2.cos();
    let x = lat1.cos() * lat2.sin() - lat1.sin() * lat2.cos() * dlon.cos();
    let bearing = y.atan2(x);

    let dx = dist * bearing.sin();
    let dy = dist * bearing.cos();
    (dx as f32, dy as f32)
}

/// Parse GPX `<trkpt>`, `<rtept>`, or `<wpt>` coordinates (with optional `<ele>`) into GTA VI
/// world `(x, y, z)` coordinates relative to `DEFAULT_ORIGIN_LAT` / `DEFAULT_ORIGIN_LON`.
///
/// Prefers `<trkpt>` if present, otherwise `<rtept>`, otherwise `<wpt>`.
pub fn parse_gpx_points(xml: &str) -> Result<Vec<(f32, f32, Option<f32>)>, String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut trkpts = Vec::new();
    let mut rtepts = Vec::new();
    let mut wpts = Vec::new();

    let mut current: Option<(PtKind, f64, f64, Option<f32>)> = None;
    let mut in_ele = false;
    let mut ele_buf = String::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let name = e.local_name();
                if let Some(kind) = PtKind::from_local_name(name.as_ref()) {
                    let (lat, lon) = parse_lat_lon_attrs(e)?;
                    current = Some((kind, lat, lon, None));
                    in_ele = false;
                    ele_buf.clear();
                } else if current.is_some() && name.as_ref() == b"ele" {
                    in_ele = true;
                    ele_buf.clear();
                }
            }
            Ok(Event::Empty(ref e)) => {
                let name = e.local_name();
                if let Some(kind) = PtKind::from_local_name(name.as_ref()) {
                    let (lat, lon) = parse_lat_lon_attrs(e)?;
                    let (x, y) = wgs84_to_world(DEFAULT_ORIGIN_LAT, DEFAULT_ORIGIN_LON, lat, lon);
                    push_pt(kind, (x, y, None), &mut trkpts, &mut rtepts, &mut wpts);
                }
            }
            Ok(Event::Text(ref e)) if in_ele => {
                if let Ok(text) = e.unescape() {
                    ele_buf.push_str(&text);
                }
            }
            Ok(Event::CData(ref e)) if in_ele => {
                if let Ok(text) = std::str::from_utf8(e.as_ref()) {
                    ele_buf.push_str(text);
                }
            }
            Ok(Event::End(ref e)) => {
                let name = e.local_name();
                if in_ele && name.as_ref() == b"ele" {
                    in_ele = false;
                    if let Some((_, _, _, ref mut ele)) = current {
                        if let Ok(val) = ele_buf.trim().parse::<f32>() {
                            if val.is_finite() {
                                *ele = Some(val);
                            }
                        }
                    }
                    ele_buf.clear();
                } else if let Some(kind) = PtKind::from_local_name(name.as_ref()) {
                    if let Some((cur_kind, lat, lon, ele)) = current.take() {
                        if cur_kind == kind {
                            let (x, y) =
                                wgs84_to_world(DEFAULT_ORIGIN_LAT, DEFAULT_ORIGIN_LON, lat, lon);
                            push_pt(kind, (x, y, ele), &mut trkpts, &mut rtepts, &mut wpts);
                        }
                    }
                    in_ele = false;
                    ele_buf.clear();
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(format!(
                    "GPX XML parse error at byte {}: {err}",
                    reader.buffer_position()
                ));
            }
            _ => {}
        }
        buf.clear();
    }

    if !trkpts.is_empty() {
        Ok(trkpts)
    } else if !rtepts.is_empty() {
        Ok(rtepts)
    } else if !wpts.is_empty() {
        Ok(wpts)
    } else {
        Err("GPX contains no track, route, or waypoint coordinates".to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PtKind {
    Trk,
    Rte,
    Wpt,
}

impl PtKind {
    fn from_local_name(name: &[u8]) -> Option<Self> {
        match name {
            b"trkpt" => Some(Self::Trk),
            b"rtept" => Some(Self::Rte),
            b"wpt" => Some(Self::Wpt),
            _ => None,
        }
    }
}

fn push_pt(
    kind: PtKind,
    pt: (f32, f32, Option<f32>),
    trkpts: &mut Vec<(f32, f32, Option<f32>)>,
    rtepts: &mut Vec<(f32, f32, Option<f32>)>,
    wpts: &mut Vec<(f32, f32, Option<f32>)>,
) {
    match kind {
        PtKind::Trk => trkpts.push(pt),
        PtKind::Rte => rtepts.push(pt),
        PtKind::Wpt => wpts.push(pt),
    }
}

fn parse_lat_lon_attrs(e: &quick_xml::events::BytesStart<'_>) -> Result<(f64, f64), String> {
    let mut lat: Option<f64> = None;
    let mut lon: Option<f64> = None;
    for attr in e.attributes() {
        let attr = attr.map_err(|err| format!("invalid GPX attribute: {err}"))?;
        match attr.key.local_name().as_ref() {
            b"lat" => {
                let raw = attr
                    .unescape_value()
                    .map_err(|err| format!("invalid lat attribute: {err}"))?;
                let val = raw
                    .trim()
                    .parse::<f64>()
                    .map_err(|_| format!("invalid lat value: {raw}"))?;
                if !val.is_finite() || !(-90.0..=90.0).contains(&val) {
                    return Err(format!("lat out of range: {val}"));
                }
                lat = Some(val);
            }
            b"lon" => {
                let raw = attr
                    .unescape_value()
                    .map_err(|err| format!("invalid lon attribute: {err}"))?;
                let val = raw
                    .trim()
                    .parse::<f64>()
                    .map_err(|_| format!("invalid lon value: {raw}"))?;
                if !val.is_finite() || !(-180.0..=180.0).contains(&val) {
                    return Err(format!("lon out of range: {val}"));
                }
                lon = Some(val);
            }
            _ => {}
        }
    }
    match (lat, lon) {
        (Some(lat), Some(lon)) => Ok((lat, lon)),
        _ => Err("GPX point missing lat or lon attribute".to_string()),
    }
}

/// Export GTA VI world `(x, y, z)` points as a valid GPX 1.1 document containing both `<rte>`
/// and `<trk>` elements projected from `DEFAULT_ORIGIN_LAT` / `DEFAULT_ORIGIN_LON`.
pub fn export_route_gpx(name: &str, points: &[(f32, f32, f32)]) -> String {
    let mut out = String::with_capacity(512 + points.len() * 140);
    let escaped_name = escape_xml(name);
    let meta_time = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);

    let _ = write!(
        out,
        concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
            "<gpx version=\"1.1\" creator=\"GTBikeVI\" ",
            "xmlns=\"http://www.topografix.com/GPX/1/1\">\n",
            "  <metadata>\n",
            "    <name>{name}</name>\n",
            "    <time>{time}</time>\n",
            "  </metadata>\n",
            "  <rte>\n",
            "    <name>{name}</name>\n",
        ),
        name = escaped_name,
        time = meta_time,
    );

    let projected: Vec<(f64, f64, f32)> = points
        .iter()
        .map(|&(x, y, z)| {
            let (lat, lon) = project_to_wgs84(DEFAULT_ORIGIN_LAT, DEFAULT_ORIGIN_LON, x, y);
            (lat, lon, z)
        })
        .collect();

    for &(lat, lon, z) in &projected {
        let _ = writeln!(
            out,
            "    <rtept lat=\"{lat:.7}\" lon=\"{lon:.7}\"><ele>{z:.2}</ele></rtept>"
        );
    }

    let _ = write!(
        out,
        "  </rte>\n  <trk>\n    <name>{name}</name>\n    <type>cycling</type>\n    <trkseg>\n",
        name = escaped_name,
    );

    for &(lat, lon, z) in &projected {
        let _ = writeln!(
            out,
            "      <trkpt lat=\"{lat:.7}\" lon=\"{lon:.7}\"><ele>{z:.2}</ele></trkpt>"
        );
    }

    out.push_str("    </trkseg>\n  </trk>\n</gpx>\n");
    out
}

#[derive(Debug, Clone)]
pub struct GpxRecorder {
    origin_lat: f64,
    origin_lon: f64,
    points: Vec<TrackPoint>,
    last_sample_time: Option<DateTime<Utc>>,
    last_pos: Option<[f32; 3]>,
    pub total_distance_m: f32,
    pub moving_time_s: f64,
}

impl Default for GpxRecorder {
    fn default() -> Self {
        Self::new(DEFAULT_ORIGIN_LAT, DEFAULT_ORIGIN_LON)
    }
}

impl GpxRecorder {
    pub fn new(origin_lat: f64, origin_lon: f64) -> Self {
        Self {
            origin_lat,
            origin_lon,
            points: Vec::new(),
            last_sample_time: None,
            last_pos: None,
            total_distance_m: 0.0,
            moving_time_s: 0.0,
        }
    }

    pub fn point_count(&self) -> usize {
        self.points.len()
    }

    pub fn points(&self) -> &[TrackPoint] {
        &self.points
    }

    pub fn last_pos(&self) -> Option<(f32, f32, f32)> {
        self.last_pos.map(|[x, y, z]| (x, y, z))
    }

    pub fn snapshot(&self) -> RecorderSnapshot {
        RecorderSnapshot {
            points: self.points.clone(),
            last_pos: self.last_pos.map(|[x, y, z]| (x, y, z)),
            total_distance_m: self.total_distance_m,
            moving_time_s: self.moving_time_s,
        }
    }

    pub fn from_snapshot(snap: RecorderSnapshot) -> Self {
        Self {
            origin_lat: DEFAULT_ORIGIN_LAT,
            origin_lon: DEFAULT_ORIGIN_LON,
            points: snap.points,
            // Reset last_sample_time so the next sample cleanly resumes without a giant dt_s jump.
            last_sample_time: None,
            last_pos: snap.last_pos.map(|(x, y, z)| [x, y, z]),
            total_distance_m: snap.total_distance_m,
            moving_time_s: snap.moving_time_s,
        }
    }

    /// Record a sample if moving and at least ~1 second has elapsed since the previous sample.
    /// Returns `true` if a new trackpoint was appended.
    pub fn record_sample(
        &mut self,
        time_utc: DateTime<Utc>,
        pos: [f32; 3],
        speed_mps: f32,
        power_w: f32,
        cadence_rpm: f32,
        heart_rate_bpm: f32,
    ) -> bool {
        self.record_sample_with_grade(time_utc, pos, speed_mps, power_w, cadence_rpm, heart_rate_bpm, 0.0)
    }

    /// Record a sample with road grade (%) metadata retained for Web UI history plots.
    /// Returns `true` if a new trackpoint was appended.
    #[allow(clippy::too_many_arguments)]
    pub fn record_sample_with_grade(
        &mut self,
        time_utc: DateTime<Utc>,
        pos: [f32; 3],
        speed_mps: f32,
        power_w: f32,
        cadence_rpm: f32,
        heart_rate_bpm: f32,
        grade_pct: f32,
    ) -> bool {
        if let Some(prev_time) = self.last_sample_time {
            let dt_ms = (time_utc - prev_time).num_milliseconds();
            if dt_ms < 1000 {
                return false;
            }
            let dt_s = (dt_ms as f64 / 1000.0).min(10.0);
            if speed_mps > 0.1 {
                self.moving_time_s += dt_s;
            }
        }

        if let Some(prev) = self.last_pos {
            let dx = pos[0] - prev[0];
            let dy = pos[1] - prev[1];
            let dz = pos[2] - prev[2];
            let step = (dx * dx + dy * dy + dz * dz).sqrt();
            // Reject teleports (> 100 m in a single ~1 s sample) from cumulative distance.
            if step < 100.0 && speed_mps > 0.1 {
                self.total_distance_m += step;
            }
        }

        let (lat, lon) = project_to_wgs84(self.origin_lat, self.origin_lon, pos[0], pos[1]);
        self.points.push(TrackPoint {
            time_utc,
            lat,
            lon,
            ele_m: pos[2],
            power_w: power_w.max(0.0),
            cadence_rpm: cadence_rpm.max(0.0),
            heart_rate_bpm: heart_rate_bpm.max(0.0),
            grade_pct: if grade_pct.is_finite() { grade_pct } else { 0.0 },
        });
        self.last_sample_time = Some(time_utc);
        self.last_pos = Some(pos);
        true
    }

    pub fn render_xml(&self, name: &str) -> String {
        let mut out = String::with_capacity(512 + self.points.len() * 256);
        let escaped_name = escape_xml(name);
        let meta_time = self
            .points
            .first()
            .map(|p| p.time_utc)
            .unwrap_or_else(Utc::now)
            .to_rfc3339_opts(SecondsFormat::Secs, true);

        let _ = write!(
            out,
            concat!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
                "<gpx version=\"1.1\" creator=\"GTBikeVI\" ",
                "xmlns=\"http://www.topografix.com/GPX/1/1\" ",
                "xmlns:gpxtpx=\"http://www.garmin.com/xmlschemas/TrackPointExtension/v1\">\n",
                "  <metadata>\n",
                "    <name>{name}</name>\n",
                "    <time>{time}</time>\n",
                "  </metadata>\n",
                "  <trk>\n",
                "    <name>{name}</name>\n",
                "    <type>cycling</type>\n",
                "    <trkseg>\n"
            ),
            name = escaped_name,
            time = meta_time,
        );

        for pt in &self.points {
            let ts = pt.time_utc.to_rfc3339_opts(SecondsFormat::Secs, true);
            let _ = writeln!(
                out,
                "      <trkpt lat=\"{:.7}\" lon=\"{:.7}\">",
                pt.lat, pt.lon
            );
            let _ = writeln!(out, "        <ele>{:.2}</ele>", pt.ele_m);
            let _ = writeln!(out, "        <time>{ts}</time>");
            let _ = writeln!(out, "        <extensions>");
            let _ = writeln!(out, "          <power>{:.0}</power>", pt.power_w);
            if pt.heart_rate_bpm > 0.0 || pt.cadence_rpm > 0.0 {
                let _ = writeln!(out, "          <gpxtpx:TrackPointExtension>");
                if pt.heart_rate_bpm > 0.0 {
                    let _ = writeln!(
                        out,
                        "            <gpxtpx:hr>{:.0}</gpxtpx:hr>",
                        pt.heart_rate_bpm
                    );
                }
                if pt.cadence_rpm > 0.0 {
                    let _ = writeln!(
                        out,
                        "            <gpxtpx:cad>{:.0}</gpxtpx:cad>",
                        pt.cadence_rpm
                    );
                }
                let _ = writeln!(out, "          </gpxtpx:TrackPointExtension>");
            }
            let _ = writeln!(out, "        </extensions>");
            let _ = writeln!(out, "      </trkpt>");
        }

        out.push_str("    </trkseg>\n  </trk>\n</gpx>\n");
        out
    }

    pub fn write_gpx(&self, path: &Path, name: &str) -> io::Result<usize> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let xml = self.render_xml(name);
        fs::write(path, xml)?;
        Ok(self.points.len())
    }
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
