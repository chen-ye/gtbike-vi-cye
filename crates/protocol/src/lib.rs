//! Shared little-endian UDP wire protocol between `gtbikevi-bridge` and `GTBikeVI.asi`.

pub const MAGIC: u32 = 0x4754_4236; // "GTB6"
pub const PROTOCOL_VERSION: u16 = 2;

pub const PLUGIN_UDP_ADDR: &str = "127.0.0.1:47610";
pub const BRIDGE_UDP_ADDR: &str = "127.0.0.1:47611";

pub const BIKE_MODELS: [&str; 5] = ["tribike", "scorcher", "erode", "cruiser", "bmx"];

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
}

pub mod plugin_action {
    pub const NONE: u8 = 0;
    pub const SPAWN_BIKE: u8 = 1;
    pub const CYCLE_BIKE: u8 = 2;
    pub const TOGGLE_OVERRIDE: u8 = 3;
    pub const TOGGLE_AUTOPILOT: u8 = 4;
    pub const TOGGLE_HUD: u8 = 5;
    pub const SELECT_BIKE: u8 = 6;
}

pub mod tel_flags {
    pub const ON_BIKE: u16 = 1 << 0;
    pub const IN_AIR: u16 = 1 << 1;
    pub const IN_WATER: u16 = 1 << 2;
    pub const OVERRIDE_ON: u16 = 1 << 3;
    pub const AUTOPILOT_ON: u16 = 1 << 4;
    pub const HUD_ON: u16 = 1 << 5;
    pub const AI_SLOWING: u16 = 1 << 6;
    pub const BIKE_IDX_SHIFT: u16 = 8;
    pub const BIKE_IDX_MASK: u16 = 0x0F00;

    pub fn encode_bike_idx(idx: usize) -> u16 {
        ((idx.min(super::BIKE_MODELS.len().saturating_sub(1)) as u16) << BIKE_IDX_SHIFT)
            & BIKE_IDX_MASK
    }

    pub fn decode_bike_idx(flags: u16) -> usize {
        let raw = ((flags & BIKE_IDX_MASK) >> BIKE_IDX_SHIFT) as usize;
        raw.min(super::BIKE_MODELS.len().saturating_sub(1))
    }
}

/// Fixed 56-byte little-endian packet sent from `gtbikevi-bridge` -> `GTBikeVI.asi`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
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
}

impl CommandPacket {
    pub const SIZE: usize = 56;

    pub fn to_bytes(&self) -> [u8; Self::SIZE] {
        let mut buf = [0u8; Self::SIZE];
        buf[0..4].copy_from_slice(&MAGIC.to_le_bytes());
        buf[4..6].copy_from_slice(&PROTOCOL_VERSION.to_le_bytes());
        buf[6..8].copy_from_slice(&self.flags.to_le_bytes());
        buf[8..12].copy_from_slice(&self.seq.to_le_bytes());
        buf[12..16].copy_from_slice(&self.target_speed_mps.to_le_bytes());
        buf[16..20].copy_from_slice(&self.power_w.to_le_bytes());
        buf[20..24].copy_from_slice(&self.cadence_rpm.to_le_bytes());
        buf[24..28].copy_from_slice(&self.heart_rate_bpm.to_le_bytes());
        buf[28..32].copy_from_slice(&self.steer_norm.to_le_bytes());
        buf[32..36].copy_from_slice(&self.steer_angle_deg.to_le_bytes());
        buf[36..40].copy_from_slice(&self.brake.to_le_bytes());
        buf[40..44].copy_from_slice(&self.distance_m.to_le_bytes());
        buf[44..48].copy_from_slice(&self.elapsed_s.to_le_bytes());
        buf[48..52].copy_from_slice(&self.action_seq.to_le_bytes());
        buf[52] = self.action_code;
        buf[53] = self.action_arg;
        buf
    }

    pub fn from_bytes(buf: &[u8]) -> Option<Self> {
        if buf.len() < Self::SIZE {
            return None;
        }
        let magic = u32::from_le_bytes(buf[0..4].try_into().ok()?);
        let version = u16::from_le_bytes(buf[4..6].try_into().ok()?);
        if magic != MAGIC || version != PROTOCOL_VERSION {
            return None;
        }
        Some(Self {
            flags: u16::from_le_bytes(buf[6..8].try_into().ok()?),
            seq: u32::from_le_bytes(buf[8..12].try_into().ok()?),
            target_speed_mps: f32::from_le_bytes(buf[12..16].try_into().ok()?),
            power_w: f32::from_le_bytes(buf[16..20].try_into().ok()?),
            cadence_rpm: f32::from_le_bytes(buf[20..24].try_into().ok()?),
            heart_rate_bpm: f32::from_le_bytes(buf[24..28].try_into().ok()?),
            steer_norm: f32::from_le_bytes(buf[28..32].try_into().ok()?),
            steer_angle_deg: f32::from_le_bytes(buf[32..36].try_into().ok()?),
            brake: f32::from_le_bytes(buf[36..40].try_into().ok()?),
            distance_m: f32::from_le_bytes(buf[40..44].try_into().ok()?),
            elapsed_s: u32::from_le_bytes(buf[44..48].try_into().ok()?),
            action_seq: u32::from_le_bytes(buf[48..52].try_into().ok()?),
            action_code: buf[52],
            action_arg: buf[53],
        })
    }
}

