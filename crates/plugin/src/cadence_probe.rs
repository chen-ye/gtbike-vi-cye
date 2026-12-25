//! Opt-in, signature-guarded GTA VI (`1.0.2.1`) Bicycle Cadence MoVE Probe.
//!
//! Replaces the ruled-out `SET_PED_MOVE_RATE_OVERRIDE` / `SET_TRANSFORM_RATE_FOR_ANIMATION`
//! no-ops on `,` (`VK_OEM_COMMA`, `0xBC`) with a live diagnostic probe targeting the verified
//! 3-stage ECS Blackboard -> MoVE bicycle pedaling pipeline:
//!
//! 1. Stance writer `0x0127B980` -> `0x009F03F0` (`0x42DA9210` / `veh_control + 0xE8`)
//! 2. Rate runner `0x01221FE0` (vtable `0x065C7310`) -> `0x051DB2E0` -> `0xFD3C3275`
//! 3. MoVE graph reader `0x05268890` -> `0x0042FA70`
//!
//! Modes cycled on `,`:
//! - `Off` (default — zero code patching, zero per-frame work)
//! - `Observe` (4 Hz read-only telemetry on overlay + `ViceHook.log`, zero patching)
//! - `ScriptSlow` (`0.25x` zero-patch direct call to `0x00320C60`)
//! - `ScriptFast` (`1.80x` zero-patch direct call to `0x00320C60`)
//! - `HookSlow` (lazy atomic `E8 rel32` call-site hooks; forces `0xFD3C3275 = 0.25`)
//! - `HookFast` (forces `0xFD3C3275 = 1.80` to test whether MoVE clamps at `1.0`)
//! - `HookCoast` (stance hook substitutes `state = 1` coasting while rolling)
//! - `HookLiveCadence` (maps live trainer `cadence_rpm` to stance + pedal rate)
//!
//! **Hot-reload safety:** Call `restore_on_unload()` from `__gtbikevi_unload` before unloading.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering};
#[cfg(all(windows, not(test)))]
use std::sync::Mutex;
use std::time::{Duration, Instant};

use vicehook::Entity;

use crate::mem::{check_sig, mem_read_bytes, mem_read_f32, mem_read_u32};
#[cfg(all(windows, not(test)))]
use crate::mem::mem_read_usize;

#[cfg(not(test))]
use vicehook::sys;

pub const VK_OEM_COMMA: u32 = 0xBC; // ',' — cycle cadence MoVE probe mode

// --- Verified GTA VI 1.0.2.1 blackboard keys, vtables, and struct offsets ---
pub const BB_KEY_BIKE_PEDAL_RATE: u32 = 0xFD3C_3275; // f32, flags 0x000A
pub const BB_KEY_BIKE_PEDAL_STATE: u32 = 0x42DA_9210; // i32, flags 0x8000
pub const RVA_BIKE_PEDAL_RATE_VTABLE: usize = 0x065C_7310;

pub const VEHICLE_TYPE_BICYCLE: u8 = 8; // at CVehicle + 0xFA
pub const VEH_OFF_TYPE: usize = 0xFA;
pub const ENTITY_OFF_ID: usize = 0x9C; // u32, both CPed and CVehicle
pub const PED_BB_COMP_OFF_BB: usize = 0x40; // CBlackboard* = comp + 0x40
pub const VEH_CTRL_OFF_PEDAL_STATE: usize = 0xE8; // i32
pub const VEH_CTRL_OFF_PEDAL_EFFORT: usize = 0xEC; // f32
pub const VEH_CTRL_OFF_COAST_FLAG: usize = 0xF0; // u8
pub const VEH_CTRL_OFF_PEDAL_ACTIVE: usize = 0xF1; // u8

pub const BIKE_STATE_COAST: i32 = 1;
pub const BIKE_STATE_PEDAL: i32 = 2;
const STATE_OVERRIDE_NONE: i32 = i32::MIN;

pub const SCRIPT_SLOW_RATE: f32 = 0.25;
pub const SCRIPT_FAST_RATE: f32 = 1.80;
pub const HOOK_SLOW_RATE: f32 = 0.25;
pub const HOOK_FAST_RATE: f32 = 1.80;

pub const LIVE_CADENCE_DEADZONE_RPM: f32 = 1.0;
pub const LIVE_CADENCE_REF_RPM: f32 = 75.0;
pub const LIVE_CADENCE_MIN_RATE: f32 = 0.15;
pub const LIVE_CADENCE_MAX_RATE: f32 = 2.2;

const OBSERVE_INTERVAL: Duration = Duration::from_millis(250); // 4 Hz
#[cfg(all(windows, not(test)))]
const UNLOAD_DRAIN_MS: u64 = 20;
#[cfg(all(windows, not(test)))]
const TRAMPOLINE_SIZE: usize = 4096;
#[cfg(all(windows, not(test)))]
const TRAMPOLINE_SCAN_LIMIT: usize = 0x4000_0000; // ±1 GiB (well within ±2 GiB rel32)
#[cfg(all(windows, not(test)))]
const TRAMPOLINE_SCAN_STEP: usize = 0x0001_0000; // 64 KiB allocation granularity
#[cfg(all(windows, not(test)))]
const TRAMPOLINE_SLOT_STRIDE: usize = 16;

// --- Verified 1.0.2.1 RVAs & [UNIQUE] byte signatures ---
pub const RVA_ENTITY_REF: usize = 0x0526_E340;
pub const SIG_ENTITY_REF: [u8; 24] = [
    0x56, 0x48, 0x83, 0xEC, 0x20, 0xE8, 0x86, 0x8F, 0x1C, 0xFB, 0x48, 0x85, 0xC0, 0x74, 0x1E, 0x48,
    0x89, 0xC6, 0x48, 0x8B, 0x00, 0xBA, 0x59, 0x16,
];

pub const RVA_VEH_REF: usize = 0x00D3_5050;
pub const SIG_VEH_REF: [u8; 20] = [
    0x56, 0x48, 0x83, 0xEC, 0x20, 0xE8, 0x76, 0x22, 0x70, 0xFF, 0x48, 0x85, 0xC0, 0x74, 0x1E, 0x48,
    0x89, 0xC6, 0x48, 0x8B,
];

pub const RVA_PED_BLACKBOARD: usize = 0x04E6_EA40;
pub const SIG_PED_BLACKBOARD: [u8; 32] = [
    0x89, 0xC8, 0x25, 0x00, 0x00, 0x3E, 0x00, 0x3D, 0x00, 0x00, 0x06, 0x00, 0x75, 0x3A, 0x81, 0xE1,
    0xFF, 0xFF, 0x01, 0x00, 0x0F, 0xAF, 0x0D, 0x71, 0x04, 0xD5, 0x05, 0x48, 0x8B, 0x05, 0x76, 0x04,
];

pub const RVA_VEH_CONTROL: usize = 0x04EC_2D10;
pub const SIG_VEH_CONTROL: [u8; 32] = [
    0x89, 0xC8, 0x25, 0x00, 0x00, 0x3E, 0x00, 0x3D, 0x00, 0x00, 0x04, 0x00, 0x75, 0x3A, 0x81, 0xE1,
    0xFF, 0xFF, 0x01, 0x00, 0x0F, 0xAF, 0x0D, 0xB9, 0xB2, 0xCF, 0x05, 0x48, 0x8B, 0x05, 0xBE, 0xB2,
];

