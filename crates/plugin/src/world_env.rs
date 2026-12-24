//! Live GTA VI (`1.0.2.1`) world environment readers: signed headwind and surface material `Crr`.
//!
//! All direct game memory reads are SEH-safe (`sys::memRead`) and gated behind verified
//! `1.0.2.1` (PE timestamp `1794606036`) instruction signatures plus bounds validation.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gtbikevi_protocol::surface;
use vicehook::natives::{ENTITY, MISC, PATHFIND};
use vicehook::{sys, Entity, Vector3};

pub const NATIVE_GET_GROUND_Z_AND_MATERIAL: u64 = 0x004F_7197_441A_49C1;
pub const GROUND_INCLUDE_WORLD_AND_WATER: u64 = 0x91; // bit 0 (world/map), bit 4 (props/bridges), bit 7 (water)
pub const GROUND_EXCLUDE_NONE: u64 = 0;

// Verified 1.0.2.1 prologue guard at RVA 0x3E950E0 before reading any raw wind global RVAs.
pub const WIND_SIG_RVA: usize = 0x3E9_50E0;
pub const WIND_SIG_BYTES: [u8; 9] = [0xC5, 0xFA, 0x11, 0x05, 0x28, 0x13, 0xCB, 0x06, 0xC3];
pub const RVA_WIND_DIR_OVERRIDE: usize = 0xAB4_6410;
pub const RVA_WIND_FLAGS: usize = 0x9FE_FFB4;
pub const RVA_WIND_VEC: usize = 0x9FE_FFC0;
pub const RVA_WIND_SCALE: usize = 0x9FE_FFCC;
pub const RVA_WIND_PTR: usize = 0x9E4_4F08;
pub const WIND_PTR_OFF_A: usize = 0x170;
pub const WIND_PTR_OFF_B: usize = 0x180;

// Verified 1.0.2.1 code guard at RVA 0x3EB1CAB before reading phMaterialMgr at RVA 0xA9B33C0.
// 48 8B 05 0E 17 B0 06  mov rax, [rip+0x06B0170E]  ; 0x3EB1CAB + 7 + 0x06B0170E = 0xA9B33C0
// 48 8B BC ...           mov rdi, [rsp+0x110]
pub const MAT_MGR_SIG_RVA: usize = 0x3EB_1CAB;
pub const MAT_MGR_SIG_BYTES: [u8; 10] = [
    0x48, 0x8B, 0x05, 0x0E, 0x17, 0xB0, 0x06, 0x48, 0x8B, 0xBC,
];
pub const RVA_PH_MATERIAL_MGR: usize = 0xA9B_33C0;
const MAT_MGR_OFF_COUNT: usize = 0x18;
const MAT_MGR_OFF_STRIDE: usize = 0x1C;
const MAT_MGR_OFF_ARRAY: usize = 0x20;
const MAT_ENTRY_OFF_NAME_PTR: usize = 0x18;
const MAT_MAX_COUNT: u32 = 2048;
const MAT_MIN_STRIDE: u32 = 0x20;
const MAT_MAX_STRIDE: u32 = 0x400;
const MAT_MAX_NAME_LEN: usize = 64;

pub const MAX_HEADWIND_MPS: f32 = 30.0;
pub const SURFACE_SAMPLE_INTERVAL: Duration = Duration::from_millis(250); // 4 Hz
pub const SURFACE_HYSTERESIS_COUNT: u8 = 2; // 2 consecutive readings (~0.5 s)
const MAT_RETRY_INTERVAL: Duration = Duration::from_secs(5);

#[repr(C, align(16))]
struct AlignedF32x4([f32; 4]);

#[repr(C, align(16))]
struct AlignedU32x4([u32; 4]);

/// Case-insensitive Jenkins one-at-a-time hash matching RAGE material names.
pub const fn joaat(s: &str) -> u32 {
    let bytes = s.as_bytes();
    let mut hash = 0u32;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i].to_ascii_lowercase();
        hash = hash.wrapping_add(b as u32);
        hash = hash.wrapping_add(hash << 10);
        hash ^= hash >> 6;
        i += 1;
    }
    hash = hash.wrapping_add(hash << 3);
    hash ^= hash >> 11;
    hash = hash.wrapping_add(hash << 15);
    hash
}