/// Fixed 40-byte little-endian packet sent from `GTBikeVI.asi` -> `gtbikevi-bridge`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TelemetryPacket {
    pub seq: u32,
    pub flags: u16,
    pub grade_pct: f32,
    pub actual_speed_mps: f32,
    pub wind_speed_mps: f32,
    pub pos_x: f32,
    pub pos_y: f32,
    pub pos_z: f32,
    pub heading_rad: f32,
}

impl TelemetryPacket {
    pub const SIZE: usize = 40;

    pub fn to_bytes(&self) -> [u8; Self::SIZE] {
        let mut buf = [0u8; Self::SIZE];
        buf[0..4].copy_from_slice(&MAGIC.to_le_bytes());
        buf[4..6].copy_from_slice(&PROTOCOL_VERSION.to_le_bytes());
        buf[6..8].copy_from_slice(&self.flags.to_le_bytes());
        buf[8..12].copy_from_slice(&self.seq.to_le_bytes());
        buf[12..16].copy_from_slice(&self.grade_pct.to_le_bytes());
        buf[16..20].copy_from_slice(&self.actual_speed_mps.to_le_bytes());
        buf[20..24].copy_from_slice(&self.wind_speed_mps.to_le_bytes());
        buf[24..28].copy_from_slice(&self.pos_x.to_le_bytes());
        buf[28..32].copy_from_slice(&self.pos_y.to_le_bytes());
        buf[32..36].copy_from_slice(&self.pos_z.to_le_bytes());
        buf[36..40].copy_from_slice(&self.heading_rad.to_le_bytes());
        buf
    }

    pub fn from_bytes(buf: &[u8]) -> Option<Self> {
        if buf.len() < Self::SIZE {
            return None;
        }
        let magic = u32::from_le_bytes(buf[0..4].try_into().ok()?);
        let version = u16::from_le_bytes(buf[4..6].try_into().ok()?);
        if magic != MAGIC || version != PROTOCOL_VERSION {
            return None;
        }
        Some(Self {
            flags: u16::from_le_bytes(buf[6..8].try_into().ok()?),
            seq: u32::from_le_bytes(buf[8..12].try_into().ok()?),
            grade_pct: f32::from_le_bytes(buf[12..16].try_into().ok()?),
            actual_speed_mps: f32::from_le_bytes(buf[16..20].try_into().ok()?),
            wind_speed_mps: f32::from_le_bytes(buf[20..24].try_into().ok()?),
            pos_x: f32::from_le_bytes(buf[24..28].try_into().ok()?),
            pos_y: f32::from_le_bytes(buf[28..32].try_into().ok()?),
            pos_z: f32::from_le_bytes(buf[32..36].try_into().ok()?),
            heading_rad: f32::from_le_bytes(buf[36..40].try_into().ok()?),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_packet_roundtrip() {
        let pkt = CommandPacket {
            seq: 42,
            flags: cmd_flags::ACTIVE
                | cmd_flags::TRAINER_OK
                | cmd_flags::STERZO_OK
                | cmd_flags::NATIVE_STEER
                | cmd_flags::AUTO_NATIVE_AI
                | cmd_flags::IMPERIAL_UNITS,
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
        };
        let bytes = pkt.to_bytes();
        assert_eq!(bytes.len(), 56);
        assert_eq!(CommandPacket::SIZE, 56);
        assert_eq!(CommandPacket::from_bytes(&bytes), Some(pkt));
    }

    #[test]
    fn telemetry_packet_roundtrip() {
        let flags = tel_flags::ON_BIKE
            | tel_flags::OVERRIDE_ON
            | tel_flags::AUTOPILOT_ON
            | tel_flags::HUD_ON
            | tel_flags::encode_bike_idx(2);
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
        let bytes = pkt.to_bytes();
        assert_eq!(bytes.len(), 40);
        let decoded = CommandPacket::from_bytes(&bytes);
        assert!(decoded.is_none());
        let decoded_tel = TelemetryPacket::from_bytes(&bytes).expect("telemetry decode");
        assert_eq!(decoded_tel, pkt);
        assert_eq!(tel_flags::decode_bike_idx(decoded_tel.flags), 2);
        assert!((decoded_tel.flags & tel_flags::OVERRIDE_ON) != 0);
        assert!((decoded_tel.flags & tel_flags::AUTOPILOT_ON) != 0);
        assert!((decoded_tel.flags & tel_flags::HUD_ON) != 0);
    }

    #[test]
    fn bike_idx_encoding_clamps() {
        for idx in 0..BIKE_MODELS.len() {
            let encoded = tel_flags::encode_bike_idx(idx);
            assert_eq!(tel_flags::decode_bike_idx(encoded), idx);
        }
        assert_eq!(
            tel_flags::decode_bike_idx(tel_flags::encode_bike_idx(99)),
            BIKE_MODELS.len() - 1
        );
        assert_eq!(
            tel_flags::decode_bike_idx(0x0F00),
            BIKE_MODELS.len() - 1
        );
    }

    #[test]
    fn rejects_bad_magic_version_and_truncated() {
        let mut bytes = CommandPacket::default().to_bytes();
        assert!(CommandPacket::from_bytes(&bytes[..20]).is_none());

        bytes[0] = 0xFF;
        assert!(CommandPacket::from_bytes(&bytes).is_none());

        let mut bytes = TelemetryPacket::default().to_bytes();
        bytes[4] = 99;
        assert!(TelemetryPacket::from_bytes(&bytes).is_none());
    }
}