pub const RVA_SIGNAL_SET_WRAPPER: usize = 0x0032_0C60;
pub const SIG_SIGNAL_SET_WRAPPER: [u8; 24] = [
    0x56, 0x48, 0x83, 0xEC, 0x30, 0x89, 0xD6, 0xC5, 0xFA, 0x11, 0x54, 0x24, 0x2C, 0xE8, 0xCE, 0xDD,
    0xB4, 0x04, 0x48, 0x85, 0xC0, 0x74, 0x1C, 0x48,
];

pub const RVA_BB_TRY_GET_FLOAT: usize = 0x0027_F120;
pub const RVA_BB_TRY_GET_FLOAT_SIG: usize = 0x0027_F208;
pub const SIG_BB_TRY_GET_FLOAT: [u8; 24] = [
    0x41, 0x8B, 0x86, 0x70, 0x25, 0x00, 0x00, 0x85, 0xC0, 0x0F, 0x84, 0x00, 0x01, 0x00, 0x00, 0x48,
    0x89, 0xD9, 0x89, 0xDA, 0x49, 0xB8, 0xB1, 0xBF,
];

pub const RVA_BB_TRY_GET_INT: usize = 0x0014_0130;
pub const RVA_BB_TRY_GET_INT_SIG: usize = 0x0014_0218;
pub const SIG_BB_TRY_GET_INT: [u8; 24] = [
    0x41, 0x8B, 0x86, 0x70, 0x25, 0x00, 0x00, 0x85, 0xC0, 0x0F, 0x84, 0xFC, 0x00, 0x00, 0x00, 0x48,
    0x89, 0xD9, 0x89, 0xDA, 0x49, 0xB8, 0xB1, 0xBF,
];

pub const RVA_SIGNAL_FLUSH: usize = 0x051D_B2E0;
pub const SIG_SIGNAL_FLUSH: [u8; 28] = [
    0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x28, 0x8B, 0x41, 0x0C, 0x48, 0x85, 0xC0, 0x74,
    0x42, 0x48, 0x8B, 0x79, 0x10, 0x48, 0x6B, 0xD8, 0x38, 0x48, 0x89, 0xD6,
];

pub const RVA_SIGNAL_RUNNER_FLUSH_SIG: usize = 0x051D_B228;
pub const SIGNAL_RUNNER_FLUSH_CALL_OFF: usize = 0x12;
pub const RVA_SIGNAL_RUNNER_FLUSH_CALL: usize =
    RVA_SIGNAL_RUNNER_FLUSH_SIG + SIGNAL_RUNNER_FLUSH_CALL_OFF; // 0x051D_B23A (disp_mod8 = 3)
pub const SIG_SIGNAL_RUNNER_FLUSH: [u8; 24] = [
    0x48, 0x8B, 0x03, 0x48, 0x8B, 0x40, 0x28, 0x48, 0x39, 0xE8, 0x75, 0x16, 0x48, 0x89, 0xD9, 0x48,
    0x89, 0xF2, 0xE8, 0xA1, 0x00, 0x00, 0x00, 0x49,
];

pub const RVA_BIKE_PEDAL_CTOR_SIG: usize = 0x01B7_5D54;
pub const SIG_BIKE_PEDAL_CTOR: [u8; 36] = [
    0x4C, 0x89, 0x41, 0x18, 0x4C, 0x8D, 0x05, 0xB1, 0x15, 0xA5, 0x04, 0x48, 0x89, 0x51, 0x20, 0x48,
    0x89, 0xF1, 0xBA, 0x75, 0x32, 0x3C, 0xFD, 0x4C, 0x89, 0x06, 0x49, 0x89, 0xC0, 0xC7, 0x46, 0x28,
    0x00, 0x00, 0x80, 0x3F,
];

pub const RVA_BIKE_STATE_SET: usize = 0x009F_03F0;
pub const SIG_BIKE_STATE_SET: [u8; 28] = [
    0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30, 0x48, 0x89, 0xCB, 0x89, 0xD1, 0x44, 0x89, 0xC6, 0xE8,
    0x0C, 0x29, 0x4D, 0x04, 0x48, 0x85, 0xC0, 0x74, 0x4B, 0x48, 0x89, 0xC7,
];

pub const RVA_BIKE_STATE_CALLSITE_SIG: usize = 0x0127_BFD4;
pub const BIKE_STATE_CALL_OFF: usize = 0x0F;
pub const RVA_BIKE_STATE_CALL: usize = RVA_BIKE_STATE_CALLSITE_SIG + BIKE_STATE_CALL_OFF; // 0x0127_BFE3 (disp_mod8 = 4)
pub const SIG_BIKE_STATE_CALLSITE: [u8; 24] = [
    0x45, 0x89, 0xE0, 0x0F, 0x92, 0xC3, 0x8B, 0x91, 0x9C, 0x00, 0x00, 0x00, 0x48, 0x89, 0xE9, 0xE8,
    0x08, 0x44, 0x77, 0xFF, 0x08, 0x5C, 0x24, 0x40,
];

type EntityRefFn = unsafe extern "C" fn(*const Entity) -> *mut u8;
type VehRefFn = unsafe extern "C" fn(*const Entity) -> *mut u8;
type PedBlackboardFn = unsafe extern "C" fn(u32) -> *mut u8;
type VehControlFn = unsafe extern "C" fn(u32) -> *mut u8;
type SignalSetWrapperFn = unsafe extern "C" fn(u32, u32, f32);
type BbTryGetFloatFn = unsafe extern "C" fn(*mut u8, u64, *mut f32) -> u8;
type BbTryGetIntFn = unsafe extern "C" fn(*mut u8, u64, *mut i32) -> u8;
#[cfg(all(windows, not(test)))]
type SignalFlushFn = unsafe extern "C" fn(*mut u8, *mut u8);
#[cfg(all(windows, not(test)))]
type BikeStateSetFn = unsafe extern "C" fn(*mut u8, u32, i32);

#[cfg(all(windows, not(test)))]
mod win32 {
    use core::ffi::c_void;

    pub const MEM_COMMIT: u32 = 0x1000;
    pub const MEM_RESERVE: u32 = 0x2000;
    pub const MEM_RELEASE: u32 = 0x8000;
    pub const PAGE_EXECUTE_READWRITE: u32 = 0x40;

    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetModuleHandleA(lp_module_name: *const u8) -> *mut c_void;
        pub fn GetCurrentProcess() -> *mut c_void;
        pub fn VirtualAlloc(
            lp_address: *mut c_void,
            dw_size: usize,
            fl_allocation_type: u32,
            fl_protect: u32,
        ) -> *mut c_void;
        pub fn VirtualFree(lp_address: *mut c_void, dw_size: usize, dw_free_type: u32) -> i32;
        pub fn VirtualProtect(
            lp_address: *mut c_void,
            dw_size: usize,
            fl_new_protect: u32,
            lpfl_old_protect: *mut u32,
        ) -> i32;
        pub fn FlushInstructionCache(
            h_process: *mut c_void,
            lp_base_address: *const c_void,
            dw_size: usize,
        ) -> i32;
    }
}

// --- Lock-free detour shared state ---
#[cfg(all(windows, not(test)))]
static HOOK_GAME_BASE: AtomicUsize = AtomicUsize::new(0);
static PLAYER_PED_ID: AtomicU32 = AtomicU32::new(0);
static PLAYER_VEH_ID: AtomicU32 = AtomicU32::new(0);
static PLAYER_BB_PTR: AtomicUsize = AtomicUsize::new(0);
static PLAYER_BB_COMP_PTR: AtomicUsize = AtomicUsize::new(0);
/// `0` means no rate override; otherwise `f32::to_bits()`.
static ACTIVE_RATE_BITS: AtomicU32 = AtomicU32::new(0);
/// `STATE_OVERRIDE_NONE` (`i32::MIN`) means no stance override.
static STATE_OVERRIDE: AtomicI32 = AtomicI32::new(STATE_OVERRIDE_NONE);

