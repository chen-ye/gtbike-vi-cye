//! Shared versioned `postcard` UDP wire protocol between `gtbikevi-bridge` and `GTBikeVI.asi`.

use serde::{de::DeserializeOwned, Deserialize, Serialize};

pub const MAGIC: u32 = 0x4754_4238; // "GTB8"
pub const PROTOCOL_VERSION: u16 = 8;
const HEADER_SIZE: usize = 6;

pub const PLUGIN_UDP_ADDR: &str = "127.0.0.1:47610";
pub const BRIDGE_UDP_ADDR: &str = "127.0.0.1:47611";

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BikeProfile {
    pub id: &'static str,
    pub spawn_model: &'static str,
    pub brand: &'static str,
    pub name: &'static str,
    pub archetype: &'static str,
    pub weight_kg: f32,
    pub cda: f32,
    pub paved_crr_mult: f32,
    pub offroad_crr_mult: f32,
}

impl BikeProfile {
    /// Effective rolling resistance coefficient for a surface tier (`0..=7`).
    /// Tiers `0..=2` (smooth paved, tarmac, rough paved) apply `paved_crr_mult`;
    /// tiers `3..=7` (hardpack, grass, gravel, mud, sand) apply `offroad_crr_mult`.
    pub fn effective_crr(&self, surface_tier: u8) -> f32 {
        let mult = if surface_tier <= surface::ROUGH_PAVED {
            self.paved_crr_mult
        } else {
            self.offroad_crr_mult
        };
        surface::crr(surface_tier) * mult
    }
}

pub const BIKE_PROFILES: [BikeProfile; 6] = [
    BikeProfile {
        id: "tribike",
        spawn_model: "tribike",
        brand: "Endurex",
        name: "Aerobike",
        archetype: "Road",
        weight_kg: 7.5,
        cda: 0.36,
        paved_crr_mult: 1.00,
        offroad_crr_mult: 1.50,
    },
    BikeProfile {
        id: "scorcher",
        spawn_model: "scorcher",
        brand: "Del Perro",
        name: "Scorcher",
        archetype: "Classic MTB",
        weight_kg: 13.5,
        cda: 0.50,
        paved_crr_mult: 1.45,
        offroad_crr_mult: 0.72,
    },
    BikeProfile {
        id: "erode",
        spawn_model: "erode",
        brand: "Del Perro",
        name: "Erode",
        archetype: "Modern MTB",
        weight_kg: 11.5,
        cda: 0.46,
        paved_crr_mult: 1.35,
        offroad_crr_mult: 0.70,
    },
    BikeProfile {
        id: "cruiser",
        spawn_model: "cruiser",
        brand: "Walter",
        name: "Cruiser",
        archetype: "Beach Cruiser",
        weight_kg: 16.0,
        cda: 0.60,
        paved_crr_mult: 1.45,
        offroad_crr_mult: 0.80,
    },
    BikeProfile {
        id: "bmx",
        spawn_model: "bmx",
        brand: "Tuff",
        name: "BMX",
        archetype: "BMX",
        weight_kg: 11.0,
        cda: 0.54,
        paved_crr_mult: 1.25,
        offroad_crr_mult: 0.95,
    },
    BikeProfile {
        id: "gravel",
        spawn_model: "tribike",
        brand: "Endurex",
        name: "Gravel",
        archetype: "Gravel",
        weight_kg: 9.0,
        cda: 0.41,
        paved_crr_mult: 1.10,
        offroad_crr_mult: 0.82,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum BikeModel {
    Aerobike = 0,
    Scorcher = 1,
    Erode = 2,
    Cruiser = 3,
    Bmx = 4,
    Gravel = 5,
}

impl BikeModel {
    pub const ALL: [Self; 6] = [
        Self::Aerobike,
        Self::Scorcher,
        Self::Erode,
        Self::Cruiser,
        Self::Bmx,
        Self::Gravel,
    ];

    /// Decode a wire bike index, falling back consistently to [`Self::Aerobike`] when out of range.
    pub const fn from_wire(idx: u8) -> Self {
        match idx {
            1 => Self::Scorcher,
            2 => Self::Erode,
            3 => Self::Cruiser,
            4 => Self::Bmx,
            5 => Self::Gravel,
            _ => Self::Aerobike,
        }
    }

    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    pub const fn profile(self) -> &'static BikeProfile {
        &BIKE_PROFILES[self as usize]
    }

    pub const fn as_str(self) -> &'static str {
        self.profile().id
    }

    pub const fn spawn_model(self) -> &'static str {
        self.profile().spawn_model
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum HudMode {
    Full = 0,
    Compact = 1,
    Minimal = 2,
    Off = 3,
}

impl HudMode {
    /// Decode a wire HUD mode, falling back consistently to [`Self::Full`] when out of range.
    pub const fn from_wire(mode: u8) -> Self {
        match mode {
            1 => Self::Compact,
            2 => Self::Minimal,
            3 => Self::Off,
            _ => Self::Full,
        }
    }

    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Compact => "compact",
            Self::Minimal => "minimal",
            Self::Off => "off",
        }
    }

    pub const fn next(self) -> Self {
        match self {
            Self::Full => Self::Compact,
            Self::Compact => Self::Minimal,
            Self::Minimal => Self::Off,
            Self::Off => Self::Full,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum SurfaceTier {
    SmoothPaved = 0,
    Tarmac = 1,
    RoughPaved = 2,
    Hardpack = 3,
    Grass = 4,
    Gravel = 5,
    Mud = 6,
    Sand = 7,
}

impl SurfaceTier {
    /// Decode a wire surface tier, falling back to [`Self::Tarmac`] when out of range.
    pub const fn from_wire(tier: u8) -> Self {
        match tier {
            0 => Self::SmoothPaved,
            2 => Self::RoughPaved,
            3 => Self::Hardpack,
            4 => Self::Grass,
            5 => Self::Gravel,
            6 => Self::Mud,
            7 => Self::Sand,
            _ => Self::Tarmac,
        }
    }

    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    pub const fn crr(self) -> f32 {
        match self {
            Self::SmoothPaved => 0.0030,
            Self::Tarmac => 0.0040,
            Self::RoughPaved => 0.0060,
            Self::Hardpack => 0.0090,
            Self::Grass => 0.0100,
            Self::Gravel => 0.0120,
            Self::Mud => 0.0160,
            Self::Sand => 0.0200,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SmoothPaved => "concrete",
            Self::Tarmac => "tarmac",
            Self::RoughPaved => "rough_paved",
            Self::Hardpack => "hardpack",
            Self::Grass => "grass",
            Self::Gravel => "gravel",
            Self::Mud => "mud",
            Self::Sand => "sand",
        }
    }

    pub fn classify_material_name(name: &str) -> Self {
        Self::from_wire(surface::classify_material_name(name))
    }
}

pub const BIKE_MODELS: [&str; 6] = ["tribike", "scorcher", "erode", "cruiser", "bmx", "gravel"];
pub const BIKE_WEIGHTS_KG: [f32; 6] = [7.5, 13.5, 11.5, 16.0, 11.0, 9.0];

pub fn bike_profile(bike_idx: u8) -> &'static BikeProfile {
    BikeModel::from_wire(bike_idx).profile()
}

pub fn bike_model_name(bike_idx: u8) -> &'static str {
    BikeModel::from_wire(bike_idx).as_str()
}

