//! GPX 1.1 ride recorder with Strava/Garmin TrackPointExtension (power, cadence, HR).
//!
//! Projects GTA VI world coordinates `(x, y, z)` in meters onto a synthetic Miami / Vice City
//! WGS84 origin using the same spherical travel-bearing projection as GTBikeV's `Activity.cs`.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::Path;

use chrono::{DateTime, SecondsFormat, Utc};

pub const DEFAULT_ORIGIN_LAT: f64 = 25.7825;
pub const DEFAULT_ORIGIN_LON: f64 = -80.1304;
const EARTH_RADIUS_M: f64 = 6_371_000.0;

#[derive(Debug, Clone, Copy)]
pub struct TrackPoint {
    pub time_utc: DateTime<Utc>,
    pub lat: f64,
    pub lon: f64,
    pub ele_m: f32,
    pub power_w: f32,
    pub cadence_rpm: f32,
    pub heart_rate_bpm: f32,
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