static FLUSH_HIT_COUNT: AtomicU64 = AtomicU64::new(0);
static LAST_FLUSH_CTX: AtomicUsize = AtomicUsize::new(0);
static LAST_FLUSH_CTX_MATCH: AtomicBool = AtomicBool::new(false);
static STATE_HIT_COUNT: AtomicU64 = AtomicU64::new(0);
static LAST_ORIG_STATE: AtomicI32 = AtomicI32::new(-1);
static LAST_APPLIED_STATE: AtomicI32 = AtomicI32::new(-1);

#[cfg(all(windows, not(test)))]
static HOOK_STATE: Mutex<Option<InstalledHooks>> = Mutex::new(None);

#[cfg(all(windows, not(test)))]
#[derive(Clone, Copy, Debug)]
struct PatchedCallsite {
    call_addr: usize,
    qword_addr: usize,
    orig_qword: u64,
    patched_qword: u64,
}

#[cfg(all(windows, not(test)))]
#[derive(Clone, Copy, Debug)]
struct InstalledHooks {
    trampoline: usize,
    flush_site: PatchedCallsite,
    state_site: PatchedCallsite,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CadenceProbeMode {
    Off,
    Observe,
    ScriptSlow,
    ScriptFast,
    HookSlow,
    HookFast,
    HookCoast,
    HookLiveCadence,
}

impl CadenceProbeMode {
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Observe,
            Self::Observe => Self::ScriptSlow,
            Self::ScriptSlow => Self::ScriptFast,
            Self::ScriptFast => Self::HookSlow,
            Self::HookSlow => Self::HookFast,
            Self::HookFast => Self::HookCoast,
            Self::HookCoast => Self::HookLiveCadence,
            Self::HookLiveCadence => Self::Off,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "OFF",
            Self::Observe => "OBSERVE",
            Self::ScriptSlow => "SCRIPT 0.25x",
            Self::ScriptFast => "SCRIPT 1.80x",
            Self::HookSlow => "HOOK 0.25x",
            Self::HookFast => "HOOK 1.80x",
            Self::HookCoast => "HOOK COAST",
            Self::HookLiveCadence => "HOOK LIVE RPM",
        }
    }

    pub fn needs_hooks(self) -> bool {
        matches!(
            self,
            Self::HookSlow | Self::HookFast | Self::HookCoast | Self::HookLiveCadence
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LiveCadenceOverride {
    pub state: i32,
    pub rate: Option<f32>,
}

/// Map live trainer cadence RPM to GTA VI bicycle stance state and pedal-rate multiplier.
pub fn compute_live_cadence_override(rpm: f32) -> LiveCadenceOverride {
    if !rpm.is_finite() || rpm <= LIVE_CADENCE_DEADZONE_RPM {
        LiveCadenceOverride {
            state: BIKE_STATE_COAST,
            rate: None,
        }
    } else {
        LiveCadenceOverride {
            state: BIKE_STATE_PEDAL,
            rate: Some((rpm / LIVE_CADENCE_REF_RPM).clamp(LIVE_CADENCE_MIN_RATE, LIVE_CADENCE_MAX_RATE)),
        }
    }
}

/// Computed 8-byte aligned atomic patch for an `E8 rel32` call instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallsitePatch {
    pub qword_addr: usize,
    pub disp_mod8: usize,
    pub orig_qword: u64,
    pub patched_qword: u64,
    pub orig_rel32: i32,
    pub new_rel32: i32,
}

/// Compute the 8-byte aligned qword patch replacing an `E8 rel32` displacement atomically.
///
/// Fails if `(call_addr + 1) & 7 > 4` (displacement crosses an 8-byte boundary), if the
/// instruction opcode inside the same qword is not `0xE8`, or if `stub_addr` is out of
/// signed 32-bit relative jump range from `call_addr + 5`.
pub fn compute_callsite_patch(
    call_addr: usize,
    orig_qword: u64,
    stub_addr: usize,
) -> Result<CallsitePatch, &'static str> {
    let disp_addr = call_addr.checked_add(1).ok_or("call_addr overflow")?;
    let disp_mod8 = disp_addr & 7;
    if disp_mod8 > 4 {
        return Err("E8 rel32 displacement crosses 8-byte alignment boundary");
    }
    let qword_addr = disp_addr & !7;
    let mut bytes = orig_qword.to_le_bytes();
    if disp_mod8 >= 1 && bytes[disp_mod8 - 1] != 0xE8 {
        return Err("instruction at call_addr is not E8 rel32");
    }
    let orig_rel32 = i32::from_le_bytes([
        bytes[disp_mod8],
        bytes[disp_mod8 + 1],
        bytes[disp_mod8 + 2],
        bytes[disp_mod8 + 3],
    ]);
    let next_rip = call_addr.checked_add(5).ok_or("next_rip overflow")?;
    let rel = (stub_addr as i128) - (next_rip as i128);
    let new_rel32 = i32::try_from(rel).map_err(|_| "trampoline stub out of rel32 range")?;
    bytes[disp_mod8..disp_mod8 + 4].copy_from_slice(&new_rel32.to_le_bytes());
    let patched_qword = u64::from_le_bytes(bytes);
    Ok(CallsitePatch {
        qword_addr,
        disp_mod8,
        orig_qword,
        patched_qword,
        orig_rel32,
        new_rel32,
    })
}

/// Encode a 14-byte x64 absolute indirect jump stub: `FF 25 00 00 00 00 <u64 target_fn>`.
pub fn encode_abs_jmp_stub(target_fn: usize) -> [u8; 14] {
    let mut stub = [0u8; 14];
    stub[0..6].copy_from_slice(&[0xFF, 0x25, 0x00, 0x00, 0x00, 0x00]);
    stub[6..14].copy_from_slice(&(target_fn as u64).to_le_bytes());
    stub
}

/// Verify that `orig_rel32` at `call_addr` jumps to `expected_target`.
pub fn verify_call_target(call_addr: usize, orig_rel32: i32, expected_target: usize) -> bool {
    let Some(next_rip) = call_addr.checked_add(5) else {
        return false;
    };
    let target = (next_rip as i128) + (orig_rel32 as i128);
    target == expected_target as i128
}

fn verify_all_signatures(base: usize) -> Result<(), &'static str> {
    if base == 0 {
        return Err("game base is 0");
    }
    let checks: [(&'static str, bool); 12] = [
        ("entity_ref", check_sig(base, RVA_ENTITY_REF, &SIG_ENTITY_REF)),
        ("veh_ref", check_sig(base, RVA_VEH_REF, &SIG_VEH_REF)),
        ("ped_blackboard", check_sig(base, RVA_PED_BLACKBOARD, &SIG_PED_BLACKBOARD)),
        ("veh_control", check_sig(base, RVA_VEH_CONTROL, &SIG_VEH_CONTROL)),
        (
            "signal_set_wrapper",
            check_sig(base, RVA_SIGNAL_SET_WRAPPER, &SIG_SIGNAL_SET_WRAPPER),
        ),
        (
            "bb_try_get_float",
            check_sig(base, RVA_BB_TRY_GET_FLOAT_SIG, &SIG_BB_TRY_GET_FLOAT),
        ),
        (
            "bb_try_get_int",
            check_sig(base, RVA_BB_TRY_GET_INT_SIG, &SIG_BB_TRY_GET_INT),
        ),
        ("signal_flush", check_sig(base, RVA_SIGNAL_FLUSH, &SIG_SIGNAL_FLUSH)),
        (
            "signal_runner_flush",
            check_sig(base, RVA_SIGNAL_RUNNER_FLUSH_SIG, &SIG_SIGNAL_RUNNER_FLUSH),
        ),
        (
            "bike_pedal_ctor",
            check_sig(base, RVA_BIKE_PEDAL_CTOR_SIG, &SIG_BIKE_PEDAL_CTOR),
        ),
        ("bike_state_set", check_sig(base, RVA_BIKE_STATE_SET, &SIG_BIKE_STATE_SET)),
        (
            "bike_state_callsite",
            check_sig(base, RVA_BIKE_STATE_CALLSITE_SIG, &SIG_BIKE_STATE_CALLSITE),
        ),
    ];
    for (name, ok) in checks {
        if !ok {
            return Err(name);
        }
    }
    Ok(())
}