pub fn bike_spawn_model(bike_idx: u8) -> &'static str {
    BikeModel::from_wire(bike_idx).spawn_model()
}

pub fn bike_model_weight_kg(bike_idx: u8) -> f32 {
    BikeModel::from_wire(bike_idx).profile().weight_kg
}

pub mod cmd_flags {
    pub const ACTIVE: u16 = 1 << 0;
    pub const AUTOPILOT: u16 = 1 << 1;
    pub const TRAINER_OK: u16 = 1 << 2;
    pub const STERZO_OK: u16 = 1 << 3;
    pub const RECORDING: u16 = 1 << 4;
    pub const MOCK_MODE: u16 = 1 << 5;
    pub const NATIVE_STEER: u16 = 1 << 6;
    pub const AUTO_NATIVE_AI: u16 = 1 << 7;
    pub const IMPERIAL_UNITS: u16 = 1 << 8;
    pub const EQUIP_CYCLING_KIT: u16 = 1 << 9;
    pub const MOCK_HRM: u16 = 1 << 10;
    pub const MOCK_STERZO: u16 = 1 << 11;
    pub const HRM_SCANNING: u16 = 1 << 12;
    pub const STERZO_SCANNING: u16 = 1 << 13;
    pub const GRADE_OVERRIDE: u16 = 1 << 14;
    pub const FTMS_SCANNING: u16 = 1 << 15;
}

pub mod plugin_action {
    pub const NONE: u8 = 0;
    pub const SPAWN_BIKE: u8 = 1;
    pub const CYCLE_BIKE: u8 = 2;
    pub const TOGGLE_OVERRIDE: u8 = 3;
    pub const TOGGLE_AUTOPILOT: u8 = 4;
    pub const TOGGLE_HUD: u8 = 5;
    pub const SELECT_BIKE: u8 = 6;
    pub const SET_HUD_MODE: u8 = 7;
}

pub mod hud_mode {
    use super::HudMode;

    pub const FULL: u8 = HudMode::Full as u8;
    pub const COMPACT: u8 = HudMode::Compact as u8;
    pub const MINIMAL: u8 = HudMode::Minimal as u8;
    pub const OFF: u8 = HudMode::Off as u8;

    pub fn next(mode: u8) -> u8 {
        HudMode::from_wire(mode).next().as_u8()
    }

    pub fn as_str(mode: u8) -> &'static str {
        HudMode::from_wire(mode).as_str()
    }
}

pub mod surface {
    use super::SurfaceTier;

    pub const SMOOTH_PAVED: u8 = SurfaceTier::SmoothPaved as u8;
    pub const TARMAC: u8 = SurfaceTier::Tarmac as u8;
    pub const ROUGH_PAVED: u8 = SurfaceTier::RoughPaved as u8;
    pub const HARDPACK: u8 = SurfaceTier::Hardpack as u8;
    pub const GRASS: u8 = SurfaceTier::Grass as u8;
    pub const GRAVEL: u8 = SurfaceTier::Gravel as u8;
    pub const MUD: u8 = SurfaceTier::Mud as u8;
    pub const SAND: u8 = SurfaceTier::Sand as u8;

    pub fn crr(tier: u8) -> f32 {
        SurfaceTier::from_wire(tier).crr()
    }