/// Compute signed headwind in m/s from RAGE world wind velocity `(wx, wy)` and bike forward `(fx, fy)`.
///
/// Positive = headwind opposing forward motion; negative = tailwind assisting forward motion.
/// Normalizes `(fx, fy)` horizontally so steep climbs don't attenuate headwind.
pub fn compute_headwind_mps(wind_vec: (f32, f32), fwd: (f32, f32)) -> f32 {
    let (wx, wy) = wind_vec;
    let (fx, fy) = fwd;
    if !wx.is_finite() || !wy.is_finite() || !fx.is_finite() || !fy.is_finite() {
        return 0.0;
    }
    let horiz = fx.hypot(fy);
    if !horiz.is_finite() || horiz < 1e-4 {
        return 0.0;
    }
    let fx_u = fx / horiz;
    let fy_u = fy / horiz;
    let hw = -(wx * fx_u + wy * fy_u);
    if hw.is_finite() {
        hw.clamp(-MAX_HEADWIND_MPS, MAX_HEADWIND_MPS)
    } else {
        0.0
    }
}

/// Pure tier hysteresis state machine so single-frame curbs/lines do not chatter `Crr`.
#[derive(Debug, Clone, Copy)]
pub struct SurfaceHysteresis {
    active_tier: u8,
    pending: Option<(u8, u8)>,
}

impl Default for SurfaceHysteresis {
    fn default() -> Self {
        Self::new()
    }
}

impl SurfaceHysteresis {
    pub fn new() -> Self {
        Self {
            active_tier: surface::TARMAC,
            pending: None,
        }
    }

    pub fn active_tier(&self) -> u8 {
        self.active_tier
    }

    pub fn reset(&mut self) {
        self.active_tier = surface::TARMAC;
        self.pending = None;
    }

    pub fn observe(&mut self, candidate_tier: u8) -> u8 {
        let candidate = candidate_tier.min(surface::SAND);
        if candidate == self.active_tier {
            self.pending = None;
            return self.active_tier;
        }
        match self.pending {
            Some((tier, count)) if tier == candidate => {
                let next = count.saturating_add(1);
                if next >= SURFACE_HYSTERESIS_COUNT {
                    self.active_tier = candidate;
                    self.pending = None;
                } else {
                    self.pending = Some((candidate, next));
                }
            }
            _ => {
                self.pending = Some((candidate, 1));
            }
        }
        self.active_tier
    }
}

pub fn select_surface_tier(ground_ok: bool, mat_tier: Option<u8>, on_road: bool) -> u8 {
    if ground_ok {
        if let Some(tier) = mat_tier {
            return tier;
        }
    }
    if on_road {
        surface::TARMAC
    } else {
        surface::GRASS
    }
}

pub struct WorldEnv {
    ground_native_ok: Option<bool>,
    wind_sig_ok: Option<bool>,
    mat_mgr_sig_ok: Option<bool>,
    mat_load_attempted_at: Option<Instant>,
    materials: HashMap<u32, (u8, String)>,
    hysteresis: SurfaceHysteresis,
    last_sample_at: Option<Instant>,
}

impl Default for WorldEnv {
    fn default() -> Self {
        Self::new()
    }
}

impl WorldEnv {
    pub fn new() -> Self {
        Self {
            ground_native_ok: None,
            wind_sig_ok: None,
            mat_mgr_sig_ok: None,
            mat_load_attempted_at: None,
            materials: HashMap::new(),
            hysteresis: SurfaceHysteresis::new(),
            last_sample_at: None,
        }
    }

    pub fn active_tier(&self) -> u8 {
        self.hysteresis.active_tier()
    }

    pub fn ground_native_ok(&mut self) -> bool {
        *self
            .ground_native_ok
            .get_or_insert_with(|| unsafe { sys::nativeExists(NATIVE_GET_GROUND_Z_AND_MATERIAL) != 0 })
    }

    pub fn wind_sig_ok(&mut self) -> bool {
        *self.wind_sig_ok.get_or_insert_with(check_wind_sig)
    }

    /// Lazily load GTA VI's `phMaterialMgr` hash -> `(tier, ASCII name)` table once per session.
    pub fn ensure_materials_loaded(&mut self, now: Instant) {
        if !self.materials.is_empty() {
            return;
        }
        let sig_ok = *self.mat_mgr_sig_ok.get_or_insert_with(check_mat_mgr_sig);
        if !sig_ok {
            return;
        }
        if let Some(prev) = self.mat_load_attempted_at {
            if now.duration_since(prev) < MAT_RETRY_INTERVAL {
                return;
            }
        }
        self.mat_load_attempted_at = Some(now);
        if let Some(loaded) = load_material_map() {
            let count = loaded.len();
            self.materials = loaded;
            vicehook::log(&format!(
                "GTBikeVI: loaded {count} GTA VI surface materials from phMaterialMgr"
            ));
        }
    }