fn game_image_base() -> usize {
    #[cfg(all(windows, not(test)))]
    {
        // Prefer ViceHook's mapped game image base (safe even when VODKA hosts the game);
        // fall back to GetModuleHandleA(null) if ViceHook returns 0.
        let vh_base = unsafe { sys::getGameBase() } as usize;
        if vh_base != 0 {
            return vh_base;
        }
        unsafe { win32::GetModuleHandleA(core::ptr::null()) as usize }
    }
    #[cfg(any(not(windows), test))]
    {
        0
    }
}

fn clear_override_atomics() {
    ACTIVE_RATE_BITS.store(0, Ordering::Release);
    STATE_OVERRIDE.store(STATE_OVERRIDE_NONE, Ordering::Release);
    PLAYER_PED_ID.store(0, Ordering::Release);
    PLAYER_VEH_ID.store(0, Ordering::Release);
    PLAYER_BB_PTR.store(0, Ordering::Release);
    PLAYER_BB_COMP_PTR.store(0, Ordering::Release);
}

#[cfg(all(windows, not(test)))]
unsafe extern "C" fn detour_signal_flush(runner: *mut u8, ctx: *mut u8) {
    let base = HOOK_GAME_BASE.load(Ordering::Acquire);
    if base == 0 {
        return;
    }
    let orig: SignalFlushFn = core::mem::transmute(base + RVA_SIGNAL_FLUSH);
    orig(runner, ctx);

    let rate_bits = ACTIVE_RATE_BITS.load(Ordering::Acquire);
    if rate_bits == 0 || runner.is_null() {
        return;
    }
    let ped_id = PLAYER_PED_ID.load(Ordering::Acquire);
    if ped_id == 0 {
        return;
    }
    let Some(vtable) = mem_read_usize(runner as usize) else {
        return;
    };
    if vtable != base + RVA_BIKE_PEDAL_RATE_VTABLE {
        return;
    }
    let ctx_addr = ctx as usize;
    let player_bb = PLAYER_BB_PTR.load(Ordering::Acquire);
    let player_bb_comp = PLAYER_BB_COMP_PTR.load(Ordering::Acquire);
    let ctx_matches =
        ctx_addr != 0 && (ctx_addr == player_bb || ctx_addr == player_bb_comp);
    FLUSH_HIT_COUNT.fetch_add(1, Ordering::Relaxed);
    LAST_FLUSH_CTX.store(ctx_addr, Ordering::Relaxed);
    LAST_FLUSH_CTX_MATCH.store(ctx_matches, Ordering::Relaxed);

    let rate = f32::from_bits(rate_bits);
    let setter: SignalSetWrapperFn = core::mem::transmute(base + RVA_SIGNAL_SET_WRAPPER);
    setter(ped_id, BB_KEY_BIKE_PEDAL_RATE, rate);
}

#[cfg(all(windows, not(test)))]
unsafe extern "C" fn detour_bike_state_set(veh: *mut u8, veh_id: u32, state: i32) {
    let base = HOOK_GAME_BASE.load(Ordering::Acquire);
    if base == 0 {
        return;
    }
    let player_veh_id = PLAYER_VEH_ID.load(Ordering::Acquire);
    let override_state = STATE_OVERRIDE.load(Ordering::Acquire);
    let effective_state =
        if player_veh_id != 0 && veh_id == player_veh_id && override_state != STATE_OVERRIDE_NONE {
            STATE_HIT_COUNT.fetch_add(1, Ordering::Relaxed);
            LAST_ORIG_STATE.store(state, Ordering::Relaxed);
            LAST_APPLIED_STATE.store(override_state, Ordering::Relaxed);
            override_state
        } else {
            state
        };
    let orig: BikeStateSetFn = core::mem::transmute(base + RVA_BIKE_STATE_SET);
    orig(veh, veh_id, effective_state);
}

#[cfg(all(windows, not(test)))]
fn alloc_trampoline_near(base: usize) -> Result<usize, &'static str> {
    let try_addr = |cand: usize| -> Option<usize> {
        if cand == 0 || cand == base {
            return None;
        }
        let ptr = unsafe {
            win32::VirtualAlloc(
                cand as *mut core::ffi::c_void,
                TRAMPOLINE_SIZE,
                win32::MEM_COMMIT | win32::MEM_RESERVE,
                win32::PAGE_EXECUTE_READWRITE,
            )
        };
        if ptr.is_null() {
            return None;
        }
        let addr = ptr as usize;
        // Verify both call sites can reach the trampoline slots with a signed 32-bit rel32.
        let flush_next = base.wrapping_add(RVA_SIGNAL_RUNNER_FLUSH_CALL + 5);
        let state_next = base.wrapping_add(RVA_BIKE_STATE_CALL + 5);
        let flush_ok = i32::try_from(addr as i128 - flush_next as i128).is_ok();
        let state_ok =
            i32::try_from((addr + TRAMPOLINE_SLOT_STRIDE) as i128 - state_next as i128).is_ok();
        if flush_ok && state_ok {
            Some(addr)
        } else {
            unsafe {
                win32::VirtualFree(ptr, 0, win32::MEM_RELEASE);
            }
            None
        }
    };

    let mut delta = TRAMPOLINE_SCAN_STEP;
    while delta <= TRAMPOLINE_SCAN_LIMIT {
        if let Some(cand) = base.checked_sub(delta) {
            if let Some(addr) = try_addr(cand) {
                return Ok(addr);
            }
        }
        if let Some(cand) = base.checked_add(delta) {
            if let Some(addr) = try_addr(cand) {
                return Ok(addr);
            }
        }
        delta += TRAMPOLINE_SCAN_STEP;
    }
    Err("failed to allocate trampoline page within rel32 range of game base")
}

#[cfg(all(windows, not(test)))]
fn patch_qword_atomic(
    qword_addr: usize,
    call_addr: usize,
    expected: u64,
    replacement: u64,
) -> Result<(), &'static str> {
    let mut old_prot: u32 = 0;
    let prot_ok = unsafe {
        win32::VirtualProtect(
            qword_addr as *mut core::ffi::c_void,
            8,
            win32::PAGE_EXECUTE_READWRITE,
            &mut old_prot,
        )
    };
    if prot_ok == 0 {
        return Err("VirtualProtect RWX failed");
    }
    let cas_res = unsafe {
        let atom = &*(qword_addr as *const AtomicU64);
        atom.compare_exchange(expected, replacement, Ordering::AcqRel, Ordering::Acquire)
    };
    let mut _tmp: u32 = 0;
    unsafe {
        let _ = win32::VirtualProtect(
            qword_addr as *mut core::ffi::c_void,
            8,
            old_prot,
            &mut _tmp,
        );
        let _ = win32::FlushInstructionCache(
            win32::GetCurrentProcess(),
            call_addr as *const core::ffi::c_void,
            5,
        );
    }
    if cas_res.is_err() {
        return Err("atomic compare_exchange mismatch");
    }
    Ok(())
}