    pub fn as_str(tier: u8) -> &'static str {
        SurfaceTier::from_wire(tier).as_str()
    }

    /// Classify a GTA VI / RAGE material name (e.g. `ROAD_TARMAC_NEW`) into a surface tier.
    pub fn classify_material_name(name: &str) -> u8 {
        let up = name.trim().to_ascii_uppercase();
        if up.is_empty() || up == "DEFAULT" {
            return TARMAC;
        }
        // Specific road/terrain prefixes first so compound names (e.g. ROAD_SAND_TRACK) map cleanly.
        if up.starts_with("ROAD_CONCRETE") {
            return SMOOTH_PAVED;
        }
        if up == "ROAD_SAND_TRACK" || up.contains("SAND_TRACK") || up.contains("SAND_COMPACT") {
            return HARDPACK;
        }
        if up.starts_with("ROAD_TARMAC") {
            return if up.contains("POTHOLE")
                || up.contains("CRACK")
                || up.contains("ROUGH")
                || up.contains("DAMAGED")
                || up.contains("GRAVEL")
            {
                ROUGH_PAVED
            } else {
                TARMAC
            };
        }
        if up.starts_with("TERRAIN_GRAVEL") || up.contains("GRAVEL") {
            return GRAVEL;
        }
        if up.starts_with("TERRAIN_MUD")
            || up.contains("MUD")
            || up.contains("MARSH")
            || up.contains("SWAMP")
        {
            return MUD;
        }
        if up.starts_with("TERRAIN_SAND") || (up.contains("SAND") && !up.contains("SANDSTONE")) {
            return SAND;
        }
        if up.starts_with("TERRAIN_GRASS") || up.contains("GRASS") {
            return GRASS;
        }
        if up.contains("COBBLE")
            || up.contains("BRICK")
            || up.contains("WOOD")
            || up.contains("SANDSTONE")
        {
            return ROUGH_PAVED;
        }
        if up.contains("HARDPACK") || up.contains("DIRT") || up.contains("SOIL") {
            return HARDPACK;
        }
        if up.contains("CONCRETE") || up.contains("PAVEMENT") {
            return SMOOTH_PAVED;
        }
        if up.contains("TARMAC") || up.contains("ASPHALT") {
            return TARMAC;
        }
        TARMAC
    }
}

pub mod tel_flags {
    pub const ON_BIKE: u16 = 1 << 0;
    pub const IN_AIR: u16 = 1 << 1;
    pub const IN_WATER: u16 = 1 << 2;
    pub const OVERRIDE_ON: u16 = 1 << 3;
    pub const AUTOPILOT_ON: u16 = 1 << 4;
    pub const HUD_ON: u16 = 1 << 5;
    pub const AI_SLOWING: u16 = 1 << 6;
    pub const SURFACE_TIER_BIT0: u16 = 1 << 7;
    pub const BIKE_IDX_SHIFT: u16 = 8;
    pub const BIKE_IDX_MASK: u16 = 0x0F00;
    pub const HUD_MODE_SHIFT: u16 = 12;
    pub const HUD_MODE_MASK: u16 = 0x3000;
    pub const SURFACE_TIER_HI_SHIFT: u16 = 14;
    pub const SURFACE_TIER_HI_MASK: u16 = 0xC000;
    pub const SURFACE_TIER_MASK: u16 = SURFACE_TIER_BIT0 | SURFACE_TIER_HI_MASK;

    pub fn encode_bike_idx(idx: usize) -> u16 {
        let model = super::BikeModel::from_wire(u8::try_from(idx).unwrap_or(u8::MAX));
        ((model.as_u8() as u16) << BIKE_IDX_SHIFT) & BIKE_IDX_MASK
    }

    pub fn decode_bike_idx(flags: u16) -> usize {
        let raw = ((flags & BIKE_IDX_MASK) >> BIKE_IDX_SHIFT) as u8;
        super::BikeModel::from_wire(raw).as_u8() as usize
    }

    pub fn encode_hud_mode(mode: u8) -> u16 {
        ((super::HudMode::from_wire(mode).as_u8() as u16) << HUD_MODE_SHIFT) & HUD_MODE_MASK
    }

    pub fn decode_hud_mode(flags: u16) -> u8 {
        let raw = ((flags & HUD_MODE_MASK) >> HUD_MODE_SHIFT) as u8;
        super::HudMode::from_wire(raw).as_u8()
    }

    /// Encode a 3-bit surface tier (`0..=7`) into bit `7` (LSB) and bits `14..=15` (MSBs).
    pub fn encode_surface_tier(tier: u8) -> u16 {
        let t = tier.min(super::surface::SAND) as u16;
        let lo = (t & 0x01) << 7;
        let hi = ((t >> 1) & 0x03) << SURFACE_TIER_HI_SHIFT;
        lo | hi
    }

    /// Decode the 3-bit surface tier (`0..=7`) from bit `7` (LSB) and bits `14..=15` (MSBs).
    pub fn decode_surface_tier(flags: u16) -> u8 {
        let lo = (flags >> 7) & 0x01;
        let hi = (flags & SURFACE_TIER_HI_MASK) >> (SURFACE_TIER_HI_SHIFT - 1);
        (lo | hi) as u8
    }
}

/// Command payload sent from `gtbikevi-bridge` -> `GTBikeVI.asi` inside [`BridgeToPlugin::Command`].
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct CommandPacket {
    pub seq: u32,
    pub flags: u16,
    pub target_speed_mps: f32,
    pub power_w: f32,
    pub cadence_rpm: f32,
    pub heart_rate_bpm: f32,
    pub steer_norm: f32,
    pub steer_angle_deg: f32,
    pub brake: f32,
    pub distance_m: f32,
    pub elapsed_s: u32,
    pub action_seq: u32,
    pub action_code: u8,
    pub action_arg: u8,
    pub rider_weight_kg: f32,
    pub ftp_w: f32,
    /// Difficulty-scaled (or manually overridden) trainer resistance grade, matching
    /// `UiSnapshot::trainer_grade_pct`. Physical FTMS hardware still receives `0.0` when mocked.
    pub trainer_grade_pct: f32,
    /// Manual grade override value in percent (used when `cmd_flags::GRADE_OVERRIDE` is set).
    pub grade_override_pct: f32,
}