    pub fn lookup_material(&self, mat_hash: u32) -> Option<(u8, &str)> {
        self.materials
            .get(&mat_hash)
            .map(|(tier, name)| (*tier, name.as_str()))
    }

    /// Read live signed headwind in m/s relative to `fwd` (`(fx, fy)`).
    /// Falls back to scalar `MISC::GET_WIND_SPEED()` when signature mismatches or memory read fails.
    pub fn sample_headwind_mps(&mut self, fwd: (f32, f32)) -> f32 {
        if self.wind_sig_ok() {
            if let Some((vec, _ovr)) = read_live_wind_vec() {
                return compute_headwind_mps(vec, fwd);
            }
        }
        let scalar = MISC::GET_WIND_SPEED();
        if scalar.is_finite() {
            scalar.clamp(-MAX_HEADWIND_MPS, MAX_HEADWIND_MPS)
        } else {
            0.0
        }
    }

    /// Sample surface material under the bike at 4 Hz with 2-reading hysteresis.
    pub fn tick_surface(&mut self, now: Instant, veh: Entity, on_bike: bool) {
        if !on_bike {
            self.hysteresis.reset();
            self.last_sample_at = None;
            return;
        }
        let due = self
            .last_sample_at
            .is_none_or(|prev| now.duration_since(prev) >= SURFACE_SAMPLE_INTERVAL);
        if !due {
            return;
        }
        self.last_sample_at = Some(now);
        self.ensure_materials_loaded(now);

        let pos = ENTITY::GET_ENTITY_COORDS(veh, false);
        let (ground_ok, _gz, mat_hash, _sflags) = if self.ground_native_ok() {
            query_ground_z_and_material(pos)
        } else {
            (false, 0.0, 0, 0)
        };
        let mat_tier = if ground_ok {
            self.lookup_material(mat_hash).map(|(tier, _)| tier)
        } else {
            None
        };
        let on_road = if ground_ok && mat_tier.is_some() {
            false
        } else {
            PATHFIND::IS_POINT_ON_ROAD(pos, veh)
        };
        let candidate = select_surface_tier(ground_ok, mat_tier, on_road);
        self.hysteresis.observe(candidate);
    }
}

/// Disassembly-verified 7-slot call to `MISC::_GET_GROUND_Z_AND_MATERIAL_FOR_3D_COORD` (`0x004F7197441A49C1`).
/// Do NOT call `vicehook::natives::MISC::_GET_GROUND_Z_AND_MATERIAL_FOR_3D_COORD` — its wrapper has wrong arg types.
pub fn query_ground_z_and_material(pos: Vector3) -> (bool, f32, u32, u32) {
    let mut out_gz = AlignedF32x4([0.0; 4]);
    let mut out_mat = AlignedU32x4([0; 4]);
    let mut out_sflags = AlignedU32x4([0; 4]);

    let ok = unsafe {
        sys::nativeInit(NATIVE_GET_GROUND_Z_AND_MATERIAL);
        // Slot 0..2 (rax+0x00..0x10): Vector3 (x, y, z + 1.0, pad 0)
        sys::nativePush64((pos.x.to_bits() as u64) | ((pos.y.to_bits() as u64) << 32));
        sys::nativePush64((pos.z + 1.0).to_bits() as u64);
        // Slot 2 (rax+0x10): i32 include_flags (bit 0 = map/world, bit 4 = props, bit 7 = water)
        sys::nativePush64(GROUND_INCLUDE_WORLD_AND_WATER);
        // Slot 3 (rax+0x18): i32 exclude_flags
        sys::nativePush64(GROUND_EXCLUDE_NONE);
        // Slot 4 (rax+0x20): *mut f32 out_ground_z
        sys::nativePush64((&mut out_gz.0[0] as *mut f32) as u64);
        // Slot 5 (rax+0x28): *mut u32 out_material_hash
        sys::nativePush64((&mut out_mat.0[0] as *mut u32) as u64);
        // Slot 6 (rax+0x30): *mut u32 out_surface_flags
        sys::nativePush64((&mut out_sflags.0[0] as *mut u32) as u64);
        let ret = sys::nativeCall();
        !ret.is_null() && (*ret & 0xFF) != 0
    };
    (ok, out_gz.0[0], out_mat.0[0], out_sflags.0[0])
}