#[cfg(all(windows, not(test)))]
fn prepare_callsite(
    call_addr: usize,
    expected_target: usize,
    stub_addr: usize,
) -> Result<PatchedCallsite, &'static str> {
    if mem_read_bytes::<1>(call_addr) != Some([0xE8]) {
        return Err("call site opcode is not 0xE8");
    }
    let disp_addr = call_addr.checked_add(1).ok_or("call_addr overflow")?;
    let disp_mod8 = disp_addr & 7;
    if disp_mod8 > 4 {
        return Err("E8 rel32 crosses 8-byte alignment boundary");
    }
    let qword_addr = disp_addr & !7;
    let orig_qword_bytes = mem_read_bytes::<8>(qword_addr).ok_or("failed to read callsite qword")?;
    let orig_qword = u64::from_le_bytes(orig_qword_bytes);
    let patch = compute_callsite_patch(call_addr, orig_qword, stub_addr)?;
    if !verify_call_target(call_addr, patch.orig_rel32, expected_target) {
        return Err("original E8 rel32 target mismatch");
    }
    Ok(PatchedCallsite {
        call_addr,
        qword_addr: patch.qword_addr,
        orig_qword: patch.orig_qword,
        patched_qword: patch.patched_qword,
    })
}

fn ensure_hooks_installed(base: usize) -> Result<(), &'static str> {
    #[cfg(all(windows, not(test)))]
    {
        let mut guard = HOOK_STATE.lock().map_err(|_| "hook mutex poisoned")?;
        if guard.is_some() {
            return Ok(());
        }
        verify_all_signatures(base)?;
        HOOK_GAME_BASE.store(base, Ordering::Release);

        let trampoline = alloc_trampoline_near(base)?;
        let flush_stub = trampoline;
        let state_stub = trampoline + TRAMPOLINE_SLOT_STRIDE;

        let flush_bytes = encode_abs_jmp_stub(detour_signal_flush as *const () as usize);
        let state_bytes = encode_abs_jmp_stub(detour_bike_state_set as *const () as usize);
        unsafe {
            core::ptr::copy_nonoverlapping(flush_bytes.as_ptr(), flush_stub as *mut u8, flush_bytes.len());
            core::ptr::copy_nonoverlapping(state_bytes.as_ptr(), state_stub as *mut u8, state_bytes.len());
            let _ = win32::FlushInstructionCache(
                win32::GetCurrentProcess(),
                trampoline as *const core::ffi::c_void,
                TRAMPOLINE_SLOT_STRIDE * 2,
            );
        }

        let flush_site = match prepare_callsite(
            base + RVA_SIGNAL_RUNNER_FLUSH_CALL,
            base + RVA_SIGNAL_FLUSH,
            flush_stub,
        ) {
            Ok(s) => s,
            Err(e) => {
                unsafe {
                    win32::VirtualFree(trampoline as *mut core::ffi::c_void, 0, win32::MEM_RELEASE);
                }
                return Err(e);
            }
        };
        let state_site = match prepare_callsite(
            base + RVA_BIKE_STATE_CALL,
            base + RVA_BIKE_STATE_SET,
            state_stub,
        ) {
            Ok(s) => s,
            Err(e) => {
                unsafe {
                    win32::VirtualFree(trampoline as *mut core::ffi::c_void, 0, win32::MEM_RELEASE);
                }
                return Err(e);
            }
        };

        if let Err(e) = patch_qword_atomic(
            flush_site.qword_addr,
            flush_site.call_addr,
            flush_site.orig_qword,
            flush_site.patched_qword,
        ) {
            unsafe {
                win32::VirtualFree(trampoline as *mut core::ffi::c_void, 0, win32::MEM_RELEASE);
            }
            return Err(e);
        }
        if let Err(e) = patch_qword_atomic(
            state_site.qword_addr,
            state_site.call_addr,
            state_site.orig_qword,
            state_site.patched_qword,
        ) {
            // Roll back the first hook before freeing the trampoline page.
            let flush_restored = patch_qword_atomic(
                flush_site.qword_addr,
                flush_site.call_addr,
                flush_site.patched_qword,
                flush_site.orig_qword,
            )
            .is_ok();
            if flush_restored {
                std::thread::sleep(Duration::from_millis(UNLOAD_DRAIN_MS));
                unsafe {
                    win32::VirtualFree(trampoline as *mut core::ffi::c_void, 0, win32::MEM_RELEASE);
                }
            }
            return Err(e);
        }

        *guard = Some(InstalledHooks {
            trampoline,
            flush_site,
            state_site,
        });
        vicehook::log(&format!(
            "GTBikeVI [CADENCE]: hooks installed (base=0x{base:X}, tramp=0x{trampoline:X}, flush=0x{:X}, state=0x{:X})",
            flush_site.call_addr, state_site.call_addr
        ));
        Ok(())
    }
    #[cfg(any(not(windows), test))]
    {
        let _ = base;
        Err("cadence hooks require Windows runtime")
    }
}