/// Active route target and progress sent from `gtbikevi-bridge` -> `GTBikeVI.asi`
/// inside [`BridgeToPlugin::Route`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct RouteTarget {
    pub active: bool,
    pub is_final: bool,
    pub loop_route: bool,
    pub wp_index: u16,             // 0-based current waypoint index
    pub wp_total: u16,             // total waypoints in route
    pub target_x: f32,
    pub target_y: f32,
    pub target_z: f32,
    pub distance_done_m: f32,      // course distance completed so far
    pub distance_remaining_m: f32, // course distance left
    pub distance_to_next_m: f32,   // distance to current target waypoint
    pub total_distance_m: f32,
    /// Optional compact 24-point normalized elevation profile [0..=255] along the route
    /// for rendering the background progress sparkline inside the Distance cell.
    pub profile_samples: Vec<u8>,
    /// Step distance in meters between consecutive samples in `upcoming_elev_dm` (`0` when unavailable).
    pub upcoming_step_m: u16,
    /// Signed offset in meters of `upcoming_elev_dm[0]` relative to `NOW` (`(-upcoming_step_m, 0.0]`).
    pub upcoming_origin_m: f32,
    /// Upcoming route elevation samples in decimeters (`(z_m * 10.0).round() as i16`).
    pub upcoming_elev_dm: Vec<i16>,
}

/// Telemetry payload sent from `GTBikeVI.asi` -> `gtbikevi-bridge` inside [`PluginToBridge::Telemetry`].
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct TelemetryPacket {
    pub seq: u32,
    pub flags: u16,
    pub grade_pct: f32,
    pub actual_speed_mps: f32,
    /// Signed headwind in m/s (`+` = headwind opposing forward travel, `-` = tailwind assisting forward travel).
    pub wind_speed_mps: f32,
    pub pos_x: f32,
    pub pos_y: f32,
    pub pos_z: f32,
    pub heading_rad: f32,
}

/// Target payload sent from `gtbikevi-bridge` -> `GTBikeVI.asi` inside [`BridgeToPlugin::SpawnAt`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SpawnAtTarget {
    pub bike_idx: u8,
    pub pos: [f32; 3],
}

/// Envelope sent from `gtbikevi-bridge` -> `GTBikeVI.asi`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum BridgeToPlugin {
    Command(CommandPacket),
    Route(RouteTarget),
    SpawnAt(SpawnAtTarget),
}

impl BridgeToPlugin {
    pub fn to_bytes(&self) -> Vec<u8> {
        encode_frame(self)
    }

    pub fn from_bytes(buf: &[u8]) -> Option<Self> {
        decode_frame(buf)
    }
}

/// Envelope sent from `GTBikeVI.asi` -> `gtbikevi-bridge`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PluginToBridge {
    Telemetry(TelemetryPacket),
}

impl PluginToBridge {
    pub fn to_bytes(&self) -> Vec<u8> {
        encode_frame(self)
    }

    pub fn from_bytes(buf: &[u8]) -> Option<Self> {
        decode_frame(buf)
    }
}

fn encode_frame<T: Serialize>(msg: &T) -> Vec<u8> {
    let payload = postcard::to_allocvec(msg).expect("postcard serialization failed");
    let mut buf = Vec::with_capacity(HEADER_SIZE + payload.len());
    buf.extend_from_slice(&MAGIC.to_le_bytes());
    buf.extend_from_slice(&PROTOCOL_VERSION.to_le_bytes());
    buf.extend_from_slice(&payload);
    buf
}