fn mem_read_bytes<const N: usize>(addr: usize) -> Option<[u8; N]> {
    if addr == 0 {
        return None;
    }
    let mut buf = [0u8; N];
    let ok = unsafe {
        sys::memRead(
            addr as *const core::ffi::c_void,
            buf.as_mut_ptr().cast(),
            N,
        ) != 0
    };
    ok.then_some(buf)
}

fn mem_read_f32(addr: usize) -> Option<f32> {
    mem_read_bytes::<4>(addr).map(f32::from_le_bytes)
}

fn mem_read_u32(addr: usize) -> Option<u32> {
    mem_read_bytes::<4>(addr).map(u32::from_le_bytes)
}

fn mem_read_usize(addr: usize) -> Option<usize> {
    mem_read_bytes::<8>(addr).map(|b| u64::from_le_bytes(b) as usize)
}

fn mem_read_f32x4(addr: usize) -> Option<[f32; 4]> {
    let b = mem_read_bytes::<16>(addr)?;
    Some([
        f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        f32::from_le_bytes([b[4], b[5], b[6], b[7]]),
        f32::from_le_bytes([b[8], b[9], b[10], b[11]]),
        f32::from_le_bytes([b[12], b[13], b[14], b[15]]),
    ])
}

fn mem_read_cstr_ascii(addr: usize) -> Option<String> {
    if addr == 0 {
        return None;
    }
    let mut bytes = Vec::with_capacity(32);
    if let Some(buf) = mem_read_bytes::<MAT_MAX_NAME_LEN>(addr) {
        for b in buf {
            if b == 0 {
                break;
            }
            bytes.push(b);
        }
    } else {
        // Fallback near page boundary: read 1 byte at a time up to MAT_MAX_NAME_LEN.
        for i in 0..MAT_MAX_NAME_LEN {
            let [b] = mem_read_bytes::<1>(addr.checked_add(i)?)?;
            if b == 0 {
                break;
            }
            bytes.push(b);
        }
    }
    if bytes.is_empty() || !bytes.iter().all(|b| b.is_ascii_graphic() || *b == b' ') {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// Verifies the exact 9-byte signature at `RVA 0x3E950E0` before reading any wind global RVAs.
pub fn check_wind_sig() -> bool {
    let base = unsafe { sys::getGameBase() } as usize;
    if base == 0 {
        return false;
    }
    mem_read_bytes::<9>(base + WIND_SIG_RVA).is_some_and(|sig| sig == WIND_SIG_BYTES)
}

/// Verifies the exact 10-byte signature at `RVA 0x3EB1CAB` before reading `phMaterialMgr`.
pub fn check_mat_mgr_sig() -> bool {
    let base = unsafe { sys::getGameBase() } as usize;
    if base == 0 {
        return false;
    }
    mem_read_bytes::<10>(base + MAT_MGR_SIG_RVA).is_some_and(|sig| sig == MAT_MGR_SIG_BYTES)
}

/// Reads the live world wind vector `(wx, wy)` in m/s and override direction (radians).
pub fn read_live_wind_vec() -> Option<((f32, f32), f32)> {
    let base = unsafe { sys::getGameBase() } as usize;
    if base == 0 {
        return None;
    }
    let ovr = mem_read_f32(base + RVA_WIND_DIR_OVERRIDE).unwrap_or(0.0);
    let flags = mem_read_u32(base + RVA_WIND_FLAGS)?;
    let vec = if (flags & (1 << 7)) != 0 {
        let scale = mem_read_f32(base + RVA_WIND_SCALE)?;
        let v = mem_read_f32x4(base + RVA_WIND_VEC)?;
        (v[0] * scale, v[1] * scale)
    } else {
        let ptr = mem_read_usize(base + RVA_WIND_PTR)?;
        if ptr == 0 {
            (0.0, 0.0)
        } else {
            let a = mem_read_f32x4(ptr + WIND_PTR_OFF_A)?;
            let b = mem_read_f32x4(ptr + WIND_PTR_OFF_B)?;
            (a[0] + b[0], a[1] + b[1])
        }
    };
    if !vec.0.is_finite() || !vec.1.is_finite() {
        return None;
    }
    Some((vec, ovr))
}

fn load_material_map() -> Option<HashMap<u32, (u8, String)>> {
    let base = unsafe { sys::getGameBase() } as usize;
    if base == 0 {
        return None;
    }
    let mgr = mem_read_usize(base + RVA_PH_MATERIAL_MGR)?;
    if mgr == 0 {
        return None;
    }
    let count = mem_read_u32(mgr + MAT_MGR_OFF_COUNT)?;
    let stride = mem_read_u32(mgr + MAT_MGR_OFF_STRIDE)?;
    let arr = mem_read_usize(mgr + MAT_MGR_OFF_ARRAY)?;
    if !(1..=MAT_MAX_COUNT).contains(&count)
        || !(MAT_MIN_STRIDE..=MAT_MAX_STRIDE).contains(&stride)
        || arr == 0
    {
        return None;
    }

    let mut map = HashMap::with_capacity(count as usize);
    for i in 0..count as usize {
        let Some(entry) = i
            .checked_mul(stride as usize)
            .and_then(|off| arr.checked_add(off))
        else {
            break;
        };
        let Some(name_ptr) = mem_read_usize(entry + MAT_ENTRY_OFF_NAME_PTR) else {
            continue;
        };
        let Some(name) = mem_read_cstr_ascii(name_ptr) else {
            continue;
        };
        let hash = joaat(&name);
        let tier = surface::classify_material_name(&name);
        map.insert(hash, (tier, name));
    }
    (!map.is_empty()).then_some(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headwind_dot_product_sign_and_normalization() {
        // Riding North (0, 1)
        let north = (0.0, 1.0);
        // Wind blowing South (0, -5) opposes rider -> +5 headwind
        assert!((compute_headwind_mps((0.0, -5.0), north) - 5.0).abs() < 1e-4);
        // Wind blowing North (0, +5) assists rider -> -5 tailwind
        assert!((compute_headwind_mps((0.0, 5.0), north) + 5.0).abs() < 1e-4);
        // Pure crosswind East (+5, 0) -> 0
        assert!(compute_headwind_mps((5.0, 0.0), north).abs() < 1e-4);
        // Steep climb (non-unit horizontal forward vector) normalizes properly
        assert!((compute_headwind_mps((0.0, -4.0), (0.0, 0.5)) - 4.0).abs() < 1e-4);
        // Clamps to +/-30 m/s
        assert_eq!(compute_headwind_mps((0.0, -100.0), north), 30.0);
        assert_eq!(compute_headwind_mps((0.0, 100.0), north), -30.0);
        // Degenerate / non-finite inputs safely return 0
        assert_eq!(compute_headwind_mps((f32::NAN, 1.0), north), 0.0);
        assert_eq!(compute_headwind_mps((1.0, 0.0), (0.0, 0.0)), 0.0);
    }

    #[test]
    fn surface_hysteresis_requires_consecutive_readings() {
        let mut h = SurfaceHysteresis::new();
        assert_eq!(h.active_tier(), surface::TARMAC);

        // Single sand reading (e.g., painted line / brief blip) does not switch.
        assert_eq!(h.observe(surface::SAND), surface::TARMAC);
        // Second consecutive sand reading switches.
        assert_eq!(h.observe(surface::SAND), surface::SAND);

        // Flickering between gravel and grass never switches.
        assert_eq!(h.observe(surface::GRAVEL), surface::SAND);
        assert_eq!(h.observe(surface::GRASS), surface::SAND);
        assert_eq!(h.observe(surface::GRAVEL), surface::SAND);
        assert_eq!(h.observe(surface::GRAVEL), surface::GRAVEL);

        // Reset returns to tarmac default.
        h.reset();
        assert_eq!(h.active_tier(), surface::TARMAC);
    }

    #[test]
    fn surface_fallback_uses_is_point_on_road() {
        assert_eq!(
            select_surface_tier(true, Some(surface::SAND), true),
            surface::SAND
        );
        assert_eq!(select_surface_tier(true, None, true), surface::TARMAC);
        assert_eq!(select_surface_tier(true, None, false), surface::GRASS);
        assert_eq!(
            select_surface_tier(false, Some(surface::SAND), false),
            surface::GRASS
        );
        assert_eq!(select_surface_tier(false, None, true), surface::TARMAC);
    }

    #[test]
    fn signature_constants_and_joaat_match_expected() {
        assert_eq!(WIND_SIG_BYTES.len(), 9);
        assert_eq!(MAT_MGR_SIG_BYTES.len(), 10);
        assert_eq!(joaat("DEFAULT"), 0xE4DF_46D5);
        assert_eq!(joaat("HEAD"), joaat("head"));
    }
}