/// Restore both patched `E8 rel32` call sites and release the trampoline page on plugin unload.
///
/// Safe to call even if hooks were never installed (becomes an immediate no-op with zero sleep).
pub fn restore_on_unload() {
    clear_override_atomics();
    #[cfg(all(windows, not(test)))]
    {
        let installed = match HOOK_STATE.lock() {
            Ok(mut guard) => guard.take(),
            Err(_) => None,
        };
        let Some(hooks) = installed else {
            return;
        };
        let flush_ok = patch_qword_atomic(
            hooks.flush_site.qword_addr,
            hooks.flush_site.call_addr,
            hooks.flush_site.patched_qword,
            hooks.flush_site.orig_qword,
        )
        .is_ok();
        let state_ok = patch_qword_atomic(
            hooks.state_site.qword_addr,
            hooks.state_site.call_addr,
            hooks.state_site.patched_qword,
            hooks.state_site.orig_qword,
        )
        .is_ok();

        std::thread::sleep(Duration::from_millis(UNLOAD_DRAIN_MS));

        if flush_ok && state_ok {
            unsafe {
                win32::VirtualFree(
                    hooks.trampoline as *mut core::ffi::c_void,
                    0,
                    win32::MEM_RELEASE,
                );
            }
            vicehook::log("GTBikeVI [CADENCE]: hooks restored and trampoline freed on unload");
        } else {
            vicehook::log(&format!(
                "GTBikeVI [CADENCE]: WARNING partial hook restore (flush_ok={flush_ok}, state_ok={state_ok}); keeping trampoline mapped"
            ));
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct CadenceSample {
    ped_id: u32,
    veh_id: u32,
    veh_type: Option<u8>,
    bb_comp: usize,
    bb_ptr: usize,
    bb_rate: Option<f32>,
    bb_state: Option<i32>,
    ctrl_state: Option<i32>,
    effort: Option<f32>,
    f0: Option<u8>,
    f1: Option<u8>,
    rpm: f32,
    flush_hits: u64,
    last_flush_ctx: usize,
    flush_ctx_match: bool,
    state_hits: u64,
    last_orig_state: i32,
    last_applied_state: i32,
}

fn read_entity_refs(base: usize, me: Entity, veh: Entity, on_bike: bool) -> (u32, u32, Option<u8>) {
    let mut ped_id = 0u32;
    let mut veh_id = 0u32;
    let mut veh_type = None;

    if me.valid() {
        let entity_ref: EntityRefFn = unsafe { core::mem::transmute(base + RVA_ENTITY_REF) };
        let ped_ptr = unsafe { entity_ref(&me) };
        if !ped_ptr.is_null() {
            ped_id = mem_read_u32(ped_ptr as usize + ENTITY_OFF_ID).unwrap_or(0);
        }
    }
    if on_bike && veh.valid() {
        let veh_ref: VehRefFn = unsafe { core::mem::transmute(base + RVA_VEH_REF) };
        let veh_ptr = unsafe { veh_ref(&veh) };
        if !veh_ptr.is_null() {
            let vp = veh_ptr as usize;
            veh_id = mem_read_u32(vp + ENTITY_OFF_ID).unwrap_or(0);
            veh_type = mem_read_bytes::<1>(vp + VEH_OFF_TYPE).map(|b| b[0]);
        }
    }
    (ped_id, veh_id, veh_type)
}

fn sample_blackboard_and_ctrl(
    base: usize,
    ped_id: u32,
    veh_id: u32,
    veh_type: Option<u8>,
    rpm: f32,
) -> CadenceSample {
    let mut s = CadenceSample {
        ped_id,
        veh_id,
        veh_type,
        rpm,
        flush_hits: FLUSH_HIT_COUNT.load(Ordering::Relaxed),
        last_flush_ctx: LAST_FLUSH_CTX.load(Ordering::Relaxed),
        flush_ctx_match: LAST_FLUSH_CTX_MATCH.load(Ordering::Relaxed),
        state_hits: STATE_HIT_COUNT.load(Ordering::Relaxed),
        last_orig_state: LAST_ORIG_STATE.load(Ordering::Relaxed),
        last_applied_state: LAST_APPLIED_STATE.load(Ordering::Relaxed),
        ..CadenceSample::default()
    };

    if ped_id != 0 {
        let get_bb: PedBlackboardFn = unsafe { core::mem::transmute(base + RVA_PED_BLACKBOARD) };
        let comp = unsafe { get_bb(ped_id) };
        if !comp.is_null() {
            let comp_addr = comp as usize;
            s.bb_comp = comp_addr;
            if let Some(bb_addr) = comp_addr.checked_add(PED_BB_COMP_OFF_BB) {
                s.bb_ptr = bb_addr;
                let try_f: BbTryGetFloatFn =
                    unsafe { core::mem::transmute(base + RVA_BB_TRY_GET_FLOAT) };
                let try_i: BbTryGetIntFn =
                    unsafe { core::mem::transmute(base + RVA_BB_TRY_GET_INT) };
                let mut rate_val = 0.0f32;
                if unsafe { try_f(bb_addr as *mut u8, BB_KEY_BIKE_PEDAL_RATE as u64, &mut rate_val) }
                    != 0
                {
                    s.bb_rate = Some(rate_val);
                }
                let mut state_val = 0i32;
                if unsafe {
                    try_i(bb_addr as *mut u8, BB_KEY_BIKE_PEDAL_STATE as u64, &mut state_val)
                } != 0
                {
                    s.bb_state = Some(state_val);
                }
            }
        }
    }

    if veh_id != 0 {
        let get_ctrl: VehControlFn = unsafe { core::mem::transmute(base + RVA_VEH_CONTROL) };
        let ctrl = unsafe { get_ctrl(veh_id) };
        if !ctrl.is_null() {
            let c = ctrl as usize;
            s.ctrl_state = mem_read_u32(c + VEH_CTRL_OFF_PEDAL_STATE).map(|v| v as i32);
            s.effort = mem_read_f32(c + VEH_CTRL_OFF_PEDAL_EFFORT);
            s.f0 = mem_read_bytes::<1>(c + VEH_CTRL_OFF_COAST_FLAG).map(|b| b[0]);
            s.f1 = mem_read_bytes::<1>(c + VEH_CTRL_OFF_PEDAL_ACTIVE).map(|b| b[0]);
        }
    }

    s
}

fn fmt_opt_f32(v: Option<f32>) -> String {
    match v {
        Some(x) => format!("{x:.2}"),
        None => "-".to_string(),
    }
}

fn fmt_opt_i32(v: Option<i32>) -> String {
    match v {
        Some(x) => format!("{x}"),
        None => "-".to_string(),
    }
}

fn fmt_opt_u8(v: Option<u8>) -> String {
    match v {
        Some(x) => format!("{x}"),
        None => "-".to_string(),
    }
}

fn format_overlay_line(mode: CadenceProbeMode, s: &CadenceSample) -> String {
    let base = format!(
        "CAD [{}] bb_r={} bb_s={} cs={} eff={} f={}/{} vt={} rpm={:.0}",
        mode.label(),
        fmt_opt_f32(s.bb_rate),
        fmt_opt_i32(s.bb_state),
        fmt_opt_i32(s.ctrl_state),
        fmt_opt_f32(s.effort),
        fmt_opt_u8(s.f0),
        fmt_opt_u8(s.f1),
        fmt_opt_u8(s.veh_type),
        s.rpm,
    );
    if mode.needs_hooks() {
        format!(
            "{base} fh={} cm={} sh={}",
            s.flush_hits, s.flush_ctx_match as u8, s.state_hits
        )
    } else {
        base
    }
}

fn format_log_line(mode: CadenceProbeMode, s: &CadenceSample) -> String {
    let is_bike = u8::from(s.veh_type == Some(VEHICLE_TYPE_BICYCLE));
    format!(
        "GTBikeVI [CADENCE] mode={} ped=0x{:X} veh=0x{:X} vt={}(bike={is_bike}) bb_rate={} bb_state={} ctrl_state={} effort={} f0/f1={}/{} rpm={:.1} fh={} ctx=0x{:X} cm={} sh={} st={}->{}",
        mode.label(),
        s.ped_id,
        s.veh_id,
        fmt_opt_u8(s.veh_type),
        fmt_opt_f32(s.bb_rate),
        fmt_opt_i32(s.bb_state),
        fmt_opt_i32(s.ctrl_state),
        fmt_opt_f32(s.effort),
        fmt_opt_u8(s.f0),
        fmt_opt_u8(s.f1),
        s.rpm,
        s.flush_hits,
        s.last_flush_ctx,
        s.flush_ctx_match as u8,
        s.state_hits,
        s.last_orig_state,
        s.last_applied_state,
    )
}

pub struct CadenceProbe {
    mode: CadenceProbeMode,
    sig_check: Option<Result<usize, &'static str>>,
    last_sample_at: Option<Instant>,
    last_overlay_line: String,
    hook_error: Option<&'static str>,
}

impl Default for CadenceProbe {
    fn default() -> Self {
        Self::new()
    }
}

impl CadenceProbe {
    pub fn new() -> Self {
        Self {
            mode: CadenceProbeMode::Off,
            sig_check: None,
            last_sample_at: None,
            last_overlay_line: String::new(),
            hook_error: None,
        }
    }

    fn ensure_sigs(&mut self) -> Result<usize, &'static str> {
        if let Some(res) = self.sig_check {
            return res;
        }
        let base = game_image_base();
        let res = verify_all_signatures(base).map(|()| base);
        match res {
            Ok(b) => vicehook::log(&format!(
                "GTBikeVI [CADENCE]: all 12 GTA VI 1.0.2.1 signatures verified (base=0x{b:X})"
            )),
            Err(name) => vicehook::log(&format!(
                "GTBikeVI [CADENCE]: signature check FAILED at '{name}' (base=0x{base:X})"
            )),
        }
        self.sig_check = Some(res);
        res
    }

    pub fn cycle_mode(&mut self) {
        self.mode = self.mode.next();
        self.last_sample_at = None;
        self.hook_error = None;

        // Always reset detour override atomics on mode change so previous modes never stick.
        clear_override_atomics();

        if self.mode == CadenceProbeMode::Off {
            self.last_overlay_line.clear();
            let msg = "GTBikeVI: Cadence probe OFF";
            vicehook::log(msg);
            vicehook::notify(msg);
            return;
        }

        let base = match self.ensure_sigs() {
            Ok(b) => b,
            Err(name) => {
                self.hook_error = Some(name);
                let msg = format!("GTBikeVI: Cadence probe SIG MISMATCH ({name})");
                vicehook::log(&msg);
                vicehook::notify(&msg);
                self.last_overlay_line = format!("CAD [{}] SIG MISMATCH: {name}", self.mode.label());
                return;
            }
        };

        if self.mode.needs_hooks() {
            if let Err(err) = ensure_hooks_installed(base) {
                self.hook_error = Some(err);
                let msg = format!("GTBikeVI: Cadence hook failed ({err})");
                vicehook::log(&msg);
                vicehook::notify(&msg);
                self.last_overlay_line = format!("CAD [{}] HOOK ERR: {err}", self.mode.label());
                return;
            }
        }

        let msg = format!("GTBikeVI: Cadence probe {}", self.mode.label());
        vicehook::log(&msg);
        vicehook::notify(&msg);
    }

    /// Execute the active cadence probe mode for this frame.
    /// Returns an overlay line when the probe wants one drawn.
    pub fn tick(
        &mut self,
        now: Instant,
        me: Entity,
        veh: Entity,
        on_bike: bool,
        cadence_rpm: f32,
    ) -> Option<&str> {
        if self.mode == CadenceProbeMode::Off {
            return None;
        }
        if self.hook_error.is_some() {
            return (!self.last_overlay_line.is_empty()).then_some(self.last_overlay_line.as_str());
        }
        let Ok(base) = self.ensure_sigs() else {
            return (!self.last_overlay_line.is_empty()).then_some(self.last_overlay_line.as_str());
        };

        let (ped_id, veh_id, veh_type) = read_entity_refs(base, me, veh, on_bike);

        // Apply active mode override before sampling so Observe/Script/Hook reflect current state.
        match self.mode {
            CadenceProbeMode::Off | CadenceProbeMode::Observe => {
                clear_override_atomics();
            }
            CadenceProbeMode::ScriptSlow if on_bike && ped_id != 0 => {
                clear_override_atomics();
                let setter: SignalSetWrapperFn =
                    unsafe { core::mem::transmute(base + RVA_SIGNAL_SET_WRAPPER) };
                unsafe { setter(ped_id, BB_KEY_BIKE_PEDAL_RATE, SCRIPT_SLOW_RATE) };
            }
            CadenceProbeMode::ScriptFast if on_bike && ped_id != 0 => {
                clear_override_atomics();
                let setter: SignalSetWrapperFn =
                    unsafe { core::mem::transmute(base + RVA_SIGNAL_SET_WRAPPER) };
                unsafe { setter(ped_id, BB_KEY_BIKE_PEDAL_RATE, SCRIPT_FAST_RATE) };
            }
            CadenceProbeMode::ScriptSlow | CadenceProbeMode::ScriptFast => {
                clear_override_atomics();
            }
            CadenceProbeMode::HookSlow
            | CadenceProbeMode::HookFast
            | CadenceProbeMode::HookCoast
            | CadenceProbeMode::HookLiveCadence => {
                if on_bike && ped_id != 0 {
                    PLAYER_PED_ID.store(ped_id, Ordering::Release);
                    PLAYER_VEH_ID.store(veh_id, Ordering::Release);
                    let (rate_opt, state_opt) = match self.mode {
                        CadenceProbeMode::HookSlow => (Some(HOOK_SLOW_RATE), None),
                        CadenceProbeMode::HookFast => (Some(HOOK_FAST_RATE), None),
                        CadenceProbeMode::HookCoast => (None, Some(BIKE_STATE_COAST)),
                        CadenceProbeMode::HookLiveCadence => {
                            let ovr = compute_live_cadence_override(cadence_rpm);
                            (ovr.rate, Some(ovr.state))
                        }
                        _ => (None, None),
                    };
                    ACTIVE_RATE_BITS.store(rate_opt.map_or(0, f32::to_bits), Ordering::Release);
                    STATE_OVERRIDE.store(state_opt.unwrap_or(STATE_OVERRIDE_NONE), Ordering::Release);
                } else {
                    clear_override_atomics();
                }
            }
        }

        let due = self
            .last_sample_at
            .is_none_or(|prev| now.duration_since(prev) >= OBSERVE_INTERVAL);
        if due {
            self.last_sample_at = Some(now);
            let sample = sample_blackboard_and_ctrl(base, ped_id, veh_id, veh_type, cadence_rpm);
            PLAYER_BB_COMP_PTR.store(sample.bb_comp, Ordering::Release);
            PLAYER_BB_PTR.store(sample.bb_ptr, Ordering::Release);
            vicehook::log(&format_log_line(self.mode, &sample));
            self.last_overlay_line = format_overlay_line(self.mode, &sample);
        }

        (!self.last_overlay_line.is_empty()).then_some(self.last_overlay_line.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_cycles_through_all_eight_states() {
        let mut m = CadenceProbeMode::Off;
        let expected = [
            CadenceProbeMode::Observe,
            CadenceProbeMode::ScriptSlow,
            CadenceProbeMode::ScriptFast,
            CadenceProbeMode::HookSlow,
            CadenceProbeMode::HookFast,
            CadenceProbeMode::HookCoast,
            CadenceProbeMode::HookLiveCadence,
            CadenceProbeMode::Off,
        ];
        for exp in expected {
            m = m.next();
            assert_eq!(m, exp);
        }
        assert!(!CadenceProbeMode::Off.needs_hooks());
        assert!(!CadenceProbeMode::Observe.needs_hooks());
        assert!(!CadenceProbeMode::ScriptSlow.needs_hooks());
        assert!(!CadenceProbeMode::ScriptFast.needs_hooks());
        assert!(CadenceProbeMode::HookSlow.needs_hooks());
        assert!(CadenceProbeMode::HookFast.needs_hooks());
        assert!(CadenceProbeMode::HookCoast.needs_hooks());
        assert!(CadenceProbeMode::HookLiveCadence.needs_hooks());
    }

    #[test]
    fn live_cadence_override_math() {
        // Coasting <= 1.0 RPM and invalid values
        for rpm in [0.0, 0.5, 1.0, -10.0, f32::NAN, f32::INFINITY] {
            assert_eq!(
                compute_live_cadence_override(rpm),
                LiveCadenceOverride {
                    state: BIKE_STATE_COAST,
                    rate: None,
                }
            );
        }
        // Very low pedaling clamps up to 0.15
        let tiny = compute_live_cadence_override(2.0);
        assert_eq!(tiny.state, BIKE_STATE_PEDAL);
        assert_eq!(tiny.rate, Some(0.15));

        // 55 RPM -> 55 / 75 = 0.7333...
        let low = compute_live_cadence_override(55.0);
        assert_eq!(low.state, BIKE_STATE_PEDAL);
        assert!((low.rate.unwrap() - (55.0 / 75.0)).abs() < 1e-6);

        // 85 RPM -> 85 / 75 = 1.1333...
        let cruise = compute_live_cadence_override(85.0);
        assert_eq!(cruise.state, BIKE_STATE_PEDAL);
        assert!((cruise.rate.unwrap() - (85.0 / 75.0)).abs() < 1e-6);

        // 120 RPM -> 120 / 75 = 1.6
        let sprint = compute_live_cadence_override(120.0);
        assert_eq!(sprint.state, BIKE_STATE_PEDAL);
        assert!((sprint.rate.unwrap() - 1.6).abs() < 1e-6);

        // Extreme RPM clamps to 2.2
        let max = compute_live_cadence_override(200.0);
        assert_eq!(max.state, BIKE_STATE_PEDAL);
        assert_eq!(max.rate, Some(2.2));
    }

    #[test]
    fn callsite_patch_flush_disp_mod8_3() {
        // Real 1.0.2.1 signal runner flush site: 0x051D_B23A (disp_mod8 = 3, rel32 = 0xA1 -> 0x051D_B2E0)
        let base: usize = 0x0000_7FF6_0000_0000;
        let call_addr = base + RVA_SIGNAL_RUNNER_FLUSH_CALL;
        assert_eq!((call_addr + 1) & 7, 3);
        let qword_addr = (call_addr + 1) & !7;
        assert_eq!(qword_addr, base + 0x051D_B238);

        // Bytes from SIG_SIGNAL_RUNNER_FLUSH[16..24]: 48 89 F2 E8 A1 00 00 00 49 -> offset 16 is F2
        let orig_bytes = [0x89, 0xF2, 0xE8, 0xA1, 0x00, 0x00, 0x00, 0x49];
        let orig_qword = u64::from_le_bytes(orig_bytes);
        let stub_addr = base - 0x0001_0000;

        let patch = compute_callsite_patch(call_addr, orig_qword, stub_addr).unwrap();
        assert_eq!(patch.qword_addr, qword_addr);
        assert_eq!(patch.disp_mod8, 3);
        assert_eq!(patch.orig_rel32, 0xA1);
        assert!(verify_call_target(
            call_addr,
            patch.orig_rel32,
            base + RVA_SIGNAL_FLUSH
        ));
        assert!(verify_call_target(call_addr, patch.new_rel32, stub_addr));

        // Surrounding bytes must stay untouched!
        let patched_bytes = patch.patched_qword.to_le_bytes();
        assert_eq!(&patched_bytes[0..3], &orig_bytes[0..3]);
        assert_eq!(patched_bytes[7], orig_bytes[7]);
        assert_eq!(
            i32::from_le_bytes([
                patched_bytes[3],
                patched_bytes[4],
                patched_bytes[5],
                patched_bytes[6],
            ]),
            patch.new_rel32
        );
    }

    #[test]
    fn callsite_patch_state_disp_mod8_4() {
        // Real 1.0.2.1 bike state call site: 0x0127_BFE3 (disp_mod8 = 4, rel32 = 0xFF774408 -> 0x009F_03F0)
        let base: usize = 0x0000_7FF6_0000_0000;
        let call_addr = base + RVA_BIKE_STATE_CALL;
        assert_eq!((call_addr + 1) & 7, 4);
        let qword_addr = (call_addr + 1) & !7;
        assert_eq!(qword_addr, base + 0x0127_BFE0);

        let orig_bytes = [0x48, 0x89, 0xE9, 0xE8, 0x08, 0x44, 0x77, 0xFF];
        let orig_qword = u64::from_le_bytes(orig_bytes);
        let stub_addr = base + 0x0200_0000;

        let patch = compute_callsite_patch(call_addr, orig_qword, stub_addr).unwrap();
        assert_eq!(patch.qword_addr, qword_addr);
        assert_eq!(patch.disp_mod8, 4);
        assert!(verify_call_target(
            call_addr,
            patch.orig_rel32,
            base + RVA_BIKE_STATE_SET
        ));
        assert!(verify_call_target(call_addr, patch.new_rel32, stub_addr));

        // Surrounding bytes (0..4) must stay untouched!
        let patched_bytes = patch.patched_qword.to_le_bytes();
        assert_eq!(&patched_bytes[0..4], &orig_bytes[0..4]);
        assert_eq!(
            i32::from_le_bytes([
                patched_bytes[4],
                patched_bytes[5],
                patched_bytes[6],
                patched_bytes[7],
            ]),
            patch.new_rel32
        );
    }

    #[test]
    fn callsite_patch_rejects_unaligned_and_non_call_and_out_of_range() {
        // disp_mod8 = 5 crosses 8-byte boundary
        assert!(compute_callsite_patch(0x1004, 0xE800_0000_0000_0000, 0x2000).is_err());
        // wrong opcode (0xE9 jmp instead of 0xE8 call)
        let bad = u64::from_le_bytes([0x90, 0x90, 0xE9, 0, 0, 0, 0, 0x90]);
        assert!(compute_callsite_patch(0x1002, bad, 0x2000).is_err());
        // stub beyond ±2 GiB
        let ok = u64::from_le_bytes([0x90, 0x90, 0xE8, 0, 0, 0, 0, 0x90]);
        assert!(compute_callsite_patch(0x1002, ok, 0x1_0000_0000).is_err());
    }

    #[test]
    fn abs_jmp_stub_and_signature_lengths_and_constants() {
        let target: usize = 0x0123_4567_89AB_CDEF;
        let stub = encode_abs_jmp_stub(target);
        assert_eq!(&stub[0..6], &[0xFF, 0x25, 0x00, 0x00, 0x00, 0x00]);
        assert_eq!(u64::from_le_bytes(stub[6..14].try_into().unwrap()), target as u64);

        // Verify signature lengths and embedded target invariants
        assert_eq!(SIG_ENTITY_REF.len(), 24);
        assert_eq!(SIG_VEH_REF.len(), 20);
        assert_eq!(SIG_PED_BLACKBOARD.len(), 32);
        assert_eq!(SIG_VEH_CONTROL.len(), 32);
        assert_eq!(SIG_SIGNAL_SET_WRAPPER.len(), 24);
        assert_eq!(SIG_BB_TRY_GET_FLOAT.len(), 24);
        assert_eq!(SIG_BB_TRY_GET_INT.len(), 24);
        assert_eq!(SIG_SIGNAL_FLUSH.len(), 28);
        assert_eq!(SIG_SIGNAL_RUNNER_FLUSH.len(), 24);
        assert_eq!(SIG_BIKE_PEDAL_CTOR.len(), 36);
        assert_eq!(SIG_BIKE_STATE_SET.len(), 28);
        assert_eq!(SIG_BIKE_STATE_CALLSITE.len(), 24);

        // Verify constructor embeds BB_KEY_BIKE_PEDAL_RATE and RVA_BIKE_PEDAL_RATE_VTABLE
        assert_eq!(
            u32::from_le_bytes(SIG_BIKE_PEDAL_CTOR[19..23].try_into().unwrap()),
            BB_KEY_BIKE_PEDAL_RATE
        );
        let vt_disp = i32::from_le_bytes(SIG_BIKE_PEDAL_CTOR[7..11].try_into().unwrap());
        assert_eq!(
            (RVA_BIKE_PEDAL_CTOR_SIG + 11) as i128 + vt_disp as i128,
            RVA_BIKE_PEDAL_RATE_VTABLE as i128
        );

        // Verify call-site signatures actually have 0xE8 at their call offsets
        assert_eq!(SIG_SIGNAL_RUNNER_FLUSH[SIGNAL_RUNNER_FLUSH_CALL_OFF], 0xE8);
        assert_eq!(SIG_BIKE_STATE_CALLSITE[BIKE_STATE_CALL_OFF], 0xE8);
    }

    #[test]
    fn restore_on_unload_is_safe_noop_when_no_hooks_installed() {
        restore_on_unload();
    }
}