fn decode_frame<T: DeserializeOwned>(buf: &[u8]) -> Option<T> {
    if buf.len() < HEADER_SIZE {
        return None;
    }
    let magic = u32::from_le_bytes(buf[0..4].try_into().ok()?);
    let version = u16::from_le_bytes(buf[4..6].try_into().ok()?);
    if magic != MAGIC || version != PROTOCOL_VERSION {
        return None;
    }
    let (msg, rest) = postcard::take_from_bytes(&buf[HEADER_SIZE..]).ok()?;
    if !rest.is_empty() {
        return None;
    }
    Some(msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_envelope_roundtrip() {
        let pkt = CommandPacket {
            seq: 42,
            flags: cmd_flags::ACTIVE
                | cmd_flags::TRAINER_OK
                | cmd_flags::STERZO_OK
                | cmd_flags::NATIVE_STEER
                | cmd_flags::AUTO_NATIVE_AI
                | cmd_flags::IMPERIAL_UNITS
                | cmd_flags::MOCK_HRM
                | cmd_flags::MOCK_STERZO
                | cmd_flags::HRM_SCANNING
                | cmd_flags::STERZO_SCANNING
                | cmd_flags::GRADE_OVERRIDE
                | cmd_flags::FTMS_SCANNING,
            target_speed_mps: 9.85,
            power_w: 235.0,
            cadence_rpm: 88.5,
            heart_rate_bpm: 152.0,
            steer_norm: -0.35,
            steer_angle_deg: -11.9,
            brake: 0.0,
            distance_m: 1234.5,
            elapsed_s: 321,
            action_seq: 9,
            action_code: plugin_action::SPAWN_BIKE,
            action_arg: 3,
            rider_weight_kg: 76.5,
            ftp_w: 265.0,
            trainer_grade_pct: 4.25,
            grade_override_pct: 8.5,
        };
        let env = BridgeToPlugin::Command(pkt);
        let bytes = env.to_bytes();
        assert_eq!(MAGIC, 0x4754_4238);
        assert_eq!(&MAGIC.to_le_bytes(), b"8BTG");
        assert_eq!(PROTOCOL_VERSION, 8);
        assert_eq!(&bytes[0..4], &MAGIC.to_le_bytes());
        assert_eq!(&bytes[4..6], &PROTOCOL_VERSION.to_le_bytes());
        assert!(bytes.len() < 128, "command envelope too large: {}", bytes.len());
        let decoded = BridgeToPlugin::from_bytes(&bytes).expect("command decode");
        assert_eq!(decoded, env);
        let BridgeToPlugin::Command(decoded_cmd) = decoded else {
            panic!("expected Command envelope");
        };
        assert!((decoded_cmd.trainer_grade_pct - 4.25).abs() < 1e-6);
        assert!((decoded_cmd.grade_override_pct - 8.5).abs() < 1e-6);
        assert_eq!(cmd_flags::MOCK_MODE, 1 << 5);
        assert_eq!(cmd_flags::MOCK_HRM, 1 << 10);
        assert_eq!(cmd_flags::MOCK_STERZO, 1 << 11);
        assert_eq!(cmd_flags::HRM_SCANNING, 1 << 12);
        assert_eq!(cmd_flags::STERZO_SCANNING, 1 << 13);
        assert_eq!(cmd_flags::GRADE_OVERRIDE, 1 << 14);
        assert_eq!(cmd_flags::FTMS_SCANNING, 1 << 15);
        assert!(PluginToBridge::from_bytes(&bytes).is_none());
    }

    #[test]
    fn spawn_at_envelope_roundtrip() {
        let target = SpawnAtTarget {
            bike_idx: 2,
            pos: [-120.5, 842.25, 34.75],
        };
        let env = BridgeToPlugin::SpawnAt(target);
        let bytes = env.to_bytes();
        assert_eq!(&bytes[0..4], &MAGIC.to_le_bytes());
        assert_eq!(&bytes[4..6], &PROTOCOL_VERSION.to_le_bytes());
        assert!(bytes.len() < 64, "spawn_at envelope too large: {}", bytes.len());
        assert_eq!(BridgeToPlugin::from_bytes(&bytes), Some(env));
        assert!(PluginToBridge::from_bytes(&bytes).is_none());
    }

    #[test]
    fn route_envelope_roundtrip() {
        let route = RouteTarget {
            active: true,
            is_final: false,
            loop_route: true,
            wp_index: 2,
            wp_total: 8,
            target_x: -120.5,
            target_y: 842.25,
            target_z: 34.75,
            distance_done_m: 1450.0,
            distance_remaining_m: 6550.0,
            distance_to_next_m: 412.5,
            total_distance_m: 8000.0,
            profile_samples: (0u8..24).map(|i| i.saturating_mul(11)).collect(),
            upcoming_step_m: 25,
            upcoming_origin_m: -12.5,
            upcoming_elev_dm: (0i16..82).map(|i| -20 + i * 10).collect(),
        };
        let env = BridgeToPlugin::Route(route);
        let bytes = env.to_bytes();
        assert_eq!(&bytes[0..4], &MAGIC.to_le_bytes());
        assert_eq!(&bytes[4..6], &PROTOCOL_VERSION.to_le_bytes());
        assert!(bytes.len() < 384, "route envelope too large: {}", bytes.len());
        assert_eq!(BridgeToPlugin::from_bytes(&bytes), Some(env));
        assert!(PluginToBridge::from_bytes(&bytes).is_none());

        let empty_env = BridgeToPlugin::Route(RouteTarget::default());
        let empty_bytes = empty_env.to_bytes();
        assert!(empty_bytes.len() < 64, "default route envelope too large: {}", empty_bytes.len());
        assert_eq!(BridgeToPlugin::from_bytes(&empty_bytes), Some(empty_env));
    }

    #[test]
    fn telemetry_envelope_roundtrip() {
        let flags = tel_flags::ON_BIKE
            | tel_flags::OVERRIDE_ON
            | tel_flags::AUTOPILOT_ON
            | tel_flags::HUD_ON
            | tel_flags::encode_bike_idx(2)
            | tel_flags::encode_hud_mode(hud_mode::COMPACT);
        let pkt = TelemetryPacket {
            seq: 7,
            flags,
            grade_pct: 4.75,
            actual_speed_mps: 8.2,
            wind_speed_mps: 1.5,
            pos_x: -100.25,
            pos_y: 250.5,
            pos_z: 18.75,
            heading_rad: 1.57,
        };
        let env = PluginToBridge::Telemetry(pkt);
        let bytes = env.to_bytes();
        assert_eq!(&bytes[0..4], &MAGIC.to_le_bytes());
        assert_eq!(&bytes[4..6], &PROTOCOL_VERSION.to_le_bytes());
        assert!(bytes.len() < 128, "telemetry envelope too large: {}", bytes.len());
        assert!(BridgeToPlugin::from_bytes(&bytes).is_none());
        let decoded = PluginToBridge::from_bytes(&bytes).expect("telemetry decode");
        assert_eq!(decoded, env);
        let PluginToBridge::Telemetry(decoded_tel) = decoded;
        assert_eq!(tel_flags::decode_bike_idx(decoded_tel.flags), 2);
        assert_eq!(
            tel_flags::decode_hud_mode(decoded_tel.flags),
            hud_mode::COMPACT
        );
        assert!((decoded_tel.flags & tel_flags::OVERRIDE_ON) != 0);
        assert!((decoded_tel.flags & tel_flags::AUTOPILOT_ON) != 0);
        assert!((decoded_tel.flags & tel_flags::HUD_ON) != 0);
    }

    #[test]
    fn bike_idx_encoding_falls_back_consistently() {
        for idx in 0..BIKE_MODELS.len() {
            let model = BikeModel::from_wire(idx as u8);
            assert_eq!(model.as_u8() as usize, idx);
            let encoded = tel_flags::encode_bike_idx(idx);
            assert_eq!(tel_flags::decode_bike_idx(encoded), idx);
            assert_eq!(bike_profile(idx as u8), model.profile());
            assert_eq!(bike_model_name(idx as u8), model.as_str());
            assert_eq!(bike_spawn_model(idx as u8), model.spawn_model());
        }
        assert_eq!(bike_model_name(5), "gravel");
        assert_eq!(bike_spawn_model(5), "tribike");
        // Out-of-range values fall back consistently to BikeModel::Aerobike (index 0) across all helpers.
        assert_eq!(BikeModel::from_wire(99), BikeModel::Aerobike);
        assert_eq!(tel_flags::decode_bike_idx(tel_flags::encode_bike_idx(99)), 0);
        assert_eq!(tel_flags::decode_bike_idx(0x0F00), 0);
        assert_eq!(tel_flags::decode_bike_idx(tel_flags::encode_bike_idx(usize::MAX)), 0);
        assert_eq!(bike_profile(99), BikeModel::Aerobike.profile());
        assert_eq!(bike_model_name(99), BikeModel::Aerobike.as_str());
        assert_eq!(bike_spawn_model(99), BikeModel::Aerobike.spawn_model());
        assert_eq!(bike_model_weight_kg(99), BikeModel::Aerobike.profile().weight_kg);
    }

    #[test]
    fn bike_model_weight_and_name_match_order() {
        let expected = [
            (0u8, "tribike", "tribike", "Endurex", "Aerobike", "Road", 7.5f32, 0.36f32, 1.00f32, 1.50f32),
            (1u8, "scorcher", "scorcher", "Del Perro", "Scorcher", "Classic MTB", 13.5f32, 0.50f32, 1.45f32, 0.72f32),
            (2u8, "erode", "erode", "Del Perro", "Erode", "Modern MTB", 11.5f32, 0.46f32, 1.35f32, 0.70f32),
            (3u8, "cruiser", "cruiser", "Walter", "Cruiser", "Beach Cruiser", 16.0f32, 0.60f32, 1.45f32, 0.80f32),
            (4u8, "bmx", "bmx", "Tuff", "BMX", "BMX", 11.0f32, 0.54f32, 1.25f32, 0.95f32),
            (5u8, "gravel", "tribike", "Endurex", "Gravel", "Gravel", 9.0f32, 0.41f32, 1.10f32, 0.82f32),
        ];
        for (idx, id, spawn_model, brand, name, archetype, weight, cda, paved_mult, offroad_mult) in expected {
            let p = bike_profile(idx);
            assert_eq!(BIKE_MODELS[idx as usize], id);
            assert_eq!(BIKE_WEIGHTS_KG[idx as usize], weight);
            assert_eq!(p.id, id);
            assert_eq!(p.spawn_model, spawn_model);
            assert_eq!(p.brand, brand);
            assert_eq!(p.name, name);
            assert_eq!(p.archetype, archetype);
            assert!((p.weight_kg - weight).abs() < 1e-6);
            assert!((p.cda - cda).abs() < 1e-6);
            assert!((p.paved_crr_mult - paved_mult).abs() < 1e-6);
            assert!((p.offroad_crr_mult - offroad_mult).abs() < 1e-6);
            assert_eq!(bike_model_name(idx), id);
            assert_eq!(bike_spawn_model(idx), spawn_model);
            assert!((bike_model_weight_kg(idx) - weight).abs() < 1e-6);

            // Paved tiers (0..=2) use paved_crr_mult; offroad tiers (3..=7) use offroad_crr_mult.
            for tier in 0..=surface::ROUGH_PAVED {
                assert!((p.effective_crr(tier) - surface::crr(tier) * paved_mult).abs() < 1e-6);
            }
            for tier in surface::HARDPACK..=surface::SAND {
                assert!((p.effective_crr(tier) - surface::crr(tier) * offroad_mult).abs() < 1e-6);
            }
        }
        // Out-of-range index falls back to tribike (index 0).
        assert_eq!(bike_profile(99).id, "tribike");
        assert_eq!(bike_model_name(99), "tribike");
        assert_eq!(bike_spawn_model(99), "tribike");
        assert!((bike_model_weight_kg(99) - 7.5).abs() < 1e-6);
        // Road bike is faster on tarmac than gravel/MTB; gravel sits between road and MTB on both tarmac and gravel.
        assert!(bike_profile(0).effective_crr(surface::TARMAC) < bike_profile(5).effective_crr(surface::TARMAC));
        assert!(bike_profile(5).effective_crr(surface::TARMAC) < bike_profile(2).effective_crr(surface::TARMAC));
        assert!(bike_profile(2).effective_crr(surface::GRAVEL) < bike_profile(5).effective_crr(surface::GRAVEL));
        assert!(bike_profile(5).effective_crr(surface::GRAVEL) < bike_profile(0).effective_crr(surface::GRAVEL));
        assert!(bike_profile(1).effective_crr(surface::SAND) < bike_profile(0).effective_crr(surface::SAND));
    }

    #[test]
    fn hud_mode_encoding_clamps_and_helpers() {
        assert_eq!(tel_flags::HUD_MODE_SHIFT, 12);
        assert_eq!(tel_flags::HUD_MODE_MASK, 0x3000);
        assert_eq!(tel_flags::HUD_MODE_MASK & tel_flags::BIKE_IDX_MASK, 0);
        assert_eq!(tel_flags::HUD_MODE_MASK & tel_flags::HUD_ON, 0);

        let expected = [
            (hud_mode::FULL, 0, "full", hud_mode::COMPACT),
            (hud_mode::COMPACT, 1, "compact", hud_mode::MINIMAL),
            (hud_mode::MINIMAL, 2, "minimal", hud_mode::OFF),
            (hud_mode::OFF, 3, "off", hud_mode::FULL),
        ];

        for (mode, val, label, next_mode) in expected {
            assert_eq!(mode, val);
            assert_eq!(hud_mode::as_str(mode), label);
            assert_eq!(hud_mode::next(mode), next_mode);
            let encoded = tel_flags::encode_hud_mode(mode);
            assert_eq!(encoded & !tel_flags::HUD_MODE_MASK, 0);
            assert_eq!(tel_flags::decode_hud_mode(encoded), mode);
            // Decoding preserves unrelated flags and ignores bits outside HUD_MODE_MASK.
            let mixed = tel_flags::HUD_ON | tel_flags::encode_bike_idx(4) | encoded | 0xC000;
            assert_eq!(tel_flags::decode_hud_mode(mixed), mode);
            assert_eq!(tel_flags::decode_bike_idx(mixed), 4);
            assert!((mixed & tel_flags::HUD_ON) != 0);
        }

        assert_eq!(HudMode::from_wire(99), HudMode::Full);
        assert_eq!(
            tel_flags::decode_hud_mode(tel_flags::encode_hud_mode(99)),
            hud_mode::FULL
        );
        assert_eq!(tel_flags::decode_hud_mode(0xFFFF), hud_mode::OFF);
        assert_eq!(hud_mode::next(99), hud_mode::COMPACT);
        assert_eq!(hud_mode::as_str(99), "full");
        assert_eq!(cmd_flags::EQUIP_CYCLING_KIT, 1 << 9);
    }

    #[test]
    fn surface_tier_encoding_exhaustive_zero_collision() {
        assert_eq!(tel_flags::SURFACE_TIER_BIT0, 1 << 7);
        assert_eq!(tel_flags::SURFACE_TIER_HI_MASK, 0xC000);
        assert_eq!(tel_flags::SURFACE_TIER_MASK, 0xC080);

        let all_other_mask: u16 = 0x007F | tel_flags::BIKE_IDX_MASK | tel_flags::HUD_MODE_MASK;
        assert_eq!(tel_flags::SURFACE_TIER_MASK & all_other_mask, 0);
        assert_eq!(tel_flags::SURFACE_TIER_MASK | all_other_mask, 0xFFFF);

        for tier in 0..=surface::SAND {
            let enc = tel_flags::encode_surface_tier(tier);
            assert_eq!(enc & !tel_flags::SURFACE_TIER_MASK, 0);
            for bike_idx in 0..BIKE_MODELS.len() {
                for mode in 0..=hud_mode::OFF {
                    for bools in 0u16..=0x7F {
                        let flags = bools
                            | tel_flags::encode_bike_idx(bike_idx)
                            | tel_flags::encode_hud_mode(mode)
                            | enc;
                        assert_eq!(tel_flags::decode_surface_tier(flags), tier);
                        assert_eq!(tel_flags::decode_bike_idx(flags), bike_idx);
                        assert_eq!(tel_flags::decode_hud_mode(flags), mode);
                        assert_eq!(flags & 0x007F, bools);
                    }
                }
            }
        }

        // Clamping above max tier (7).
        assert_eq!(
            tel_flags::decode_surface_tier(tel_flags::encode_surface_tier(42)),
            surface::SAND
        );
    }

    #[test]
    fn surface_crr_labels_and_material_classifier() {
        let expected = [
            (surface::SMOOTH_PAVED, "concrete", 0.0030),
            (surface::TARMAC, "tarmac", 0.0040),
            (surface::ROUGH_PAVED, "rough_paved", 0.0060),
            (surface::HARDPACK, "hardpack", 0.0090),
            (surface::GRASS, "grass", 0.0100),
            (surface::GRAVEL, "gravel", 0.0120),
            (surface::MUD, "mud", 0.0160),
            (surface::SAND, "sand", 0.0200),
        ];
        for (tier, label, crr) in expected {
            let st = SurfaceTier::from_wire(tier);
            assert_eq!(st.as_u8(), tier);
            assert_eq!(st.as_str(), label);
            assert!((st.crr() - crr).abs() < 1e-6);
            assert_eq!(surface::as_str(tier), label);
            assert!((surface::crr(tier) - crr).abs() < 1e-6);
        }
        assert_eq!(SurfaceTier::from_wire(99), SurfaceTier::Tarmac);
        assert_eq!(surface::as_str(99), "tarmac");
        assert!((surface::crr(99) - 0.0040).abs() < 1e-6);
        assert_eq!(SurfaceTier::classify_material_name("TERRAIN_GRAVEL_DEEP"), SurfaceTier::Gravel);

        let cases = [
            ("ROAD_CONCRETE", surface::SMOOTH_PAVED),
            ("road_concrete_smooth", surface::SMOOTH_PAVED),
            ("CONCRETE", surface::SMOOTH_PAVED),
            ("PAVEMENT", surface::SMOOTH_PAVED),
            ("ROAD_TARMAC_NEW", surface::TARMAC),
            ("ROAD_TARMAC_OLD", surface::TARMAC),
            ("ROAD_TARMAC_POTHOLE", surface::ROUGH_PAVED),
            ("TARMAC", surface::TARMAC),
            ("COBBLESTONE", surface::ROUGH_PAVED),
            ("BRICK", surface::ROUGH_PAVED),
            ("WOOD_BOARDWALK", surface::ROUGH_PAVED),
            ("SANDSTONE", surface::ROUGH_PAVED),
            ("ROAD_SAND_TRACK", surface::HARDPACK),
            ("DIRT_TRACK", surface::HARDPACK),
            ("SOIL", surface::HARDPACK),
            ("TERRAIN_GRASS", surface::GRASS),
            ("terrain_grass_short", surface::GRASS),
            ("TERRAIN_GRAVEL_SMALL", surface::GRAVEL),
            ("TERRAIN_GRAVEL_DEEP", surface::GRAVEL),
            ("TERRAIN_MUD_SOFT", surface::MUD),
            ("MARSH", surface::MUD),
            ("SWAMP", surface::MUD),
            ("TERRAIN_SAND_WET", surface::SAND),
            ("TERRAIN_SAND_LOOSE", surface::SAND),
            ("DEFAULT", surface::TARMAC),
            ("", surface::TARMAC),
        ];
        for (name, expected_tier) in cases {
            assert_eq!(
                surface::classify_material_name(name),
                expected_tier,
                "material {name}"
            );
        }
    }

    #[test]
    fn rejects_bad_magic_version_truncated_and_corrupted() {
        // Empty and truncated headers.
        assert!(BridgeToPlugin::from_bytes(&[]).is_none());
        assert!(BridgeToPlugin::from_bytes(&[0u8; 5]).is_none());
        assert!(PluginToBridge::from_bytes(&[]).is_none());
        assert!(PluginToBridge::from_bytes(&[0u8; 5]).is_none());

        // BridgeToPlugin::Command header and payload errors.
        let mut cmd_bytes = BridgeToPlugin::Command(CommandPacket::default()).to_bytes();
        assert!(BridgeToPlugin::from_bytes(&cmd_bytes[..HEADER_SIZE]).is_none());
        assert!(BridgeToPlugin::from_bytes(&cmd_bytes[..cmd_bytes.len() - 1]).is_none());
        cmd_bytes.push(0x00); // trailing garbage
        assert!(BridgeToPlugin::from_bytes(&cmd_bytes).is_none());

        let mut cmd_bytes = BridgeToPlugin::Command(CommandPacket::default()).to_bytes();
        cmd_bytes[0..4].copy_from_slice(&0x4754_4237u32.to_le_bytes()); // old GTB7 magic
        cmd_bytes[4..6].copy_from_slice(&7u16.to_le_bytes()); // old v7
        assert!(BridgeToPlugin::from_bytes(&cmd_bytes).is_none());

        let mut cmd_bytes = BridgeToPlugin::Command(CommandPacket::default()).to_bytes();
        cmd_bytes[4..6].copy_from_slice(&7u16.to_le_bytes()); // GTB8 magic with old v7
        assert!(BridgeToPlugin::from_bytes(&cmd_bytes).is_none());

        let mut cmd_bytes = BridgeToPlugin::Command(CommandPacket::default()).to_bytes();
        cmd_bytes[0..4].copy_from_slice(&0x4754_4236u32.to_le_bytes()); // old GTB6 magic
        cmd_bytes[4..6].copy_from_slice(&6u16.to_le_bytes()); // old v6
        assert!(BridgeToPlugin::from_bytes(&cmd_bytes).is_none());

        let mut cmd_bytes = BridgeToPlugin::Command(CommandPacket::default()).to_bytes();
        cmd_bytes[4..6].copy_from_slice(&5u16.to_le_bytes()); // old v5
        assert!(BridgeToPlugin::from_bytes(&cmd_bytes).is_none());

        let mut cmd_bytes = BridgeToPlugin::Command(CommandPacket::default()).to_bytes();
        cmd_bytes[0] = 0xFF; // bad magic
        assert!(BridgeToPlugin::from_bytes(&cmd_bytes).is_none());

        let mut cmd_bytes = BridgeToPlugin::Command(CommandPacket::default()).to_bytes();
        cmd_bytes[HEADER_SIZE] = 9; // invalid enum variant
        assert!(BridgeToPlugin::from_bytes(&cmd_bytes).is_none());

        // BridgeToPlugin::Route corrupted payload (invalid bool byte and truncated vec).
        let mut route_bytes = BridgeToPlugin::Route(RouteTarget {
            active: true,
            profile_samples: vec![10, 20, 30],
            ..RouteTarget::default()
        })
        .to_bytes();
        assert!(BridgeToPlugin::from_bytes(&route_bytes[..route_bytes.len() - 1]).is_none());
        route_bytes[HEADER_SIZE + 1] = 2; // invalid bool encoding for `active`
        assert!(BridgeToPlugin::from_bytes(&route_bytes).is_none());

        // PluginToBridge::Telemetry header and payload errors.
        let mut tel_bytes = PluginToBridge::Telemetry(TelemetryPacket::default()).to_bytes();
        assert!(PluginToBridge::from_bytes(&tel_bytes[..HEADER_SIZE]).is_none());
        assert!(PluginToBridge::from_bytes(&tel_bytes[..tel_bytes.len() - 1]).is_none());
        tel_bytes.push(0x42); // trailing garbage
        assert!(PluginToBridge::from_bytes(&tel_bytes).is_none());

        let mut tel_bytes = PluginToBridge::Telemetry(TelemetryPacket::default()).to_bytes();
        tel_bytes[4..6].copy_from_slice(&3u16.to_le_bytes()); // old v3
        assert!(PluginToBridge::from_bytes(&tel_bytes).is_none());

        let mut tel_bytes = PluginToBridge::Telemetry(TelemetryPacket::default()).to_bytes();
        tel_bytes[4] = 99;
        assert!(PluginToBridge::from_bytes(&tel_bytes).is_none());

        let mut tel_bytes = PluginToBridge::Telemetry(TelemetryPacket::default()).to_bytes();
        tel_bytes[0] = 0xFF;
        assert!(PluginToBridge::from_bytes(&tel_bytes).is_none());

        let mut tel_bytes = PluginToBridge::Telemetry(TelemetryPacket::default()).to_bytes();
        tel_bytes[HEADER_SIZE] = 1; // invalid enum variant for PluginToBridge
        assert!(PluginToBridge::from_bytes(&tel_bytes).is_none());
    }
}
